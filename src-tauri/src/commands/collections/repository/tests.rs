use super::*;
mod format_validation;
mod qa_requests;
mod qa_values;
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

#[test]
fn saving_a_request_keeps_edits_to_other_requests_and_conflicts_on_the_same_request() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let mut first = add(&mut connection, &link.collection_id, "Users", None);
    let second = add(&mut connection, &link.collection_id, "Orders", None);
    let path = root.0.join(".conductor/requests/root.json");
    hand_edit(&path, &second.id, "/external-orders");

    first.url = "/local-users".into();
    let result = store_request(&mut connection, first.clone()).unwrap();
    let SaveRequestResult::Saved {
        revision,
        refresh: Some(refresh),
    } = result
    else {
        panic!("unrelated edits can coexist")
    };
    first.repository_revision = revision;
    let after = group::parse(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        after.requests[remote_id(&first.id)].as_ref().unwrap().url,
        "/local-users"
    );
    assert_eq!(
        after.requests[remote_id(&second.id)].as_ref().unwrap().url,
        "/external-orders"
    );
    assert_eq!(refresh.changed_requests[0].request_id, second.id);

    hand_edit(&path, &first.id, "/external-users");
    first.url = "/my-draft".into();
    let result = store_request(&mut connection, first.clone()).unwrap();
    let SaveRequestResult::Conflict { revision, .. } = result else {
        panic!("external edit must conflict")
    };
    first.repository_revision = revision;
    hand_edit(&path, &first.id, "/external-users-again");
    assert!(matches!(
        store_request(&mut connection, first).unwrap(),
        SaveRequestResult::Conflict { .. }
    ));
}

#[test]
fn refresh_loads_valid_siblings_and_prunes_confirmed_removals() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let bad = add(&mut connection, &link.collection_id, "Bad input", None);
    let good = add(&mut connection, &link.collection_id, "Valid", None);
    let removed = add(&mut connection, &link.collection_id, "Removed", None);
    let path = root.0.join(".conductor/requests/root.json");
    let old = fs::read(&path).unwrap();
    fs::write(&path, format!(r#"{{"requests":{{"bad-input":{{"id":"{}","name":false}},"valid":{{"id":"{}","name":"Updated","method":"GET","url":"/hand-edited"}}}}}}"#,
        remote_id(&bad.id), remote_id(&good.id))).unwrap();
    let refreshed = refresh_all(&mut connection).unwrap();
    let issue = refreshed.collections.as_ref().unwrap()[0]
        .repository
        .as_ref()
        .unwrap()
        .issue
        .as_ref()
        .unwrap();
    assert!(issue.contains("requests/root.json"));
    assert!(issue.contains(remote_id(&bad.id)));
    assert!(refreshed
        .changed_requests
        .iter()
        .any(|change| change.request_id == removed.id && change.revision.is_none()));
    assert_eq!(
        cache::revision(&connection, &bad.id).unwrap(),
        bad.repository_revision
    );
    assert_ne!(
        cache::revision(&connection, &good.id).unwrap(),
        good.repository_revision
    );

    fs::write(&path, b"{").unwrap();
    assert!(refresh_all(&mut connection)
        .unwrap()
        .changed_requests
        .is_empty());
    assert_eq!(
        read_tree(&connection, &link.collection_id).unwrap().len(),
        2
    );
    fs::write(&path, old).unwrap();
    assert_eq!(
        refresh_all(&mut connection).unwrap().changed_requests.len(),
        2
    );
}

#[test]
fn moves_keep_request_identity_and_relink_preserves_local_values() {
    let scratch = Scratch::new();
    let root = scratch.0.join("before");
    let moved = scratch.0.join("after");
    fs::create_dir(&root).unwrap();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root, true, None).unwrap();
    let id = &link.collection_id;
    let folder = mutate(&mut connection, id, |connection| {
        add_folder(
            connection,
            &CreateFolderInput {
                collection_id: id.clone(),
                parent_id: None,
                name: "../../users".into(),
                position: 0,
            },
        )
    })
    .unwrap();
    let admin = mutate(&mut connection, id, |connection| {
        add_folder(
            connection,
            &CreateFolderInput {
                collection_id: id.clone(),
                parent_id: Some(folder.clone()),
                name: "Admin".into(),
                position: 0,
            },
        )
    })
    .unwrap();
    let mut request = add(&mut connection, id, "Health", Some(admin));
    let requests = root.join(".conductor/requests");
    assert!(requests.join("users/admin.json").is_file());
    request.name = "Ping".into();
    let SaveRequestResult::Saved { revision, .. } =
        store_request(&mut connection, request.clone()).unwrap()
    else {
        panic!("renaming must save");
    };
    request.repository_revision = revision;
    fs::rename(requests.join("users.json"), requests.join("members.json")).unwrap();
    fs::rename(requests.join("users"), requests.join("members")).unwrap();
    assert!(refresh_all(&mut connection)
        .unwrap()
        .changed_requests
        .is_empty());
    mutate(&mut connection, id, |connection| {
        reparent_node(
            connection,
            &MoveNodeInput {
                node_id: request.id.clone(),
                parent_id: None,
                position: 99,
            },
        )
    })
    .unwrap();
    let group = fs::read(root.join(".conductor/requests/root.json")).unwrap();
    assert_eq!(
        group::key_for(&group, remote_id(&request.id))
            .unwrap()
            .as_deref(),
        Some("health")
    );
    assert_eq!(
        group::parse(&group).unwrap().requests[remote_id(&request.id)]
            .as_ref()
            .unwrap()
            .name,
        "Ping"
    );
    request.url = "/open-draft".into();
    assert!(matches!(
        store_request(&mut connection, request).unwrap(),
        SaveRequestResult::Saved { .. }
    ));
    fs::write(
        root.join(".conductor/variables/collection/collection.local.json"),
        br#"{"token":{"value":"private-token","sensitive":true}}"#,
    )
    .unwrap();
    fs::rename(&root, &moved).unwrap();
    let refresh = refresh_all(&mut connection).unwrap();
    assert!(refresh.collections.as_ref().unwrap()[0]
        .repository
        .as_ref()
        .unwrap()
        .issue
        .is_some());
    assert_eq!(read_tree(&connection, id).unwrap().len(), 2);
    let collections = relocate(&mut connection, id, &moved)
        .unwrap()
        .collections
        .unwrap();
    assert!(collections[0].repository.as_ref().unwrap().issue.is_none());
    let value: String = connection
        .query_row(
            "SELECT value FROM repository_variables WHERE collection_id = ? AND scope_id = collection_id",
            [id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(value, "private-token");
}

#[test]
fn missing_identity_retains_the_last_good_group_and_blocks_replacement() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let folder = mutate(&mut connection, &link.collection_id, |connection| {
        add_folder(
            connection,
            &CreateFolderInput {
                collection_id: link.collection_id.clone(),
                parent_id: None,
                name: "Operations".into(),
                position: 0,
            },
        )
    })
    .unwrap();
    let request = add(
        &mut connection,
        &link.collection_id,
        "Health",
        Some(folder.clone()),
    );
    let path = root.0.join(".conductor/requests/operations.json");
    fs::write(
        &path,
        format!(r#"{{"folderId":"{}","requests":{{"health":{{"name":"Health","method":"GET","url":"/"}}}}}}"#, remote_id(&folder)),
    )
    .unwrap();

    let refreshed = refresh_all(&mut connection).unwrap();
    assert!(refreshed.changed_requests.is_empty());
    assert_eq!(
        cache::revision(&connection, &request.id).unwrap(),
        request.repository_revision
    );
    let mut other_connection = test_connection();
    let other = connect(&mut other_connection, &root.0, false, None).unwrap();
    assert!(other.collections[0]
        .repository
        .as_ref()
        .unwrap()
        .issue
        .as_ref()
        .unwrap()
        .contains("health has no usable ID"));

    let result = mutate(&mut other_connection, &other.collection_id, |connection| {
        add_request(
            connection,
            &CreateRequestInput {
                collection_id: other.collection_id.clone(),
                name: "Other".into(),
                parent_id: Some(folder_id(&other.collection_id, remote_id(&folder))),
                position: 99,
            },
        )
    });
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("health has no usable ID"));
    assert!(!root
        .0
        .join(".conductor/requests/operations-2.json")
        .exists());
}

