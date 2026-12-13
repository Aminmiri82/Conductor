//! Fast path for a single edited file in a previously clean folder.
//! None means discard the savepoint and let the full scanner resolve identity,
//! fill missing private placeholders or report the precise validation error.
use super::super::{
    cache::{self, Entity, File, RequestGroup},
    files::{format, group, paths},
    folder_id, local_id, remote_id, values, Changes, RepositoryRequestChange, StorageError,
    MAX_REPOSITORY_BYTES,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;

pub(super) fn apply(
    db: &Connection,
    collection_id: &str,
    root: &Path,
    path: &str,
) -> Result<Option<Changes>, StorageError> {
    if path.starts_with("requests/") {
        return request_group(db, collection_id, root, path);
    }
    if path.starts_with("variables/") {
        return variables(db, collection_id, root, path);
    }
    Ok(None)
}

fn fits(
    db: &Connection,
    collection_id: &str,
    old: usize,
    new: usize,
) -> Result<bool, StorageError> {
    Ok(new <= old
        || cache::repository_bytes(db, collection_id)? as usize + new - old <= MAX_REPOSITORY_BYTES)
}

fn request_group(
    db: &Connection,
    collection_id: &str,
    root: &Path,
    path: &str,
) -> Result<Option<Changes>, StorageError> {
    let Ok(Some(bytes)) = paths::read(root, path) else {
        return Ok(None);
    };
    let Ok(group) = group::parse(&bytes) else {
        return Ok(None);
    };
    if group.identity_issue.is_some()
        || !group.duplicate_keys.is_empty()
        || !group.duplicate_ids.is_empty()
    {
        return Ok(None);
    }
    let folder = group.folder_id.as_deref().unwrap_or_default();
    let Some((previous_path, size)) = cache::request_group(db, collection_id, folder)? else {
        return Ok(None);
    };
    if previous_path != path || !fits(db, collection_id, size as usize, bytes.len())? {
        return Ok(None);
    }
    // Same membership rules out moves and duplicate IDs in a different group.
    let parent = group
        .folder_id
        .as_ref()
        .map(|id| folder_id(collection_id, id));
    let mut statement = db.prepare_cached(
        "SELECT request_id FROM collection_nodes WHERE collection_id=? AND parent_id IS ? AND request_id IS NOT NULL"
    )?;
    let ids = statement.query_map(params![collection_id, parent], |row| {
        row.get::<_, String>(0)
    })?;
    let mut count = 0;
    for id in ids {
        if !group.requests.contains_key(remote_id(&id?)) {
            return Ok(None);
        }
        count += 1;
    }
    if count != group.requests.len() {
        return Ok(None);
    }
    let mut changes = Changes::default();
    let now = Utc::now().to_rfc3339();
    for (id, parsed) in group.requests {
        let Ok(request) = parsed else { return Ok(None) };
        let request_id = local_id(collection_id, &id);
        let Some(old) = cache::stored_request(db, &request_id)? else {
            return Ok(None);
        };
        let contents = format::encode(&request)?;
        if contents == old.contents {
            continue;
        }
        let previous: format::Request = serde_json::from_slice(&old.contents)?;
        changes.shared |= previous.position != request.position
            || previous.name != request.name
            || previous.method != request.method;
        cache::write_request(db, collection_id, &request_id, &request, &now)?;
        let name = Some(request.name.clone());
        let method = Some(request.method.clone());
        let file = File {
            contents,
            entity: Entity::Request(Box::new(request)),
        };
        let revision = cache::record_file(
            db,
            collection_id,
            &cache::request_key(&id),
            &file,
            Some(&old),
        )?;
        changes.requests.push(RepositoryRequestChange {
            request_id,
            revision: Some(revision),
            name,
            method,
        });
    }
    if bytes.len() != size as usize {
        cache::record_group(
            db,
            collection_id,
            path,
            &RequestGroup {
                folder_id: folder.to_owned(),
                byte_count: bytes.len() as u32,
            },
        )?;
    }
    Ok(Some(changes))
}

fn variables(
    db: &Connection,
    collection_id: &str,
    root: &Path,
    path: &str,
) -> Result<Option<Changes>, StorageError> {
    let collection = matches!(path, values::LOCAL | values::COLLECTION);
    let public = path.replace(".local.json", ".json");
    let private = values::local_path((!collection).then(|| values::environment_stem(&public)));
    let Ok((local_bytes, local)) = values::read_file(root, &private) else {
        return Ok(None);
    };
    let Ok(bytes) = paths::read(root, &public) else {
        return Ok(None);
    };
    let Ok(shared) = format::parse_variables(bytes.as_deref().unwrap_or(b"{}")) else {
        return Ok(None);
    };
    if shared.secrets.iter().any(|key| !local.contains_key(key)) {
        return Ok(None);
    }
    let mut changes = Changes::default();
    let scope = if collection {
        collection_id.to_owned()
    } else if let Some(contents) = bytes {
        let environment = db
            .query_row(
                "SELECT entity_id, length(contents) FROM repository_files
             WHERE collection_id=? AND path=? AND kind='environment'",
                params![collection_id, public],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?)),
            )
            .optional()?;
        let Some((id, size)) = environment else {
            return Ok(None);
        };
        if path == public {
            if !fits(db, collection_id, size as usize, contents.len())? {
                return Ok(None);
            }
            db.execute(
                "UPDATE repository_files SET contents=?1, revision=?2
                 WHERE collection_id=?3 AND path=?4 AND contents IS NOT ?1",
                params![
                    contents,
                    uuid::Uuid::new_v4().to_string(),
                    collection_id,
                    path
                ],
            )?;
            // The path determines the environment name. No environment
            // list or tree reload is needed for an edit in place.
        }
        id
    } else {
        values::private::id(collection_id, &private)
    };
    changes.variables = values::cache_scope(
        db,
        collection_id,
        &scope,
        (&shared.values, &shared.secrets, &shared.order),
        local_bytes.as_ref().map(|_| &local),
        None,
    )?;
    Ok(Some(changes))
}
