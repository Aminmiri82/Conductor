//! Plan file operations in recovery order, with stable group names and keys.
use super::super::{
    cache::{self, Entity, File, Files, Groups, RequestGroup, StoredFiles, MANIFEST},
    files::{format, group, paths, writes::Edit},
    input, MAX_REPOSITORY_BYTES, NEW_FOLDER, REPOSITORY_SIZE_ERROR,
};
use crate::storage::StorageError;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::Path,
};

fn request(file: Option<&File>) -> Option<&format::Request> {
    match file {
        Some(File {
            entity: Entity::Request(request),
            ..
        }) => Some(request.as_ref()),
        _ => None,
    }
}

pub(in super::super) fn plan_projection(
    root: &Path,
    before: &Files,
    after: &Files,
    stored: &StoredFiles,
    groups: &Groups,
    check_ownership: bool,
) -> Result<(Vec<String>, Groups, Vec<Edit>), StorageError> {
    let changed: Vec<_> = before
        .keys()
        .chain(after.keys().filter(|path| !before.contains_key(*path)))
        .filter(|path| {
            before.get(*path).map(|file| &file.contents)
                != after.get(*path).map(|file| &file.contents)
        })
        .cloned()
        .collect();

    let mut edits = Vec::new();
    let mut moves = Vec::new();
    let mut move_sources = HashSet::new();
    let mut request_groups: BTreeMap<&str, RequestEdits> = BTreeMap::new();
    let baseline = |path: &str| stored.get(path).map(|file| file.contents.as_slice());
    let mut manifest_baseline = paths::read(root, MANIFEST)?;
    if manifest_baseline.as_deref() != baseline(MANIFEST) {
        return Err(input(
            "collection.json changed on disk. Refresh before editing.",
        ));
    }
    for path in &changed {
        let previous = before.get(path);
        let next = after.get(path);
        let (old_request, new_request) = (request(previous), request(next));
        if old_request.is_some() || new_request.is_some() {
            if let (Some(old), Some(new)) = (old_request, new_request) {
                if old.parent_id != new.parent_id {
                    let source = old.parent_id.as_deref().unwrap_or_default();
                    moves.push((
                        old.id.as_str(),
                        source,
                        new.parent_id.as_deref().unwrap_or_default(),
                    ));
                    move_sources.insert(source);
                }
            }
            if let Some(old) = old_request {
                let folder = old.parent_id.as_deref().unwrap_or_default();
                request_groups
                    .entry(folder)
                    .or_default()
                    .insert(old.id.clone(), None);
            }
            if let Some(new) = new_request {
                let folder = new.parent_id.as_deref().unwrap_or_default();
                request_groups
                    .entry(folder)
                    .or_default()
                    .insert(new.id.clone(), Some(new));
            }
            continue;
        }
        let old = if path == MANIFEST {
            manifest_baseline.take()
        } else {
            paths::read(root, path)?
        };
        if old.as_deref() != baseline(path) {
            return Err(input(format!(
                "{path} changed on disk. Refresh before editing."
            )));
        }
        edits.push(Edit {
            order: 1,
            path: path.clone(),
            old,
            next: next.map(|file| file.contents.clone()),
        });
    }

    let folders = match after.get(MANIFEST).map(|file| &file.entity) {
        Some(Entity::Manifest(manifest)) => &manifest.folders[..],
        _ => &[],
    };
    // Creation and deletion of a folder are also visible as creation and deletion
    // of its request file, even if there are no requests in that folder.
    let old_folders = match before.get(MANIFEST).map(|file| &file.entity) {
        Some(Entity::Manifest(manifest)) => &manifest.folders[..],
        _ => &[],
    };
    let previous: HashMap<_, _> = old_folders
        .iter()
        .map(|folder| (folder.id.as_str(), folder))
        .collect();
    let by_id: HashMap<_, _> = folders
        .iter()
        .map(|folder| (folder.id.as_str(), folder))
        .collect();
    if changed.iter().any(|path| path == MANIFEST) {
        for folder in previous
            .keys()
            .filter(|folder| !by_id.contains_key(*folder))
        {
            request_groups.entry(folder).or_default();
        }
        for (id, folder) in &by_id {
            if !folder.name.eq_ignore_ascii_case(NEW_FOLDER)
                && previous
                    .get(id)
                    .is_none_or(|old| old.name.eq_ignore_ascii_case(NEW_FOLDER))
            {
                request_groups.entry(id).or_default();
            }
        }
    }
    if before.is_empty() {
        request_groups.entry("").or_default();
    }

    let mut next_groups = groups.clone();
    let needs_rekey = |folder: &str, path: &str| {
        let stem = path
            .rsplit('/')
            .next()
            .and_then(|name| name.strip_suffix(".json"));
        paths::placeholder_group(path)
            && previous
                .get(folder)
                .is_some_and(|item| item.name.eq_ignore_ascii_case(NEW_FOLDER))
            && by_id.get(folder).is_some_and(|item| {
                !item.name.eq_ignore_ascii_case(NEW_FOLDER)
                    && stem != Some(paths::slug(&item.name).as_str())
            })
    };
    let needs_paths = request_groups.keys().any(|folder| {
        !folder.is_empty()
            && by_id.contains_key(folder)
            && groups
                .iter()
                .find(|(_, group)| group.folder_id == *folder)
                .is_none_or(|(path, _)| needs_rekey(folder, path))
    });
    let disk = (needs_paths || (check_ownership && !request_groups.is_empty()))
        .then(|| paths::list(root, "requests"))
        .transpose()?
        .unwrap_or_default();
    let mut readable_paths = needs_paths.then(|| ReadablePaths::new(&disk, groups));
    let mut loaded = if check_ownership {
        check_ownership_on_disk(root, &disk, groups, before, &request_groups)?
    } else {
        HashMap::new()
    };

    let mut move_keys = HashMap::new();
    for (id, source, _) in &moves {
        let path = group_path(groups, source)?
            .ok_or_else(|| input("Source file removed. Refresh before moving requests."))?;
        if !loaded.contains_key(path) {
            loaded.insert(path.to_owned(), read_group(root, path));
        }
        let key = loaded
            .get(path)
            .and_then(|group| group.as_ref().ok())
            .and_then(Option::as_ref)
            .and_then(|(_, group)| group.key(id))
            .ok_or_else(|| {
                input(format!(
                    "{path} [{id}]: The source request could not be read."
                ))
            })?;
        move_keys.insert(*id, key.to_owned());
    }
    let mut destinations = HashSet::new();
    for (_, _, destination) in moves {
        destinations.insert(destination);
    }
    for (folder, requests) in request_groups {
        let definition = by_id.get(folder);
        let removed = !folder.is_empty() && definition.is_none();
        let existing_path = group_path(groups, folder)?;
        let path = if let Some(path) = existing_path {
            path.to_string()
        } else if folder.is_empty() {
            "requests/root.json".into()
        } else if let Some(item) = definition {
            let paths = readable_paths.as_mut().expect("paths initialized");
            // A group created outside Conductor could have appeared between
            // the previous refresh and the first save in this folder.
            if !check_ownership {
                for path in disk.iter().filter(|path| !groups.contains_key(*path)) {
                    if paths::validate_readable_path(path).is_ok()
                        && paths::read(root, path)?.is_some_and(|contents| {
                            group::folder_id(&contents)
                                .is_ok_and(|id| id.as_deref() == Some(folder))
                        })
                    {
                        return Err(input(format!(
                            "{path}: New request file found. Refresh before editing."
                        )));
                    }
                }
            }
            paths.for_folder(item, &by_id)
        } else {
            continue;
        };
        let previous = loaded
            .remove(&path)
            .unwrap_or_else(|| read_group(root, &path))?;
        verify_group(
            &path,
            folder,
            &requests,
            before,
            previous.as_ref().map(|(_, group)| group),
            removed,
            existing_path.is_some(),
        )?;

        let next = if removed {
            None
        } else {
            Some(group::edit_with_keys(
                previous
                    .as_ref()
                    .map(|(bytes, group)| (bytes.as_slice(), group)),
                (!folder.is_empty()).then_some(folder),
                &requests,
                &move_keys,
            )?)
        };
        let old = previous.map(|(bytes, _)| bytes);
        if needs_rekey(folder, &path) && old.is_some() {
            let paths = readable_paths.as_mut().expect("paths initialized");
            paths.paths.remove(folder);
            let renamed = paths.for_folder(by_id[folder], &by_id);
            let next = next.expect("renamed group");
            next_groups.remove(&path);
            next_groups.insert(
                renamed.clone(),
                RequestGroup {
                    folder_id: folder.to_string(),
                    byte_count: next.len() as u32,
                },
            );
            edits.push(Edit {
                order: 0,
                path: renamed,
                old: None,
                next: Some(next),
            });
            edits.push(Edit {
                order: 3,
                path,
                old,
                next: None,
            });
        } else if old != next {
            if let Some(bytes) = &next {
                next_groups.insert(
                    path.clone(),
                    RequestGroup {
                        folder_id: folder.to_string(),
                        byte_count: bytes.len() as u32,
                    },
                );
            } else {
                next_groups.remove(&path);
            }
            let priority = if removed || destinations.contains(folder) {
                0
            } else if move_sources.contains(folder) {
                3
            } else {
                2
            };
            edits.push(Edit {
                order: priority,
                path,
                old,
                next,
            });
        }
    }
    check_size(&next_groups, stored, &edits)?;

    // Remove obsolete groups before their manifest entries. Add manifest
    // entries before creating their groups. Move copies precede removals.
    edits.sort_by_key(|edit| edit.order);
    Ok((changed, next_groups, edits))
}

