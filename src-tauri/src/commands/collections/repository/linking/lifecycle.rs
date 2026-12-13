//! Detach a folder or point an existing link at another checkout.

use super::super::{
    canonical_root, fs, input, io, lock_root, read_collections, read_link, read_manifest,
    read_tree, repository_exists, root_string,
    sync::{deliver, refresh_link, refresh_locked, snapshot::Snapshot},
    Delivery, RepositoryRefresh,
};
use crate::{
    commands::{error::CommandError, models::ImportedCollection},
    storage::StorageError,
    AppState,
};
use chrono::Utc;
use rusqlite::{params, Connection};
use std::{collections::BTreeMap, path::Path};
use tauri::State;
use uuid::Uuid;

#[tauri::command(async)]
#[specta::specta]
pub fn unlink_repository(
    collection_id: String,
    delete_from_root: Option<String>,
    state: State<'_, AppState>,
) -> Result<(ImportedCollection, Option<String>), CommandError> {
    Ok(state
        .database
        .with_connection(|db| unlink(db, &collection_id, delete_from_root.as_deref()))?)
}

pub(in super::super) fn unlink(
    db: &mut Connection,
    id: &str,
    delete_from_root: Option<&str>,
) -> Result<(ImportedCollection, Option<String>), StorageError> {
    let link = read_link(db, id)?.ok_or_else(|| input("This collection has no linked folder."))?;
    let Some(confirmed) = delete_from_root else {
        // An offline folder can still be detached using its last readable copy.
        if Path::new(&link.root)
            .join(".conductor")
            .try_exists()
            .map_err(io)?
        {
            refresh_link(db, id, &link, Delivery::Deferred)?;
            if let Some(issue) = read_link(db, id)?.and_then(|current| current.issue) {
                let local = detach(db, id)?;
                return Ok((
                    local,
                    Some(format!("Unlinked using the last readable data. {issue}")),
                ));
            }
        }
        return Ok((detach(db, id)?, None));
    };
    if confirmed != link.root {
        return Err(input(
            "The linked folder changed. Review it again before deleting.",
        ));
    }
    let root = Path::new(&link.root);
    let _lock = lock_root(root)?;
    if !repository_exists(root)? {
        return Ok((detach(db, id)?, None));
    }
    let folder = root.join(".conductor");
    let verify = || -> Result<(), StorageError> {
        read_manifest(root, Some(&link.manifest_id))?;
        if folder.join(".git").try_exists().map_err(io)? {
            return Err(input(
                "This .conductor folder is itself a Git checkout. Unlink without deleting it.",
            ));
        }
        Ok(())
    };
    verify()?;
    // Include edits made outside Conductor before removing the only files that hold them.
    let (_, watch) = refresh_locked(db, id, &link, Snapshot::read(root), Delivery::Deferred)?;
    let watch = watch.ok_or_else(|| {
        input("Could not read the linked folder. Unlink without deleting the folder.")
    })?;
    if let Some(issue) = read_link(db, id)?.and_then(|current| current.issue) {
        return Err(input(format!(
            "Resolve linked folder issues or unlink without deleting the folder. {issue}"
        )));
    }
    // A failed SQLite commit must leave the entire checkout available for recovery.
    let local = detach(db, id)?;
    let remove = || -> Result<(), StorageError> {
        verify()?;
        if Snapshot::read(root)?.files != watch.files {
            return Err(input("Files changed during unlink."));
        }
        fs::remove_dir_all(&folder).map_err(io)
    };
    let warning = remove().err().map(|error| {
        format!(
            "Collection unlinked, but cleanup was incomplete. Check {}. {error}",
            folder.display()
        )
    });
    Ok((local, warning))
}

fn detach(db: &mut Connection, id: &str) -> Result<ImportedCollection, StorageError> {
    let tx = db.savepoint()?;
    let now = Utc::now().to_rfc3339();
    // Materialize the last usable values before deleting the link cascades its cache.
    // Private environment IDs include paths, which aren't valid local UUIDs.
    let environments = tx
        .prepare("SELECT id FROM environments WHERE collection_id=? AND archived=0")?
        .query_map([id], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut environment_id_map = BTreeMap::new();
    let mut copy = tx.prepare(
        "INSERT INTO variables
         (scope, collection_id, environment_id, key, current_value, enabled, sensitive, required_secret, created_at, updated_at)
         SELECT ?1, ?2, ?3, key, coalesce(value, ''), enabled, sensitive, required_secret OR local_required, ?4, ?4
         FROM repository_variables WHERE collection_id = ?5 AND scope_id = ?6 ORDER BY position",
    )?;
    copy.execute(params!["collection", id, None::<String>, now, id, id])?;
    for old in environments {
        let new_id = Uuid::new_v4().to_string();
        tx.execute(
            "UPDATE environments SET id=?,private_file=NULL WHERE id=?",
            params![new_id, old],
        )?;
        copy.execute(params!["environment", None::<String>, new_id, now, id, old])?;
        environment_id_map.insert(old, new_id);
    }
    drop(copy);
    tx.execute(
        "DELETE FROM environments WHERE collection_id=? AND archived=1",
        [id],
    )?;
    tx.execute("DELETE FROM repository_links WHERE collection_id=?", [id])?;
    let result = ImportedCollection {
        environment_id_map,
        collection_id: id.into(),
        collections: read_collections(&tx)?,
        tree: read_tree(&tx, id)?,
    };
    tx.commit()?;
    Ok(result)
}

#[tauri::command(async)]
#[specta::specta]
pub fn relink_repository(
    collection_id: String,
    root: String,
    state: State<'_, AppState>,
) -> Result<RepositoryRefresh, CommandError> {
    let root = canonical_root(&root)?;
    Ok(state
        .database
        .with_connection(|connection| relocate(connection, &collection_id, &root))?)
}

pub(in super::super) fn relocate(
    connection: &mut Connection,
    collection_id: &str,
    root: &Path,
) -> Result<RepositoryRefresh, StorageError> {
    let mut link = read_link(connection, collection_id)?
        .ok_or_else(|| input("This collection has no linked folder."))?;
    let _lock = lock_root(root)?;
    link.root = root_string(root)?.to_owned();
    link.watch = None;
    connection.execute_batch("SAVEPOINT relocate")?;
    let result = (|| {
        connection.execute(
            "UPDATE repository_links SET root=? WHERE collection_id=?",
            params![link.root, collection_id],
        )?;
        let (mut changes, _) = refresh_locked(
            connection,
            collection_id,
            &link,
            Snapshot::read(root),
            Delivery::Relink,
        )?;
        changes.summary = true;
        let refresh = deliver(connection, [(collection_id.to_owned(), link, changes)])?;
        connection.execute_batch("RELEASE relocate")?;
        Ok(refresh)
    })();
    if result.is_err() && !connection.is_autocommit() {
        connection.execute_batch("ROLLBACK TO relocate; RELEASE relocate")?;
    }
    result
}
