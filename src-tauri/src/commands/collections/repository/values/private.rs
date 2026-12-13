use super::super::{
    cache::Files,
    files::{format, paths, validation, writes::Batch},
    input, read_link, read_manifest,
    sync::{refresh_locked, snapshot::Snapshot},
    Changes, Delivery,
};
use super::{
    cache_scope, check_private, ensure_ignore, environment_stem, files, local_path, private_stem,
    read_file, target, with_refresh, Entries, LocalValue, LocalValues, Shared, Target,
    ENVIRONMENTS, LOCAL,
};
use crate::{
    commands::models::{PrivateEnvironmentAction as Action, VariableTarget},
    storage::StorageError,
};
use rusqlite::{params, Connection};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(in super::super) fn id(cid: &str, path: &str) -> String {
    format!("{cid}/private/{path}")
}

// Every local file without a shared sibling is a complete environment.
// Keep its bytes out of repository_files and the shared projection.
pub(in super::super) fn cache(
    connection: &Connection,
    cid: &str,
    files: &Files,
    local: &LocalValues,
    changes: &mut Changes,
) -> Result<(), StorageError> {
    let mut statement = connection.prepare(
        "SELECT id, private_file FROM environments WHERE collection_id=? AND private_file IS NOT NULL",
    )?;
    let mut old = statement
        .query_map([cid], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, String>(0)?))
        })?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let now = chrono::Utc::now().to_rfc3339();
    for (stem, entries) in &local.environments {
        if files.contains_key(&format!("{ENVIRONMENTS}/{stem}.json")) {
            continue;
        }
        let path = local_path(Some(stem));
        old.remove(&path);
        let scope = id(cid, &path);
        let name = stem;
        if connection.execute(
            "INSERT INTO environments(id, collection_id, name, private_file, created_at, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, updated_at=excluded.updated_at
             WHERE name IS NOT excluded.name",
            params![scope, cid, name, path, now],
        )? > 0 {
            changes.environments.push(scope.clone());
        }
        changes.variables |= cache_scope(
            connection,
            cid,
            &scope,
            (&BTreeMap::new(), &BTreeSet::new(), &[]),
            Some(&entries.0),
            None,
        )?;
    }
    for scope in old.into_values() {
        connection.execute(
            "DELETE FROM repository_variables WHERE collection_id=? AND scope_id=?",
            [cid, &scope],
        )?;
        connection.execute("DELETE FROM environments WHERE id=?", [&scope])?;
        changes.environments.push(scope);
        changes.variables = true;
    }
    Ok(())
}

fn create(
    batch: &mut Batch,
    root: &Path,
    name: &str,
    entries: Entries,
) -> Result<String, StorageError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(input("Enter an environment name."));
    }
    let mut slugs = paths::Slugs::default();
    for path in paths::list(root, ENVIRONMENTS)? {
        if let Some(base) = path
            .strip_suffix(".local.json")
            .or_else(|| path.strip_suffix(".json"))
        {
            slugs.reserve(base);
        }
    }
    let path = local_path(Some(environment_stem(&slugs.file(ENVIRONMENTS, name))));
    files::write_file(batch, root, &path, None, &Entries::new(), &entries)?;
    Ok(path)
}

