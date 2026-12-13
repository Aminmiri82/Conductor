use super::super::{
    files::{
        format, paths,
        writes::{with_files, Batch},
    },
    input, lock_root, read_link, read_manifest,
    sync::snapshot::{file_metadata, file_stamp},
    Changes,
};
use super::{
    cache_scope, files, private, projection, read_file, shared_file, Entries, LocalValue, Target,
    LOCAL,
};
use crate::{
    commands::models::{VariableChange, VariableOrigin},
    storage::StorageError,
};
use rusqlite::{params, Connection, Transaction};
use std::collections::{BTreeMap, BTreeSet};

fn advance_local_watch(
    db: &Connection,
    target: &Target,
    path: &str,
    prior: Option<(u64, u64)>,
    entries: &Entries,
) -> Result<(), StorageError> {
    let Some(mut watch) = read_link(db, &target.collection_id)?
        .filter(|link| link.issue.is_none())
        .and_then(|link| link.watch)
    else {
        return Ok(());
    };
    let previous = if path == LOCAL {
        watch.local
    } else {
        watch.private.get(path).copied()
    };
    if !watch.issues.is_empty() || previous != prior.map(|(stamp, _)| stamp) {
        return Ok(());
    }
    let root = &target.root;
    let stamp = file_stamp(root, path)?;
    let Ok((bytes, actual)) = read_file(root, path) else {
        return Ok(());
    };
    let deleted = entries.is_empty() && target.private_file.is_none();
    if bytes.is_none() != deleted || actual != *entries || file_stamp(root, path)? != stamp {
        return Ok(());
    }
    let Some(remaining) = watch
        .local_bytes
        .checked_sub(prior.map_or(0, |(_, len)| len))
    else {
        return Ok(());
    };
    watch.local_bytes = remaining + bytes.map_or(0, |b| b.len() as u64);
    if watch.local_bytes > paths::MAX_FILE_BYTES {
        return Ok(());
    }
    if path == LOCAL {
        watch.local = stamp
    } else if let Some(value) = stamp {
        watch.private.insert(path.into(), value);
    } else {
        watch.private.remove(path);
    }
    db.execute(
        "UPDATE repository_links SET watch_stamp=? WHERE collection_id=?",
        params![serde_json::to_string(&watch)?, target.collection_id],
    )?;
    Ok(())
}

fn update(
    batch: &mut Batch,
    connection: &Connection,
    target: &Target,
    edit: Option<&VariableChange>,
    operation: impl FnOnce(&mut Entries, &BTreeSet<String>) -> Result<(), StorageError>,
) -> Result<bool, StorageError> {
    read_manifest(&target.root, Some(&target.manifest_id))?;
    let path = if let Some(file) = &target.private_file {
        private::check_standalone(&target.root, file)?;
        file.clone()
    } else {
        target.local_override(connection)?
    };
    let prior = file_metadata(&target.root, &path)?;
    let (bytes, before) = read_file(&target.root, &path)?;
    if bytes.is_none() && target.private_file.is_some() {
        return Err(input("Private environment no longer exists."));
    }
    let mut entries = before.clone();
    let mut shared = projection(connection, &target.collection_id, &target.scope_id)?;
    // A retry can find the local value already written. Use the submitted
    // origin to distinguish a new key from a script or file-only override.
    let mut placeholder_write = None;
    if let Some(change) = edit.filter(|_| target.private_file.is_none()) {
        let added = change
            .upserts
            .iter()
            .filter(|row| row.origin.is_none())
            .map(|row| row.key.trim())
            .filter(|key| {
                !key.is_empty()
                    && !shared.values.contains_key(*key)
                    && !shared.secrets.contains(*key)
            })
            .collect::<Vec<_>>();
        if !added.is_empty() {
            let (public, original, mut current) = shared_file(connection, target)?;
            let previous = format::shared_map(&current.values, &current.secrets, &current.order);
            let mut next = previous.clone();
            for key in &added {
                next.entry(*key).or_insert(None);
            }
            if next.len() != previous.len() {
                let encoded = if original.is_empty() {
                    format::encode(&next)?
                } else {
                    files::update_json(&original, &previous, &next)?
                };
                placeholder_write = Some((public, original, encoded));
            }
            for key in added {
                if !current.values.contains_key(key) && current.secrets.insert(key.into()) {
                    current.order.push(key.into());
                }
            }
            shared = current;
        }
    }
    operation(&mut entries, &shared.secrets)?;
    files::validate_entries(&entries)?;
    if entries != before {
        let write = if target.private_file.is_some() {
            files::write_file
        } else {
            if entries.is_empty() && path != LOCAL {
                // An external editor can remove the public file while we hold
                // the app lock. Do not delete a now-standalone environment.
                target.read_environment(connection)?;
            }
            files::write_override
        };
        write(batch, &target.root, &path, bytes, &before, &entries)?;
    }
    if let Some((public, original, encoded)) = placeholder_write {
        batch.replace(
            &target.root,
            &public,
            (!original.is_empty()).then_some(original),
            Some(encoded),
        )?;
    }
    let changed = cache_scope(
        connection,
        &target.collection_id,
        &target.scope_id,
        (&shared.values, &shared.secrets, &shared.order),
        Some(&entries),
        edit,
    )?;
    if entries != before && shared.secrets.iter().all(|key| entries.contains_key(key)) {
        advance_local_watch(connection, target, &path, prior, &entries)?;
    }
    if changed && edit.is_none() {
        let mut pending = Changes {
            variables: true,
            ..Default::default()
        };
        if let Some(older) =
            read_link(connection, &target.collection_id)?.and_then(|link| link.pending)
        {
            pending.include_pending(&older)?;
        }
        connection.execute(
            "UPDATE repository_links SET pending_changes=? WHERE collection_id=?",
            params![serde_json::to_string(&pending)?, target.collection_id],
        )?;
    }
    Ok(changed)
}