#[test]
fn review_regression_publishing_keeps_secret_named_defaults_out_of_the_shared_manifest() {
    use crate::commands::models::VariableTarget;

    let root = Scratch::new();
    let mut connection = test_connection();
    let source = fixtures::collection(&connection);
    let target = VariableTarget::Collection {
        collection_id: source.clone(),
    };
    let keys = [
        "SECRET_KEY",
        "AWS_SECRET_ACCESS_KEY",
        "accessKey",
        "apiKeyProd",
        "jwt",
        "passwd",
    ];
    for key in keys {
        fixtures::variable(&connection, &target, key, "private-default");
    }
    fixtures::variable(&connection, &target, "host", "example.test");
    let mut preview = publish_preview(&connection, &source).unwrap();
    preview[0].shared_keys.insert("host".into());
    connect(&mut connection, &root.0, true, Some((&source, &preview))).unwrap();

    let manifest = format::parse_variables(
        &fs::read(root.0.join(".conductor").join(values::COLLECTION)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        manifest.secrets,
        keys.into_iter().map(str::to_owned).collect()
    );
    assert_eq!(
        manifest.values,
        BTreeMap::from([("host".into(), "example.test".into())])
    );
}

#[test]
fn review_regression_publish_preview_keeps_user_selected_keys_private() {
    use crate::commands::models::VariableTarget;

    let root = Scratch::new();
    let mut connection = test_connection();
    let source = fixtures::collection(&connection);
    let target = VariableTarget::Collection {
        collection_id: source.clone(),
    };
    let env_id = fixtures::environment(&connection, &source);
    let environment = VariableTarget::Environment {
        environment_id: env_id.clone(),
    };
    fixtures::variable(&connection, &target, "host", "private-host");
    fixtures::variable(&connection, &target, "apiKeyProd", "private-key");
    fixtures::variable(&connection, &environment, "host", "shared-env-host");

    let mut preview = publish_preview(&connection, &source).unwrap();
    assert_eq!(preview[0].environment_id, None);
    assert!(!preview[0].shared_keys.contains("host"));
    assert!(preview[0].credential_keys.contains("apiKeyProd"));
    assert_eq!(preview[1].environment_id.as_deref(), Some(env_id.as_str()));
    preview[1].private_environment = false;
    preview[1].shared_keys.insert("host".into());
    assert!(!root.0.join(".conductor").exists());

    connect(&mut connection, &root.0, true, Some((&source, &preview))).unwrap();
    let manifest = format::parse_variables(
        &fs::read(
            root.0
                .join(".conductor/variables/collection/collection.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(manifest.values.is_empty());
    assert_eq!(
        manifest.secrets,
        std::collections::BTreeSet::from(["host".into(), "apiKeyProd".into()])
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(
                root.0
                    .join(".conductor/variables/collection/collection.local.json")
            )
            .unwrap()
        )
        .unwrap()["host"],
        "private-host",
    );
}

#[test]
fn review_regression_a_stale_publish_preview_requires_review_before_writing() {
    use crate::commands::models::VariableTarget;

    let root = Scratch::new();
    let mut connection = test_connection();
    let source = fixtures::collection(&connection);
    let preview = publish_preview(&connection, &source).unwrap();
    fixtures::variable(
        &connection,
        &VariableTarget::Collection {
            collection_id: source.clone(),
        },
        "host",
        "new-default",
    );

    let error = connect(&mut connection, &root.0, true, Some((&source, &preview))).unwrap_err();
    assert!(error.to_string().contains("Review them again"));
    assert!(fs::read_dir(&root.0).unwrap().next().is_none());
}

#[test]
fn publishing_shares_public_values_and_keeps_private_values_in_local_json() {
    let root = Scratch::new();
    git_init(&root.0);
    let mut connection = test_connection();
    let source = fixtures::collection(&connection);
    let environment = fixtures::environment(&connection, &source);
    connection.execute(
        "INSERT INTO variables (scope,environment_id,key,current_value,sensitive,created_at,updated_at)
         VALUES ('environment',?,'token','private-token',1,'',''), ('environment',?,'host','current-host',0,'','')",
        [&environment, &environment],
    ).unwrap();
    let mut preview = publish_preview(&connection, &source).unwrap();
    preview[1].private_environment = false;
    preview[1].shared_keys.insert("host".into());
    let link = connect(&mut connection, &root.0, true, Some((&source, &preview))).unwrap();
    let path = format::list(&root.0, "variables/environments")
        .unwrap()
        .into_iter()
        .find(|path| !format::private_filename(path))
        .unwrap();
    let shared = format::parse_variables(&format::read(&root.0, &path).unwrap().unwrap()).unwrap();
    assert_eq!(
        shared.values.get("host").map(String::as_str),
        Some("current-host")
    );
    assert!(shared.secrets.contains("token"));
    assert!(!shared.values.contains_key("token"));
    let private = fs::read_to_string(
        root.0
            .join(".conductor/variables/environments/environment.local.json"),
    )
    .unwrap();
    assert!(private.contains("private-token"));
    let local: serde_json::Value = serde_json::from_str(&private).unwrap();

    assert_eq!(local["token"], "private-token");
    assert!(!private.contains("current-host"));
    let values: String = connection
        .query_row(
            "SELECT group_concat(value, ',') FROM repository_variables WHERE collection_id = ?",
            [&link.collection_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(values.contains("private-token"));
    assert!(values.contains("current-host"));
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

#[test]
fn review_regression_rejects_private_writes_to_a_tracked_file_in_a_nested_checkout() {
    let root = Scratch::new();
    let mut connection = test_connection();
    connect(&mut connection, &root.0, true, None).unwrap();
    let directory = root.0.join(".conductor");
    git_init(&directory);
    let placeholder = b"{}";
    let path = directory.join(values::LOCAL);
    fs::write(&path, placeholder).unwrap();
    assert!(std::process::Command::new("git")
        .args(["add", "-f", "--", values::LOCAL])
        .current_dir(&directory)
        .status()
        .unwrap()
        .success());

    let selected = canonical_root(directory.to_str().unwrap()).unwrap();
    let local = values::LocalValues::fixture(QA_PRIVATE_BYTES);
    let error = values::write_local(&selected, &local).unwrap_err();
    assert!(error
        .to_string()
        .contains(".conductor is itself a Git checkout"));
    assert_eq!(fs::read(path).unwrap(), placeholder);
}

#[test]
fn review_regression_git_hides_shared_write_and_publish_staging_leftovers() {
    let root = Scratch::new();
    git_init(&root.0);
    connect(&mut test_connection(), &root.0, true, None).unwrap();
    let group = root.0.join(".conductor/requests/nested");
    fs::create_dir_all(&group).unwrap();
    fs::write(
        group.join(format!(".conductor-{}.tmp", Uuid::new_v4())),
        b"{}",
    )
    .unwrap();
    fs::write(
        group.join(format!(
            ".group.json.conductor-deleted-{}.tmp",
            Uuid::new_v4()
        )),
        b"{}",
    )
    .unwrap();
    let staging = Publish::new(&root.0).unwrap();
    fs::write(staging.path.join(".conductor/collection.json"), b"{}").unwrap();

    clean_staging(&root.0).unwrap();
    assert!(staging.path.join(".conductor/collection.json").is_file());
    let visible = unignored_files(&root.0);
    assert!(!visible.contains(".conductor-"), "{visible}");
}

const QA_INTERRUPTED_LOCAL: &str =
    ".conductor/.local.json-2cace730-9dac-4381-b33d-2da1c4215d8e.tmp";
const QA_PRIVATE_BYTES: &[u8] = br#"{"token":"qa-private-atomic-write-token"}"#;

#[test]
fn qa_interrupted_initial_private_write_is_ignored_while_rules_are_present() {
    let root = Scratch::new();
    git_init(&root.0);
    let mut connection = test_connection();
    connect(&mut connection, &root.0, true, None).unwrap();
    // Exiting after writing and syncing the first temporary file can leave it
    // on disk before the local.json name is installed.
    fs::write(root.0.join(QA_INTERRUPTED_LOCAL), QA_PRIVATE_BYTES).unwrap();
    assert!(!root
        .0
        .join(".conductor/variables/collection/collection.local.json")
        .exists());
    assert!(!unignored_files(&root.0).contains(QA_INTERRUPTED_LOCAL));
}

#[test]
fn qa_private_write_rejects_ignore_rules_that_reinclude_temporary_files() {
    let root = Scratch::new();
    git_init(&root.0);
    let mut connection = test_connection();
    connect(&mut connection, &root.0, true, None).unwrap();
    fs::write(
        root.0.join(".conductor/.gitignore"),
        b"*.local.json\n.local.json-*.tmp\n!.local.json-*.tmp\n",
    )
    .unwrap();
    let local = values::LocalValues::fixture(QA_PRIVATE_BYTES);
    let error = values::write_local(&root.0, &local).unwrap_err();
    assert!(error.to_string().contains("ignored by Git and untracked"));
    assert!(!root
        .0
        .join(".conductor/variables/collection/collection.local.json")
        .exists());
    assert!(!unignored_files(&root.0).contains(".local.json-"));
}

#[test]
fn qa_request_save_rename_move_and_refresh_keep_the_private_token_local() {
    let root = Scratch::new();
    git_init(&root.0);
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let collection = &link.collection_id;
    let folder = add_users_folder(&mut connection, collection);
    let mut request = add(&mut connection, collection, "Fetch", None);
    let local = values::LocalValues::fixture(QA_PRIVATE_BYTES);
    values::write_local(&root.0, &local).unwrap();
    let private_path = root
        .0
        .join(".conductor/variables/collection/collection.local.json");
    let original = fs::read(&private_path).unwrap();
    let assert_private = || {
        assert_eq!(fs::read(&private_path).unwrap(), original);
        for relative in unignored_files(&root.0).lines() {
            assert!(
                !fs::read_to_string(root.0.join(relative))
                    .unwrap()
                    .contains("qa-private-atomic-write-token"),
                "{relative} contains the token from local.json"
            );
        }
    };

    request.auth = Some(
        serde_json::from_value(serde_json::json!({"authType":"bearer","token":"{{token}}"}))
            .unwrap(),
    );
    let SaveRequestResult::Saved { revision, .. } =
        store_request(&mut connection, request.clone()).unwrap()
    else {
        panic!("saving an auth reference must succeed");
    };
    assert_private();

    request.repository_revision = revision;
    request.name = "Fetch renamed".into();
    assert!(matches!(
        store_request(&mut connection, request.clone()).unwrap(),
        SaveRequestResult::Saved { .. }
    ));
    assert_private();

    mutate(&mut connection, collection, |connection| {
        reparent_node(
            connection,
            &MoveNodeInput {
                node_id: request.id,
                parent_id: Some(folder),
                position: 0,
            },
        )
    })
    .unwrap();
    assert_private();
    assert!(
        fs::read_to_string(root.0.join(".conductor/requests/users.json"))
            .unwrap()
            .contains("{{token}}")
    );
    refresh_all(&mut connection).unwrap();
    assert_private();
}

#[cfg(unix)]
#[test]
fn qa_private_write_rejects_local_json_symlink_without_touching_its_target() {
    let root = Scratch::new();
    git_init(&root.0);
    let mut connection = test_connection();
    connect(&mut connection, &root.0, true, None).unwrap();
    let target = root.0.join("shared.json");
    fs::write(&target, b"{}").unwrap();
    let link = root
        .0
        .join(".conductor/variables/collection/collection.local.json");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let local = values::LocalValues::fixture(QA_PRIVATE_BYTES);
    let error = values::write_local(&root.0, &local).unwrap_err();
    assert!(error.to_string().contains("must be a regular file"));
    assert_eq!(fs::read_link(link).unwrap(), target);
    assert_eq!(fs::read(target).unwrap(), b"{}");
}

#[test]
fn qa_private_write_without_git_uses_safe_rules_or_refuses() {
    const CHILD: &str = "CONDUCTOR_QA_WITHOUT_GIT";
    if std::env::var_os(CHILD).is_some() {
        let root = Scratch::new();
        let mut connection = test_connection();
        connect(&mut connection, &root.0, true, None).unwrap();
        let local = values::LocalValues::fixture(QA_PRIVATE_BYTES);
        values::write_local(&root.0, &local).unwrap();
        let path = root
            .0
            .join(".conductor/variables/collection/collection.local.json");
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("qa-private-atomic-write-token"));
        fs::remove_file(&path).unwrap();
        fs::create_dir(root.0.join(".git")).unwrap();
        let error = values::write_local(&root.0, &local).unwrap_err();
        assert!(error.to_string().contains("ignored by Git and untracked"));
        assert!(!path.exists());
        return;
    }

    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("qa_private_write_without_git_uses_safe_rules_or_refuses")
        .env(CHILD, "1")
        .env("PATH", "")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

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

#[test]
fn refresh_and_relink_keep_the_destination_after_an_interrupted_move() {
    let scratch = Scratch::new();
    let root = scratch.0.join("before");
    fs::create_dir(&root).unwrap();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root, true, None).unwrap();
    let folder = add_users_folder(&mut connection, &link.collection_id);
    let request = add(&mut connection, &link.collection_id, "List users", None);
    duplicate_into_folder(&root, &request.id, &folder, 1);

    let renamed = scratch.0.join("renamed");
    fs::rename(&root, &renamed).unwrap();
    let collections = relocate(&mut connection, &link.collection_id, &renamed)
        .unwrap()
        .collections
        .unwrap();
    refresh_all(&mut connection).unwrap();
    let issue = collections[0]
        .repository
        .as_ref()
        .unwrap()
        .issue
        .as_ref()
        .unwrap();
    assert!(issue.contains("Duplicate request ID (using requests/users.json)"));
    assert_eq!(
        cache::revision(&connection, &request.id).unwrap(),
        request.repository_revision
    );
    let reopened = connect(&mut test_connection(), &renamed, false, None).unwrap();
    let [node] = reopened.tree.as_slice() else {
        panic!("one root folder expected");
    };
    let CollectionNodeKind::Folder { children } = &node.kind else {
        panic!("Users folder expected");
    };
    assert_eq!(children[0].name, "List users");
    let source = fs::read_to_string(renamed.join(".conductor/requests/root.json")).unwrap();
    assert!(
        source.contains("list-users"),
        "refresh must preserve external bytes"
    );
}

#[test]
fn saving_reports_a_duplicate_added_to_another_group() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let folder = add_users_folder(&mut connection, &link.collection_id);
    let mut request = add(&mut connection, &link.collection_id, "List users", None);
    duplicate_into_folder(&root.0, &request.id, &folder, 0);
    request.url = "/draft-change".into();
    let outcome = store_request(&mut connection, request.clone()).unwrap();
    assert!(matches!(outcome, SaveRequestResult::Conflict { .. }));

    let path = root.0.join(".conductor/requests/users.json");
    let mut group: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    group["requests"]["list-users"]["url"] = serde_json::Value::Bool(false);
    fs::write(path, serde_json::to_vec_pretty(&group).unwrap()).unwrap();
    let outcome = store_request(&mut connection, request).unwrap();
    assert!(matches!(outcome, SaveRequestResult::Conflict { .. }));
}

#[test]
fn publishing_cleans_up_abandoned_staging() {
    let root = Scratch::new();
    let staging = Publish::new(&root.0).unwrap();
    let abandoned = staging.path.clone();
    fs::write(abandoned.join(".conductor/collection.json"), b"{}").unwrap();
    let mut staging = staging;
    drop(staging.marker.take());
    std::mem::forget(staging);
    connect(&mut test_connection(), &root.0, true, None).unwrap();
    assert!(!abandoned.exists());
}

#[test]
fn a_badly_named_group_is_reported_without_blocking_valid_edits() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let mut request = add(&mut connection, &link.collection_id, "Ping", None);
    fs::write(root.0.join(".conductor/requests/Billing API.json"), b"{}").unwrap();
    request.url = "/still-saves".into();
    let SaveRequestResult::Saved {
        refresh: Some(refresh),
        ..
    } = store_request(&mut connection, request).unwrap()
    else {
        panic!("valid group should remain editable");
    };
    assert!(refresh.collections.as_ref().unwrap()[0]
        .repository
        .as_ref()
        .unwrap()
        .issue
        .as_ref()
        .unwrap()
        .contains("requests/Billing API.json"));
}

#[test]
fn placeholder_names_rekey_on_first_rename_and_moves_suffix_collisions() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let id = &link.collection_id;
    let folder = mutate(&mut connection, id, |connection| {
        add_folder(
            connection,
            &CreateFolderInput {
                collection_id: id.clone(),
                name: "New folder".into(),
                parent_id: None,
                position: 0,
            },
        )
    })
    .unwrap();
    add(&mut connection, id, "Ping", Some(folder.clone()));
    rename(&mut connection, id, Some(&folder), "Health", |connection| {
        connection.execute(
            "UPDATE collection_nodes SET name = 'Health' WHERE id = ?",
            [&folder],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(!root
        .0
        .join(format!(
            ".conductor/requests/new-folder-{}.json",
            remote_id(&folder)
        ))
        .exists());
    let mut request = add(&mut connection, id, "New request", None);
    request.name = "Ping".into();
    assert!(matches!(
        store_request(&mut connection, request.clone()).unwrap(),
        SaveRequestResult::Saved { .. }
    ));
    let root_group = fs::read(root.0.join(".conductor/requests/root.json")).unwrap();
    assert_eq!(
        group::key_for(&root_group, remote_id(&request.id))
            .unwrap()
            .as_deref(),
        Some("ping")
    );
    mutate(&mut connection, id, |connection| {
        reparent_node(
            connection,
            &MoveNodeInput {
                node_id: request.id.clone(),
                parent_id: Some(folder),
                position: 99,
            },
        )
    })
    .unwrap();
    let group = fs::read(root.0.join(".conductor/requests/health.json")).unwrap();
    assert_eq!(
        group::key_for(&group, remote_id(&request.id))
            .unwrap()
            .as_deref(),
        Some("ping-2")
    );
}

#[test]
fn adding_to_a_folder_keeps_a_group_created_on_disk_since_the_last_refresh() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let folder = add_users_folder(&mut connection, &link.collection_id);
    let remote_folder = remote_id(&folder);
    let requests = root.0.join(".conductor/requests");
    fs::remove_file(requests.join("users.json")).unwrap();
    refresh_all(&mut connection).unwrap();

    let external = Uuid::new_v4();
    fs::write(
        requests.join("previous-name.json"),
        format!(
            r#"{{"folderId":"{remote_folder}","requests":{{"external":{{"id":"{external}","name":"External","method":"GET","url":"/external"}}}}}}"#
        ),
    )
    .unwrap();
    let created = mutate(&mut connection, &link.collection_id, |connection| {
        add_request(
            connection,
            &CreateRequestInput {
                collection_id: link.collection_id.clone(),
                name: "Local".into(),
                parent_id: Some(folder),
                position: 0,
            },
        )
    });

    let reopened = connect(&mut test_connection(), &root.0, false, None).unwrap();
    let CollectionNodeKind::Folder { children } = &reopened.tree[0].kind else {
        panic!("the Users folder must remain visible");
    };
    assert_eq!(
        children.len(),
        if created.is_ok() { 2 } else { 1 },
        "an independent cache must see the external request and any successfully added request"
    );
    assert!(children.iter().any(|node| node.name == "External"));
}

#[test]
fn a_failed_request_cache_write_leaves_the_repository_at_its_previous_version() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let mut request = add(&mut connection, &link.collection_id, "List users", None);
    let original_url = request.url.clone();
    connection
        .execute_batch(
            "CREATE TEMP TRIGGER reject_group_write BEFORE INSERT ON repository_request_groups
             BEGIN SELECT RAISE(ABORT, 'simulated cache write failure'); END;",
        )
        .unwrap();

    request.url = "/new-users-with-different-length".into();
    let request_id = request.id.clone();
    let error = store_request(&mut connection, request).err().unwrap();
    assert!(error.to_string().contains("simulated cache write failure"));
    connection
        .execute_batch("DROP TRIGGER reject_group_write")
        .unwrap();
    refresh_all(&mut connection).unwrap();
    let cached_url: String = connection
        .query_row(
            "SELECT url FROM requests WHERE id = ?",
            [request_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        cached_url, original_url,
        "a failed save must stay unapplied after refresh"
    );
}

#[test]
fn publishing_can_be_retried_when_the_initial_database_write_fails() {
    let root = Scratch::new();
    let mut connection = test_connection();
    git_init(&root.0);
    let source = fixtures::collection(&connection);
    connection
        .execute(
            "UPDATE collections SET auth_json=? WHERE id=?",
            params![r#"{"authType":"bearer","token":"inline-retry"}"#, source],
        )
        .unwrap();
    connection.execute(
        "INSERT INTO variables (scope,collection_id,key,current_value,sensitive,created_at,updated_at)
         VALUES ('collection',?1,'token','retry-secret',1,'',''),
                ('collection',?1,'host','public-default',0,'','')", [&source],
    ).unwrap();
    connection
        .execute_batch(
            "CREATE TEMP TRIGGER reject_link_write BEFORE INSERT ON repository_links
             BEGIN SELECT RAISE(ABORT, 'simulated link write failure'); END;",
        )
        .unwrap();

    let mut preview = publish_preview(&connection, &source).unwrap();
    preview[0].shared_keys.insert("host".into());
    let error = connect(&mut connection, &root.0, true, Some((&source, &preview)))
        .err()
        .unwrap();
    assert!(error.to_string().contains("simulated link write failure"));
    assert!(repository_exists(&root.0).unwrap());
    fs::remove_file(
        root.0
            .join(".conductor/variables/collection/collection.local.json"),
    )
    .unwrap();
    connection
        .execute_batch("DROP TRIGGER reject_link_write")
        .unwrap();
    connection
        .execute(
            "UPDATE variables SET current_value='changed' WHERE key='host'",
            [],
        )
        .unwrap();
    let stale = connect(&mut connection, &root.0, true, Some((&source, &preview)));
    assert!(stale.is_err(), "a retry must check the original review");
    connection
        .execute(
            "UPDATE variables SET current_value='public-default' WHERE key='host'",
            [],
        )
        .unwrap();
    assert!(preview[0].shared_keys.remove("host"));
    let Err(error) = connect(&mut connection, &root.0, true, Some((&source, &preview))) else {
        panic!("the installed key is still shared");
    };
    assert!(error.to_string().contains("already published"));
    assert!(!root
        .0
        .join(".conductor/variables/collection/collection.local.json")
        .exists());

    let retry = connect(&mut connection, &root.0, false, None);
    assert!(retry.is_ok(), "retry failed: {:?}", retry.err());
    let local = fs::read_to_string(
        root.0
            .join(".conductor/variables/collection/collection.local.json"),
    )
    .unwrap();
    assert!(local.contains("retry-secret"));
    assert!(local.contains("inline-retry"));
}

#[test]
fn refresh_keeps_last_good_requests_when_their_group_is_renamed_and_invalid() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let folder = add_users_folder(&mut connection, &link.collection_id);
    let request = add(
        &mut connection,
        &link.collection_id,
        "List users",
        Some(folder),
    );
    let groups = root.0.join(".conductor/requests");
    let renamed = groups.join("renamed.json");
    fs::rename(groups.join("users.json"), &renamed).unwrap();
    fs::write(renamed, b"{").unwrap();

    refresh_all(&mut connection).unwrap();
    assert_eq!(
        cache::revision(&connection, &request.id).unwrap(),
        request.repository_revision,
        "an unreadable renamed group must retain its last good requests"
    );
}

#[test]
fn a_placement_only_disk_change_allows_save_and_delivers_the_refresh() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let mut first = add(&mut connection, &link.collection_id, "First", None);
    let second = add(&mut connection, &link.collection_id, "Second", None);
    let path = root.0.join(".conductor/requests/root.json");
    let mut group: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    group["requests"]["first"]["position"] = serde_json::json!(9999);
    group["requests"]["second"]["position"] = serde_json::json!(1);
    fs::write(&path, serde_json::to_vec_pretty(&group).unwrap()).unwrap();

    first.url = "/saved-after-reorder".into();
    let SaveRequestResult::Saved {
        refresh: Some(refresh),
        ..
    } = store_request(&mut connection, first).unwrap()
    else {
        panic!("a matching revision must save and carry the placement refresh");
    };
    assert_eq!(
        refresh.changed_collection_ids,
        std::slice::from_ref(&link.collection_id)
    );
    assert!(refresh.changed_environment_ids.is_empty());
    assert!(refresh.changed_variable_collection_ids.is_empty());
    let tree = read_tree(&connection, &link.collection_id).unwrap();
    assert_eq!(tree[0].id, second.id);
    let saved = fs::read_to_string(path).unwrap();
    assert!(saved.contains("/saved-after-reorder"));
}

#[test]
fn unchanged_refresh_reads_no_repository_file_contents() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let assert_no_reads = |connection: &mut Connection| {
        format::FILE_READS.with(|reads| reads.set(0));
        assert!(refresh_all(connection)
            .unwrap()
            .changed_collection_ids
            .is_empty());
        format::FILE_READS.with(|reads| assert_eq!(reads.get(), 0));
    };
    assert_no_reads(&mut connection);
    let mut request = add(&mut connection, &link.collection_id, "Ping", None);
    request.url = "/changed".into();
    assert!(matches!(
        store_request(&mut connection, request).unwrap(),
        SaveRequestResult::Saved { .. }
    ));
    assert_no_reads(&mut connection);
}

#[test]
fn removing_a_link_leaves_repository_and_local_file_intact() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let data = root.0.join(".conductor");
    assert_eq!(canonical_root(data.to_str().unwrap()).unwrap(), root.0);
    let local = br#"{"token":"fixture"}"#;
    fs::write(data.join(values::LOCAL), local).unwrap();

    super::super::remove_collection(&connection, &link.collection_id).unwrap();
    assert!(!linked(&connection, &link.collection_id).unwrap());
    assert_eq!(fs::read(data.join(values::LOCAL)).unwrap(), local);
    assert!(data.join("collection.json").is_file());
    assert!(!data.join(".conductor").exists());
}

#[test]
fn creating_at_a_previously_linked_root_requires_recovery() {
    let root = Scratch::new();
    let mut connection = test_connection();
    connect(&mut connection, &root.0, true, None).unwrap();
    fs::remove_dir_all(root.0.join(".conductor")).unwrap();
    let error = connect(&mut connection, &root.0, true, None).err().unwrap();
    assert!(error
        .to_string()
        .contains("Restore its .conductor directory or relink"));
}

#[test]
fn process_locks_only_contend_for_the_same_repository() {
    let root = Scratch::new();
    let mut locks = Vec::new();
    for index in 0..65 {
        let path = root.0.join(index.to_string());
        fs::create_dir(&path).unwrap();
        locks.push(lock_process_root(&path).unwrap());
    }
    let first = root.0.join("0");
    assert!(lock_process_root(&first).is_err());
    drop(locks);
    assert!(lock_process_root(&first).is_ok());
}

#[cfg(unix)]
#[test]
fn repository_lock_coordinates_processes_without_worktree_files() {
    const CHILD_ROOT: &str = "CONDUCTOR_TEST_ROOT_LOCK";
    if let Some(root) = std::env::var_os(CHILD_ROOT) {
        let _lock = lock_root(Path::new(&root)).unwrap();
        std::process::exit(0);
    }

    let root = Scratch::new();
    let run_child = || {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "commands::collections::repository::tests::repository_lock_coordinates_processes_without_worktree_files",
            ])
            .env(CHILD_ROOT, &root.0)
            .output()
            .unwrap()
    };
    let lock = lock_root(&root.0).unwrap();
    let blocked = run_child();
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stdout).contains("Another Conductor window"));
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 0);
    drop(lock);
    assert!(run_child().status.success());
    assert!(lock_root(&root.0).is_ok());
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

