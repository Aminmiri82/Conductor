//! Shared fixtures for linked-folder integration tests.
use super::{
    files::{
        group,
        writes::{apply_edits, Edit},
    },
    *,
};
use crate::{
    commands::{
        collections::{add_folder, tree::reparent_node},
        models::{
            CollectionNodeKind, CreateFolderInput, CreateRequestInput, MoveNodeInput, RequestDetail,
        },
        requests::{add_request, store_request, SaveRequestResult},
    },
    fixtures,
    storage::test_connection,
};
use rusqlite::params;
use std::collections::HashSet;

use super::{
    linking::{clean_staging, connect_inner, relocate, unlink, Publish},
    sync::{refresh_one, refresh_workspace},
};

mod environments;
mod format_validation;
mod groups;
mod linking;
mod private_files;
mod publication;
mod recovery;
mod refresh;
mod requests;
mod variable_edits;
mod variable_overrides;
mod variable_recovery;
mod variable_sharing;

pub(super) struct Scratch(pub(super) PathBuf);

impl Scratch {
    pub(super) fn new() -> Self {
        let path = std::env::temp_dir().join(format!("conductor-repo-test-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(fs::canonicalize(path).unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn add(connection: &mut Connection, id: &str, name: &str, parent: Option<String>) -> RequestDetail {
    let created = mutate(connection, id, |connection| {
        add_request(
            connection,
            &CreateRequestInput {
                collection_id: id.into(),
                name: name.into(),
                parent_id: parent,
                position: 99,
            },
        )
    })
    .unwrap();
    RequestDetail {
        repository_revision: cache::revision(connection, &created.request_id).unwrap(),
        id: created.request_id,
        collection_id: id.into(),
        name: name.into(),
        method: "GET".into(),
        ..Default::default()
    }
}

fn hand_edit(path: &Path, local_id: &str, url: &str) {
    let before = fs::read(path).unwrap();
    let parsed = group::parse(&before).unwrap();
    let id = remote_id(local_id);
    let mut request = parsed.requests[id].as_ref().unwrap().clone();
    request.url = url.into();
    let bytes = group::edit(
        Some(&before),
        parsed.folder_id.as_deref(),
        &BTreeMap::from([(id.into(), Some(&request))]),
    )
    .unwrap();
    fs::write(path, bytes).unwrap();
}

fn git_init(root: &Path) {
    assert!(std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(root)
        .status()
        .unwrap()
        .success());
}

fn unignored_files(root: &Path) -> String {
    let output = std::process::Command::new("git")
        .args(["ls-files", "--others", "--exclude-standard"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

const QA_INTERRUPTED_LOCAL: &str =
    ".conductor/.local.json-2cace730-9dac-4381-b33d-2da1c4215d8e.tmp";
const QA_PRIVATE_BYTES: &[u8] = br#"{"token":"qa-private-atomic-write-token"}"#;

fn add_users_folder(connection: &mut Connection, collection_id: &str) -> String {
    mutate(connection, collection_id, |connection| {
        add_folder(
            connection,
            &CreateFolderInput {
                collection_id: collection_id.into(),
                parent_id: None,
                name: "Users".into(),
                position: 0,
            },
        )
    })
    .unwrap()
}

fn duplicate_into_folder(root: &Path, request_id: &str, folder: &str, moves: u32) {
    let bytes = fs::read(root.join(".conductor/requests/root.json")).unwrap();
    let mut request = group::parse(&bytes).unwrap().requests[remote_id(request_id)]
        .as_ref()
        .unwrap()
        .clone();
    request.move_generation = moves;
    request.parent_id = Some(remote_id(folder).into());
    let path = root.join(".conductor/requests/users.json");
    let old = fs::read(&path).unwrap();
    let next = group::edit(
        Some(&old),
        Some(remote_id(folder)),
        &BTreeMap::from([(request.id.clone(), Some(&request))]),
    )
    .unwrap();
    fs::write(path, next).unwrap();
}

fn add_environment(connection: &mut Connection, collection: &str, name: &str) -> String {
    let id = new_entity_id(connection, collection).unwrap();
    mutate(connection, collection, |connection| {
        connection.execute(
            "INSERT INTO environments (id, collection_id, name, created_at, updated_at)
             VALUES (?, ?, ?, '', '')",
            params![id, collection, name],
        )?;
        Ok(())
    })
    .unwrap();
    id
}

fn private_token(connection: &Connection, scope: &str) -> Option<String> {
    connection
        .query_row(
            "SELECT value FROM repository_variables WHERE scope_id = ? AND key = 'token' AND local",
            [scope],
            |row| row.get(0),
        )
        .optional()
        .unwrap()
}