type GroupRead = Result<Option<(Vec<u8>, group::Group)>, StorageError>;

// Keep parsed groups touched by this edit so the planner can reuse the
// exact bytes it validated, including any external changes to siblings.
fn check_ownership_on_disk(
    root: &Path,
    disk: &[String],
    groups: &Groups,
    before: &Files,
    request_groups: &BTreeMap<&str, RequestEdits>,
) -> Result<HashMap<String, GroupRead>, StorageError> {
    let mut loaded = HashMap::new();
    let touched: HashMap<_, _> = request_groups
        .values()
        .flatten()
        .map(|(id, _)| {
            let expected_folder = request(before.get(&cache::request_key(id)))
                .map(|request| request.parent_id.as_deref().unwrap_or_default());
            (id.as_str(), expected_folder)
        })
        .collect();
    for path in disk {
        if paths::validate_readable_path(path).is_err() {
            continue;
        }
        let parsed = read_group(root, path);
        if let Ok(Some((_, group))) = &parsed {
            let folder = group.folder_id.as_deref().unwrap_or_default();
            if group.requests.keys().any(|id| {
                touched.get(id.as_str()).is_some_and(|expected| {
                    *expected != Some(folder)
                        || group_path(groups, folder).ok().flatten() != Some(path)
                })
            }) {
                return Err(input(format!(
                    "{path}: Request moved to another file. Refresh before editing."
                )));
            }
            if !groups.contains_key(path) && request_groups.contains_key(folder) {
                return Err(input(format!(
                    "{path}: New request file found. Refresh before editing."
                )));
            }
        }
        if groups
            .get(path)
            .is_some_and(|group| request_groups.contains_key(group.folder_id.as_str()))
        {
            loaded.insert(path.clone(), parsed);
        }
    }

    Ok(loaded)
}

