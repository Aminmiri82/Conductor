use super::*;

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
                "commands::collections::repository::tests::recovery::repository_lock_coordinates_processes_without_worktree_files",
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

#[cfg(unix)]
#[test]
fn a_single_file_save_reports_directory_sync_failure_before_committing_the_cache() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let linked = connect(&mut connection, &root.0, true, None).unwrap();
    let mut request = add(&mut connection, &linked.collection_id, "Ping", None);
    request.url = "/not-yet-durable".into();

    let path = root.0.join(".conductor/requests/root.json");
    let before = fs::read(&path).unwrap();
    paths::FAIL_DIRECTORY_SYNC.set(true);
    let saved = store_request(&mut connection, request.clone());
    let sync_was_attempted = !paths::FAIL_DIRECTORY_SYNC.replace(false);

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
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn failed_save_preserves_an_external_edit_made_before_rollback() {
    let root = Scratch::new();
    let mut db = test_connection();
    connect(&mut db, &root.0, true, None).unwrap();
    let path = root.0.join(".conductor").join(MANIFEST);
    let before = fs::read(&path).unwrap();
    let mut manifest = format::parse_manifest(&before).unwrap();
    manifest.name = "App".into();
    let edit = Edit {
        path: MANIFEST.into(),
        old: Some(before),
        next: Some(format::encode(&manifest).unwrap()),
        order: 1,
    };
    manifest.name = "Editor".into();
    let external = format::encode(&manifest).unwrap();
    let error = apply_edits(&root.0, &[edit], || {
        fs::write(&path, &external).unwrap();
        Err(input("commit failed"))
    })
    .unwrap_err();
    assert_eq!(fs::read(path).unwrap(), external);
    assert!(error.to_string().contains("Could not undo"));
}