// A script or transfer can touch more than one folder. Always take
// the locks in path order, and only once for each folder.
fn lock_folders<'a>(
    targets: impl Iterator<Item = &'a Target>,
) -> Result<Vec<impl Drop>, StorageError> {
    targets
        .map(|target| &target.root)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|root| lock_root(root))
        .collect()
}

pub(crate) fn edit(
    tx: Transaction<'_>,
    changes: &[(Target, &VariableChange)],
) -> Result<bool, StorageError> {
    let mut by_scope: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (target, change) in changes {
        by_scope
            .entry((&target.root, &target.scope_id))
            .or_default()
            .push((target, *change));
    }
    let _locks = lock_folders(changes.iter().map(|entry| &entry.0))?;
    // A transfer intentionally leaves a durable copy if source removal fails.
    // Retry can find both copies, but never neither.
    if by_scope.len() > 1 && changes.iter().any(|(_, change)| !change.deletes.is_empty()) {
        with_files(|batch| {
            for changes in by_scope.values() {
                if changes.iter().any(|(_, change)| !change.upserts.is_empty()) {
                    edit_file(batch, &tx, changes, false)?;
                }
            }
            Ok(())
        })?;
    }
    with_files(|batch| {
        let mut needs_reload = false;
        for changes in by_scope.values() {
            needs_reload |= edit_file(batch, &tx, changes, true)?;
        }
        tx.commit()?;
        Ok(needs_reload)
    })
}

fn edit_file(
    batch: &mut Batch,
    connection: &Connection,
    changes: &[(&Target, &VariableChange)],
    apply_deletes: bool,
) -> Result<bool, StorageError> {
    update(
        batch,
        connection,
        changes[0].0,
        Some(changes[0].1),
        |entries, required| {
            for (_, change) in changes {
                let baseline: BTreeMap<_, _> = change
                    .baseline
                    .iter()
                    .flatten()
                    .map(|row| (row.key.as_str(), row))
                    .collect();

                if apply_deletes {
                    for key in &change.deletes {
                        entries.shift_remove(key);
                    }
                }
                for variable in &change.upserts {
                    let key = variable.key.trim();
                    if key.is_empty() {
                        continue;
                    }
                    let (mut value, mut enabled, mut sensitive) = (
                        variable.value.as_str(),
                        variable.enabled,
                        variable.sensitive,
                    );
                    if let Some(prior) = baseline.get(key) {
                        if let Some(latest) = entries.get(key) {
                            let (latest_value, latest_enabled, latest_sensitive) = latest.fields();
                            if value == prior.value {
                                value = latest_value;
                            }
                            if enabled == prior.enabled {
                                enabled = latest_enabled;
                            }
                            if sensitive == prior.sensitive {
                                sensitive = latest_sensitive;
                            }
                        } else if prior.origin == Some(VariableOrigin::Local)
                            && value == prior.value
                            && !change.deletes.iter().any(|removed| removed == key)
                        {
                            return Err(input(format!(
                                "Private variable {key:?} was removed. Refresh before editing."
                            )));
                        }
                    }
                    let updated = LocalValue::edited(
                        entries.get(key),
                        value,
                        enabled,
                        sensitive,
                        required.contains(key),
                    );
                    entries.insert(key.into(), updated);
                }
            }
            Ok(())
        },
    )
}

pub(crate) fn set_script_values(
    tx: Transaction<'_>,
    writes: &[(Target, &str, &str)],
) -> Result<(), StorageError> {
    let mut groups = BTreeMap::new();
    for (target, key, value) in writes {
        groups
            .entry((&target.root, &target.scope_id))
            .or_insert_with(Vec::new)
            .push((target, *key, *value));
    }
    let _locks = lock_folders(writes.iter().map(|entry| &entry.0))?;
    with_files(|batch| {
        for writes in groups.into_values() {
            update(batch, &tx, writes[0].0, None, |entries, required| {
                for (_, key, value) in &writes {
                    let prior = entries.get(*key);
                    let updated = LocalValue::edited(
                        prior,
                        value,
                        true,
                        prior.is_some_and(|v| v.fields().2),
                        required.contains(*key),
                    );
                    entries.insert((*key).into(), updated);
                }
                Ok(())
            })?;
        }
        tx.commit()?;
        Ok(())
    })
}
