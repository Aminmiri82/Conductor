use super::super::{
    cache::{Entity, File, Files},
    files::{format, validation, writes::Edit},
    local_id, remote_id,
};
use super::{
    environment_stem, files, local_path, read_file, shared_scopes, Entries, LocalValue,
    LocalValues, Shared, Target,
};
use crate::{
    commands::models::{
        VariableChange, VariableEntry, VariableOrigin, VariablePresentation, VariableRemoval,
    },
    storage::StorageError,
};
use rusqlite::{params, Connection};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn projection(
    connection: &Connection,
    collection_id: &str,
    scope: &str,
) -> Result<Shared, StorageError> {
    let mut shared = Shared::default();
    let mut statement = connection.prepare_cached(
        "SELECT key, shared_value, required_secret FROM repository_variables
         WHERE collection_id = ? AND scope_id = ? AND (shared_value IS NOT NULL OR required_secret) ORDER BY position",
    )?;
    let mut rows = statement.query(params![collection_id, scope])?;
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        shared.order.push(key.clone());
        if row.get(2)? {
            shared.secrets.insert(key);
        } else {
            shared.values.insert(key, row.get(1)?);
        }
    }
    Ok(shared)
}

pub(in super::super) fn cache(
    connection: &Connection,
    collection_id: &str,
    files: &Files,
    local: &LocalValues,
) -> Result<bool, StorageError> {
    let mut updated = connection.execute(
        "DELETE FROM repository_variables WHERE collection_id = ?1 AND scope_id != ?1
         AND scope_id NOT IN (SELECT id FROM environments WHERE collection_id = ?1 AND archived = 0)",
        [collection_id],
    )? > 0;
    for (environment, values, secrets, order) in shared_scopes(files) {
        let scope = environment
            .map(|environment| local_id(collection_id, environment.id))
            .unwrap_or_else(|| collection_id.to_owned());
        updated |= cache_scope(
            connection,
            collection_id,
            &scope,
            (values, secrets, order),
            local.entries(environment.map(|environment| environment.stem)),
            None,
        )?;
    }
    Ok(updated)
}

