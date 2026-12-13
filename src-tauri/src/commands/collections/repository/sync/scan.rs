//! Full reconciliation handles moves, duplicate identities and invalid groups.
use super::super::{
    cache::{self, Entity, File, Files, Groups, RequestGroup, StoredFiles, MANIFEST},
    files::{format, group, paths},
    input, read_manifest, remote_id,
    sync::snapshot::Snapshot,
    values, Issue, IssueKind, MAX_REPOSITORY_BYTES, REPOSITORY_SIZE_ERROR,
};
use crate::storage::StorageError;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use uuid::Uuid;

pub(in super::super) fn scan(
    root: &Path,
    snapshot: &Snapshot,
    expected_id: Option<&str>,
    stored: &StoredFiles,
    old_groups: &Groups,
    archived: &HashMap<String, String>,
) -> Result<(Files, Groups, Vec<Issue>), StorageError> {
    let mut manifest = read_manifest(root, expected_id)?;
    let Entity::Manifest(data) = &mut manifest.entity else {
        unreachable!()
    };
    if let Some(bytes) = paths::read(root, values::COLLECTION)? {
        let vars = format::parse_variables(&bytes)
            .map_err(|error| format::at_path(values::COLLECTION, error))?;
        data.values = vars.values;
        data.secrets = vars.secrets;
        data.order = vars.order;
    }
    let parents: HashSet<_> = data
        .folders
        .iter()
        .map(|folder| folder.id.as_str())
        .collect();
    let mut files = Files::new();
    let mut groups = Groups::new();
    let mut issues = Vec::new();
    let mut bytes_read = 0;
    let mut folder_paths = HashSet::new();
    let mut unknown_group = false;
    let mut duplicate = false;
    let mut candidates = Candidates::new();
    let mut failed_folders = HashSet::new();
    let mut invalid_requests = HashMap::new();
    // Reuse the sorted inventory from the metadata pass. A second snapshot
    // after parsing detects files that changed while we read them.
    for (path, _) in snapshot.shared() {
        if path == MANIFEST || path == values::COLLECTION {
            continue;
        }
        let path = path.clone();
        if let Err(error) = paths::validate_readable_path(&path) {
            issues.push(error.to_string().into());
            unknown_group |= path.starts_with("requests/");
            continue;
        }
        let Some(read) = paths::read(root, &path).transpose() else {
            continue;
        };
        if let Ok(bytes) = &read {
            bytes_read += bytes.len();
            if bytes_read > MAX_REPOSITORY_BYTES + paths::MAX_FILE_BYTES as usize {
                return Err(input(REPOSITORY_SIZE_ERROR));
            }
        }
        if path.starts_with("variables/environments/") {
            let parsed =
                read.and_then(|contents| environment_file(&path, contents, stored, archived));
            let file = match parsed {
                Ok(file) => file,
                Err(error) => {
                    issues.push(format::at_path(&path, error).to_string().into());
                    let Some(old) = stored.get(&path) else {
                        continue;
                    };
                    environment_file(&path, old.contents.clone(), stored, archived)?
                }
            };
            files.insert(path, file);
            continue;
        }
        let parsed = read.and_then(|contents| {
            let parsed = group::parse(&contents)?;
            if (path == "requests/root.json") != parsed.folder_id.is_none() {
                return Err(input("Only requests/root.json can omit folderId."));
            }
            if parsed
                .folder_id
                .as_deref()
                .is_some_and(|folder| !parents.contains(folder))
            {
                return Err(input("Folder ID is missing from collection.json."));
            }
            Ok((contents.len() as u32, parsed))
        });
        let (byte_count, parsed) = match parsed {
            Ok(parsed) => parsed,
            Err(error) => {
                issues.push(format::at_path(&path, error).to_string().into());
                if let Some(old) = old_groups.get(&path) {
                    if old.folder_id.is_empty() || parents.contains(old.folder_id.as_str()) {
                        failed_folders.insert(old.folder_id.clone());
                        groups.insert(path, old.clone());
                    }
                } else {
                    unknown_group = true;
                }
                continue;
            }
        };
        let folder_id = parsed.folder_id.unwrap_or_default();
        if !folder_paths.insert(folder_id.clone()) {
            duplicate = true;
            issues.push(Issue::new(
                IssueKind::DuplicateGroup,
                format!("{path}: Folder has more than one request file."),
            ));
        }
        if let Some(error) = parsed.identity_issue {
            failed_folders.insert(folder_id.clone());
            issues.push(format!("{path}: {error}").into());
        }
        for key in parsed.duplicate_keys {
            issues.push(Issue::new(IssueKind::DuplicateKey, format!("{path}: Duplicate request key {key:?}. Saving the group will assign distinct keys.")));
        }
        for id in parsed.duplicate_ids {
            issues.push(Issue::new(
                IssueKind::DuplicateRequest(id.clone()),
                format!("{path} [{id}]: Duplicate request ID."),
            ));
        }
        for (id, request) in parsed.requests {
            let request = match request {
                Ok(request) => Some(request),
                Err(error) => {
                    issues.push(format!("{path} [{id}]: {error}").into());
                    invalid_requests
                        .entry(id.clone())
                        .or_insert_with(|| (!folder_id.is_empty()).then(|| folder_id.clone()));
                    None
                }
            };
            candidates
                .entry(id)
                .or_default()
                .push((path.clone(), request));
        }
        groups.insert(
            path,
            RequestGroup {
                folder_id,
                byte_count,
            },
        );
    }

    // An unreadable file at a new path could be a renamed group. A missing
    // path is only a confirmed removal once the new groups can be identified.
    if unknown_group {
        for (path, old) in old_groups {
            if !folder_paths.contains(&old.folder_id)
                && (old.folder_id.is_empty() || parents.contains(old.folder_id.as_str()))
            {
                failed_folders.insert(old.folder_id.clone());
                groups.entry(path.clone()).or_insert_with(|| old.clone());
            }
        }
    }

    duplicate |= select_requests(candidates, &failed_folders, &mut issues, &mut files)?;

    // A valid ID in a malformed member still identifies the user's last
    // readable request, including after a move to a different group.
    for (id, parent_id) in invalid_requests {
        let key = cache::request_key(&id);
        if let Some(old) = stored.get(&key).filter(|_| !files.contains_key(&key)) {
            let mut request: format::Request = serde_json::from_slice(&old.contents)?;
            request.parent_id = parent_id;
            cache::put_request(&mut files, request)?;
        }
    }

    if !failed_folders.is_empty() {
        for old in stored.values().filter(|old| old.kind == "request") {
            let request = serde_json::from_slice::<format::Request>(&old.contents)?;
            if failed_folders.contains(request.parent_id.as_deref().unwrap_or_default())
                && !files.contains_key(&cache::request_key(&request.id))
            {
                cache::put_request(&mut files, request)?;
            }
        }
    }

    if bytes_read > MAX_REPOSITORY_BYTES && !duplicate {
        return Err(input(REPOSITORY_SIZE_ERROR));
    }
    files.insert(MANIFEST.into(), manifest);
    issues.sort_unstable_by(|a, b| a.message.cmp(&b.message));
    Ok((files, groups, issues))
}