fn rename(
    batch: &mut Batch,
    root: &Path,
    stem: &str,
    name: &str,
    shared_bytes: Option<Vec<u8>>,
) -> Result<String, StorageError> {
    if name.trim().is_empty() {
        return Err(input("Enter an environment name."));
    }
    let next = paths::slug(name);
    let shared = format!("{ENVIRONMENTS}/{stem}.json");
    let new_shared = format!("{ENVIRONMENTS}/{next}.json");
    paths::validate_readable_path(&new_shared)?;
    if next == stem {
        return Ok(next);
    }
    let local = local_path(Some(stem));
    let new_local = local_path(Some(&next));
    if paths::read(root, &new_shared)?.is_some() || paths::read(root, &new_local)?.is_some() {
        return Err(input("An environment with that filename already exists."));
    }
    let (overrides, _) = read_file(root, &local)?;
    if shared_bytes.is_none() && overrides.is_none() {
        return Err(input("Private environment no longer exists."));
    }
    let mut moves = Vec::new();
    if let Some(bytes) = overrides {
        check_private(root, &[&local, &new_local])?;
        moves.push((local, new_local, bytes));
    }
    if let Some(bytes) = shared_bytes {
        moves.push((shared, new_shared, bytes));
    }
    // Install both destinations before removing either source. Byte checks
    // prevent cleanup from removing a concurrent edit.
    for (_, path, bytes) in &moves {
        batch.replace(root, path, None, Some(bytes.clone()))?;
    }
    for (old, _, bytes) in moves.into_iter().rev() {
        batch.replace(root, &old, Some(bytes), None)?;
    }
    Ok(next)
}

// Validate the exact names and values the user reviewed before encoding
// the shared file. Keys the user kept private become null placeholders.
fn reviewed_share(
    entries: &Entries,
    keys: &BTreeSet<String>,
    values: &BTreeMap<String, String>,
) -> Result<(Vec<u8>, Entries), StorageError> {
    let mut remaining = entries.clone();
    if remaining.len() != keys.len() || !remaining.keys().all(|key| keys.contains(key)) {
        return Err(input("Variable names changed. Review them again."));
    }
    for (key, value) in values {
        if !validation::valid_variable_key(key)
            || entries.get(key).map(|v| v.fields().0) != Some(value.as_str())
        {
            return Err(input(format!(
                "The value for {key:?} changed. Review it again."
            )));
        }
        remaining.shift_remove(key);
    }
    // Shared nulls carry the requirement. Drop redundant flags left
    // by earlier versions when the environment was private.
    for entry in remaining.values_mut() {
        let (value, enabled, _) = entry.fields();
        *entry = LocalValue::new(value.into(), enabled, false);
    }
    let secrets = remaining.keys().cloned().collect();
    validation::validate_shared(values, &secrets)?;
    let encoded = format::encode(
        &entries
            .keys()
            .map(|key| (key, values.get(key)))
            .collect::<indexmap::IndexMap<_, _>>(),
    )?;
    Ok((encoded, remaining))
}

fn standalone_entries(env: Shared, overrides: Entries) -> Entries {
    let mut entries = Entries::new();
    for key in env.order {
        let value = if let Some(default) = env.values.get(&key) {
            overrides
                .get(&key)
                .cloned()
                .unwrap_or_else(|| LocalValue::Plain(default.clone()))
        } else {
            let (value, enabled, _) = overrides
                .get(&key)
                .map(LocalValue::fields)
                .unwrap_or(("", true, true));
            LocalValue::standalone(value, enabled)
        };
        entries.insert(key, value);
    }
    for (key, value) in overrides {
        entries.entry(key).or_insert(value);
    }
    entries
}

pub(crate) fn apply(connection: &mut Connection, action: Action) -> Result<String, StorageError> {
    let scope = match &action {
        Action::Create { collection_id, .. } => VariableTarget::Collection {
            collection_id: collection_id.clone(),
        },
        Action::Copy { environment_id, .. }
        | Action::Share { environment_id, .. }
        | Action::Move { environment_id }
        | Action::Rename { environment_id, .. }
        | Action::Delete { environment_id } => VariableTarget::Environment {
            environment_id: environment_id.clone(),
        },
    };
    let target = target(connection, &scope)?.ok_or_else(|| input("Choose a linked collection."))?;
    with_refresh(connection, &target, |connection, batch| {
        change(connection, batch, &target, action)
    })
}