// When an editor submits a change, report whether its table differs from
// the stored result. A normal refresh reports any change to the cache.
pub(in super::super) fn cache_scope(
    connection: &Connection,
    collection_id: &str,
    scope: &str,
    (values, secrets, order): (&BTreeMap<String, String>, &BTreeSet<String>, &[String]),
    local: Option<&Entries>,
    edit: Option<&VariableChange>,
) -> Result<bool, StorageError> {
    let submitted = edit.map(|edit| {
        let upserts = edit
            .upserts
            .iter()
            .map(|row| (row.key.trim(), row))
            .collect::<BTreeMap<_, _>>();
        let deletes = edit
            .deletes
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        (upserts, deletes)
    });
    let local_keys = local.into_iter().flat_map(Entries::keys);
    let keys: indexmap::IndexSet<_> = order.iter().chain(local_keys).collect();
    let mut existing = connection.prepare_cached(
        "SELECT key FROM repository_variables WHERE collection_id = ? AND scope_id = ?",
    )?;
    let old_keys = existing
        .query_map(params![collection_id, scope], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut changed = false;
    let mut remove = connection.prepare_cached(
        "DELETE FROM repository_variables WHERE collection_id = ? AND scope_id = ? AND key = ?",
    )?;
    for key in old_keys.iter().filter(|key| !keys.contains(key)) {
        let removed = remove.execute(params![collection_id, scope, key])? > 0;
        changed |= removed
            && submitted
                .as_ref()
                .is_none_or(|(_, deletes)| !deletes.contains(key.as_str()));
    }
    let mut upsert = connection.prepare_cached(
        "INSERT INTO repository_variables
          (collection_id, scope_id, key, value, enabled, sensitive, local, shared_value, required_secret, local_required, position)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?,?)
         ON CONFLICT(collection_id, scope_id, key) DO UPDATE SET value = excluded.value,
           enabled = excluded.enabled, sensitive = excluded.sensitive, local = excluded.local,
           shared_value = excluded.shared_value, required_secret = excluded.required_secret,
           local_required = excluded.local_required, position = excluded.position
         WHERE value IS NOT excluded.value OR enabled IS NOT excluded.enabled
           OR sensitive IS NOT excluded.sensitive OR local IS NOT excluded.local
           OR shared_value IS NOT excluded.shared_value OR required_secret IS NOT excluded.required_secret
           OR local_required IS NOT excluded.local_required OR position IS NOT excluded.position",
    )?;
    for (position, key) in keys.into_iter().enumerate() {
        let shared = values.get(key).map(String::as_str);
        let value = local.and_then(|local| local.get(key));
        let local_required = value.is_some_and(LocalValue::is_required);
        let required = secrets.contains(key) || local_required;
        let (effective, enabled, sensitive) = match value {
            Some(value) => {
                let (value, enabled, sensitive) = value.fields();
                (
                    Some(value),
                    enabled && (!required || !value.is_empty()),
                    sensitive || required || validation::sensitive_key(key),
                )
            }
            None => (shared, shared.is_some(), required),
        };
        let updated = upsert.execute(params![
            collection_id,
            scope,
            key,
            effective,
            enabled,
            sensitive,
            value.is_some(),
            shared,
            secrets.contains(key),
            local_required,
            position as i64
        ])? > 0;
        changed |= match &submitted {
            Some((upserts, deletes)) => match upserts.get(key.as_str()) {
                Some(row) => {
                    let shown_value = effective.unwrap_or_default();
                    let (origin, presentation) = display(
                        shown_value,
                        enabled,
                        value.is_some(),
                        shared.is_some(),
                        required,
                        secrets.contains(key),
                    );
                    row.value != shown_value
                        || row.enabled != enabled
                        || row.sensitive != sensitive
                        || row.origin != Some(origin)
                        || row.presentation.as_ref() != Some(&presentation)
                        || row.required_secret != Some(required)
                }
                None => updated || deletes.contains(key.as_str()),
            },
            None => updated,
        };
    }
    Ok(changed)
}

pub(in super::super) fn cached_local(
    connection: &Connection,
    collection_id: &str,
    files: &Files,
) -> Result<LocalValues, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT v.scope_id, f.path, v.key, v.value, v.enabled, v.sensitive, v.local_required
         FROM repository_variables v LEFT JOIN repository_files f
           ON f.collection_id = v.collection_id AND f.kind = 'environment' AND f.entity_id = v.scope_id
         WHERE v.collection_id = ? AND v.local ORDER BY v.position",
    )?;
    let mut local = LocalValues::default();
    let mut rows = statement.query([collection_id])?;
    while let Some(row) = rows.next()? {
        let scope: String = row.get(0)?;
        let path: Option<String> = row.get(1)?;
        let stem = if scope == collection_id {
            None
        } else {
            let Some(path) = path.as_deref() else {
                continue;
            };
            if !matches!(
                files.get(path).map(|file| &file.entity),
                Some(Entity::Environment(file)) if file.id == remote_id(&scope)
            ) {
                continue;
            }
            Some(environment_stem(path))
        };
        local
            .entries_mut(stem)
            .insert(row.get(2)?, LocalValue::from_row(row, 3)?);
    }
    Ok(local)
}