#[test]
fn renaming_a_linked_environment_moves_the_pair_without_overwriting_existing_files() {
    use crate::commands::{
        models::PrivateEnvironmentAction as Action, variables::read_environments,
    };
    let root = Scratch::new();
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let id = add_environment(&mut db, &cid, "Team Dev");
    let dir = root.0.join(".conductor/variables/environments");
    let shared = br#"{"host":"team", "token":null}"#;
    let local = br#"{"token":"private"}"#;
    fs::write(dir.join("team-dev.json"), shared).unwrap();
    fs::write(dir.join("team-dev.local.json"), local).unwrap();
    fs::write(dir.join("prod.local.json"), b"{}").unwrap();
    refresh_all(&mut db).unwrap();
    let rename = |name: &str| Action::Rename {
        environment_id: id.clone(),
        name: name.into(),
    };
    assert!(values::private::apply(&mut db, rename("prod")).is_err());
    assert_eq!(fs::read(dir.join("prod.local.json")).unwrap(), b"{}");
    let renamed = values::private::apply(&mut db, rename("QA West")).unwrap();
    assert!(!dir.join("team-dev.json").exists());
    assert!(!dir.join("team-dev.local.json").exists());
    assert_eq!(fs::read(dir.join("qa-west.json")).unwrap(), shared);
    assert_eq!(fs::read(dir.join("qa-west.local.json")).unwrap(), local);
    assert_eq!(private_token(&db, &renamed).as_deref(), Some("private"));
    assert!(read_environments(&db)
        .unwrap()
        .iter()
        .any(|env| env.name == "qa-west" && env.id == renamed));
}

