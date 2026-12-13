//! Linked folders own their definitions. Each checkout gets local IDs and a
//! SQLite projection. Linking manages the checkout, sync reads external changes,
//! and editing plans app writes. Both directions use the same file format.

mod cache;
mod editing;
mod files;
mod linking;
mod sync;
#[cfg(test)]
mod tests;
pub(crate) mod values;

pub(crate) use editing::{mutate, rename, request_file, save_linked_request};
#[cfg(test)]
pub(crate) use linking::{connect, publish_preview};
pub use linking::{
    open_repository, preview_repository_publish, relink_repository, unlink_repository,
};
#[cfg(test)]
pub(crate) use sync::refresh_all;
pub(crate) use sync::{live, private_needs_refresh_for_send, refresh_private_for_send};
pub use sync::{refresh_repositories, refresh_repository};

use cache::{Entity, File, MANIFEST};
use files::{format, paths};

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use uuid::Uuid;

use crate::{
    commands::{
        error::CommandError,
        models::{CollectionSummary, RepositoryLink},
    },
    storage::StorageError,
    AppState,
};

use super::{read_collections, tree::read_tree};

// A directory lock coordinates processes using the same worktree even when
// their databases differ. It requires no lock files or worktree changes.
#[cfg(unix)]
struct RootLock(fs::File);

#[cfg(unix)]
impl Drop for RootLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(unix)]
fn lock_root(root: &Path) -> Result<RootLock, StorageError> {
    ensure_same_root(root)?;
    let directory = fs::File::open(root).map_err(io)?;
    directory
        .try_lock()
        .map_err(|_| input("Another Conductor window is using this folder. Try again."))?;
    Ok(RootLock(directory))
}

#[cfg(not(unix))]
use lock_process_root as lock_root;

#[cfg(any(not(unix), test))]
fn lock_process_root(root: &Path) -> Result<impl Drop, StorageError> {
    use std::{collections::BTreeSet, sync::Mutex};

    static ROOTS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
    struct Guard(PathBuf);

    impl Drop for Guard {
        fn drop(&mut self) {
            ROOTS.lock().unwrap().remove(&self.0);
        }
    }

    ensure_same_root(root)?;
    if !ROOTS.lock().unwrap().insert(root.to_owned()) {
        return Err(input(
            "Another Conductor window is using this folder. Try again.",
        ));
    }
    Ok(Guard(root.to_owned()))
}

const MAX_REPOSITORY_BYTES: usize = 64 * 1024 * 1024;
const REPOSITORY_SIZE_ERROR: &str =
    "A linked collection may contain at most 64 MiB of request and environment files.";

struct Link {
    root: String,
    manifest_id: String,
    issue: Option<String>,
    watch: Option<WatchState>,
    pending: Option<String>,
}

impl Link {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let watch: Option<String> = row.get(3)?;
        Ok(Self {
            root: row.get(0)?,
            manifest_id: row.get(1)?,
            issue: row.get(2)?,
            pending: row.get(4)?,
            // An older stamp cannot establish whether a safety gate applies.
            watch: watch.and_then(|watch| serde_json::from_str(&watch).ok()),
        })
    }

    fn has_issue(&self, kind: &IssueKind) -> bool {
        self.watch
            .as_ref()
            .is_some_and(|watch| watch.issues.contains(kind))
    }
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
enum IssueKind {
    DuplicateRequest(String),
    DuplicateGroup,
    DuplicateKey,
    InvalidLocal,
    Other,
}

struct Issue {
    kind: IssueKind,
    message: String,
}

impl Issue {
    fn new(kind: IssueKind, message: String) -> Self {
        Self { kind, message }
    }
}

impl From<String> for Issue {
    fn from(message: String) -> Self {
        Self::new(IssueKind::Other, message)
    }
}

#[derive(Deserialize, Serialize)]
struct WatchState {
    local_bytes: u64,
    shared: BTreeMap<String, u64>,
    local: Option<u64>,
    private: BTreeMap<String, u64>,
    issues: Vec<IssueKind>,
}

#[derive(Debug, Deserialize, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryRequestChange {
    pub request_id: String,
    pub revision: Option<String>,
    pub name: Option<String>,
    pub method: Option<String>,
}

#[derive(Debug, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryRefresh {
    pub collections: Option<Vec<CollectionSummary>>,
    pub changed_requests: Vec<RepositoryRequestChange>,
    pub changed_collection_ids: Vec<String>,
    pub changed_environment_ids: Vec<String>,
    pub changed_variable_collection_ids: Vec<String>,
}

pub(crate) fn linked(connection: &Connection, collection_id: &str) -> Result<bool, StorageError> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM repository_links WHERE collection_id = ?)",
        [collection_id],
        |row| row.get(0),
    )?)
}