fn cached_entries(
    connection: &Connection,
    collection_id: &str,
    scope: &str,
) -> Result<Entries, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT key, value, enabled, sensitive AND NOT required_secret, local_required FROM repository_variables
         WHERE collection_id = ? AND scope_id = ? AND local ORDER BY position",
    )?;
    let rows = statement.query_map(params![collection_id, scope], |row| {
        Ok((row.get(0)?, LocalValue::from_row(row, 1)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(in super::super) fn plan_new_environments<'a>(
    connection: &Connection,
    collection_id: &str,
    files: impl Iterator<Item = (&'a str, &'a File)>,
) -> Result<Vec<Edit>, StorageError> {
    let mut edits = Vec::new();
    for (path, file) in files {
        let scope = local_id(collection_id, file.entity.id());
        connection.execute(
            "UPDATE environments SET name=? WHERE id=?",
            params![environment_stem(path), scope],
        )?;
        let entries = cached_entries(connection, collection_id, &scope)?;
        if !entries.is_empty() {
            let path = local_path(Some(environment_stem(path)));
            edits.push(Edit {
                order: 1,
                path,
                old: None,
                next: Some(format::encode(&entries)?),
            });
        }
    }
    Ok(edits)
}

pub(crate) fn list(
    connection: &Connection,
    target: &Target,
    keys: Option<&str>,
) -> Result<Vec<VariableEntry>, StorageError> {
    let filter = if keys.is_some() {
        " AND key IN (SELECT value FROM json_each(?3))"
    } else {
        ""
    };
    let mut statement = connection.prepare_cached(&format!(
        "SELECT key, value, enabled, sensitive, local, shared_value IS NOT NULL,
                required_secret OR local_required, required_secret
         FROM repository_variables WHERE collection_id = ?1 AND scope_id = ?2
           AND NOT EXISTS (SELECT 1 FROM environments WHERE id = ?2 AND archived)
           {filter} ORDER BY position"
    ))?;
    let read = |row: &rusqlite::Row<'_>| {
        let value = row.get::<_, Option<String>>(1)?.unwrap_or_default();
        let enabled: bool = row.get(2)?;
        let has_shared: bool = row.get(5)?;
        let required = row.get(6)?;
        let (origin, presentation) = display(
            &value,
            enabled,
            row.get(4)?,
            has_shared,
            required,
            row.get(7)?,
        );
        Ok(VariableEntry {
            key: row.get(0)?,
            value,
            enabled,
            sensitive: row.get(3)?,
            origin: Some(origin),
            presentation: Some(presentation),
            required_secret: Some(required),
        })
    };
    let rows = match keys {
        Some(keys) => {
            statement.query_map(params![target.collection_id, target.scope_id, keys], read)?
        }
        None => statement.query_map(params![target.collection_id, target.scope_id], read)?,
    };
    Ok(rows.collect::<Result<_, _>>()?)
}

fn display(
    value: &str,
    enabled: bool,
    local: bool,
    has_shared: bool,
    required: bool,
    shared_required: bool,
) -> (VariableOrigin, VariablePresentation) {
    let origin = if required && (!enabled || value.is_empty()) {
        VariableOrigin::MissingSecret
    } else if local {
        VariableOrigin::Local
    } else {
        VariableOrigin::Shared
    };
    (
        origin,
        VariablePresentation {
            fixed_key: has_shared || shared_required,
            edit_shared: has_shared && !required,
            removal: match origin {
                VariableOrigin::Shared => VariableRemoval::None,
                _ if has_shared => VariableRemoval::UseShared,
                _ if shared_required && value.is_empty() => VariableRemoval::None,
                _ => VariableRemoval::Local,
            },
        },
    )
}

pub(crate) fn stage_environment_copy(
    connection: &Connection,
    source: &Target,
    destination: &str,
) -> Result<(), StorageError> {
    let (_, local) = read_file(&source.root, &source.local_override(connection)?)?;
    let shared = projection(connection, &source.collection_id, &source.scope_id)?;
    cache_scope(
        connection,
        &source.collection_id,
        destination,
        (&shared.values, &shared.secrets, &shared.order),
        Some(&local),
        None,
    )?;
    Ok(())
}

pub(crate) fn stage_environment_import(
    connection: &Connection,
    target: &Target,
    variables: impl Iterator<Item = VariableEntry>,
) -> Result<(), StorageError> {
    let mut entries = Entries::new();
    for variable in variables {
        entries.insert(
            variable.key,
            LocalValue::new(variable.value, variable.enabled, variable.sensitive),
        );
    }
    files::validate_entries(&entries)?;
    let shared = Shared::default();
    cache_scope(
        connection,
        &target.collection_id,
        &target.scope_id,
        (&shared.values, &shared.secrets, &shared.order),
        Some(&entries),
        None,
    )?;
    Ok(())
}
