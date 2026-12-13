use super::*;

#[test]
fn removing_a_link_leaves_repository_and_local_file_intact() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let data = root.0.join(".conductor");
    assert_eq!(canonical_root(data.to_str().unwrap()).unwrap(), root.0);
    let local = br#"{"token":"fixture"}"#;
    fs::write(data.join(values::LOCAL), local).unwrap();

    crate::commands::collections::remove_collection(&connection, &link.collection_id).unwrap();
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
        &mut db,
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

        assert_eq!(
            read_variables(&db, &VariableTarget::Collection { collection_id: id }).unwrap()[0]
                .value,
            "latest"
        );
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
    paths::FILE_READS.set(0);
    assert!(refresh_all(&mut db).unwrap().changed_requests.is_empty());
    assert_eq!(paths::FILE_READS.get(), 0);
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