#[test]
fn externally_renamed_environment_leaves_unpaired_local_values_private() {
    use crate::commands::{models::VariableTarget, variables::read_environments};
    let root = Scratch::new();
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let id = add_environment(&mut db, &cid, "dev");
    let dir = root.0.join(".conductor/variables/environments");
    let local = dir.join("dev.local.json");
    let original = br#"{"token":"private"}"#;
    fs::write(&local, original).unwrap();
    refresh_all(&mut db).unwrap();
    let target = values::target(
        &db,
        &VariableTarget::Environment {
            environment_id: id.clone(),
        },
    )
    .unwrap()
    .unwrap();
    fs::rename(dir.join("dev.json"), dir.join("qa.json")).unwrap();
    let error = values::set_script_values(&db, &[(target, "token", "stale-write")]).unwrap_err();
    assert!(error.to_string().contains("Refresh the repository"));
    assert_eq!(fs::read(&local).unwrap(), original);
    refresh_all(&mut db).unwrap();
    let envs = read_environments(&db).unwrap();
    assert_eq!(envs.len(), 2);
    assert_eq!(private_token(&db, &id), None);
    let private = envs.iter().find(|e| e.name == "dev").unwrap();
    assert_eq!(private_token(&db, &private.id).as_deref(), Some("private"));
    let qa = envs.iter().find(|e| e.name == "qa").unwrap();
    assert_ne!(qa.id, id);
    assert_eq!(private_token(&db, &qa.id), None);
    fs::rename(local, dir.join("qa.local.json")).unwrap();
    refresh_all(&mut db).unwrap();
    assert_eq!(private_token(&db, &qa.id).as_deref(), Some("private"));
}

