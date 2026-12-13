use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{de, Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::{
    commands::models::{
        RepositoryPublishScope, SharePreview, SharedVariableChange, VariableChange, VariableEntry,
        VariableOrigin, VariablePresentation, VariableRemoval, VariableTarget,
    },
    storage::StorageError,
};

use super::{
    cache::{Entity, File, Files},
    format, input, local_id, lock_root, read_manifest, remote_id, MANIFEST,
};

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
pub(super) const IGNORE: &str = ".gitignore";
pub(crate) mod private;

const IGNORE_RULES: [&str; 4] = [
    "*.local.json",
    ".local.json-*.tmp",
    ".conductor-*.tmp",
    ".*.conductor-deleted-*.tmp",
];

type Entries = indexmap::IndexMap<String, LocalValue>;

#[derive(Clone, Default, PartialEq)]
pub(super) struct LocalValues {
    collection: Entries,
    environments: BTreeMap<String, EnvironmentEntries>,
}

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
struct EnvironmentEntries(#[serde(deserialize_with = "format::unique_keys")] Entries);

#[derive(Clone, PartialEq, Serialize)]
#[serde(untagged)]
enum LocalValue {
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
struct ValueOptions {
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
    slugs: &mut format::Slugs,
) -> Result<(), StorageError> {
    for path in format::list(root, ENVIRONMENTS)? {
        if let Some(base) = path.strip_suffix(".local.json") {
            slugs.reserve(base);
        }
    }
    Ok(())
}

pub(super) fn ensure_ignore(root: &Path) -> Result<(), StorageError> {
    let before = format::read(root, IGNORE)?;
    let bytes = before.as_deref().unwrap_or_default();
    let text =
        std::str::from_utf8(bytes).map_err(|_| input(".conductor/.gitignore is not UTF-8."))?;
    let mut after = text.to_owned();
    for rule in IGNORE_RULES {
        if text.lines().any(|line| line == rule) {
            continue;
        }
        if !after.is_empty() && !after.ends_with('\n') {
            after.push('\n');
        }
        after.push_str(rule);
        after.push('\n');
    }
    if after != text {
        format::replace(root, IGNORE, before.as_deref(), Some(after.as_bytes()))?;
        format::sync_directories(root, [IGNORE])?;
    }
    Ok(())
}

fn git(root: &Path, arguments: &[&str]) -> std::io::Result<Output> {
    Command::new("git")
        .current_dir(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(arguments)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .output()
}

pub(super) fn check_private(root: &Path, names: &[&str]) -> Result<(), StorageError> {
    // A nested checkout can track private files independently of its parent.
    for dir in [
        "variables",
        "variables/environments",
        "variables/collection",
    ] {
        if names.iter().any(|name| name.starts_with(dir))
            && root
                .join(".conductor")
                .join(dir)
                .join(".git")
                .try_exists()
                .map_err(|_| private_error())?
        {
            return Err(private_error());
        }
    }
    match fs::symlink_metadata(root.join(".conductor/.git")) {
        Ok(_) => {
            return Err(input(
                "Cannot write private values because .conductor is itself a Git checkout.",
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(private_error()),
    }
    let paths: Vec<_> = names
        .iter()
        .map(|name| format!(".conductor/{name}"))
        .collect();
    let path_args = paths.iter().map(String::as_str);
    if inside_git(root)? {
        let tracked_paths: Vec<_> = paths
            .iter()
            .map(|path| format!(":(icase,literal){path}"))
            .collect();
        let args: Vec<_> = ["ls-files", "--"]
            .into_iter()
            .chain(tracked_paths.iter().map(String::as_str))
            .collect();
        let tracked = git(root, &args).map_err(|_| private_error())?;
        if !tracked.status.success() || !tracked.stdout.is_empty() {
            return Err(private_error());
        }

        let args: Vec<_> = ["check-ignore", "--"]
            .into_iter()
            .chain(path_args)
            .collect();
        let ignored = git(root, &args).map_err(|_| private_error())?;
        if ignored.status.success()
            && paths.iter().all(|path| {
                ignored
                    .stdout
                    .split(|&byte| byte == b'\n')
                    .any(|line| line == path.as_bytes())
            })
        {
            return Ok(());
        }
        return Err(private_error());
    }

    // In a plain directory, recognize our own rules so an initialization
    // later still ignores these files.
    let ignore = format::read(root, IGNORE)?.ok_or_else(private_error)?;
    let ignore = std::str::from_utf8(&ignore).map_err(|_| private_error())?;
    let final_rules = ignore
        .lines()
        .rev()
        .take_while(|line| !line.starts_with('!'));
    if IGNORE_RULES
        .into_iter()
        .all(|rule| final_rules.clone().any(|line| line == rule))
    {
        Ok(())
    } else {
        // Without Git, only the final unconditional rules establish that
        // a preceding negation or wildcard cannot expose the file.
        Err(private_error())
    }
}

fn inside_git(root: &Path) -> Result<bool, StorageError> {
    for ancestor in root.ancestors() {
        match fs::symlink_metadata(ancestor.join(".git")) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(private_error()),
        }
    }
    Ok(false)
}

pub(super) fn staging_directories(root: &Path) -> Result<Vec<PathBuf>, StorageError> {
    let git_path = |argument| -> Result<PathBuf, StorageError> {
        let result = git(root, &["rev-parse", argument]).map_err(|_| private_error())?;
        if !result.status.success() {
            return Err(private_error());
        }
        let path = std::str::from_utf8(&result.stdout).map_err(|_| private_error())?;
        let path = path.strip_suffix('\n').ok_or_else(private_error)?;
        fs::canonicalize(path).map_err(|_| private_error())
    };
    let mut directories = Vec::new();
    let worktree = if inside_git(root)? {
        let worktree = git_path("--show-toplevel")?;
        let metadata = git_path("--absolute-git-dir")?;
        // A configured Git dir inside a tracked subdirectory is unsafe.
        // The standard .git and linked-worktree metadata are excluded by Git.
        if metadata == worktree.join(".git")
            || (!metadata.starts_with(&worktree)
                && (metadata.components().any(|part| part.as_os_str() == ".git")
                    || !inside_git(&metadata)?))
        {
            directories.push(metadata);
        }
        worktree
    } else {
        root.to_path_buf()
    };
    let temp = fs::canonicalize(std::env::temp_dir()).ok();
    for candidate in worktree.parent().into_iter().chain(temp.as_deref()) {
        if !candidate.starts_with(&worktree)
            && !inside_git(candidate)?
            && !directories.iter().any(|existing| existing == candidate)
        {
            directories.push(candidate.to_path_buf());
        }
    }
    Ok(directories)
}

fn private_error() -> StorageError {
    input("*.local.json files and their temporary copies must be ignored by Git and untracked.")
}

fn read_file(root: &Path, path: &str) -> Result<(Option<Vec<u8>>, Entries), StorageError> {
    let bytes = format::read(root, path)?;
    let mut entries = Entries::new();
    if let Some(contents) = &bytes {
        entries = format::decode_local_json::<EnvironmentEntries>(path, contents)?.0;
        validate_entries(&entries)?;
    }
    Ok((bytes, entries))
}

// Only refresh visits every scope. An editor or script reads its own pair.
fn load_local(root: &Path, files: Option<&Files>) -> Result<(LocalValues, bool), StorageError> {
    let mut paths: BTreeMap<String, &BTreeSet<String>> = BTreeMap::new();
    let empty = BTreeSet::new();
    paths.insert(LOCAL.into(), &empty);
    for path in format::list(root, ENVIRONMENTS)? {
        if format::private_filename(&path) {
            paths.insert(path, &empty);
        }
    }
    if let Some(files) = files {
        for (env, _, secrets, _) in shared_scopes(files) {
            if !secrets.is_empty() {
                paths.insert(local_path(env.map(|env| env.stem)), secrets);
            }
        }
    }
    let mut local = LocalValues::default();
    let mut changed = false;
    let mut total = 0;
    for (path, secrets) in paths {
        let (bytes, mut entries) = read_file(root, &path)?;
        if let Some(bytes) = &bytes {
            total += bytes.len();
            if total > format::MAX_FILE_BYTES as usize {
                return Err(input("Local variables exceed 16 MiB."));
            }
        }
        if secrets.iter().any(|key| !entries.contains_key(key)) {
            let before = entries.clone();
            for key in secrets {
                entries
                    .entry(key.clone())
                    .or_insert_with(|| LocalValue::Plain(String::new()));
            }
            write_file(root, &path, bytes.as_deref(), &before, &entries)?;
            changed = true;
        }
        if path == LOCAL {
            local.collection = entries;
        } else {
            let stem = private_stem(&path);
            local
                .environments
                .insert(stem.into(), EnvironmentEntries(entries));
        }
    }
    Ok((local, changed))
}

fn validate_entries(entries: &Entries) -> Result<(), StorageError> {
    if entries.keys().any(|key| !format::valid_variable_key(key)) {
        return Err(input(
            "*.local.json: variable keys must be nonempty and trimmed.",
        ));
    }
    Ok(())
}

pub(super) fn read(root: &Path) -> Result<LocalValues, StorageError> {
    Ok(load_local(root, None)?.0)
}

// Only a paired override is disposable. An empty standalone file defines an environment.
fn write_override(
    root: &Path,
    path: &str,
    bytes: Option<&[u8]>,
    before: &Entries,
    after: &Entries,
) -> Result<(), StorageError> {
    if after.is_empty() {
        check_private(root, &[path])?;
        format::replace(root, path, bytes, None)?;
        return format::sync_directories(root, [path]);
    }
    write_file(root, path, bytes, before, after)
}

fn write_file(
    root: &Path,
    path: &str,
    bytes: Option<&[u8]>,
    before: &Entries,
    after: &Entries,
) -> Result<(), StorageError> {
    if before == after && bytes.is_some() {
        return Ok(());
    }
    let next = if let Some(bytes) = bytes {
        update_json(bytes, before, after)?
    } else {
        format::encode(after)?
    };
    format::replace(root, path, bytes, Some(&next))?;
    format::sync_directories(root, [path])
}

fn update_json(
    bytes: &[u8],
    before: &impl Serialize,
    after: &impl Serialize,
) -> Result<Vec<u8>, StorageError> {
    let mut next = Vec::with_capacity(bytes.len());
    next.extend_from_slice(&bytes[..bytes.len() - bytes.trim_ascii_start().len()]);
    merge_json(
        &mut next,
        bytes.trim_ascii(),
        &serde_json::to_value(before)?,
        &serde_json::to_value(after)?,
        0,
    )?;
    next.extend_from_slice(&bytes[bytes.trim_ascii_end().len()..]);
    Ok(next)
}

fn merge_json(
    output: &mut Vec<u8>,
    bytes: &[u8],
    before: &Value,
    after: &Value,
    depth: usize,
) -> Result<(), StorageError> {
    let (Some(before), Some(after)) = (before.as_object(), after.as_object()) else {
        return write_json(output, after, bytes.contains(&b'\n'), depth);
    };
    let members = format::json_members(bytes, std::convert::identity)?;
    let multiline = bytes.contains(&b'\n');
    output.push(b'{');
    let mut count = 0;
    for member in &members {
        let previous = before.get(&member.key);
        let next = after.get(&member.key);
        if previous == next || next.is_some() {
            format::write_separator(output, &bytes[member.separator.clone()], count > 0);
            count += 1;
        }
        if previous == next {
            output.extend_from_slice(&bytes[member.separator.end..member.value.end]);
        } else if let Some(next) = next {
            output.extend_from_slice(&bytes[member.separator.end..member.value.start]);
            merge_json(
                output,
                &bytes[member.value.clone()],
                previous.unwrap_or(&Value::Null),
                next,
                depth + 1,
            )?;
        }
    }
    let existing: BTreeSet<_> = members.iter().map(|member| member.key.as_str()).collect();
    for (key, next) in after
        .iter()
        .filter(|(key, _)| !existing.contains(key.as_str()))
    {
        if count > 0 {
            output.push(b',');
        }
        count += 1;
        if multiline {
            output.push(b'\n');
            output.extend(std::iter::repeat_n(b' ', (depth + 1) * 2));
        }
        serde_json::to_writer(&mut *output, key)?;
        output.extend_from_slice(if multiline { b": " } else { b":" });
        write_json(output, next, multiline, depth + 1)?;
    }
    output.extend_from_slice(&bytes[members.last().map_or(1, |member| member.value.end)..]);
    Ok(())
}

fn write_json(
    output: &mut Vec<u8>,
    value: &Value,
    multiline: bool,
    depth: usize,
) -> Result<(), StorageError> {
    if multiline {
        let bytes = serde_json::to_vec_pretty(value)?;
        for (index, line) in bytes.split(|byte| *byte == b'\n').enumerate() {
            if index > 0 {
                output.push(b'\n');
                output.extend(std::iter::repeat_n(b' ', depth * 2));
            }
            output.extend_from_slice(line);
        }
    } else {
        serde_json::to_writer(output, value)?;
    }
    Ok(())
}

pub(super) fn write_local(root: &Path, values: &LocalValues) -> Result<(), StorageError> {
    for stem in std::iter::once(None).chain(values.environments.keys().map(|s| Some(s.as_str()))) {
        let Some(incoming) = values
            .entries(stem)
            .filter(|map| stem.is_some() || !map.is_empty())
        else {
            continue;
        };
        let path = local_path(stem);
        let (bytes, before) = read_file(root, &path)?;
        let mut next = before.clone();
        for (key, value) in incoming {
            next.entry(key.clone()).or_insert_with(|| value.clone());
        }
        write_file(root, &path, bytes.as_deref(), &before, &next)?;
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

pub(super) fn fill_missing(
    root: &Path,
    files: &Files,
) -> Result<(LocalValues, bool), StorageError> {
    load_local(root, Some(files))
}

pub(super) fn cache(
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
fn cache_scope(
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
          (collection_id, scope_id, key, value, enabled, sensitive, local, shared_value, required_secret, local_required,position)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?,?)
         ON CONFLICT(collection_id, scope_id, key) DO UPDATE SET value = excluded.value,
           enabled = excluded.enabled, sensitive = excluded.sensitive, local = excluded.local,
           shared_value = excluded.shared_value, required_secret = excluded.required_secret,
           local_required = excluded.local_required,position=excluded.position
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
                    sensitive || required || format::sensitive_key(key),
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

pub(super) fn cached_local(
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

pub(super) fn write_new_environments<'a>(
    connection: &Connection,
    collection_id: &str,
    root: &Path,
    files: impl Iterator<Item = (&'a str, &'a File)>,
) -> Result<(), StorageError> {
    for (path, file) in files {
        let scope = local_id(collection_id, file.entity.id());
        connection.execute(
            "UPDATE environments SET name=? WHERE id=?",
            params![environment_stem(path), scope],
        )?;
        let entries = cached_entries(connection, collection_id, &scope)?;
        if !entries.is_empty() {
            let path = local_path(Some(environment_stem(path)));
            write_file(root, &path, None, &Entries::new(), &entries)?;
        }
    }
    Ok(())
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
    let mut statement=connection.prepare_cached(&format!(
        "SELECT key, value, enabled, sensitive, local, shared_value IS NOT NULL, required_secret OR local_required, required_secret
         FROM repository_variables WHERE collection_id = ?1 AND scope_id = ?2
           AND NOT EXISTS (SELECT 1 FROM environments WHERE id = ?2 AND archived)
           {filter} ORDER BY position"))?;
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
        let stale = || input("Environment changed. Refresh the repository.");
        let path: String = connection
            .prepare_cached(
                "SELECT path FROM repository_files
                 WHERE kind='environment' AND entity_id=? AND collection_id=?",
            )?
            .query_row(params![self.scope_id, self.collection_id], |row| row.get(0))
            .optional()?
            .ok_or_else(stale)?;
        let bytes = format::read(&self.root, &path)?.ok_or_else(stale)?;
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
        let bytes = format::read(&target.root, COLLECTION)?.unwrap_or_default();
        let shared = if bytes.is_empty() {
            Shared::default()
        } else {
            format::parse_variables(&bytes)?
        };
        return Ok((COLLECTION.into(), bytes, shared));
    }
    target.read_environment(connection)
}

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
    connection: &Connection,
    target: &Target,
    key: &str,
    change: SharedVariableChange,
) -> Result<(), StorageError> {
    let key = key.trim();
    if !format::valid_variable_key(key) {
        return Err(input("Enter a variable name."));
    }
    let _lock = lock_root(&target.root)?;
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
            write_file(&target.root, &local, original.as_deref(), &entries, &next)?;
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
            write_local(&target.root, &placeholder)?;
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
        update_json(&bytes, &previous, &next)?
    };
    format::replace(
        &target.root,
        &path,
        (!bytes.is_empty()).then_some(bytes.as_slice()),
        Some(&encoded),
    )?;
    format::sync_directories(&target.root, [path.as_str()])?;
    // Install the default first. A failed cleanup leaves a recoverable override.
    if let Some(current) = cleanup {
        let mut next = current.local.clone();
        next.shift_remove(key);
        write_override(&target.root,&local_path(local_scope(&path)),current.bytes.as_deref(),&current.local,&next)
            .map_err(|_| input("Public value saved. Your private override remains. Refresh before restoring the public value."))?;
    }
    Ok(())
}

fn advance_local_watch(
    db: &Connection,
    target: &Target,
    path: &str,
    prior: Option<(u64, u64)>,
    entries: &Entries,
) -> Result<(), StorageError> {
    let Some(mut watch) = super::read_link(db, &target.collection_id)?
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
    let stamp = super::file_stamp(root, path)?;
    let Ok((bytes, actual)) = read_file(root, path) else {
        return Ok(());
    };
    let deleted = entries.is_empty() && target.private_file.is_none();
    if bytes.is_none() != deleted || actual != *entries || super::file_stamp(root, path)? != stamp {
        return Ok(());
    }
    let Some(remaining) = watch
        .local_bytes
        .checked_sub(prior.map_or(0, |(_, len)| len))
    else {
        return Ok(());
    };
    watch.local_bytes = remaining + bytes.map_or(0, |b| b.len() as u64);
    if watch.local_bytes > format::MAX_FILE_BYTES {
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
    connection: &Connection,
    target: &Target,
    edit: Option<&VariableChange>,
    operation: impl FnOnce(&mut Entries, &BTreeSet<String>) -> Result<(), StorageError>,
) -> Result<bool, StorageError> {
    let _lock = lock_root(&target.root)?;
    read_manifest(&target.root, Some(&target.manifest_id))?;
    let path = if let Some(file) = &target.private_file {
        private::check_standalone(&target.root, file)?;
        file.clone()
    } else {
        target.local_override(connection)?
    };
    let prior = super::file_metadata(&target.root, &path)?;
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
                    update_json(&original, &previous, &next)?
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
    validate_entries(&entries)?;
    if entries != before {
        let write = if target.private_file.is_some() {
            write_file
        } else {
            if entries.is_empty() && path != LOCAL {
                // An external editor can remove the public file while we hold
                // the app lock. Do not delete a now-standalone environment.
                target.read_environment(connection)?;
            }
            write_override
        };
        write(&target.root, &path, bytes.as_deref(), &before, &entries)?;
    }
    if let Some((public, original, encoded)) = placeholder_write {
        format::replace(
            &target.root,
            &public,
            (!original.is_empty()).then_some(original.as_slice()),
            Some(&encoded),
        )?;
        format::sync_directories(&target.root, [public.as_str()])?;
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
        let mut pending = super::Changes {
            variables: true,
            ..Default::default()
        };
        if let Some(older) =
            super::read_link(connection, &target.collection_id)?.and_then(|link| link.pending)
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

pub(crate) fn edit(
    connection: &Connection,
    changes: &[(Target, &VariableChange)],
) -> Result<bool, StorageError> {
    let mut by_scope: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (target, change) in changes {
        by_scope
            .entry((&target.root, &target.scope_id))
            .or_default()
            .push((target, *change));
    }
    // A move across scopes has two destination files. Apply additions before
    // removing any sources. A normal editor batch uses one atomic replacement.
    if by_scope.len() > 1 && changes.iter().any(|(_, change)| !change.deletes.is_empty()) {
        for changes in by_scope.values() {
            if changes.iter().any(|(_, change)| !change.upserts.is_empty()) {
                edit_file(connection, changes, false)?;
            }
        }
    }
    let mut needs_reload = false;
    for changes in by_scope.values() {
        needs_reload |= edit_file(connection, changes, true)?;
    }
    Ok(needs_reload)
}

fn edit_file(
    connection: &Connection,
    changes: &[(&Target, &VariableChange)],
    apply_deletes: bool,
) -> Result<bool, StorageError> {
    update(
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
    connection: &Connection,
    writes: &[(Target, &str, &str)],
) -> Result<(), StorageError> {
    let mut groups = BTreeMap::new();
    for (target, key, value) in writes {
        groups
            .entry((&target.root, &target.scope_id))
            .or_insert_with(Vec::new)
            .push((target, *key, *value));
    }
    for writes in groups.into_values() {
        update(connection, writes[0].0, None, |entries, required| {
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
    Ok(())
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
    validate_entries(&entries)?;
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
                        .filter_map(format::header_credential)
                        .flat_map(format::credential_keys),
                );
            }
            Entity::Environment(_) => {}
        }
    }
    keys.into_iter().map(str::to_owned).collect()
}

fn auth_keys(auth: &crate::commands::models::AuthConfig) -> impl Iterator<Item = &str> {
    format::auth_credentials(auth).flat_map(|(_, value)| format::credential_keys(value))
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

pub(super) fn share_source(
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
        validate_entries(&entries)?;
        order.extend(entries.keys().cloned());
        for (key, entry) in entries {
            let (value, enabled, _) = entry.fields();
            (&key, value, enabled, entry.is_required()).hash(&mut revision);
            let credential =
                credentials.contains(&key) || format::sensitive_key(&key) || entry.is_required();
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
            Entity::Manifest(manifest) => format::validate_manifest(manifest)?,
            Entity::Environment(environment) => format::validate_environment(environment)?,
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

pub(super) fn matches_published_scopes(files: &Files, projected: &Files) -> bool {
    shared_scopes(files)
        .map(|(e, v, s, _)| (e, v, s))
        .eq(shared_scopes(projected).map(|(e, v, s, _)| (e, v, s)))
}

pub(super) fn publish_local(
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
        validate_entries(&entries)?;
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
            validate_entries(entries)?;
        }
    }
    Ok(local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_git_metadata_inside_the_worktree_is_not_used_for_private_staging() {
        let root = super::super::tests::Scratch::new();
        let metadata = root.0.join("tracked-metadata");
        assert!(git(
            &root.0,
            &[
                "init",
                "--quiet",
                "--separate-git-dir",
                metadata.to_str().unwrap()
            ]
        )
        .unwrap()
        .status
        .success());

        let candidates = staging_directories(&root.0).unwrap();
        assert!(!candidates.is_empty());
        assert!(candidates.iter().all(|path| !path.starts_with(&root.0)));
    }

    #[test]
    fn git_ignores_private_values_and_refuses_an_explicit_unignore() {
        let root =
            std::env::temp_dir().join(format!("conductor-git-ignore-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join(".conductor")).unwrap();
        let result = (|| {
            assert!(git(&root, &["init", "--quiet"]).unwrap().status.success());
            ensure_ignore(&root)?;
            let local_path = root.join(".conductor").join(LOCAL);
            let ignore_path = root.join(".conductor/.gitignore");
            let before = br#"{"collection":{"token":"fixture-token"}}"#;
            format::replace(&root, LOCAL, None, Some(before))?;
            let status = git(
                &root,
                &["status", "--short", "--ignored", "--untracked-files=all"],
            )
            .unwrap();
            assert!(status.status.success());
            assert!(String::from_utf8_lossy(&status.stdout)
                .contains("!! .conductor/variables/collection/collection.local.json"));

            let mut rules = fs::read(&ignore_path).unwrap();
            rules.extend_from_slice(b"!*.local.json\n");
            fs::write(&ignore_path, rules).unwrap();
            let error = format::replace(&root, LOCAL, Some(before), Some(b"{}")).unwrap_err();
            assert!(error.to_string().contains("ignored by Git and untracked"));
            assert_eq!(fs::read(local_path).unwrap(), before);
            Ok::<_, StorageError>(())
        })();
        fs::remove_dir_all(root).unwrap();
        result.unwrap();
    }
}
