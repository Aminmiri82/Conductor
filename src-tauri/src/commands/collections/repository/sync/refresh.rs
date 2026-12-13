//! Reconcile file snapshots and deliver changes to the workspace.

use super::super::{
    cache, input, lock_root, read_collections, read_link,
    sync::{
        scan,
        snapshot::{file_stamp, Snapshot},
    },
    values, Changes, Delivery, Issue, IssueKind, Link, RepositoryRefresh,
};
use crate::{
    commands::{error::CommandError, models::CollectionSummary},
    storage::StorageError,
    AppState,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use tauri::State;

#[tauri::command(async)]
#[specta::specta]
pub fn refresh_repository(
    collection_id: String,
    previous_issue: Option<String>,
    previously_cached: bool,
    state: State<'_, AppState>,
) -> Result<RepositoryRefresh, CommandError> {
    Ok(state.database.with_connection(|db| {
        refresh_one(
            db,
            &collection_id,
            previous_issue.as_deref(),
            previously_cached,
        )
    })?)
}

pub(in super::super) fn refresh_one(
    db: &mut Connection,
    id: &str,
    previous_issue: Option<&str>,
    previously_cached: bool,
) -> Result<RepositoryRefresh, StorageError> {
    let Some(link) = read_link(db, id)? else {
        return Ok(RepositoryRefresh::default());
    };
    let mut changes = refresh_link(db, id, &link, Delivery::Immediate)?;
    changes.summary |= previous_issue != link.issue.as_deref();
    if !changes.summary && (previously_cached || link.watch.is_none()) {
        let cached: bool = db.query_row(
            "SELECT watch_stamp IS NULL FROM repository_links WHERE collection_id=?",
            [id],
            |row| row.get(0),
        )?;
        changes.summary = previously_cached != cached;
    }
    deliver(db, [(id.to_owned(), link, changes)])
}

#[tauri::command(async)]
#[specta::specta]
pub fn refresh_repositories(
    linked_collections: Vec<CollectionSummary>,
    state: State<'_, AppState>,
) -> Result<RepositoryRefresh, CommandError> {
    Ok(state
        .database
        .with_connection(|connection| refresh_workspace(connection, &linked_collections))?)
}

pub(in super::super) fn refresh_workspace(
    connection: &mut Connection,
    linked_collections: &[CollectionSummary],
) -> Result<RepositoryRefresh, StorageError> {
    let mut refresh = refresh_all(connection)?;
    let current = match refresh.collections.take() {
        Some(current) => current,
        None => read_collections(connection)?,
    };
    // A send can refresh private values without updating the workspace.
    refresh.collections = current
        .iter()
        .filter(|collection| collection.repository.is_some())
        .ne(linked_collections)
        .then_some(current);
    Ok(refresh)
}

pub(crate) fn refresh_all(connection: &mut Connection) -> Result<RepositoryRefresh, StorageError> {
    let links = {
        let mut statement = connection.prepare(
            "SELECT root, manifest_id, issue, watch_stamp, pending_changes, collection_id FROM repository_links",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(5)?, Link::from_row(row)?))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let mut refreshed = Vec::with_capacity(links.len());
    for (id, link) in links {
        let changes = match refresh_link(connection, &id, &link, Delivery::Immediate) {
            Ok(changes) => changes,
            Err(error) => report_refresh_error(connection, &id, &link, error)?,
        };
        refreshed.push((id, link, changes));
    }
    deliver(connection, refreshed)
}

pub(in super::super) fn deliver(
    connection: &Connection,
    refreshed: impl IntoIterator<Item = (String, Link, Changes)>,
) -> Result<RepositoryRefresh, StorageError> {
    let mut delivered = Vec::new();
    let mut summary_changed = false;
    let mut changed_collection_ids = Vec::new();
    let mut changed_requests = Vec::new();
    let mut changed_environment_ids = Vec::new();
    let mut changed_variable_collection_ids = Vec::new();
    for (id, link, mut changes) in refreshed {
        if let Some(pending) = &link.pending {
            delivered.push(id.clone());
            changes.include_pending(pending)?;
        }
        summary_changed |= changes.summary;
        if changes.shared {
            changed_collection_ids.push(id.clone());
        }
        if changes.variables {
            changed_variable_collection_ids.push(id);
        }
        changed_requests.append(&mut changes.requests);
        changed_environment_ids.append(&mut changes.environments);
    }
    let collections = summary_changed
        .then(|| read_collections(connection))
        .transpose()?;
    for id in delivered {
        connection.execute(
            "UPDATE repository_links SET pending_changes=NULL WHERE collection_id=?",
            [id],
        )?;
    }
    Ok(RepositoryRefresh {
        collections,
        changed_requests,
        changed_collection_ids,
        changed_environment_ids,
        changed_variable_collection_ids,
    })
}

pub(in super::super) fn refresh_link(
    connection: &mut Connection,
    collection_id: &str,
    link: &Link,
    delivery: Delivery,
) -> Result<Changes, StorageError> {
    let root = Path::new(&link.root);
    match lock_root(root) {
        Ok(_lock) => refresh_locked(
            connection,
            collection_id,
            link,
            Snapshot::read(root),
            delivery,
        )
        .map(|(changes, _)| changes),
        Err(error) => report_refresh_error(connection, collection_id, link, error),
    }
}

fn report_refresh_error(
    connection: &Connection,
    id: &str,
    link: &Link,
    error: StorageError,
) -> Result<Changes, StorageError> {
    let issue = error.to_string();
    let changed = link.issue.as_ref() != Some(&issue);
    if changed || link.watch.is_some() {
        connection.execute(
            "UPDATE repository_links SET issue = ?, watch_stamp = NULL WHERE collection_id = ?",
            params![issue, id],
        )?;
    }
    Ok(Changes {
        shared: changed,
        summary: changed,
        ..Default::default()
    })
}

fn try_single_edit(
    connection: &mut Connection,
    collection_id: &str,
    link: &Link,
    current: &Snapshot,
    delivery: Delivery,
) -> Result<Option<Changes>, StorageError> {
    if link.issue.is_some() || matches!(delivery, Delivery::Relink) {
        return Ok(None);
    }
    let Some(path) = link
        .watch
        .as_ref()
        .and_then(|previous| current.single_edit(previous))
    else {
        return Ok(None);
    };
    let root = Path::new(&link.root);
    let tx = connection.savepoint()?;
    let Some(mut changes) = super::incremental::apply(&tx, collection_id, root, path)? else {
        return Ok(None);
    };
    let mut issues = Vec::new();
    current.check_private(root, &mut issues);
    if !issues.is_empty() {
        return Ok(None);
    }
    // A second editor may have saved while we parsed the group.
    if !Snapshot::read(root).is_ok_and(|after| after.files == current.files) {
        return Ok(None);
    }
    finish_refresh(
        &tx,
        collection_id,
        link,
        delivery,
        &mut changes,
        None,
        current.encode(Vec::new())?,
    )?;
    tx.commit()?;
    Ok(Some(changes))
}

struct FolderRead {
    watch: Snapshot,
    stored: cache::StoredFiles,
    old_groups: cache::Groups,
    files: cache::Files,
    groups: cache::Groups,
    issues: Vec<Issue>,
    local: values::LocalValues,
}

// Finish reading and validating the folder before opening the cache transaction.
fn read_folder(
    connection: &Connection,
    collection_id: &str,
    link: &Link,
    mut watch: Snapshot,
    delivery: Delivery,
) -> Result<FolderRead, StorageError> {
    let root = Path::new(&link.root);
    // A relink must verify the new checkout before touching its files.
    let protection = if matches!(delivery, Delivery::Relink) {
        Ok(())
    } else {
        values::ensure_ignore(root)
    };
    let stored = cache::stored_files(connection, collection_id)?;
    let old_groups = cache::groups(connection, collection_id)?;
    let (files, groups, mut issues) = scan(
        root,
        &watch,
        Some(&link.manifest_id),
        &stored,
        &old_groups,
        &cache::archived_environments(connection, collection_id)?,
    )?;
    if matches!(delivery, Delivery::Relink) {
        values::ensure_ignore(root)?;
    }
    let local = match values::fill_missing(root, &files) {
        Ok((local, wrote_placeholders)) => {
            if wrote_placeholders {
                let after = Snapshot::read(root)?;
                if values::read(root)? != local || !watch.shared().eq(after.shared()) {
                    return Err(input("Variables changed during refresh. Try again."));
                }
                watch = after;
            }
            local
        }
        Err(error) => {
            issues.push(Issue::new(
                IssueKind::InvalidLocal,
                format!("{INVALID_LOCAL}: {error}"),
            ));
            values::cached_local(connection, collection_id, &files)?
        }
    };
    if let Err(error) = protection {
        issues.push(error.to_string().into());
    }
    watch.check_private(root, &mut issues);
    let after = Snapshot::read(root)?;
    if !watch.contents().eq(after.contents()) {
        return Err(input("Folder changed. Refresh again."));
    }
    Ok(FolderRead {
        watch: after,
        stored,
        old_groups,
        files,
        groups,
        issues,
        local,
    })
}

pub(in super::super) fn refresh_locked(
    connection: &mut Connection,
    collection_id: &str,
    link: &Link,
    watch: Result<Snapshot, StorageError>,
    delivery: Delivery,
) -> Result<(Changes, Option<Snapshot>), StorageError> {
    if watch
        .as_ref()
        .is_ok_and(|watch| watch.matches(link.watch.as_ref()))
    {
        return Ok((Changes::default(), watch.ok()));
    }
    if let Ok(current) = &watch {
        if let Some(changes) = try_single_edit(connection, collection_id, link, current, delivery)?
        {
            return Ok((changes, watch.ok()));
        }
    }

    let snapshot =
        watch.and_then(|watch| read_folder(connection, collection_id, link, watch, delivery));
    let FolderRead {
        watch,
        stored,
        old_groups,
        files,
        groups,
        issues,
        local,
    } = match snapshot {
        Ok(snapshot) => snapshot,
        Err(error) if matches!(delivery, Delivery::Relink) => return Err(error),
        Err(error) => {
            return Ok((
                report_refresh_error(connection, collection_id, link, error)?,
                None,
            ))
        }
    };
    let valid_local = !issues
        .iter()
        .any(|issue| issue.kind == IssueKind::InvalidLocal);
    let issue = issue_text(&issues);
    let stamp = watch.encode(issue_kinds(issues))?;
    let tx = connection.savepoint()?;
    let mut changes = Changes::default();
    if files.len() != stored.len()
        || files.iter().any(|(path, file)| {
            stored
                .get(path)
                .is_none_or(|old| old.contents != file.contents)
        })
    {
        changes = cache::apply(&tx, collection_id, &files, &stored)?;
        changes.shared = true;
    }
    cache::record_groups(&tx, collection_id, &old_groups, &groups)?;
    changes.variables = values::cache(&tx, collection_id, &files, &local)?;
    if valid_local {
        values::private::cache(&tx, collection_id, &files, &local, &mut changes)?;
    }
    finish_refresh(
        &tx,
        collection_id,
        link,
        delivery,
        &mut changes,
        issue,
        stamp,
    )?;
    tx.commit()?;
    Ok((changes, Some(watch)))
}

fn finish_refresh(
    tx: &Connection,
    collection_id: &str,
    link: &Link,
    delivery: Delivery,
    changes: &mut Changes,
    issue: Option<String>,
    stamp: String,
) -> Result<(), StorageError> {
    changes.summary |= issue != link.issue;
    changes.shared |= changes.summary;
    // The stamp invalidates the previous diff. Persist any undelivered delta
    // in the same transaction so a failed Send or private edit cannot lose it.
    let pending = if matches!(delivery, Delivery::Deferred) {
        if let Some(older) = &link.pending {
            changes.include_pending(older)?;
        }
        Some(serde_json::to_string(&changes)?)
    } else {
        None
    };
    tx.execute(
        "UPDATE repository_links SET issue = ?, watch_stamp = ?, pending_changes=COALESCE(?, pending_changes) WHERE collection_id = ?",
        params![issue, stamp, pending, collection_id],
    )?;
    Ok(())
}

const INVALID_LOCAL: &str = "A .local.json file is unreadable";

fn repair_local() -> StorageError {
    input("Fix the unreadable .local.json file and refresh before sending.")
}

pub(crate) fn private_needs_refresh_for_send(
    connection: &Connection,
    collection_id: &str,
    environment_id: Option<&str>,
) -> Result<bool, StorageError> {
    let Some(link) = read_link(connection, collection_id)? else {
        return Ok(false);
    };
    let current = file_stamp(Path::new(&link.root), values::LOCAL).map_err(|_| repair_local())?;
    if !link
        .watch
        .as_ref()
        .is_some_and(|watch| watch.local == current)
    {
        return Ok(true);
    }
    if let (Some(watch), Some(environment_id)) = (&link.watch, environment_id) {
        let paths = connection
            .prepare_cached(
                "SELECT e.private_file, f.path FROM environments e
             LEFT JOIN repository_files f ON f.collection_id=e.collection_id
                 AND f.kind='environment' AND f.entity_id=e.id
             WHERE e.id=? AND e.collection_id=? AND e.archived=0",
            )?
            .query_row(params![environment_id, collection_id], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            })
            .optional()?;
        let path = match paths {
            Some((Some(path), _)) => path,
            Some((_, Some(path))) => values::local_path(Some(values::environment_stem(&path))),
            _ => {
                return Err(input(
                    "Environment changed on disk. Refresh before sending.",
                ))
            }
        };
        if file_stamp(Path::new(&link.root), &path)? != watch.private.get(&path).copied() {
            return Ok(true);
        }
    }
    if link.has_issue(&IssueKind::InvalidLocal) {
        return Err(repair_local());
    }
    Ok(false)
}

pub(crate) fn refresh_private_for_send(
    connection: &mut Connection,
    collection_id: &str,
    environment_id: Option<&str>,
) -> Result<(), StorageError> {
    if private_needs_refresh_for_send(connection, collection_id, environment_id)? {
        let link = read_link(connection, collection_id)?.expect("checked linked collection");
        refresh_link(connection, collection_id, &link, Delivery::Deferred)?;
        if private_needs_refresh_for_send(connection, collection_id, environment_id)? {
            return Err(repair_local());
        }
    }
    Ok(())
}

pub(in super::super) fn issue_text(issues: &[Issue]) -> Option<String> {
    (!issues.is_empty()).then(|| {
        issues
            .iter()
            .map(|issue| issue.message.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    })
}

pub(in super::super) fn issue_kinds(issues: Vec<Issue>) -> Vec<IssueKind> {
    issues
        .into_iter()
        .map(|issue| issue.kind)
        .filter(|kind| *kind != IssueKind::Other)
        .collect()
}