#[test]
fn new_environment_names_come_from_the_allocated_filename() {
    use crate::commands::variables::read_environments;
    let root = Scratch::new();
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    add_environment(&mut db, &cid, "Team Dev");
    add_environment(&mut db, &cid, "Team-Dev");
    let dir = root.0.join(".conductor/variables/environments");
    for name in ["team-dev", "team-dev-2"] {
        let bytes = fs::read(dir.join(format!("{name}.json"))).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            serde_json::json!({})
        );
        assert!(read_environments(&db)
            .unwrap()
            .iter()
            .any(|env| env.name == name));
    }
}

#[test]
fn local_stems_keep_other_files_byte_stable_during_variable_edits() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let id = add_environment(&mut connection, &link.collection_id, "Development");
    let local_path = root
        .0
        .join(".conductor/variables/environments/development.local.json");
    let other = root
        .0
        .join(".conductor/variables/environments/retired.local.json");
    let untouched = r#""ne\u0069ghbor" : { "sensitive": true, "value" : "fixture-neighbor" }"#;
    fs::write(&other, br#"{"token":"fixture-orphan"}"#).unwrap();
    fs::write(
        root.0.join(".conductor").join(values::LOCAL),
        br#"{"token":"fixture-collection"}"#,
    )
    .unwrap();
    fs::write(&local_path, format!(r#"{{{untouched},"token":"old"}}"#)).unwrap();
    refresh_all(&mut connection).unwrap();
    let mut reopened = test_connection();
    let reopened_link = connect(&mut reopened, &root.0, false, None).unwrap();
    assert!(reopened_link.collections[0]
        .repository
        .as_ref()
        .unwrap()
        .issue
        .is_none());
    let target = values::target(
        &connection,
        &crate::commands::models::VariableTarget::Environment {
            environment_id: id.clone(),
        },
    )
    .unwrap()
    .unwrap();
    values::set_script_values(&connection, &[(target, "token", "edited")]).unwrap();
    format::FILE_READS.set(0);
    let delta = refresh_all(&mut connection).unwrap();
    assert_eq!(format::FILE_READS.get(), 0);
    assert_eq!(
        delta.changed_variable_collection_ids,
        std::slice::from_ref(&link.collection_id)
    );
    assert_eq!(private_token(&connection, &id).as_deref(), Some("edited"));
    assert_eq!(
        private_token(&connection, &link.collection_id).as_deref(),
        Some("fixture-collection")
    );
    assert_eq!(
        private_token(&reopened, &reopened_link.collection_id).as_deref(),
        Some("fixture-collection")
    );
    let after = fs::read_to_string(local_path).unwrap();
    assert!(after.contains(untouched));
    assert_eq!(fs::read(&other).unwrap(), br#"{"token":"fixture-orphan"}"#);
}

#[test]
fn local_stems_disambiguate_colliding_names_and_reserve_private_files() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let local_path = root
        .0
        .join(".conductor/variables/environments/team-dev.local.json");
    fs::write(&local_path, br#"{"token":"fixture-orphan"}"#).unwrap();
    let first = add_environment(&mut connection, &link.collection_id, "Team Dev");
    let second = add_environment(&mut connection, &link.collection_id, "Team-Dev");
    let paths: Vec<_> = format::list(&root.0, "variables/environments")
        .unwrap()
        .into_iter()
        .filter(|p| !format::private_filename(p))
        .collect();
    assert_eq!(
        paths,
        [
            "variables/environments/team-dev-2.json",
            "variables/environments/team-dev-3.json"
        ]
    );
    fs::write(
        local_path.with_file_name("team-dev-2.local.json"),
        br#"{"token":"first"}"#,
    )
    .unwrap();
    fs::write(
        local_path.with_file_name("team-dev-3.local.json"),
        br#"{"token":"second"}"#,
    )
    .unwrap();
    refresh_all(&mut connection).unwrap();
    assert_eq!(private_token(&connection, &first).as_deref(), Some("first"));
    assert_eq!(
        private_token(&connection, &second).as_deref(),
        Some("second")
    );
}

#[test]
fn local_stems_reject_duplicate_json_keys_without_rewriting_the_file() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    add_environment(&mut connection, &link.collection_id, "Development");
    let local_path = root
        .0
        .join(".conductor/variables/collection/collection.local.json");
    let duplicate = br#"{"token":"first","tok\u0065n":"second"}"#;
    fs::write(&local_path, duplicate).unwrap();
    let refresh = refresh_all(&mut connection).unwrap();
    let issue = refresh.collections.as_ref().unwrap()[0]
        .repository
        .as_ref()
        .unwrap()
        .issue
        .as_deref()
        .unwrap();
    assert!(issue.contains("invalid local values"));
    assert!(!issue.contains("first") && !issue.contains("second"));
    assert_eq!(fs::read(local_path).unwrap(), duplicate);
}

#[cfg(unix)]
#[test]
fn a_single_file_save_reports_directory_sync_failure_before_committing_the_cache() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let linked = connect(&mut connection, &root.0, true, None).unwrap();
    let mut request = add(&mut connection, &linked.collection_id, "Ping", None);
    request.url = "/not-yet-durable".into();

    format::FAIL_DIRECTORY_SYNC.set(true);
    let saved = store_request(&mut connection, request.clone());
    let sync_was_attempted = !format::FAIL_DIRECTORY_SYNC.replace(false);

    assert!(sync_was_attempted);
    let Err(error) = saved else {
        panic!("save must report directory sync failure");
    };
    assert!(error
        .to_string()
        .contains("simulated directory sync failure"));
    assert_eq!(
        cache::revision(&connection, &request.id).unwrap(),
        request.repository_revision
    );
}

#[cfg(unix)]
#[test]
fn a_malformed_filename_can_report_an_issue_without_faking_a_duplicate_request() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let linked = connect(&mut connection, &root.0, true, None).unwrap();
    let mut request = add(&mut connection, &linked.collection_id, "Ping", None);
    let misleading = format!(
        "fake [{}]: Duplicate request ID.json",
        remote_id(&request.id)
    );
    fs::write(root.0.join(".conductor/requests").join(&misleading), b"{}").unwrap();

    let refresh = refresh_all(&mut connection).unwrap();
    assert!(refresh.collections.unwrap()[0]
        .repository
        .as_ref()
        .unwrap()
        .issue
        .as_ref()
        .unwrap()
        .contains(&misleading));
    request.url = "/still-editable".into();
    assert!(matches!(
        store_request(&mut connection, request).unwrap(),
        SaveRequestResult::Saved { .. }
    ));
}

