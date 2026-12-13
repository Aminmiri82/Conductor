//! Opening a folder and publishing a local collection.
use super::super::{
    cache::{self, Entity, Files, Groups, StoredFiles, MANIFEST},
    canonical_root,
    editing::plan_projection,
    files::{format, paths},
    fs, input, io, linked,
    linking::credentials,
    local_id, lock_root, read_collections, read_link, read_manifest, read_tree, repository_exists,
    root_string,
    sync::{issue_kinds, issue_text, refresh_link, scan, snapshot::Snapshot},
    values, Changes, Delivery,
};
use crate::{
    commands::{
        error::CommandError,
        models::{ImportedCollection, RepositoryOpen, RepositoryPublishScope},
    },
    storage::StorageError,
    AppState,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::{BTreeMap, HashMap},
    io::Write,
    path::{Path, PathBuf},
};
use tauri::State;
use uuid::Uuid;

#[tauri::command(async)]
#[specta::specta]
pub fn preview_repository_publish(
    source_collection_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<RepositoryPublishScope>, CommandError> {
    Ok(state
        .database
        .with_read_connection(|connection| publish_preview(connection, &source_collection_id))?)
}

pub(crate) fn publish_preview(
    connection: &Connection,
    source: &str,
) -> Result<Vec<RepositoryPublishScope>, StorageError> {
    let projection = publish_projection(connection, source, &Uuid::new_v4().to_string(), None)?;
    Ok(projection.scopes)
}

struct Publication {
    files: Files,
    scopes: Vec<RepositoryPublishScope>,
    credentials: credentials::Credentials,
}

fn publish_projection(
    connection: &Connection,
    source: &str,
    manifest_id: &str,
    approved: Option<&[RepositoryPublishScope]>,
) -> Result<Publication, StorageError> {
    if linked(connection, source)? {
        return Err(input("Choose a local collection to publish."));
    }
    let mut credentials = credentials::Credentials::new(connection, source)?;
    let mut files = cache::project(
        connection,
        source,
        // The checkout UUID is allocated only at installation. Keep the
        // projected bytes stable between review and approval.
        &Uuid::nil().to_string(),
        &StoredFiles::new(),
        cache::Projection::Publish(&mut credentials),
    )?;
    let scopes = values::share_source(
        connection,
        source,
        &mut files,
        &credentials.values,
        approved,
    )?;
    let file = files.get_mut(MANIFEST).unwrap();
    let Entity::Manifest(metadata) = &mut file.entity else {
        unreachable!()
    };
    metadata.id = manifest_id.into();
    file.contents = format::encode(metadata)?;
    Ok(Publication {
        files,
        scopes,
        credentials,
    })
}

#[tauri::command(async)]
#[specta::specta]
pub fn open_repository(
    root: String,
    action: RepositoryOpen,
    state: State<'_, AppState>,
) -> Result<ImportedCollection, CommandError> {
    let root = canonical_root(&root)?;
    Ok(state.database.with_connection(|connection| match &action {
        RepositoryOpen::Open => connect(connection, &root, false, None),
        RepositoryOpen::Create => connect(connection, &root, true, None),
        RepositoryOpen::Adopt { source, manifest } => {
            connect_inner(connection, &root, false, None, Some(source), Some(manifest))
        }
        RepositoryOpen::Link { source, preview } => connect_inner(
            connection,
            &root,
            true,
            Some((source, preview)),
            Some(source),
            None,
        ),
        RepositoryOpen::Copy { source, preview } => {
            connect(connection, &root, true, Some((source, preview)))
        }
    })?)
}

pub(crate) fn connect(
    connection: &mut Connection,
    root: &Path,
    create: bool,
    source: Option<(&str, &[RepositoryPublishScope])>,
) -> Result<ImportedCollection, StorageError> {
    connect_inner(connection, root, create, source, None, None)
}

pub(in super::super) fn connect_inner(
    connection: &mut Connection,
    root: &Path,
    create: bool,
    source: Option<(&str, &[RepositoryPublishScope])>,
    reuse: Option<&str>,
    reviewed_manifest: Option<&str>,
) -> Result<ImportedCollection, StorageError> {
    let root_text = root_string(root)?;
    let existing: Option<String> = connection
        .query_row(
            "SELECT collection_id FROM repository_links WHERE root = ?",
            [root_text],
            |row| row.get(0),
        )
        .optional()?;
    let mut environment_id_map = BTreeMap::new();
    let collection_id = match existing {
        Some(id) => {
            if reuse.is_some() || (create && source.is_some()) {
                return Err(input("Already linked. Select it from Collections."));
            }
            if create && !repository_exists(root)? {
                return Err(input("This folder is already linked. Restore its .conductor directory or relink the collection."));
            }
            if let Some(link) = read_link(connection, &id)? {
                refresh_link(connection, &id, &link, Delivery::Deferred)?;
            }
            id
        }
        None => {
            let _lock = lock_root(root)?;
            let pending: Option<(String, Option<String>)> = connection.query_row(
                "SELECT manifest_id, source_collection_id FROM repository_pending_publishes WHERE root = ?",
                [root_text],
                |row| Ok((row.get(0)?, row.get(1)?)),
            ).optional()?;
            clean_staging(root)?;
            let source_id = source.map(|(id, _)| id);
            let has_repository = repository_exists(root)?;
            let mut expected = reviewed_manifest.map(str::to_owned);
            let mut publish_source = None;
            let mut published = None;
            if has_repository && reuse.is_some() && create {
                return Err(input(
                    "This folder contains .conductor. Open it or choose another folder.",
                ));
            }
            if let Some(id) = reuse {
                if linked(connection, id)?
                    || !connection.query_row(
                        "SELECT EXISTS(SELECT 1 FROM collections WHERE id=?)",
                        [id],
                        |row| row.get::<_, bool>(0),
                    )?
                {
                    return Err(input("Choose a local collection to link."));
                }
            }
            if reviewed_manifest.is_some() {
                if pending.is_some() {
                    return Err(input(
                        "Open this folder from the sidebar to finish linking.",
                    ));
                }
            } else if has_repository {
                if let Some((id, previous_source)) = pending {
                    if create && source_id != previous_source.as_deref() {
                        return Err(input("Another collection was already published here. Open it from the sidebar."));
                    }
                    if read_manifest(root, None)?.entity.id() == id {
                        expected = Some(id);
                        publish_source = previous_source;
                    } else if create {
                        return Err(input(
                            "This folder already contains a different .conductor collection.",
                        ));
                    }
                }
                if create && expected.is_none() {
                    return Err(input("This folder already contains .conductor."));
                }
            } else if create {
                let manifest_id = Uuid::new_v4().to_string();
                let files = if let Some((source, preview)) = source {
                    let publication =
                        publish_projection(connection, source, &manifest_id, Some(preview))?;
                    published = Some((publication.credentials, publication.scopes));
                    publication.files
                } else {
                    let manifest = Entity::Manifest(format::Manifest {
                        conductor_format: format::READABLE_FORMAT,
                        id: manifest_id.clone(),
                        name: root
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("New collection")
                            .to_string(),
                        auth: None,
                        folders: vec![],
                        values: Default::default(),
                        secrets: Default::default(),
                        order: vec![],
                    });
                    let mut files = Files::new();
                    cache::put(&mut files, MANIFEST.into(), manifest)?;
                    files
                };
                install_publication(connection, root, &manifest_id, source_id, &files)?;
                expected = Some(manifest_id);
                publish_source = source_id.map(str::to_owned);
            }

            // The first scan needs the source IDs to pair reviewed local values
            // with their installed files, including after an interrupted publish.
            if let Some(source) = &publish_source {
                if published.is_none() {
                    let projection =
                        publish_projection(connection, source, expected.as_deref().unwrap(), None)?;
                    published = Some((projection.credentials, projection.scopes));
                }
            }
            let identities = published
                .iter()
                .flat_map(|(_, scopes)| scopes)
                .filter_map(|scope| Some((scope.path.clone(), scope.environment_id.clone()?)))
                .collect();
            let before = Snapshot::read(root)?;
            let (files, groups, mut issues) = scan(
                root,
                &before,
                expected.as_deref(),
                &StoredFiles::new(),
                &Groups::new(),
                &identities,
            )?;
            if has_repository {
                if let Some((source_id, approved)) = source {
                    let projection = publish_projection(
                        connection,
                        source_id,
                        expected.as_deref().unwrap(),
                        Some(approved),
                    )?;
                    if !values::matches_published_scopes(&files, &projection.files) {
                        return Err(input("Collection already published with different variables. Open the folder to finish linking."));
                    }
                    published = Some((projection.credentials, projection.scopes));
                }
            }
            values::ensure_ignore(root)?;
            if let (Some(source), Some((credentials, scopes))) = (publish_source, published) {
                let local = values::publish_local(
                    connection,
                    &source,
                    &files,
                    credentials.values,
                    &scopes,
                )?;
                values::write_local(root, &local)?;
            }
            let (local, _) = values::fill_missing(root, &files)?;
            let watch = Snapshot::read(root)?;
            watch.check_private(root, &mut issues);
            if !before.shared().eq(watch.shared()) || Snapshot::read(root)?.stamp() != watch.stamp()
            {
                return Err(input("Folder changed. Open it again."));
            }
            let issue = issue_text(&issues);
            let stamp = watch.encode(issue_kinds(issues))?;
            let Entity::Manifest(manifest) = &files[MANIFEST].entity else {
                unreachable!()
            };
            let tx = connection.savepoint()?;
            let published_id = reuse
                .map(str::to_owned)
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            if let Some((source_id, scopes)) = source {
                environment_id_map = remap_environments(&tx, source_id, &published_id, scopes)?;
            }
            let id = if let Some(id) = reuse {
                if let Some(problem) = &issue {
                    return Err(input(problem.clone()));
                }
                // The repository projection uses checkout-scoped child IDs. Replace
                // the local rows only once both halves of the publication are durable.
                tx.execute("DELETE FROM collection_nodes WHERE collection_id=?", [id])?;
                tx.execute("DELETE FROM requests WHERE collection_id=?", [id])?;
                tx.execute("DELETE FROM environments WHERE collection_id=?", [id])?;
                tx.execute("DELETE FROM variables WHERE collection_id=?", [id])?;
                id.to_owned()
            } else {
                let id = published_id;
                let now = Utc::now().to_rfc3339();
                tx.execute(
                    "INSERT INTO collections (id, name, created_at, updated_at) VALUES (?, ?, ?, ?)",
                    params![id, manifest.name, now, now],
                )?;
                id
            };
            tx.execute(
                "INSERT INTO repository_links (collection_id, root, manifest_id, issue, watch_stamp) VALUES (?, ?, ?, ?, ?)",
                params![id, root_text, manifest.id, issue, stamp],
            )?;
            cache::apply(&tx, &id, &files, &StoredFiles::new())?;
            cache::record_groups(&tx, &id, &Groups::new(), &groups)?;
            values::cache(&tx, &id, &files, &local)?;
            values::private::cache(&tx, &id, &files, &local, &mut Changes::default())?;
            tx.execute(
                "DELETE FROM repository_pending_publishes WHERE root = ?",
                [root_text],
            )?;
            tx.commit()?;
            id
        }
    };

    Ok(ImportedCollection {
        environment_id_map,
        collections: read_collections(connection)?,
        tree: read_tree(connection, &collection_id)?,
        collection_id,
    })
}

fn remap_environments(
    tx: &Connection,
    source_id: &str,
    published_id: &str,
    scopes: &[RepositoryPublishScope],
) -> Result<BTreeMap<String, String>, StorageError> {
    let mut environment_id_map = BTreeMap::new();
    // Older local databases can contain 32-digit IDs without hyphens.
    let mut ids = tx.prepare("SELECT id FROM environments WHERE collection_id=? AND archived=0")?;
    let originals = ids
        .query_map([source_id], |row| row.get::<_, String>(0))?
        .map(|row| row.map(|id| (id.replace('-', ""), id)))
        .collect::<Result<HashMap<_, _>, _>>()?;
    for scope in scopes {
        let Some(remote) = &scope.environment_id else {
            continue;
        };
        if let Some(old) = originals.get(&remote.replace('-', "")) {
            let new = if scope.private_environment {
                let path = values::local_path(Some(values::environment_stem(&scope.path)));
                values::private::id(published_id, &path)
            } else {
                local_id(published_id, remote)
            };
            environment_id_map.insert(old.clone(), new);
        }
    }
    Ok(environment_id_map)
}

// Validate the complete publication beside its destination before the rename.
// The pending record lets a later open finish linking after a crash.
fn install_publication(
    connection: &Connection,
    root: &Path,
    manifest_id: &str,
    source_id: Option<&str>,
    files: &Files,
) -> Result<(), StorageError> {
    let staging = Publish::new(root)?;
    values::ensure_ignore(&staging.path)?;
    paths::real_directory(staging.path.join(".conductor/variables"), true)?;
    paths::real_directory(staging.path.join(".conductor/variables/environments"), true)?;
    let Entity::Manifest(metadata) = &files[MANIFEST].entity else {
        unreachable!()
    };
    let shared = format::encode(&format::shared_map(
        &metadata.values,
        &metadata.secrets,
        &metadata.order,
    ))?;
    paths::replace(&staging.path, values::COLLECTION, None, Some(&shared))?;
    paths::sync_directories(&staging.path, [values::COLLECTION])?;
    let (_, _, edits) = plan_projection(
        &staging.path,
        &Files::new(),
        files,
        &StoredFiles::new(),
        &Groups::new(),
        false,
    )?;
    for edit in &edits {
        edit.apply(&staging.path)?;
    }
    paths::sync_directories(&staging.path, edits.iter().map(|edit| edit.path.as_str()))?;
    let (_, _, issues) = scan(
        &staging.path,
        &Snapshot::read(&staging.path)?,
        Some(manifest_id),
        &StoredFiles::new(),
        &Groups::new(),
        &HashMap::new(),
    )?;
    if let Some(issue) = issue_text(&issues) {
        return Err(input(issue));
    }
    // Record only the identity needed to finish linking if the app
    // exits after installing the directory.
    connection.execute(
        "INSERT OR REPLACE INTO repository_pending_publishes
     (root, manifest_id, source_collection_id) VALUES (?, ?, ?)",
        params![root_string(root)?, manifest_id, source_id],
    )?;
    if repository_exists(root)? {
        return Err(input("This folder already contains .conductor."));
    }
    fs::rename(staging.path.join(".conductor"), root.join(".conductor")).map_err(io)?;
    paths::sync_directories(root, [MANIFEST])?;
    Ok(())
}

const PUBLISH_MARKER: &str = ".gitignore";
const PUBLISH_IGNORE: &[u8] = b"# Conductor publish staging\n/*\n";

pub(in super::super) struct Publish {
    pub path: PathBuf,
    pub marker: Option<fs::File>,
}

impl Publish {
    pub fn new(root: &Path) -> Result<Self, StorageError> {
        let path = root.join(format!(".conductor-publish-{}", Uuid::new_v4()));
        fs::create_dir(&path).map_err(io)?;
        let mut staging = Self { path, marker: None };
        let mut marker = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(staging.path.join(PUBLISH_MARKER))
            .map_err(io)?;
        // This root-level directory needs its own ignore rules before it
        // holds any staged files. It stays on the same volume for rename.
        marker.write_all(PUBLISH_IGNORE).map_err(io)?;
        marker.sync_all().map_err(io)?;
        // Git must be able to read .gitignore on Windows while cleanup
        // still needs an exclusive lock to reclaim an abandoned publish.
        marker
            .try_lock_shared()
            .map_err(|_| input("Could not lock the staging directory."))?;
        staging.marker = Some(marker);
        fs::create_dir(staging.path.join(".conductor")).map_err(io)?;
        paths::sync_directories(&staging.path, [MANIFEST])?;
        Ok(staging)
    }
}

impl Drop for Publish {
    fn drop(&mut self) {
        drop(self.marker.take());
        let _ = remove_staging(&self.path);
    }
}

pub(in super::super) fn clean_staging(root: &Path) -> Result<(), StorageError> {
    for entry in fs::read_dir(root).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry.file_name();
        let owned_name = name
            .to_str()
            .and_then(|name| name.strip_prefix(".conductor-publish-"))
            .is_some_and(|suffix| Uuid::parse_str(suffix).is_ok());
        if !owned_name || !entry.file_type().map_err(io)?.is_dir() {
            continue;
        }
        let path = entry.path();
        let marker_path = path.join(PUBLISH_MARKER);
        if !fs::symlink_metadata(&marker_path).is_ok_and(|metadata| {
            metadata.is_file() && metadata.len() == PUBLISH_IGNORE.len() as u64
        }) || !fs::read(&marker_path).is_ok_and(|contents| contents == PUBLISH_IGNORE)
        {
            continue;
        }
        let marker = match fs::OpenOptions::new().write(true).open(&marker_path) {
            Ok(marker) => marker,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io(error)),
        };
        if marker.try_lock().is_err() {
            continue;
        }
        remove_staging(&path)?;
    }
    Ok(())
}

fn remove_staging(path: &Path) -> Result<(), StorageError> {
    // Leave the ignore file in place until there is no staged content.
    match fs::remove_dir_all(path.join(".conductor")) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(io(error)),
    }
    #[cfg(unix)]
    fs::File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(io)?;
    fs::remove_dir_all(path).map_err(io)
}