fn read_link(connection: &Connection, collection_id: &str) -> Result<Option<Link>, StorageError> {
    Ok(connection.query_row(
        "SELECT root, manifest_id, issue, watch_stamp, pending_changes FROM repository_links WHERE collection_id = ?",
        [collection_id],
        Link::from_row,
    ).optional()?)
}

pub(crate) fn new_entity_id(
    connection: &Connection,
    collection_id: &str,
) -> Result<String, StorageError> {
    let id = Uuid::new_v4().to_string();
    Ok(if linked(connection, collection_id)? {
        local_id(collection_id, &id)
    } else {
        id
    })
}

pub(crate) fn new_folder_id(
    connection: &Connection,
    collection_id: &str,
) -> Result<String, StorageError> {
    let id = Uuid::new_v4().to_string();
    Ok(if linked(connection, collection_id)? {
        folder_id(collection_id, &id)
    } else {
        id
    })
}

fn local_id(collection_id: &str, id: &str) -> String {
    format!("{collection_id}/{id}")
}

fn folder_id(collection_id: &str, id: &str) -> String {
    format!("{collection_id}/folder/{id}")
}

fn remote_id(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

fn input(message: impl Into<String>) -> StorageError {
    StorageError::InvalidInput(message.into())
}

fn io(error: std::io::Error) -> StorageError {
    input(error.to_string())
}

fn canonical_root(root: &str) -> Result<PathBuf, StorageError> {
    let selected = Path::new(root);
    let root = if selected
        .file_name()
        .is_some_and(|name| name == ".conductor")
    {
        selected
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    } else {
        selected
    };
    let path = fs::canonicalize(root).map_err(io)?;
    if !path.is_dir() {
        return Err(input("Choose a folder."));
    }
    Ok(path)
}

fn root_string(root: &Path) -> Result<&str, StorageError> {
    root.to_str()
        .ok_or_else(|| input("The folder path must be valid Unicode."))
}

#[tauri::command(async)]
#[specta::specta]
pub fn inspect_repository(root: String) -> Result<Option<(String, String)>, CommandError> {
    let root = canonical_root(&root)?;
    if !repository_exists(&root)? {
        return Ok(None);
    }
    let Entity::Manifest(metadata) = read_manifest(&root, None)?.entity else {
        unreachable!()
    };
    Ok(Some((metadata.id, metadata.name)))
}

fn repository_exists(root: &Path) -> Result<bool, StorageError> {
    match fs::symlink_metadata(root.join(".conductor")) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io(error)),
    }
}

#[derive(Clone, Copy)]
enum Delivery {
    Relink,
    Immediate,
    Deferred,
}

#[derive(Default, Deserialize, Serialize)]
struct Changes {
    shared: bool,
    summary: bool,
    variables: bool,
    requests: Vec<RepositoryRequestChange>,
    environments: Vec<String>,
}

impl Changes {
    // Implicit refreshes can run several times before the workspace asks for
    // changes. Keep only the newest revision (including removals) per request.
    fn include_pending(&mut self, pending: &str) -> Result<(), StorageError> {
        let older: Self = serde_json::from_str(pending)?;
        self.shared |= older.shared;
        self.summary |= older.summary;
        self.variables |= older.variables;
        self.environments.extend(older.environments);
        self.environments.sort_unstable();
        self.environments.dedup();
        self.requests.extend(older.requests);
        self.requests
            .sort_by(|a, b| a.request_id.cmp(&b.request_id));
        self.requests.dedup_by(|a, b| a.request_id == b.request_id);
        Ok(())
    }
}

fn ensure_same_root(root: &Path) -> Result<(), StorageError> {
    let actual = fs::canonicalize(root).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            input("Linked folder missing. Locate it again.")
        } else {
            io(error)
        }
    })?;
    if actual != root {
        return Err(input("Linked folder moved. Locate it again."));
    }
    Ok(())
}

fn read_manifest(root: &Path, expected_id: Option<&str>) -> Result<File, StorageError> {
    ensure_same_root(root)?;
    let contents = paths::read(root, MANIFEST)?
        .ok_or_else(|| input("Missing .conductor/collection.json. Locate the folder again."))?;
    let manifest =
        format::parse_manifest(&contents).map_err(|error| format::at_path(MANIFEST, error))?;
    if expected_id.is_some_and(|id| id != manifest.id) {
        return Err(input(
            "Different collection found. Locate the original folder.",
        ));
    }
    Ok(File {
        contents,
        entity: Entity::Manifest(manifest),
    })
}

pub(crate) const NEW_REQUEST: &str = "New Request";
pub(crate) const NEW_FOLDER: &str = "New Folder";

pub(super) fn summary_link(
    root: Option<String>,
    issue: Option<String>,
    using_cache: bool,
) -> Option<RepositoryLink> {
    root.map(|root| RepositoryLink {
        root,
        issue,
        using_cache,
    })
}