#[test]
fn refresh_sends_tab_labels_and_only_replaces_changed_collection_summaries() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let linked = connect(&mut connection, &root.0, true, None).unwrap();
    let request = add(&mut connection, &linked.collection_id, "Ping", None);
    let data = root.0.join(".conductor");
    let group_path = data.join("requests/root.json");
    let mut group: serde_json::Value =
        serde_json::from_slice(&fs::read(&group_path).unwrap()).unwrap();
    group["requests"]["ping"]["name"] = serde_json::json!("Write health");
    group["requests"]["ping"]["method"] = serde_json::json!("POST");
    fs::write(group_path, serde_json::to_vec(&group).unwrap()).unwrap();

    let refresh = refresh_all(&mut connection).unwrap();
    assert!(refresh.collections.is_none());
    let [change] = refresh.changed_requests.as_slice() else {
        panic!("refresh must report the edited request");
    };
    assert_eq!(change.request_id, request.id);
    assert_eq!(change.name.as_deref(), Some("Write health"));
    assert_eq!(change.method.as_deref(), Some("POST"));

    let path = data.join(MANIFEST);
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["name"] = serde_json::json!("Health checks");
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert_eq!(
        refresh_all(&mut connection).unwrap().collections.unwrap()[0].name,
        "Health checks"
    );
    assert!(refresh_all(&mut connection).unwrap().collections.is_none());
}

#[test]
fn saving_one_request_has_a_constant_shared_file_read_budget() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let linked = connect(&mut connection, &root.0, true, None).unwrap();
    let folder = add_users_folder(&mut connection, &linked.collection_id);
    add(
        &mut connection,
        &linked.collection_id,
        "Other request",
        Some(folder),
    );
    let mut request = add(&mut connection, &linked.collection_id, "Ping", None);
    request.url = "/edited".into();

    format::FILE_READS.set(0);
    assert!(matches!(
        store_request(&mut connection, request).unwrap(),
        SaveRequestResult::Saved { refresh: None, .. }
    ));
    // The target group is loaded, rechecked at replacement, and verified
    // before its metadata stamp is cached.
    assert!(format::FILE_READS.get() <= 3);
}

#[test]
fn a_private_refresh_during_send_does_not_hide_a_collection_rename_from_the_sidebar() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let linked = connect(&mut connection, &root.0, true, None).unwrap();
    let data = root.0.join(".conductor");
    let path = data.join(MANIFEST);
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["name"] = serde_json::json!("Renamed collection");
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::write(data.join(values::LOCAL), br#"{"token":"test-fixture"}"#).unwrap();

    refresh_private_for_send(&mut connection, &linked.collection_id, None).unwrap();
    let refresh = refresh_one(&mut connection, &linked.collection_id, None, false).unwrap();

    assert_eq!(refresh.collections.unwrap()[0].name, "Renamed collection");
}

#[test]
fn link_and_unlink_keep_one_collection_and_its_effective_values_even_offline() {
    use crate::commands::{
        models::VariableTarget,
        variables::{read_environments, read_variables},
    };
    let root = Scratch::new();
    let mut db = test_connection();
    let id = fixtures::collection(&db);
    let folder = fixtures::folder(&mut db, &id, None);
    fixtures::request(&mut db, &id, Some(&folder));
    let scope = VariableTarget::Collection {
        collection_id: id.clone(),
    };
    fixtures::variable(&db, &scope, "accessToken", "sample");
    let mut preview = publish_preview(&db, &id).unwrap();
    let collection = preview
        .iter_mut()
        .find(|p| p.environment_id.is_none())
        .unwrap();
    assert!(collection.credential_keys.contains("accessToken"));
    collection.shared_keys.insert("accessToken".into());
    collection.confirmed_credentials = true;
    let opened = connect_inner(
        &mut db,
        &root.0,
        true,
        Some((&id, &preview)),
        Some(&id),
        None,
    )
    .unwrap();
    assert_eq!(opened.collection_id, id);
    assert_eq!(opened.collections.len(), 1);
    let dir = root.0.join(".conductor");
    assert!(fs::read_to_string(dir.join(values::COLLECTION))
        .unwrap()
        .contains("sample"));
    fs::write(
        dir.join("variables/collection/collection.local.json"),
        br#"{"accessToken":"override"}"#,
    )
    .unwrap();
    fs::write(
        dir.join("variables/environments/dev.local.json"),
        br#"{"region":"west"}"#,
    )
    .unwrap();
    refresh_all(&mut db).unwrap();
    let target = values::target(&db, &scope).unwrap().unwrap();
    let preview = values::preview_share(&db, &target, "accessToken").unwrap();
    values::edit_shared(
        &db,
        &target,
        "accessToken",
        crate::commands::models::SharedVariableChange::MakeShared { preview },
    )
    .unwrap();
    assert!(!dir
        .join("variables/collection/collection.local.json")
        .exists());
    refresh_all(&mut db).unwrap();
    let offline = root.0.join("offline");
    fs::rename(&dir, &offline).unwrap();
    let (local, warning) = unlink(&mut db, &id, None).unwrap();
    assert!(warning.is_none());
    assert_eq!(local.collection_id, id);
    assert_eq!(local.collections.len(), 1);
    assert!(!linked(&db, &id).unwrap());
    assert_eq!(read_variables(&db, &scope).unwrap()[0].value, "override");
    let env = read_environments(&db).unwrap().pop().unwrap();
    assert!(env.private_file.is_none());
    assert_eq!(
        read_variables(
            &db,
            &VariableTarget::Environment {
                environment_id: env.id
            }
        )
        .unwrap()[0]
            .value,
        "west"
    );
    assert!(offline
        .join("variables/environments/dev.local.json")
        .exists());
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM requests WHERE collection_id=?",
            [&id],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    publish_preview(&db, &id).unwrap();
}

