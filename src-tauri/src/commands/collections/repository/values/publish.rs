use super::super::{
    cache::{Entity, Files, MANIFEST},
    files::validation,
    input,
};
use super::{
    environment_stem, files, shared_scopes, Entries, EnvironmentEntries, LocalValue, LocalValues,
    COLLECTION,
};
use crate::{commands::models::RepositoryPublishScope, storage::StorageError};
use rusqlite::{params, Connection};
use std::collections::{BTreeMap, BTreeSet};

fn credential_keys(files: &Files) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for file in files.values() {
        match &file.entity {
            Entity::Manifest(manifest) => {
                keys.extend(
                    manifest
                        .auth
                        .iter()
                        .chain(
                            manifest
                                .folders
                                .iter()
                                .filter_map(|folder| folder.auth.as_ref()),
                        )
                        .flat_map(auth_keys),
                );
            }
            Entity::Request(request) => {
                keys.extend(request.auth.iter().flat_map(auth_keys));
                keys.extend(
                    request
                        .headers
                        .iter()
                        .filter_map(validation::header_credential)
                        .flat_map(validation::credential_keys),
                );
            }
            Entity::Environment(_) => {}
        }
    }
    keys.into_iter().map(str::to_owned).collect()
}

fn auth_keys(auth: &crate::commands::models::AuthConfig) -> impl Iterator<Item = &str> {
    validation::auth_credentials(auth).flat_map(|(_, value)| validation::credential_keys(value))
}