fn change(
    connection: &mut Connection,
    batch: &mut Batch,
    target: &Target,
    action: Action,
) -> Result<String, StorageError> {
    let root = &target.root;
    let cid = &target.collection_id;
    read_manifest(root, Some(&target.manifest_id))?;
    let link = read_link(connection, cid)?.ok_or_else(|| input("Folder disconnected."))?;
    ensure_ignore(root)?;
    let mut shared_path = None;
    let deleting = matches!(action, Action::Delete { .. });
    let file = if let Action::Rename { name, .. } = &action {
        let next = if let Some(file) = &target.private_file {
            check_standalone(root, file)?;
            rename(batch, root, private_stem(file), name, None)?
        } else {
            let (path, bytes, _) = target.read_environment(connection)?;
            rename(batch, root, environment_stem(&path), name, Some(bytes))?
        };
        if target.private_file.is_none() {
            shared_path = Some(format!("{ENVIRONMENTS}/{next}.json"));
        }
        local_path(Some(&next))
    } else if let Some(file) = target.private_file.as_deref() {
        check_standalone(root, file)?;
        let (bytes, entries) = read_file(root, file)?;
        let bytes = bytes.ok_or_else(|| input("Private environment no longer exists."))?;
        match action {
            Action::Copy { name, .. } => create(batch, root, &name, entries)?,
            Action::Share {
                name, keys, values, ..
            } => {
                let stem = private_stem(file);
                if name != stem {
                    return Err(input(
                        "The environment name changed. Refresh and try again.",
                    ));
                }
                check_private(root, &[file])?;
                let (encoded, remaining) = reviewed_share(&entries, &keys, &values)?;
                let shared = format!("{ENVIRONMENTS}/{stem}.json");
                if paths::read(root, file)?.as_deref() != Some(&bytes) {
                    return Err(input("Local values changed. Review them again."));
                }
                batch.replace(root, &shared, None, Some(encoded))?;
                files::write_override(batch, root, file, Some(bytes), &entries, &remaining)?;
                shared_path = Some(shared);
                file.into()
            }
            Action::Delete { .. } => {
                batch.replace(root, file, Some(bytes), None)?;
                file.into()
            }
            _ => return Err(input("Invalid private environment action.")),
        }
    } else if let Action::Create { name, .. } = action {
        create(batch, root, &name, Entries::new())?
    } else {
        let (path, bytes, env) = target.read_environment(connection)?;
        let stem = environment_stem(&path);
        let local = local_path(Some(stem));
        let (prior, overrides) = read_file(root, &local)?;
        let entries = standalone_entries(env, overrides);
        match action {
            Action::Copy { name, .. } => create(batch, root, &name, entries)?,
            Action::Move { .. } => {
                check_private(root, &[&local])?;
                // Until the shared file is removed this is a recoverable override.
                batch.replace(root, &local, prior, Some(format::encode(&entries)?))?;
                batch.replace(root, &path, Some(bytes), None)?;
                local
            }
            _ => return Err(input("Choose a private environment.")),
        }
    };
    let (_, watch) = refresh_locked(
        connection,
        cid,
        &link,
        Snapshot::read(root),
        Delivery::Deferred,
    )?;
    let result = if let Some(path) = shared_path {
        connection.query_row(
            "SELECT entity_id FROM repository_files WHERE collection_id=? AND path=?",
            params![cid, path],
            |row| row.get(0),
        )?
    } else {
        id(cid, &file)
    };
    if watch.is_none()
        || (!deleting
            && !connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM environments WHERE id=?)",
                [&result],
                |r| r.get::<_, bool>(0),
            )?)
    {
        return Err(input(
            "Environment changed on disk. Check linked folder issues and refresh.",
        ));
    }
    Ok(result)
}

pub(super) fn check_standalone(root: &Path, file: &str) -> Result<(), StorageError> {
    if !paths::private_filename(file)
        || file == LOCAL
        || paths::read(root, &format!("{ENVIRONMENTS}/{}.json", private_stem(file)))?.is_some()
    {
        return Err(input(
            "Environment changed on disk. Refresh before editing.",
        ));
    }
    check_private(root, &[file])
}
