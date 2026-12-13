use super::super::{
    files::{format, validation, writes::Batch},
    input, read_link,
    sync::{deliver, refresh_locked, snapshot::Snapshot},
    Delivery, RepositoryRefresh,
};
use super::{
    check_private, environment_stem, files, local_path, read_file, shared_file, with_refresh,
    Entries, LocalValue, LocalValues, Shared, Target, COLLECTION,
};
use crate::{
    commands::models::{SharePreview, SharedVariableChange},
    storage::StorageError,
};
use rusqlite::Connection;

pub(crate) fn read_shared(
    connection: &Connection,
    target: &Target,
    key: &str,
) -> Result<String, StorageError> {
    let (_, _, mut shared) = shared_file(connection, target)?;
    shared
        .values
        .remove(key)
        .ok_or_else(|| input(format!("No shared value for {key:?}.")))
}

struct Promotion {
    preview: SharePreview,
    bytes: Option<Vec<u8>>,
    local: Entries,
}

fn local_scope(path: &str) -> Option<&str> {
    (path != COLLECTION).then(|| environment_stem(path))
}

fn promotion(
    target: &Target,
    path: &str,
    shared: &Shared,
    key: &str,
) -> Result<Promotion, StorageError> {
    let (bytes, local) = read_file(&target.root, &local_path(local_scope(path)))?;
    let (value, enabled, sensitive) = local
        .get(key)
        .ok_or_else(|| input("Save the local variable before sharing it."))?
        .fields();
    let required = shared.secrets.contains(key);
    Ok(Promotion {
        preview: SharePreview {
            destination: target
                .root
                .join(".conductor")
                .join(path)
                .display()
                .to_string(),
            key: key.into(),
            value: value.into(),
            required,
            enabled,
            previous: shared.values.get(key).cloned(),
            sensitive,
        },
        bytes,
        local,
    })
}

pub(crate) fn preview_share(
    connection: &Connection,
    target: &Target,
    key: &str,
) -> Result<SharePreview, StorageError> {
    let (path, _, shared) = shared_file(connection, target)?;
    Ok(promotion(target, &path, &shared, key)?.preview)
}

pub(crate) fn edit_shared(
    db: &mut Connection,
    target: &Target,
    key: &str,
    change: SharedVariableChange,
) -> Result<RepositoryRefresh, StorageError> {
    with_refresh(db, target, |db, batch| {
        let id = &target.collection_id;
        let link = read_link(db, id)?.ok_or_else(|| input("Folder disconnected."))?;
        write_shared(db, batch, target, key, change)?;
        let (changes, snapshot) = refresh_locked(
            db,
            id,
            &link,
            Snapshot::read(&target.root),
            Delivery::Immediate,
        )?;
        if snapshot.is_none() {
            return Err(input(
                "Could not verify the updated folder. Refresh before retrying.",
            ));
        }
        deliver(db, [(id.clone(), link, changes)])
    })
}

fn write_shared(
    connection: &Connection,
    batch: &mut Batch,
    target: &Target,
    key: &str,
    change: SharedVariableChange,
) -> Result<(), StorageError> {
    let key = key.trim();
    if !validation::valid_variable_key(key) {
        return Err(input("Enter a variable name."));
    }
    let (path, bytes, before) = shared_file(connection, target)?;
    let mut after = before.clone();
    let mut cleanup = None;
    match change {
        SharedVariableChange::MakeShared { mut preview } => {
            let current = promotion(target, &path, &before, key)?;
            // Legacy display metadata is not part of publication approval.
            preview.sensitive = current.preview.sensitive;
            if current.preview != preview {
                return Err(input(
                    "The variable or destination changed. Review it again before sharing.",
                ));
            }
            check_private(&target.root, &[&local_path(local_scope(&path))])?;
            after.secrets.remove(key);
            after.values.insert(key.into(), preview.value);
            cleanup = Some(current);
        }
        SharedVariableChange::Value { previous, value } => {
            if before.secrets.contains(key) {
                return Err(input(format!(
                    "The required secret {key:?} can only have a local value."
                )));
            }
            if before.values.get(key) != Some(&previous) {
                return Err(input(format!(
                    "Public value for {key:?} changed on disk. Reopen the editor."
                )));
            }
            if previous == value {
                return Ok(());
            }
            after.values.insert(key.into(), value);
        }
        SharedVariableChange::Remove { previous } => {
            if before.values.get(key) != Some(&previous) {
                return Err(input(format!(
                    "Public value for {key:?} changed on disk. Refresh and retry."
                )));
            }
            after.values.remove(key);
        }
        SharedVariableChange::MakePrivate { previous } => {
            if before.values.get(key) != Some(&previous) {
                return Err(input(format!(
                    "Public value for {key:?} changed on disk. Refresh and retry."
                )));
            }
            let local = local_path(local_scope(&path));
            let (original, entries) = read_file(&target.root, &local)?;
            if entries.contains_key(key) {
                return Err(input(format!(
                    "Private value exists for {key:?}. Refresh to review it."
                )));
            }
            // Write privately first so a failed shared-file update never loses the value.
            let mut next = entries.clone();
            next.insert(key.into(), LocalValue::Plain(previous));
            files::write_file(batch, &target.root, &local, original, &entries, &next)?;
            after.values.remove(key);
            after.secrets.insert(key.into());
        }
        SharedVariableChange::RequiredSecret => {
            if before.values.contains_key(key) {
                return Err(input(format!(
                    "{key:?} already has a public value. Choose another name."
                )));
            }
            let mut placeholder = LocalValues::default();
            placeholder
                .entries_mut(local_scope(&path))
                .insert(key.into(), LocalValue::Plain(String::new()));
            files::merge_local(batch, &target.root, &placeholder)?;
            if !after.secrets.insert(key.into()) {
                return Ok(());
            }
        }
    }
    let previous = format::shared_map(&before.values, &before.secrets, &before.order);
    let next = format::shared_map(&after.values, &after.secrets, &after.order);
    let encoded = if bytes.is_empty() {
        format::encode(&next)?
    } else {
        files::update_json(&bytes, &previous, &next)?
    };
    batch.replace(
        &target.root,
        &path,
        (!bytes.is_empty()).then_some(bytes),
        Some(encoded),
    )?;
    if let Some(current) = cleanup {
        let mut next = current.local.clone();
        next.shift_remove(key);
        files::write_override(
            batch,
            &target.root,
            &local_path(local_scope(&path)),
            current.bytes,
            &current.local,
            &next,
        )?;
    }
    Ok(())
}
