use super::super::{
    cache::Files,
    files::{
        format, paths, validation,
        writes::{with_files, Batch},
    },
    input,
};
use super::{
    check_private, local_path, private_stem, shared_scopes, Entries, EnvironmentEntries,
    LocalValue, LocalValues, ENVIRONMENTS, LOCAL,
};
use crate::storage::StorageError;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(in super::super) fn read_file(
    root: &Path,
    path: &str,
) -> Result<(Option<Vec<u8>>, Entries), StorageError> {
    let bytes = paths::read(root, path)?;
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
    for path in paths::list(root, ENVIRONMENTS)? {
        if paths::private_filename(&path) {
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
    let mut pending = Vec::new();
    let mut total = 0;
    for (path, secrets) in paths {
        let (bytes, mut entries) = read_file(root, &path)?;
        if let Some(bytes) = &bytes {
            total += bytes.len();
            if total > paths::MAX_FILE_BYTES as usize {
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
            let next = encode_local(bytes.as_deref(), &before, &entries)?;
            pending.push((path.clone(), bytes, next));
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
    let changed = !pending.is_empty();
    with_files(|batch| {
        for (path, old, next) in pending {
            batch.replace(root, &path, old, Some(next))?;
        }
        Ok((local, changed))
    })
}

pub(super) fn validate_entries(entries: &Entries) -> Result<(), StorageError> {
    if entries
        .keys()
        .any(|key| !validation::valid_variable_key(key))
    {
        return Err(input(
            "*.local.json: variable keys must be nonempty and trimmed.",
        ));
    }
    Ok(())
}

pub(in super::super) fn read(root: &Path) -> Result<LocalValues, StorageError> {
    Ok(load_local(root, None)?.0)
}

// An empty standalone file defines an environment. Only paired overrides
// disappear when the user removes the last entry.
pub(super) fn write_override(
    batch: &mut Batch,
    root: &Path,
    path: &str,
    bytes: Option<Vec<u8>>,
    before: &Entries,
    after: &Entries,
) -> Result<(), StorageError> {
    if after.is_empty() {
        check_private(root, &[path])?;
        return batch.replace(root, path, bytes, None);
    }
    write_file(batch, root, path, bytes, before, after)
}

fn encode_local(
    bytes: Option<&[u8]>,
    before: &Entries,
    after: &Entries,
) -> Result<Vec<u8>, StorageError> {
    match bytes {
        Some(bytes) => update_json(bytes, before, after),
        None => format::encode(after),
    }
}

pub(super) fn write_file(
    batch: &mut Batch,
    root: &Path,
    path: &str,
    bytes: Option<Vec<u8>>,
    before: &Entries,
    after: &Entries,
) -> Result<(), StorageError> {
    if before == after && bytes.is_some() {
        return Ok(());
    }
    let next = encode_local(bytes.as_deref(), before, after)?;
    batch.replace(root, path, bytes, Some(next))
}

pub(super) fn update_json(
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

pub(in super::super) fn write_local(root: &Path, values: &LocalValues) -> Result<(), StorageError> {
    with_files(|batch| merge_local(batch, root, values))
}

pub(super) fn merge_local(
    batch: &mut Batch,
    root: &Path,
    values: &LocalValues,
) -> Result<(), StorageError> {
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
        write_file(batch, root, &path, bytes, &before, &next)?;
    }
    Ok(())
}

pub(in super::super) fn fill_missing(
    root: &Path,
    files: &Files,
) -> Result<(LocalValues, bool), StorageError> {
    load_local(root, Some(files))
}
