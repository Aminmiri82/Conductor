//! A scope combines a shared JSON object with its private overrides. A lone
//! environment override is a complete private environment. See files for JSON
//! handling, projection for SQLite, and editor for local edits and script writes.
use super::{
    cache::{Entity, Files},
    files::{
        format, paths,
        writes::{with_files, Batch},
    },
    input, lock_root, read_manifest,
};
use crate::{commands::models::VariableTarget, storage::StorageError};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de, Deserialize, Deserializer, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

mod editor;
mod files;
mod git;
pub(crate) mod private;
mod projection;
mod publish;
mod sharing;

pub(crate) use editor::{edit, set_script_values};
pub(super) use files::{fill_missing, read, read_file, write_local};
pub(super) use git::{check_private, ensure_ignore, staging_directories};
pub(super) use projection::{cache, cache_scope, cached_local, plan_new_environments};
pub(crate) use projection::{list, projection, stage_environment_copy, stage_environment_import};
pub(super) use publish::{matches_published_scopes, publish_local, share_source};
pub(crate) use sharing::{edit_shared, preview_share, read_shared};

pub(super) const IGNORE: &str = ".gitignore";
pub(crate) const LOCAL: &str = "variables/collection/collection.local.json";
pub(crate) const COLLECTION: &str = "variables/collection/collection.json";
const ENVIRONMENTS: &str = "variables/environments";

pub(super) fn local_path(stem: Option<&str>) -> String {
    stem.map_or_else(
        || LOCAL.to_owned(),
        |stem| format!("{ENVIRONMENTS}/{stem}.local.json"),
    )
}

fn private_stem(path: &str) -> &str {
    path.trim_start_matches("variables/environments/")
        .trim_end_matches(".local.json")
}

pub(super) type Entries = indexmap::IndexMap<String, LocalValue>;

#[derive(Clone, Default, PartialEq)]
pub(super) struct LocalValues {
    collection: Entries,
    environments: BTreeMap<String, EnvironmentEntries>,
}

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
struct EnvironmentEntries(#[serde(deserialize_with = "format::unique_keys")] Entries);

#[derive(Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub(super) enum LocalValue {
    Missing,
    Plain(String),
    Options(ValueOptions),
}

impl<'de> Deserialize<'de> for LocalValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LocalEntry;
        impl<'de> de::Visitor<'de> for LocalEntry {
            type Value = LocalValue;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a string, null or an object with local value options")
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(LocalValue::Missing)
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(LocalValue::Plain(value.to_owned()))
            }

            fn visit_string<E: de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(LocalValue::Plain(value))
            }

            fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                ValueOptions::deserialize(de::value::MapAccessDeserializer::new(map))
                    .map(LocalValue::Options)
            }
        }
        deserializer.deserialize_any(LocalEntry)
    }
}

#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ValueOptions {
    value: String,
    #[serde(default = "enabled", skip_serializing_if = "is_enabled")]
    enabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    sensitive: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    required: bool,
}

fn enabled() -> bool {
    true
}

fn is_enabled(value: &bool) -> bool {
    *value
}

impl LocalValue {
    fn new(value: String, enabled: bool, sensitive: bool) -> Self {
        if enabled && !sensitive {
            Self::Plain(value)
        } else {
            Self::Options(ValueOptions {
                value,
                enabled,
                sensitive,
                required: false,
            })
        }
    }

    // A formerly shared requirement must keep blocking lower scopes when
    // the environment moves to a standalone private file.
    fn required(value: String, enabled: bool) -> Self {
        if value.is_empty() {
            return Self::Missing;
        }
        Self::Options(ValueOptions {
            value,
            enabled,
            sensitive: true,
            required: true,
        })
    }

    // A filled, enabled value already wins over every lower scope.
    fn standalone(value: &str, enabled: bool) -> Self {
        if enabled && !value.is_empty() {
            Self::Plain(value.into())
        } else {
            Self::required(value.into(), enabled)
        }
    }

    fn edited(
        prior: Option<&Self>,
        value: &str,
        enabled: bool,
        sensitive: bool,
        shared_required: bool,
    ) -> Self {
        if shared_required {
            Self::new(value.into(), enabled, false)
        } else if prior.is_some_and(Self::is_required) {
            Self::standalone(value, enabled)
        } else {
            Self::new(value.into(), enabled, sensitive)
        }
    }

    fn is_required(&self) -> bool {
        matches!(self, Self::Missing) || matches!(self, Self::Options(options) if options.required)
    }

    fn from_row(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Self> {
        let value = row.get(index)?;
        let enabled = row.get(index + 1)?;
        Ok(if row.get(index + 3)? {
            Self::required(value, enabled)
        } else {
            Self::new(value, enabled, row.get(index + 2)?)
        })
    }

    fn fields(&self) -> (&str, bool, bool) {
        match self {
            Self::Missing => ("", true, true),
            Self::Plain(value) => (value, true, false),
            Self::Options(value) => (&value.value, value.enabled, value.sensitive),
        }
    }
}

impl LocalValues {
    #[cfg(test)]
    pub(super) fn fixture(bytes: &[u8]) -> Self {
        Self {
            collection: serde_json::from_slice(bytes).unwrap(),
            ..Default::default()
        }
    }
    fn entries(&self, environment: Option<&str>) -> Option<&Entries> {
        match environment {
            Some(stem) => self.environments.get(stem).map(|entries| &entries.0),
            None => Some(&self.collection),
        }
    }

