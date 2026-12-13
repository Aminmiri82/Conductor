use super::*;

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

    paths::FILE_READS.set(0);
    assert!(matches!(
        store_request(&mut connection, request).unwrap(),
        SaveRequestResult::Saved { refresh: None, .. }
    ));
    // The target group is loaded, rechecked at replacement, and verified
    // before its metadata stamp is cached.
    assert!(paths::FILE_READS.get() <= 3);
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
            crate::commands::collections::update_collection_name(db, &id, name)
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