fn environment_file(
    path: &str,
    contents: Vec<u8>,
    stored: &StoredFiles,
    archived: &HashMap<String, String>,
) -> Result<File, StorageError> {
    let previous = stored
        .get(path)
        .map(|file| remote_id(&file.id))
        .or_else(|| archived.get(path).map(|id| remote_id(id)));
    let vars = format::parse_variables(&contents)?;
    let entity = Entity::Environment(format::Environment {
        id: previous
            .map(str::to_owned)
            .unwrap_or_else(|| Uuid::new_v4().to_string()),
        name: values::environment_stem(path).into(),
        values: vars.values,
        secrets: vars.secrets,
        order: vars.order,
    });
    Ok(File { contents, entity })
}

type Candidates = HashMap<String, Vec<(String, Option<format::Request>)>>;

// Interrupted moves can leave two copies. Prefer the newest generation,
// then a non-placeholder path. Keep both files and flag the duplicate.
fn select_requests(
    candidates: Candidates,
    failed_folders: &HashSet<String>,
    issues: &mut Vec<Issue>,
    files: &mut Files,
) -> Result<bool, StorageError> {
    let mut duplicate = false;
    for (id, entries) in candidates {
        let winner = entries
            .iter()
            .enumerate()
            .filter_map(|(index, (path, request))| {
                let request = request.as_ref()?;
                if failed_folders.contains(request.parent_id.as_deref().unwrap_or_default()) {
                    return None;
                }
                Some((
                    std::cmp::Reverse(request.move_generation),
                    paths::placeholder_group(path),
                    path,
                    index,
                ))
            })
            .min()
            .map(|(_, _, _, index)| index);
        if entries.len() > 1 {
            duplicate = true;
            let selection = winner.map_or_else(String::new, |index| {
                format!(" (using {})", entries[index].0)
            });
            for (index, (path, _)) in entries.iter().enumerate() {
                if Some(index) != winner {
                    issues.push(Issue::new(
                        IssueKind::DuplicateRequest(id.clone()),
                        format!("{path} [{id}]: Duplicate request ID{selection}."),
                    ));
                }
            }
        }
        if let Some(index) = winner {
            let (_, request) = entries.into_iter().nth(index).expect("selected entry");
            cache::put_request(files, request.expect("selected valid request"))?;
        }
    }

    Ok(duplicate)
}