    fn entries_mut(&mut self, environment: Option<&str>) -> &mut Entries {
        match environment {
            Some(stem) => &mut self.environments.entry(stem.into()).or_default().0,
            None => &mut self.collection,
        }
    }
}

pub(super) fn environment_stem(path: &str) -> &str {
    path.strip_prefix("variables/environments/")
        .and_then(|name| name.strip_suffix(".json"))
        .expect("environment files use variables/environments/<stem>.json")
}

pub(super) fn reserve_environment_paths(
    root: &Path,
    slugs: &mut paths::Slugs,
) -> Result<(), StorageError> {
    for path in paths::list(root, ENVIRONMENTS)? {
        if let Some(base) = path.strip_suffix(".local.json") {
            slugs.reserve(base);
        }
    }
    Ok(())
}

#[derive(Clone, Default, Serialize)]
pub(crate) struct Shared {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) values: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) secrets: BTreeSet<String>,
    #[serde(skip)]
    pub(super) order: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
struct EnvironmentScope<'a> {
    id: &'a str,
    stem: &'a str,
}

fn shared_scopes(
    files: &Files,
) -> impl Iterator<
    Item = (
        Option<EnvironmentScope<'_>>,
        &BTreeMap<String, String>,
        &BTreeSet<String>,
        &[String],
    ),
> {
    files.iter().filter_map(|(path, file)| match &file.entity {
        Entity::Manifest(file) => Some((None, &file.values, &file.secrets, file.order.as_slice())),
        Entity::Environment(file) => Some((
            Some(EnvironmentScope {
                id: &file.id,
                stem: environment_stem(path),
            }),
            &file.values,
            &file.secrets,
            file.order.as_slice(),
        )),
        Entity::Request(_) => None,
    })
}

pub(crate) struct Target {
    collection_id: String,
    scope_id: String,
    root: PathBuf,
    manifest_id: String,
    pub(crate) private_file: Option<String>,
}

pub(crate) fn target(
    connection: &Connection,
    target: &VariableTarget,
) -> Result<Option<Target>, StorageError> {
    let (_, collection_id, environment_id) = target.columns();
    let scope = collection_id.or(environment_id);
    let Some(scope) = scope else { return Ok(None) };
    Ok(connection
        .prepare_cached(
            "SELECT root, collection_id, manifest_id, (SELECT private_file FROM environments WHERE id=?2) FROM repository_links
             WHERE collection_id = COALESCE(?1, (SELECT collection_id FROM environments WHERE id = ?2))",
        )?
        .query_row(params![collection_id, environment_id], |row| {
            Ok(Target {
                root: PathBuf::from(row.get::<_, String>(0)?),
                collection_id: row.get(1)?,
                scope_id: scope.into(),
                manifest_id: row.get(2)?,
                private_file: row.get(3)?,
            })
        })
        .optional()?)
}

impl Target {
    fn local_override(&self, connection: &Connection) -> Result<String, StorageError> {
        if self.scope_id == self.collection_id {
            return Ok(LOCAL.into());
        }
        let (path, _, _) = self.read_environment(connection)?;
        Ok(local_path(Some(environment_stem(&path))))
    }

    fn read_environment(
        &self,
        connection: &Connection,
    ) -> Result<(String, Vec<u8>, Shared), StorageError> {
        let stale = || input("Environment changed. Refresh from the folder.");
        let path: String = connection
            .prepare_cached(
                "SELECT path FROM repository_files
                 WHERE kind='environment' AND entity_id=? AND collection_id=?",
            )?
            .query_row(params![self.scope_id, self.collection_id], |row| row.get(0))
            .optional()?
            .ok_or_else(stale)?;
        let bytes = paths::read(&self.root, &path)?.ok_or_else(stale)?;
        let environment =
            format::parse_variables(&bytes).map_err(|error| format::at_path(&path, error))?;
        Ok((path, bytes, environment))
    }
}

fn shared_file(
    connection: &Connection,
    target: &Target,
) -> Result<(String, Vec<u8>, Shared), StorageError> {
    if target.private_file.is_some() {
        return Err(input("Private environments cannot share variables."));
    }
    read_manifest(&target.root, Some(&target.manifest_id))?;
    if target.scope_id == target.collection_id {
        let bytes = paths::read(&target.root, COLLECTION)?.unwrap_or_default();
        let shared = if bytes.is_empty() {
            Shared::default()
        } else {
            format::parse_variables(&bytes)?
        };
        return Ok((COLLECTION.into(), bytes, shared));
    }
    target.read_environment(connection)
}

// Refresh uses its own SQLite savepoint. Keep an outer one open until the
// caller has verified the refreshed environment or delivered the changes.
fn with_refresh<T>(
    db: &mut Connection,
    target: &Target,
    change: impl FnOnce(&mut Connection, &mut Batch) -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    let _lock = lock_root(&target.root)?;
    db.execute_batch("SAVEPOINT edit_variables")?;
    let result = with_files(|batch| {
        let saved = change(db, batch)?;
        db.execute_batch("RELEASE edit_variables")?;
        Ok(saved)
    });
    if result.is_err() && !db.is_autocommit() {
        db.execute_batch("ROLLBACK TO edit_variables; RELEASE edit_variables")?;
    }
    result
}