fn source_values(
    connection: &Connection,
    source: &str,
    environment: Option<&str>,
) -> Result<Entries, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT v.key, v.current_value, v.enabled, v.sensitive, v.required_secret FROM variables v
         LEFT JOIN environments e ON v.environment_id = e.id
         WHERE (v.scope = 'collection' AND ?2 IS NULL AND v.collection_id = ?1)
            OR (v.scope = 'environment' AND e.collection_id = ?1 AND (e.id = ?2
                 OR (length(e.id) = 32 AND e.id = replace(?2, '-', '')))) ORDER BY v.rowid",
    )?;
    let rows = statement.query_map(params![source, environment], |row| {
        Ok((row.get(0)?, LocalValue::from_row(row, 1)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(in super::super) fn share_source(
    connection: &Connection,
    source: &str,
    files: &mut Files,
    inline: &BTreeMap<String, String>,
    approved: Option<&[RepositoryPublishScope]>,
) -> Result<Vec<RepositoryPublishScope>, StorageError> {
    use std::{
        hash::{BuildHasher, Hash, Hasher, RandomState},
        sync::LazyLock,
    };

    // Keep source values in Rust. Process-keyed revisions prevent the review
    // token from becoming a stable fingerprint of a private value.
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let mut revision = KEY.build_hasher();
    source.hash(&mut revision);
    inline.hash(&mut revision);
    for (path, file) in files.iter() {
        path.hash(&mut revision);
        file.contents.hash(&mut revision);
    }
    let credentials = credential_keys(files);
    let mut scopes = Vec::new();
    for (path, file) in files.iter_mut() {
        let (id, name, values, secrets, order) = match &mut file.entity {
            Entity::Manifest(manifest) => (
                None,
                &manifest.name,
                &mut manifest.values,
                &mut manifest.secrets,
                &mut manifest.order,
            ),
            Entity::Environment(environment) => (
                Some(environment.id.as_str()),
                &environment.name,
                &mut environment.values,
                &mut environment.secrets,
                &mut environment.order,
            ),
            Entity::Request(_) => continue,
        };
        let selected = approved.and_then(|choices| choices.get(scopes.len()));
        let private_environment =
            id.is_some() && selected.is_none_or(|scope| scope.private_environment);
        let inline_keys = secrets.clone();
        let mut enabled_keys = BTreeSet::new();
        let mut disabled_keys = BTreeSet::new();
        let mut credential_keys = BTreeSet::new();
        let entries = source_values(connection, source, id)?;
        files::validate_entries(&entries)?;
        order.extend(entries.keys().cloned());
        for (key, entry) in entries {
            let (value, enabled, _) = entry.fields();
            (&key, value, enabled, entry.is_required()).hash(&mut revision);
            let credential = credentials.contains(&key)
                || validation::sensitive_key(&key)
                || entry.is_required();
            if credential {
                credential_keys.insert(key.clone());
            }
            if !enabled {
                disabled_keys.insert(key);
                continue;
            }
            enabled_keys.insert(key.clone());
            if private_environment {
                continue;
            }
            if selected.is_some_and(|scope| scope.shared_keys.contains(&key)) {
                if credential && !selected.is_some_and(|scope| scope.confirmed_credentials) {
                    return Err(input("Confirm that these credentials can be public."));
                }
                values.insert(key, value.into());
            }
        }
        if !private_environment {
            secrets.extend(
                enabled_keys
                    .iter()
                    .chain(&disabled_keys)
                    .filter(|key| !values.contains_key(*key))
                    .cloned(),
            );
        }
        let confirmed_credentials = values.keys().any(|key| credential_keys.contains(key));
        scopes.push(RepositoryPublishScope {
            environment_id: id.map(str::to_owned),
            name: name.clone(),
            path: if id.is_none() {
                COLLECTION.into()
            } else {
                path.clone()
            },
            private_environment,
            enabled_keys,
            disabled_keys,
            credential_keys,
            confirmed_credentials,
            shared_keys: values.keys().cloned().collect(),
            inline_keys,
            revision: format!("{:016x}", revision.finish()),
        });
        match &file.entity {
            Entity::Manifest(manifest) => validation::validate_manifest(manifest)?,
            Entity::Environment(environment) => validation::validate_environment(environment)?,
            Entity::Request(_) => unreachable!(),
        }
        file.contents = file.entity.encode()?;
    }
    if approved.is_some_and(|approved| approved != scopes) {
        return Err(input(
            "The collection or its variables changed. Review them again before publishing.",
        ));
    }
    for scope in &scopes {
        if scope.private_environment {
            files.remove(&scope.path);
        }
    }
    Ok(scopes)
}

pub(in super::super) fn matches_published_scopes(files: &Files, projected: &Files) -> bool {
    shared_scopes(files)
        .map(|(e, v, s, _)| (e, v, s))
        .eq(shared_scopes(projected).map(|(e, v, s, _)| (e, v, s)))
}

pub(in super::super) fn publish_local(
    connection: &Connection,
    source: &str,
    files: &Files,
    inline: BTreeMap<String, String>,
    scopes: &[RepositoryPublishScope],
) -> Result<LocalValues, StorageError> {
    let mut local = LocalValues::default();
    let Entity::Manifest(manifest) = &files[MANIFEST].entity else {
        unreachable!()
    };
    for (key, value) in inline {
        if manifest.secrets.contains(&key) {
            local.collection.insert(key, LocalValue::Plain(value));
        }
    }
    // A retry can follow a partial install. The installed public files,
    // rather than the current defaults, determine which scopes are private.
    let installed: BTreeSet<_> = shared_scopes(files)
        .filter_map(|(environment, _, _, _)| environment.map(|env| env.id))
        .collect();
    for scope in scopes {
        let Some(id) = scope.environment_id.as_deref() else {
            continue;
        };
        if installed.contains(id) {
            continue;
        }
        if files.contains_key(&scope.path) {
            return Err(input(
                "Environment files changed during publication. Review them before retrying.",
            ));
        }
        let entries = source_values(connection, source, Some(id))?;
        files::validate_entries(&entries)?;
        local.environments.insert(
            environment_stem(&scope.path).into(),
            EnvironmentEntries(entries),
        );
    }
    for (environment, values, secrets, _) in shared_scopes(files) {
        for (key, value) in source_values(
            connection,
            source,
            environment.map(|environment| environment.id),
        )? {
            let (current, enabled, _) = value.fields();
            if !enabled || values.get(&key).is_none_or(|shared| shared != current) {
                let local_value = if secrets.contains(&key) {
                    LocalValue::new(current.into(), enabled, false)
                } else {
                    value
                };
                local
                    .entries_mut(environment.map(|env| env.stem))
                    .insert(key, local_value);
            }
        }
        if let Some(entries) = local.entries(environment.map(|env| env.stem)) {
            files::validate_entries(entries)?;
        }
    }
    Ok(local)
}
