//! Project tree mutations into checked file edits inside a SQLite savepoint.
use super::super::files::{paths, validation};

use super::super::{
    cache::{self, Entity, File, MANIFEST},
    editing::plan_projection,
    files::{
        format,
        writes::{apply_edits, Edit},
    },
    input, lock_root, read_link, remote_id,
    sync::snapshot::Snapshot,
    values, IssueKind, WatchState, NEW_FOLDER,
};
use crate::storage::StorageError;
use rusqlite::{params, Connection};
use std::path::Path;

/// Only the first rename of a placeholder folder can change a group path.
pub(crate) fn rename(
    db: &mut Connection,
    id: &str,
    folder: Option<&str>,
    name: &str,
    operation: impl FnOnce(&Connection) -> Result<(), StorageError>,
) -> Result<(), StorageError> {
    let Some(link) = read_link(db, id)? else {
        return operation(db);
    };
    let baseline: Vec<u8> = db.query_row(
        "SELECT contents FROM repository_files WHERE collection_id=? AND path=?",
        params![id, MANIFEST],
        |row| row.get(0),
    )?;
    let mut manifest = format::parse_manifest(&baseline)?;
    let label = if let Some(folder) = folder {
        let item = manifest
            .folders
            .iter_mut()
            .find(|f| f.id == remote_id(folder))
            .ok_or_else(|| input("Folder changed. Refresh from the folder."))?;
        if item.name.eq_ignore_ascii_case(NEW_FOLDER) {
            return mutate(db, id, |db| operation(db));
        }
        &mut item.name
    } else {
        &mut manifest.name
    };
    if label == name {
        return Ok(());
    }
    *label = name.to_owned();
    validation::validate_manifest(&manifest)?;
    let file = File {
        contents: format::encode(&manifest)?,
        entity: Entity::Manifest(manifest),
    };
    let root = Path::new(&link.root);
    let _lock = lock_root(root)?;
    let edits = [Edit {
        order: 1,
        path: MANIFEST.into(),
        old: Some(baseline),
        next: Some(file.contents.clone()),
    }];
    let watch = link.watch.as_ref().and_then(|state| {
        let watch = Snapshot::read(root).ok()?;
        (watch.matches(Some(state)) && watch.matches_before(root, &edits)).then_some(watch)
    });
    let tx = db.savepoint()?;
    operation(&tx)?;
    cache::record_file(&tx, id, MANIFEST, &file, None)?;
    apply_edits(root, &edits, || {
        record_watch(
            &tx,
            id,
            watch.and_then(|w| w.after_edit(root, &edits)),
            link.watch,
        )?;
        tx.commit()?;
        Ok(())
    })
}

/// Reuse the ordinary SQL operation in the linked cache. Compare its shared
/// projection before and after, so a local-only edit or untouched hand-edited
/// file is never rewritten.
pub(crate) fn mutate<T>(
    connection: &mut Connection,
    collection_id: &str,
    operation: impl FnOnce(&mut Connection) -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    let Some(link) = read_link(connection, collection_id)? else {
        return operation(connection);
    };
    let root = Path::new(&link.root);
    let _lock = lock_root(root)?;
    let watch = link.watch.as_ref().and_then(|state| {
        let watch = Snapshot::read(root).ok()?;
        watch.matches(Some(state)).then_some(watch)
    });
    let stored = cache::stored_files(connection, collection_id)?;
    let groups = cache::groups(connection, collection_id)?;
    let project = |connection: &Connection| {
        cache::project(
            connection,
            collection_id,
            &link.manifest_id,
            &stored,
            cache::Projection::Linked(root),
        )
    };
    let duplicate_key = link.has_issue(&IssueKind::DuplicateKey);
    let before = project(connection)?;
    connection.execute_batch("SAVEPOINT repository_edit")?;
    let result = (|| {
        let result = operation(connection)?;
        let after = project(connection)?;
        let (edited, next_groups, mut edits) = plan_projection(
            root,
            &before,
            &after,
            &stored,
            &groups,
            watch.is_none()
                || link.watch.as_ref().is_some_and(|watch| {
                    watch.issues.iter().any(|kind| {
                        matches!(
                            kind,
                            IssueKind::DuplicateRequest(_) | IssueKind::DuplicateGroup
                        )
                    })
                }),
        )?;
        cache::record_groups(connection, collection_id, &groups, &next_groups)?;
        for path in edited {
            match after.get(&path) {
                Some(file) => {
                    cache::record_file(connection, collection_id, &path, file, stored.get(&path))?;
                }
                None => cache::remove_file(connection, collection_id, &path)?,
            }
        }
        // Local values for new environments are staged in the savepoint until
        // the projected files have unique stems and the shared writes are planned.
        let environment_edits = edits
            .iter()
            .filter(|edit| edit.path.starts_with("variables/environments/"));
        let local_creates = values::plan_new_environments(
            connection,
            collection_id,
            environment_edits
                .clone()
                .filter(|edit| edit.old.is_none())
                .map(|edit| (edit.path.as_str(), &after[&edit.path])),
        )?;
        let membership_changed = environment_edits
            .clone()
            .any(|edit| edit.old.is_none() || edit.next.is_none());
        // A user deletion owns both siblings. An external removal during
        // refresh must leave the ignored file alone across branch switches.
        if membership_changed {
            let mut local_deletes = Vec::new();
            for edit in &mut edits {
                if edit.next.is_some() || !edit.path.starts_with("variables/environments/") {
                    continue;
                }
                let path = values::local_path(Some(values::environment_stem(&edit.path)));
                if let Some(old) = paths::read(root, &path)? {
                    values::check_private(root, &[&path])?;
                    // Back up only the public file so a failed second delete can
                    // restore it without ever linking private bytes into Git.
                    edit.order = 0;
                    local_deletes.push(Edit {
                        order: 1,
                        path,
                        old: Some(old),
                        next: None,
                    });
                }
            }
            edits.extend(local_deletes);
        }
        edits.splice(0..0, local_creates);
        let watch = watch.filter(|watch| {
            !membership_changed && !duplicate_key && watch.matches_before(root, &edits)
        });
        apply_edits(root, &edits, || {
            if !edits.is_empty() {
                record_watch(
                    connection,
                    collection_id,
                    watch.and_then(|watch| watch.after_edit(root, &edits)),
                    link.watch,
                )?;
            }
            connection.execute_batch("RELEASE repository_edit")?;
            Ok(())
        })?;
        Ok(result)
    })();
    if result.is_err() && !connection.is_autocommit() {
        connection.execute_batch("ROLLBACK TO repository_edit; RELEASE repository_edit;")?;
    }
    result
}

pub(super) fn record_watch(
    connection: &Connection,
    collection_id: &str,
    watch: Option<Snapshot>,
    previous: Option<WatchState>,
) -> Result<(), StorageError> {
    let stamp = watch
        .map(|watch| watch.encode(previous.map_or_else(Vec::new, |state| state.issues)))
        .transpose()?;
    connection.execute(
        "UPDATE repository_links SET watch_stamp = ? WHERE collection_id = ?",
        params![stamp, collection_id],
    )?;
    Ok(())
}
