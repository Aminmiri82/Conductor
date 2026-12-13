use super::*;

#[test]
fn review_regression_rejects_private_writes_to_a_tracked_file_in_a_nested_checkout() {
    // Agents may run this test. Git stages only a disposable Scratch fixture, never the project checkout.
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