fn check_size(
    next_groups: &Groups,
    stored: &StoredFiles,
    edits: &[Edit],
) -> Result<(), StorageError> {
    let mut bytes = next_groups
        .values()
        .map(|group| group.byte_count as usize)
        .sum::<usize>()
        + stored
            .values()
            .filter(|file| file.kind == "environment")
            .map(|file| file.contents.len())
            .sum::<usize>();
    for edit in edits
        .iter()
        .filter(|edit| edit.path.starts_with("variables/environments/"))
    {
        bytes -= stored.get(&edit.path).map_or(0, |file| file.contents.len());
        bytes += edit.next.as_ref().map_or(0, Vec::len);
    }
    if bytes > MAX_REPOSITORY_BYTES {
        return Err(input(REPOSITORY_SIZE_ERROR));
    }

    Ok(())
}

type RequestEdits<'a> = BTreeMap<String, Option<&'a format::Request>>;

// Compare only the members being written. An editor may have changed other
// requests in this group since the workspace last refreshed.
fn verify_group(
    path: &str,
    folder: &str,
    requests: &RequestEdits,
    before: &Files,
    actual: Option<&group::Group>,
    removed: bool,
    expected_file: bool,
) -> Result<(), StorageError> {
    let expected = |id: &str| {
        let file = before.get(&cache::request_key(id))?;
        let item = request(Some(file))?;
        (item.parent_id.as_deref().unwrap_or_default() == folder)
            .then_some(file.contents.as_slice())
    };
    let Some(actual) = actual else {
        if expected_file || requests.keys().any(|id| expected(id).is_some()) {
            return Err(input(format!(
                "{path} was removed. Refresh before editing."
            )));
        }
        return Ok(());
    };
    if let Some(error) = &actual.identity_issue {
        return Err(input(format!("{path}: {error}")));
    }
    if actual.folder_id.as_deref().unwrap_or_default() != folder
        || (removed && actual.requests.len() != requests.len())
    {
        return Err(input(format!(
            "{path} changed on disk. Refresh before editing."
        )));
    }
    for id in requests.keys() {
        let latest = actual
            .request_bytes(id)
            .map_err(|error| input(format!("{path} [{id}]: {error}")))?;
        if latest.as_deref() != expected(id) {
            return Err(input(format!(
                "{path} [{id}] changed on disk. Refresh before editing."
            )));
        }
    }
    Ok(())
}

