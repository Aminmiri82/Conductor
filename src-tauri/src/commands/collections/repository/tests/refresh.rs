use super::*;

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
fn unchanged_refresh_reads_no_repository_file_contents() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let assert_no_reads = |connection: &mut Connection| {
        paths::FILE_READS.with(|reads| reads.set(0));
        assert!(refresh_all(connection)
            .unwrap()
            .changed_collection_ids
            .is_empty());
        paths::FILE_READS.with(|reads| assert_eq!(reads.get(), 0));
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
        crate::commands::collections::update_collection_name(db, &id, "Renamed")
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
fn refreshing_a_request_edit_only_reads_its_group() {
    let root = Scratch::new();
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let folder = add_users_folder(&mut db, &cid);
    let request = add(&mut db, &cid, "Search", Some(folder));
    add(&mut db, &cid, "Ping", None);
    refresh_all(&mut db).unwrap();
    hand_edit(
        &root.0.join(".conductor/requests/users.json"),
        &request.id,
        "/updated",
    );
    paths::FILE_READS.set(0);
    let delta = refresh_all(&mut db).unwrap();
    assert_eq!(delta.changed_requests.len(), 1);
    assert_eq!(delta.changed_requests[0].request_id, request.id);
    assert!(delta.changed_collection_ids.is_empty());
    assert_eq!(paths::FILE_READS.get(), 1);
}