#[test]
fn unlink_with_delete_keeps_cached_data_when_the_folder_is_already_gone() {
    use crate::commands::{models::VariableTarget, variables::read_variables};
    let root = Scratch::new();
    let mut db = test_connection();
    let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    add(&mut db, &id, "Health", None);
    let folder = root.0.join(".conductor");
    fs::write(folder.join(values::LOCAL), br#"{"host":"cached"}"#).unwrap();
    refresh_all(&mut db).unwrap();

    // A missing manifest alone must never authorize deleting the rest.
    fs::remove_file(folder.join(MANIFEST)).unwrap();
    let confirmed = Some(root_string(&root.0).unwrap());
    assert!(unlink(&mut db, &id, confirmed).is_err());
    assert!(folder.join(values::LOCAL).is_file());

    fs::remove_dir_all(&folder).unwrap();
    refresh_all(&mut db).unwrap();
    let (local, warning) = unlink(&mut db, &id, confirmed).unwrap();
    assert!(warning.is_none());
    assert!(!linked(&db, &id).unwrap());
    assert!(!folder.exists());
    assert_eq!(local.tree.len(), 1);
    let scope = VariableTarget::Collection { collection_id: id };
    assert_eq!(read_variables(&db, &scope).unwrap()[0].value, "cached");
}

#[test]
fn unlink_only_deletes_the_confirmed_folder_after_saving_external_edits() {
    use crate::commands::{models::VariableTarget, variables::read_variables};
    for delete in [false, true] {
        let root = Scratch::new();
        let mut db = test_connection();
        let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
        let dir = root.0.join(".conductor");
        fs::write(root.0.join("keep.txt"), "untouched").unwrap();
        fs::write(dir.join(values::LOCAL), br#"{"host":"latest"}"#).unwrap();
        let (_, warning) = unlink(
            &mut db,
            &id,
            delete.then_some(root_string(&root.0).unwrap()),
        )
        .unwrap();
        assert!(warning.is_none());
        assert!(!linked(&db, &id).unwrap());
        assert_eq!(dir.exists(), !delete);
        assert!(root.0.join("keep.txt").is_file());
        if delete {
            assert_eq!(
                read_variables(&db, &VariableTarget::Collection { collection_id: id }).unwrap()[0]
                    .value,
                "latest"
            );
        }
    }
}

#[test]
fn deleting_on_unlink_refuses_a_changed_target_and_preserves_files_on_database_failure() {
    let root = Scratch::new();
    let other = Scratch::new();
    let mut db = test_connection();
    let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    connect(&mut db, &other.0, true, None).unwrap();
    let path = root_string(&root.0).unwrap();
    assert!(unlink(&mut db, &id, Some(root_string(&other.0).unwrap())).is_err());
    let manifest = root.0.join(".conductor/collection.json");
    let bytes = fs::read(&manifest).unwrap();
    fs::copy(other.0.join(".conductor/collection.json"), &manifest).unwrap();
    assert!(unlink(&mut db, &id, Some(path)).is_err());
    assert!(linked(&db, &id).unwrap());
    assert!(manifest.exists());
    fs::write(&manifest, &bytes).unwrap();
    db.execute_batch("CREATE TRIGGER fail_unlink BEFORE DELETE ON repository_links BEGIN SELECT RAISE(ABORT,'disk full'); END;").unwrap();
    let error = unlink(&mut db, &id, Some(path)).err().unwrap();
    assert!(error.to_string().contains("disk full"));
    assert!(linked(&db, &id).unwrap());
    assert_eq!(fs::read(manifest).unwrap(), bytes);
}

#[test]
fn publication_review_rejects_a_changed_value_even_with_the_same_key() {
    let root = Scratch::new();
    let mut db = test_connection();
    let id = fixtures::collection(&db);
    let target = crate::commands::models::VariableTarget::Collection {
        collection_id: id.clone(),
    };
    fixtures::variable(&db, &target, "region", "west");
    let preview = publish_preview(&db, &id).unwrap();
    fixtures::variable(&db, &target, "region", "east");
    assert!(connect(&mut db, &root.0, true, Some((&id, &preview))).is_err());
    assert!(!root.0.join(".conductor").exists());
}

#[test]
fn publication_review_keeps_legacy_values_and_environment_names_private_by_default() {
    let root = Scratch::new();
    let mut db = test_connection();
    let id = fixtures::collection(&db);
    let env = fixtures::environment(&db, &id);
    fixtures::variable(
        &db,
        &crate::commands::models::VariableTarget::Environment {
            environment_id: env,
        },
        "region",
        "west",
    );
    let preview = publish_preview(&db, &id).unwrap();
    connect(&mut db, &root.0, true, Some((&id, &preview))).unwrap();
    let dir = root.0.join(".conductor/variables/environments");
    assert!(!dir.join("environment.json").exists());
    assert!(fs::read_to_string(dir.join("environment.local.json"))
        .unwrap()
        .contains("west"));
}

#[test]
fn repository_transition_missing_secrets_keep_shadowing_a_global() {
    use crate::commands::{models::VariableTarget, variables::load_variable_context};
    let root = Scratch::new();
    let mut db = test_connection();
    let linked = connect(&mut db, &root.0, true, None).unwrap();
    let request = add(&mut db, &linked.collection_id, "Protected", None);
    fixtures::variable(&db, &VariableTarget::Global, "token", "global-token");
    fs::write(
        root.0.join(".conductor").join(values::COLLECTION),
        br#"{"token":null}"#,
    )
    .unwrap();
    refresh_all(&mut db).unwrap();
    let resolved = |db: &Connection| {
        load_variable_context(db, &request, None)
            .unwrap()
            .get("token")
    };
    assert_eq!(resolved(&db), None);
    unlink(&mut db, &linked.collection_id, None).unwrap();
    assert_eq!(resolved(&db), None);
}

#[test]
fn repository_transition_restores_an_idless_environment_after_branch_switch() {
    use crate::commands::variables::read_environments;
    let root = Scratch::new();
    let mut db = test_connection();
    connect(&mut db, &root.0, true, None).unwrap();
    let path = root.0.join(".conductor/variables/environments/dev.json");
    fs::write(&path, br#"{"token":null}"#).unwrap();
    refresh_all(&mut db).unwrap();
    let selected = read_environments(&db).unwrap().remove(0).id;
    fs::remove_file(&path).unwrap();
    refresh_all(&mut db).unwrap();
    assert!(read_environments(&db)
        .unwrap()
        .iter()
        .all(|env| env.id != selected));
    fs::write(&path, br#"{"token":null}"#).unwrap();
    refresh_all(&mut db).unwrap();
    assert_eq!(read_environments(&db).unwrap()[0].id, selected);
}

#[test]
fn repository_transition_send_refresh_preserves_changes_until_workspace_refresh() {
    let root = Scratch::new();
    let mut db = test_connection();
    let linked = connect(&mut db, &root.0, true, None).unwrap();
    let other = add(&mut db, &linked.collection_id, "Other", None);
    hand_edit(
        &root.0.join(".conductor/requests/root.json"),
        &other.id,
        "/external",
    );
    fs::write(
        root.0.join(".conductor").join(values::LOCAL),
        br#"{"token":"new"}"#,
    )
    .unwrap();
    refresh_private_for_send(&mut db, &linked.collection_id, None).unwrap();
    let refresh = refresh_workspace(&mut db, &linked.collections).unwrap();
    assert_eq!(refresh.changed_requests.len(), 1);
    assert_eq!(refresh.changed_requests[0].request_id, other.id);
    assert_eq!(
        refresh.changed_variable_collection_ids,
        [linked.collection_id]
    );
    assert!(refresh_workspace(&mut db, &linked.collections)
        .unwrap()
        .changed_requests
        .is_empty());
}

#[test]
fn repository_transition_private_move_keeps_required_secret_shadowing() {
    use crate::commands::{
        models::{PrivateEnvironmentAction, VariableTarget},
        variables::{load_variable_context, read_environments},
    };
    let root = Scratch::new();
    let mut db = test_connection();
    let linked = connect(&mut db, &root.0, true, None).unwrap();
    let request = add(&mut db, &linked.collection_id, "Protected", None);
    fixtures::variable(&db, &VariableTarget::Global, "token", "global-token");
    fs::write(
        root.0.join(".conductor/variables/environments/dev.json"),
        br#"{"token":null}"#,
    )
    .unwrap();
    refresh_all(&mut db).unwrap();
    let environment_id = read_environments(&db).unwrap().remove(0).id;
    let id =
        values::private::apply(&mut db, PrivateEnvironmentAction::Move { environment_id }).unwrap();
    assert_eq!(
        load_variable_context(&db, &request, Some(&id))
            .unwrap()
            .get("token"),
        None
    );
}

#[test]
fn publication_review_requires_positive_confirmation_for_credentials() {
    let root = Scratch::new();
    let mut db = test_connection();
    let id = fixtures::collection(&db);
    db.execute(
        "UPDATE collections SET auth_json=? WHERE id=?",
        params![r#"{"authType":"bearer","token":"{{custom}}"}"#, id],
    )
    .unwrap();
    fixtures::variable(
        &db,
        &crate::commands::models::VariableTarget::Collection {
            collection_id: id.clone(),
        },
        "custom",
        "test-token",
    );
    let mut preview = publish_preview(&db, &id).unwrap();
    preview[0].shared_keys.insert("custom".into());
    assert!(connect(&mut db, &root.0, true, Some((&id, &preview))).is_err());
    assert!(!root.0.join(".conductor").exists());
    preview[0].confirmed_credentials = true;
    connect(&mut db, &root.0, true, Some((&id, &preview))).unwrap();
    assert!(
        fs::read_to_string(root.0.join(".conductor").join(values::COLLECTION))
            .unwrap()
            .contains("test-token")
    );
}

#[test]
fn publication_shares_placeholders_for_all_private_variables_regardless_of_masking() {
    let root = Scratch::new();
    let mut db = test_connection();
    let id = fixtures::collection(&db);
    let env = fixtures::environment(&db, &id);
    let target = crate::commands::models::VariableTarget::Environment {
        environment_id: env,
    };
    for key in ["team", "personal", "region"] {
        fixtures::variable(&db, &target, key, &format!("{key}-value"));
    }
    db.execute("UPDATE variables SET sensitive=1 WHERE key='team'", [])
        .unwrap();
    let mut preview = publish_preview(&db, &id).unwrap();
    preview[1].private_environment = false;
    preview[1].shared_keys.insert("team".into());
    connect(&mut db, &root.0, true, Some((&id, &preview))).unwrap();
    let dir = root.0.join(".conductor/variables/environments");
    let public: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("environment.json")).unwrap()).unwrap();
    assert_eq!(public["team"], "team-value");
    assert_eq!(public.get("personal"), Some(&serde_json::Value::Null));
    assert_eq!(public.get("region"), Some(&serde_json::Value::Null));
    let private = fs::read_to_string(dir.join("environment.local.json")).unwrap();
    assert!(private.contains("personal-value") && private.contains("region-value"));
}

#[test]
fn repository_transition_maps_same_named_environments_through_link_copy_and_unlink() {
    use crate::commands::variables::read_environments;
    for reuse in [true, false] {
        let root = Scratch::new();
        let mut db = test_connection();
        let source = fixtures::collection(&db);
        let shared = fixtures::environment(&db, &source);
        let private = fixtures::environment(&db, &source);
        let legacy = private.replace('-', "");
        db.execute(
            "UPDATE environments SET id=? WHERE id=?",
            params![legacy, private],
        )
        .unwrap();
        let mut preview = publish_preview(&db, &source).unwrap();
        preview
            .iter_mut()
            .find(|scope| scope.environment_id.as_ref() == Some(&shared))
            .unwrap()
            .private_environment = false;
        let linked = connect_inner(
            &mut db,
            &root.0,
            true,
            Some((&source, &preview)),
            reuse.then_some(source.as_str()),
            None,
        )
        .unwrap();
        let environments = read_environments(&db).unwrap();
        let mapped_shared = &linked.environment_id_map[&shared];
        let mapped_private = &linked.environment_id_map[&legacy];
        assert!(environments
            .iter()
            .any(|env| env.id == *mapped_shared && env.shared_file.is_some()));
        assert!(environments
            .iter()
            .any(|env| env.id == *mapped_private && env.private_file.is_some()));
        let (detached, _) = unlink(&mut db, &linked.collection_id, None).unwrap();
        let environments = read_environments(&db).unwrap();
        for old in [mapped_shared, mapped_private] {
            let remapped = &detached.environment_id_map[old];
            assert!(environments
                .iter()
                .any(|env| env.id == *remapped && env.collection_id == linked.collection_id));
        }
    }
}

#[test]
fn repository_transition_private_edit_delivers_latest_external_request_revision() {
    use crate::commands::models::PrivateEnvironmentAction;
    let root = Scratch::new();
    let mut db = test_connection();
    let linked = connect(&mut db, &root.0, true, None).unwrap();
    let other = add(&mut db, &linked.collection_id, "Other", None);
    let path = root.0.join(".conductor/requests/root.json");
    hand_edit(&path, &other.id, "/external");
    let env = values::private::apply(
        &mut db,
        PrivateEnvironmentAction::Create {
            collection_id: linked.collection_id.clone(),
            name: "Private".into(),
        },
    )
    .unwrap();
    hand_edit(&path, &other.id, "/latest");
    let refresh = refresh_workspace(&mut db, &linked.collections).unwrap();
    assert_eq!(refresh.changed_environment_ids, [env]);
    assert_eq!(refresh.changed_requests.len(), 1);
    assert_eq!(
        refresh.changed_requests[0].revision,
        cache::revision(&db, &other.id).unwrap()
    );
}

#[test]
fn targeted_refresh_leaves_other_checkouts_and_their_pending_drafts_alone() {
    let mut db = test_connection();
    let roots = [Scratch::new(), Scratch::new()];
    let ids = roots.each_ref().map(|root| {
        let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
        let req = add(&mut db, &id, "Draft", None);
        hand_edit(
            &root.0.join(".conductor/requests/root.json"),
            &req.id,
            "/other",
        );
        fs::write(
            root.0.join(".conductor").join(values::LOCAL),
            br#"{"token":"new"}"#,
        )
        .unwrap();
        refresh_private_for_send(&mut db, &id, None).unwrap();
        (id, req.id)
    });
    fs::write(
        roots[1].0.join(".conductor").join(values::LOCAL),
        br#"{"token":"later"}"#,
    )
    .unwrap();
    let first = refresh_one(&mut db, &ids[0].0, None, false).unwrap();
    assert_eq!(first.changed_requests.len(), 1);
    assert_eq!(first.changed_requests[0].request_id, ids[0].1);
    assert_eq!(private_token(&db, &ids[1].0).as_deref(), Some("new"));
    let other = refresh_all(&mut db).unwrap();
    assert_eq!(other.changed_requests.len(), 1);
    assert_eq!(other.changed_requests[0].request_id, ids[1].1);
    assert_eq!(private_token(&db, &ids[1].0).as_deref(), Some("later"));
}

#[test]
fn relink_returns_draft_changes_once_and_rejects_an_unrelated_checkout() {
    let mut db = test_connection();
    let root = Scratch::new();
    let moved = root.0.join("moved");
    let original = root.0.join("original");
    fs::create_dir(&original).unwrap();
    let id = connect(&mut db, &original, true, None)
        .unwrap()
        .collection_id;
    let req = add(&mut db, &id, "Draft", None);
    let unrelated = Scratch::new();
    connect(&mut test_connection(), &unrelated.0, true, None).unwrap();
    assert!(relocate(&mut db, &id, &unrelated.0).is_err());
    assert_eq!(
        Path::new(&read_link(&db, &id).unwrap().unwrap().root),
        original
    );
    fs::rename(original, &moved).unwrap();
    hand_edit(
        &moved.join(".conductor/requests/root.json"),
        &req.id,
        "/external",
    );
    let delta = relocate(&mut db, &id, &moved).unwrap();
    assert_eq!(delta.changed_requests[0].request_id, req.id);
    format::FILE_READS.set(0);
    assert!(refresh_all(&mut db).unwrap().changed_requests.is_empty());
    assert_eq!(format::FILE_READS.get(), 0);
}

#[test]
fn established_renames_only_edit_the_manifest_and_reject_stale_bytes() {
    let root = Scratch::new();
    let mut db = test_connection();
    let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let folder = add_users_folder(&mut db, &id);
    add(&mut db, &id, "Get", Some(folder.clone()));
    let file = root.0.join(".conductor/requests/users.json");
    let before = fs::read(&file).unwrap();
    rename(&mut db, &id, Some(&folder), "People", |db| {
        db.execute(
            "UPDATE collection_nodes SET name='People' WHERE id=?",
            [&folder],
        )?;
        Ok(())
    })
    .unwrap();
    let change = |db: &mut Connection, name: &str| {
        rename(db, &id, None, name, |db| {
            super::super::update_collection_name(db, &id, name)
        })
    };
    change(&mut db, "Team").unwrap();
    assert_eq!(fs::read(file).unwrap(), before);
    let path = root.0.join(".conductor").join(MANIFEST);
    let mut bytes = fs::read(&path).unwrap();
    let manifest = format::parse_manifest(&bytes).unwrap();
    assert_eq!(manifest.folders[0].name, "People");
    assert_eq!(manifest.name, "Team");
    bytes.push(b' ');
    fs::write(&path, &bytes).unwrap();
    assert!(change(&mut db, "Stale").is_err());
    assert_eq!(read_collections(&db).unwrap()[0].name, "Team");
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn targeted_refresh_clears_the_cached_badge_after_a_rename() {
    let root = Scratch::new();
    let mut db = test_connection();
    let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let req = add(&mut db, &id, "Draft", None);
    hand_edit(
        &root.0.join(".conductor/requests/root.json"),
        &req.id,
        "/changed",
    );
    rename(&mut db, &id, None, "Renamed", |db| {
        super::super::update_collection_name(db, &id, "Renamed")
    })
    .unwrap();
    let before = read_collections(&db).unwrap().remove(0).repository.unwrap();
    assert!(before.using_cache);
    let delta = refresh_one(&mut db, &id, before.issue.as_deref(), before.using_cache).unwrap();
    assert!(
        !delta.collections.unwrap()[0]
            .repository
            .as_ref()
            .unwrap()
            .using_cache
    );
    assert_eq!(delta.changed_requests[0].request_id, req.id);
}

#[test]
fn adopting_existing_repository_replaces_only_the_selected_collection() {
    let root = Scratch::new();
    let mut other = test_connection();
    let repo = connect(&mut other, &root.0, true, None).unwrap();
    add(&mut other, &repo.collection_id, "Repository request", None);
    let mut db = test_connection();
    let id = fixtures::collection(&db);
    fixtures::request(&mut db, &id, None);
    let old = fixtures::environment(&db, &id);
    let manifest = read_manifest(&root.0, None).unwrap().entity.id().to_owned();
    assert!(connect_inner(&mut db, &root.0, false, None, Some(&id), Some("wrong")).is_err());
    assert_eq!(
        crate::commands::variables::read_environments(&db)
            .unwrap()
            .len(),
        1
    );
    let opened = connect_inner(&mut db, &root.0, false, None, Some(&id), Some(&manifest)).unwrap();
    assert_eq!(opened.collection_id, id);
    assert_eq!(opened.collections.len(), 1);
    assert_eq!(opened.collections[0].name, repo.collections[0].name);
    assert_eq!(opened.tree.len(), 1);
    assert_eq!(opened.tree[0].name, "Repository request");
    assert!(!db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM environments WHERE id=?)",
            [old],
            |row| row.get::<_, bool>(0)
        )
        .unwrap());
}
