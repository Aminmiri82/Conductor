use super::*;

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
    let error = values::set_script_values(
        db.unchecked_transaction().unwrap(),
        &[(target, "token", "stale-write")],
    )
    .unwrap_err();
    assert!(error.to_string().contains("Refresh from the folder"));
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
    values::set_script_values(
        connection.unchecked_transaction().unwrap(),
        &[(target, "token", "edited")],
    )
    .unwrap();
    paths::FILE_READS.set(0);
    let delta = refresh_all(&mut connection).unwrap();
    assert_eq!(paths::FILE_READS.get(), 0);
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
    let paths: Vec<_> = paths::list(&root.0, "variables/environments")
        .unwrap()
        .into_iter()
        .filter(|p| !paths::private_filename(p))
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