pub(super) fn read_group(root: &Path, path: &str) -> GroupRead {
    paths::read(root, path)?
        .map(|bytes| {
            let group = group::parse(&bytes).map_err(|error| format::at_path(path, error))?;
            Ok((bytes, group))
        })
        .transpose()
}

fn group_path<'a>(groups: &'a Groups, folder: &str) -> Result<Option<&'a str>, StorageError> {
    let mut found = groups.iter().filter(|(_, value)| value.folder_id == folder);
    let first = found.next().map(|(path, _)| path.as_str());
    if found.next().is_some() {
        return Err(input(
            "Resolve duplicate request files in this folder and refresh.",
        ));
    }
    Ok(first)
}

struct ReadablePaths<'a> {
    paths: HashMap<&'a str, String>,
    slugs: paths::Slugs,
}

impl<'a> ReadablePaths<'a> {
    fn new(disk: &[String], groups: &'a Groups) -> Self {
        let mut slugs = paths::Slugs::default();
        slugs.reserve("requests/root");
        for path in disk.iter().chain(groups.keys()) {
            let path = path.to_ascii_lowercase();
            let Some(mut directory) = path.strip_suffix(".json") else {
                continue;
            };
            slugs.reserve(directory);
            while let Some((parent, _)) = directory.rsplit_once('/') {
                if parent == "requests" {
                    break;
                }
                slugs.reserve(parent);
                directory = parent;
            }
        }
        Self {
            paths: groups
                .iter()
                .map(|(path, group)| (group.folder_id.as_str(), path.clone()))
                .collect(),
            slugs,
        }
    }

    fn for_folder(
        &mut self,
        folder: &'a format::Folder,
        folders: &HashMap<&str, &'a format::Folder>,
    ) -> String {
        if let Some(path) = self.paths.get(folder.id.as_str()) {
            return path.clone();
        }
        let parent = folder.parent_id.as_deref().and_then(|id| folders.get(id));
        let parent_path = parent.map(|parent| self.for_folder(parent, folders));
        let directory = parent_path
            .as_deref()
            .and_then(|path| path.strip_suffix(".json"))
            .filter(|path| paths::can_nest_in(path))
            .unwrap_or("requests");
        let path = if folder.name.eq_ignore_ascii_case(NEW_FOLDER) {
            self.slugs
                .file(directory, &format!("new-folder-{}", folder.id))
        } else {
            self.slugs.file(directory, &folder.name)
        };
        self.paths.insert(&folder.id, path.clone());
        path
    }
}
