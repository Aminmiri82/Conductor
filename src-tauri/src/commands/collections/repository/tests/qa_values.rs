use super::*;
use crate::commands::{
    models::{SharedVariableChange, VariableChange, VariableTarget},
    variables::{read_environments, read_variables},
};

#[test]
fn masking_a_variable_preserves_a_value_edited_on_disk() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let scope = VariableTarget::Collection {
        collection_id: link.collection_id,
    };
    let local = root
        .0
        .join(".conductor/variables/collection/collection.local.json");
    fs::write(&local, br#"{"token":"original-token"}"#).unwrap();
    refresh_all(&mut connection).unwrap();

    let baseline = read_variables(&connection, &scope).unwrap();
    let mut row = read_variables(&connection, &scope).unwrap().remove(0);
    assert_eq!(row.value, "original-token");
    row.sensitive = true;
    let change = VariableChange {
        baseline: Some(baseline),
        target: scope.clone(),
        upserts: vec![row],
        deletes: vec![],
    };

    fs::write(&local, br#"{"token":"rotated-in-editor"}"#).unwrap();
    refresh_all(&mut connection).unwrap();
    let target = values::target(&connection, &scope).unwrap().unwrap();
    assert!(values::edit(&connection, &[(target, &change)]).unwrap());

    refresh_all(&mut connection).unwrap();
    let stored = read_variables(&connection, &scope).unwrap().remove(0);
    assert_eq!(stored.value, "rotated-in-editor");
    assert!(stored.sensitive);
}

#[test]
fn unrelated_editor_changes_survive_a_variable_save() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let id = link.collection_id;
    let scope = VariableTarget::Collection {
        collection_id: id.clone(),
    };
    let local = root
        .0
        .join(".conductor/variables/collection/collection.local.json");
    let manifest = root.0.join(".conductor/collection.json");
    let shared = fs::read(&manifest).unwrap();
    fs::write(&local, br#"{"token":"original-token"}"#).unwrap();
    refresh_all(&mut connection).unwrap();
    let mut row = read_variables(&connection, &scope).unwrap().remove(0);
    row.value = "token-from-app".into();
    let change = VariableChange {
        baseline: None,
        target: scope.clone(),
        upserts: vec![row],
        deletes: vec![],
    };
    let edited = r#""neighbor" : "written-in-editor""#;
    fs::write(&local, format!(r#"{{"token":"original-token",{edited}}}"#)).unwrap();
    let target = values::target(&connection, &scope).unwrap().unwrap();
    assert!(values::edit(&connection, &[(target, &change)]).unwrap());

    assert!(fs::read_to_string(&local).unwrap().contains(edited));
    assert_eq!(
        private_token(&connection, &id).as_deref(),
        Some("token-from-app")
    );
    assert_eq!(fs::read(&manifest).unwrap(), shared);
}

#[test]
fn typing_a_local_value_keeps_the_variable_table_current_without_reloading() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let scope = VariableTarget::Collection {
        collection_id: link.collection_id,
    };
    fs::write(
        root.0
            .join(".conductor/variables/collection/collection.local.json"),
        br#"{"endpoint":"http://127.0.0.1/old"}"#,
    )
    .unwrap();
    refresh_all(&mut connection).unwrap();

    let baseline = read_variables(&connection, &scope).unwrap();
    let mut row = read_variables(&connection, &scope).unwrap().remove(0);
    row.value = "http://127.0.0.1/new".into();
    let change = VariableChange {
        baseline: Some(baseline),
        target: scope.clone(),
        upserts: vec![row],
        deletes: vec![],
    };
    let target = values::target(&connection, &scope).unwrap().unwrap();
    assert!(!values::edit(&connection, &[(target, &change)]).unwrap());
    assert_eq!(
        read_variables(&connection, &scope).unwrap()[0].value,
        "http://127.0.0.1/new"
    );
}

#[test]
fn an_invalid_local_file_keeps_cached_private_values_and_blocks_saves() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let id = add_environment(&mut connection, &link.collection_id, "Development");
    let local = root
        .0
        .join(".conductor/variables/environments/development.local.json");
    fs::write(&local, br#"{"token":"last-valid-token"}"#).unwrap();
    refresh_all(&mut connection).unwrap();
    let invalid = br#"{"environments":{"development":{"token":"unfinished"#;
    fs::write(&local, invalid).unwrap();
    let refresh = refresh_all(&mut connection).unwrap();

    let issue = refresh.collections.as_ref().unwrap()[0]
        .repository
        .as_ref()
        .unwrap()
        .issue
        .as_deref()
        .unwrap();
    assert!(issue.contains("invalid local values"));
    assert!(!issue.contains("unfinished"));
    assert_eq!(
        private_token(&connection, &id).as_deref(),
        Some("last-valid-token")
    );
    let target = values::target(
        &connection,
        &VariableTarget::Environment { environment_id: id },
    )
    .unwrap()
    .unwrap();
    let error =
        values::set_script_values(&connection, &[(target, "token", "app-write")]).unwrap_err();
    assert!(error.to_string().contains("invalid local values"));
    assert_eq!(fs::read(local).unwrap(), invalid);
}

#[test]
fn reopening_a_removed_link_restores_its_private_environment_values() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let id = add_environment(&mut connection, &link.collection_id, "Development");
    let local = root
        .0
        .join(".conductor/variables/environments/development.local.json");
    let bytes = br#"{"token":"private-token"}"#;
    fs::write(&local, bytes).unwrap();
    refresh_all(&mut connection).unwrap();
    assert_eq!(
        private_token(&connection, &id).as_deref(),
        Some("private-token")
    );

    super::super::super::remove_collection(&connection, &link.collection_id).unwrap();
    let reopened = connect(&mut connection, &root.0, false, None).unwrap();
    let environments = read_environments(&connection).unwrap();
    assert_eq!(environments.len(), 1);
    let environment = &environments[0];
    assert_eq!(environment.collection_id, reopened.collection_id);
    assert_eq!(
        private_token(&connection, &environment.id).as_deref(),
        Some("private-token")
    );
    assert_eq!(fs::read(local).unwrap(), bytes);
}

#[test]
fn a_failed_cross_repository_transfer_keeps_the_token_at_both_ends_for_retry() {
    let source_root = Scratch::new();
    let destination_root = Scratch::new();
    git_init(&source_root.0);
    git_init(&destination_root.0);
    let mut connection = test_connection();
    let source = connect(&mut connection, &source_root.0, true, None).unwrap();
    let destination = connect(&mut connection, &destination_root.0, true, None).unwrap();
    let source_scope = VariableTarget::Collection {
        collection_id: source.collection_id,
    };
    let destination_scope = VariableTarget::Collection {
        collection_id: destination.collection_id,
    };
    let source_local = source_root
        .0
        .join(".conductor/variables/collection/collection.local.json");
    let destination_local = destination_root
        .0
        .join(".conductor/variables/collection/collection.local.json");
    fs::write(&source_local, QA_PRIVATE_BYTES).unwrap();
    refresh_all(&mut connection).unwrap();
    let original = read_variables(&connection, &source_scope)
        .unwrap()
        .remove(0);
    let remove = VariableChange {
        baseline: None,
        target: source_scope.clone(),
        deletes: vec![original.key.clone()],
        upserts: vec![],
    };
    let insert = VariableChange {
        baseline: None,
        target: destination_scope.clone(),
        deletes: vec![],
        upserts: vec![original],
    };
    let source_ignore = source_root.0.join(".conductor/.gitignore");
    let ignore = fs::read(&source_ignore).unwrap();
    fs::write(&source_ignore, [&ignore[..], b"!*.local.json\n"].concat()).unwrap();
    let transfer = |connection: &Connection| {
        values::edit(
            connection,
            &[
                (
                    values::target(connection, &source_scope).unwrap().unwrap(),
                    &remove,
                ),
                (
                    values::target(connection, &destination_scope)
                        .unwrap()
                        .unwrap(),
                    &insert,
                ),
            ],
        )
    };

    let error = transfer(&connection).unwrap_err();
    assert!(error.to_string().contains("ignored by Git and untracked"));
    assert_eq!(fs::read(&source_local).unwrap(), QA_PRIVATE_BYTES);
    let copied = fs::read_to_string(&destination_local).unwrap();
    assert!(copied.contains("qa-private-atomic-write-token"));
    assert!(!unignored_files(&destination_root.0).contains("local.json"));

    fs::write(&source_ignore, ignore).unwrap();
    transfer(&connection).unwrap();
    assert!(!source_local.exists());
    assert_eq!(fs::read_to_string(destination_local).unwrap(), copied);
}

#[test]
fn editing_shared_values_updates_the_selected_file_and_keeps_local_overrides() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let environment_id = add_environment(&mut connection, &link.collection_id, "Development");
    let environment = VariableTarget::Environment { environment_id };
    let collection = VariableTarget::Collection {
        collection_id: link.collection_id,
    };
    let conductor = root.0.join(".conductor");
    let local_bytes = br#"{"baseUrl":"personal-url"}"#;
    fs::write(
        conductor.join("variables/environments/development.local.json"),
        local_bytes,
    )
    .unwrap();

    for (scope, file) in [
        (&collection, "variables/collection/collection.json"),
        (&environment, "variables/environments/development.json"),
    ] {
        let file = conductor.join(file);
        let initial = fs::read_to_string(&file).unwrap();
        let initial = initial.trim_end().strip_suffix('}').unwrap();
        let original = format!(
            "{initial}{}\n  \"baseUrl\" : \"team-url\", \"neighbor\" : \"keep\" \n}}\n",
            if initial.trim() == "{" { "" } else { "," }
        );
        fs::write(&file, &original).unwrap();
        refresh_all(&mut connection).unwrap();
        let target = values::target(&connection, scope).unwrap().unwrap();
        let previous = values::read_shared(&connection, &target, "baseUrl").unwrap();
        assert_eq!(previous, "team-url");

        values::edit_shared(
            &connection,
            &target,
            "baseUrl",
            SharedVariableChange::Value {
                previous: previous.clone(),
                value: "new-team-url".into(),
            },
        )
        .unwrap();
        let saved = fs::read_to_string(&file).unwrap();
        assert_eq!(saved, original.replace("team-url", "new-team-url"));
        let error = values::edit_shared(
            &connection,
            &target,
            "baseUrl",
            SharedVariableChange::Value {
                previous,
                value: "stale-editor-url".into(),
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("changed on disk"));
        assert_eq!(fs::read_to_string(&file).unwrap(), saved);
    }

    refresh_all(&mut connection).unwrap();
    assert_eq!(
        read_variables(&connection, &collection).unwrap()[0].value,
        "new-team-url"
    );
    assert_eq!(
        read_variables(&connection, &environment).unwrap()[0].value,
        "personal-url"
    );
    assert_eq!(
        fs::read(conductor.join("variables/environments/development.local.json")).unwrap(),
        local_bytes
    );
}

#[test]
fn declaring_a_required_secret_writes_only_its_name_and_rejects_a_shared_value() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let scope = VariableTarget::Collection {
        collection_id: link.collection_id,
    };
    let conductor = root.0.join(".conductor");
    let target = values::target(&connection, &scope).unwrap().unwrap();
    values::edit_shared(
        &connection,
        &target,
        "apiToken",
        SharedVariableChange::RequiredSecret,
    )
    .unwrap();
    let path = conductor.join("variables/collection/collection.json");
    let bytes = fs::read(&path).unwrap();
    let manifest = format::parse_variables(&bytes).unwrap();
    assert!(manifest.secrets.contains("apiToken"));
    assert!(!manifest.values.contains_key("apiToken"));
    let local: serde_json::Value = serde_json::from_slice(
        &fs::read(conductor.join("variables/collection/collection.local.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(local["apiToken"], "");

    let error = values::edit_shared(
        &connection,
        &target,
        "apiToken",
        SharedVariableChange::Value {
            previous: String::new(),
            value: "private-token".into(),
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("can only have a local value"));
    assert_eq!(fs::read(path).unwrap(), bytes);

    refresh_all(&mut connection).unwrap();
    let row = read_variables(&connection, &scope).unwrap().remove(0);
    assert_eq!(row.key, "apiToken");
    assert!(row.value.is_empty() && row.sensitive && !row.enabled);
}

#[test]
fn making_a_variable_public_then_private_preserves_its_value_and_scope() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let environment = VariableTarget::Environment {
        environment_id: add_environment(&mut connection, &link.collection_id, "Development"),
    };
    let collection = VariableTarget::Collection {
        collection_id: link.collection_id,
    };
    let directory = root.0.join(".conductor");
    let local = directory.join("variables/collection/collection.local.json");
    fs::write(&local, br#"{"region":"west","neighbor":"keep"}"#).unwrap();
    let env_local = directory.join("variables/environments/development.local.json");
    fs::write(&env_local, br#"{"region":"east"}"#).unwrap();
    let target = values::target(&connection, &environment).unwrap().unwrap();
    values::edit_shared(
        &connection,
        &target,
        "region",
        SharedVariableChange::RequiredSecret,
    )
    .unwrap();
    refresh_all(&mut connection).unwrap();
    for (scope, value, path, required) in [
        (
            &collection,
            "west",
            "variables/collection/collection.json",
            false,
        ),
        (
            &environment,
            "east",
            "variables/environments/development.json",
            true,
        ),
    ] {
        let target = values::target(&connection, scope).unwrap().unwrap();
        let preview = values::preview_share(&connection, &target, "region").unwrap();
        assert_eq!(Path::new(&preview.destination), directory.join(path));
        assert_eq!(preview.value, value);
        assert_eq!(preview.required, required);
        values::edit_shared(
            &connection,
            &target,
            "region",
            SharedVariableChange::MakeShared { preview },
        )
        .unwrap();
        refresh_all(&mut connection).unwrap();
        let row = read_variables(&connection, scope)
            .unwrap()
            .into_iter()
            .find(|row| row.key == "region")
            .unwrap();
        assert_eq!(
            row.origin,
            Some(crate::commands::models::VariableOrigin::Shared)
        );
        assert_eq!(row.value, value);
        assert_eq!(row.required_secret, Some(false));
        let shared: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.join(path)).unwrap()).unwrap();
        assert_eq!(shared["region"], value);
        assert!(shared.get("secrets").is_none());
        let remaining = fs::read_to_string(&local).unwrap();
        assert!(!remaining.contains(value));
        assert!(remaining.contains("keep"));
        if !required {
            assert!(fs::read_to_string(&env_local).unwrap().contains("east"));
        } else {
            assert!(!env_local.exists());
        }

        values::edit_shared(
            &connection,
            &target,
            "region",
            SharedVariableChange::MakePrivate {
                previous: value.into(),
            },
        )
        .unwrap();
        refresh_all(&mut connection).unwrap();
        let shared: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.join(path)).unwrap()).unwrap();
        assert_eq!(shared.get("region"), Some(&serde_json::Value::Null));
        let row = read_variables(&connection, scope)
            .unwrap()
            .into_iter()
            .find(|row| row.key == "region")
            .unwrap();
        assert_eq!(
            row.origin,
            Some(crate::commands::models::VariableOrigin::Local)
        );
        assert_eq!(row.value, value);
        assert!(row.enabled);
        assert!(fs::read_to_string(&local).unwrap().contains("keep"));
    }
}

#[test]
fn making_private_rejects_a_changed_default_or_a_new_override() {
    let root = Scratch::new();
    let mut db = test_connection();
    let scope = VariableTarget::Collection {
        collection_id: connect(&mut db, &root.0, true, None).unwrap().collection_id,
    };
    let target = values::target(&db, &scope).unwrap().unwrap();
    let dir = root.0.join(".conductor/variables/collection");
    let shared = dir.join("collection.json");
    let local = dir.join("collection.local.json");
    let make_private = |previous: &str| {
        values::edit_shared(
            &db,
            &target,
            "region",
            SharedVariableChange::MakePrivate {
                previous: previous.into(),
            },
        )
    };
    fs::write(&shared, br#"{"region":"east"}"#).unwrap();
    assert!(make_private("west").is_err());
    assert!(!local.exists());
    fs::write(&local, br#"{"region":"north"}"#).unwrap();
    assert!(make_private("east").is_err());
    assert_eq!(fs::read(shared).unwrap(), br#"{"region":"east"}"#);
    assert_eq!(fs::read(local).unwrap(), br#"{"region":"north"}"#);
}

#[test]
fn promotion_rechecks_the_value_but_allows_confirmed_auth_variables() {
    let root = Scratch::new();
    let mut connection = test_connection();
    let link = connect(&mut connection, &root.0, true, None).unwrap();
    let environment = VariableTarget::Environment {
        environment_id: add_environment(&mut connection, &link.collection_id, "Development"),
    };
    let target = values::target(&connection, &environment).unwrap().unwrap();
    let directory = root.0.join(".conductor");
    let local = directory.join("variables/environments/development.local.json");
    let shared = directory.join("variables/environments/development.json");
    let original = fs::read(&shared).unwrap();
    fs::write(&local, br#"{"region":"west"}"#).unwrap();
    let preview = values::preview_share(&connection, &target, "region").unwrap();
    let rotated = br#"{"region":"east"}"#;
    fs::write(&local, rotated).unwrap();
    assert!(values::edit_shared(
        &connection,
        &target,
        "region",
        SharedVariableChange::MakeShared { preview }
    )
    .is_err());
    let preview = values::preview_share(&connection, &target, "region").unwrap();
    let manifest = directory.join("collection.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    data["auth"] = serde_json::json!({"authType":"apikey","value":"{{prefix}}{{region}}"});
    fs::write(&manifest, serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(fs::read(&shared).unwrap(), original);
    assert_eq!(fs::read(&local).unwrap(), rotated);
    values::edit_shared(
        &connection,
        &target,
        "region",
        SharedVariableChange::MakeShared { preview },
    )
    .unwrap();
    assert!(!local.exists());
    assert!(fs::read_to_string(shared).unwrap().contains("east"));
}

#[test]
fn private_copy_and_move_keep_effective_values_out_of_shared_files() {
    use crate::commands::models::PrivateEnvironmentAction as Action;
    let root = Scratch::new();
    git_init(&root.0);
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let environment_id = add_environment(&mut db, &cid, "Example");
    let dir = root.0.join(".conductor");
    let shared = dir.join("variables/environments/example.json");
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&shared).unwrap()).unwrap();
    data["host"] = "localhost".into();
    data["token"] = serde_json::Value::Null;
    let snapshot = serde_json::to_vec(&data).unwrap();
    fs::write(&shared, &snapshot).unwrap();
    let local = dir.join("variables/collection/collection.local.json");
    let overrides = br#"{"other":"keep"}"#;
    fs::write(&local, overrides).unwrap();
    fs::write(
        dir.join("variables/environments/example.local.json"),
        br#"{"token":"mine"}"#,
    )
    .unwrap();
    refresh_all(&mut db).unwrap();
    let copy = values::private::apply(
        &mut db,
        Action::Copy {
            environment_id: environment_id.clone(),
            name: "Local".into(),
        },
    )
    .unwrap();
    assert_eq!(fs::read(&shared).unwrap(), snapshot);
    assert_eq!(fs::read(&local).unwrap(), overrides);
    assert_eq!(private_token(&db, &copy).as_deref(), Some("mine"));
    let moved = values::private::apply(&mut db, Action::Move { environment_id }).unwrap();
    assert!(!shared.exists());
    assert_eq!(private_token(&db, &moved).as_deref(), Some("mine"));
    let text = fs::read_to_string(local).unwrap();
    assert!(text.contains("keep") && !text.contains("mine"));
    let scope = VariableTarget::Environment {
        environment_id: moved.clone(),
    };
    let rows = read_variables(&db, &scope).unwrap();
    assert_eq!(rows[0].value, "localhost");
    assert!(rows[1].sensitive);
    let collection = VariableTarget::Collection {
        collection_id: cid.clone(),
    };
    values::set_script_values(
        &db,
        &[
            (
                values::target(&db, &scope).unwrap().unwrap(),
                "token",
                "edited",
            ),
            (
                values::target(&db, &collection).unwrap().unwrap(),
                "other",
                "other-edit",
            ),
        ],
    )
    .unwrap();
    assert_eq!(private_token(&db, &moved).as_deref(), Some("edited"));
    assert!(
        !fs::read_to_string(dir.join("variables/collection/collection.local.json"))
            .unwrap()
            .contains("edited")
    );
    let renamed = values::private::apply(
        &mut db,
        Action::Rename {
            environment_id: moved.clone(),
            name: "Staging".into(),
        },
    )
    .unwrap();
    assert_eq!(read_environments(&db).unwrap()[1].name, "staging");
    values::private::apply(
        &mut db,
        Action::Delete {
            environment_id: renamed,
        },
    )
    .unwrap();
    assert_eq!(read_environments(&db).unwrap().len(), 1);
    add(&mut db, &cid, "Home", None);
    assert!(format::list(&root.0, "variables/environments")
        .unwrap()
        .iter()
        .all(|p| format::private_filename(p)));
    assert!(dir.join("variables/environments/local.local.json").exists());
}

#[test]
fn refreshing_a_shared_secret_adds_only_missing_local_keys() {
    let root = Scratch::new();
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    add_environment(&mut db, &cid, "Example");
    let dir = root.0.join(".conductor");
    let shared = dir.join("variables/environments/example.json");
    let local = dir.join("variables/environments/example.local.json");
    fs::write(&local, br#"{"existing":"keep"}"#).unwrap();
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&shared).unwrap()).unwrap();
    data["existing"] = serde_json::Value::Null;
    data["missing"] = serde_json::Value::Null;
    fs::write(&shared, serde_json::to_vec(&data).unwrap()).unwrap();
    refresh_all(&mut db).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&local).unwrap()).unwrap();
    assert_eq!(saved, serde_json::json!({"existing":"keep","missing":""}));
}

#[test]
fn flat_files_pair_by_stem_and_local_only_files_are_private() {
    let root = Scratch::new();
    git_init(&root.0);
    let mut db = test_connection();
    connect(&mut db, &root.0, true, None).unwrap();
    let dir = root.0.join(".conductor/variables/environments");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("local.json"),
        br#"{"host":"localhost","token":null,"region":"west"}"#,
    )
    .unwrap();
    fs::write(dir.join("local.local.json"), br#"{"region":"east"}"#).unwrap();
    fs::write(
        dir.join("prod.local.json"),
        br#"{"host":"production.test"}"#,
    )
    .unwrap();
    refresh_all(&mut db).unwrap();
    let envs = read_environments(&db).unwrap();
    assert_eq!(envs.len(), 2);
    assert_eq!(envs[0].name, "local");
    assert!(envs[0].private_file.is_none());
    assert!(envs[1].private_file.is_some());
    let scope = VariableTarget::Environment {
        environment_id: envs[0].id.clone(),
    };
    let vars = read_variables(&db, &scope).unwrap();
    assert_eq!(vars[0].value, "localhost");
    assert_eq!(vars[1].required_secret, Some(true));
    assert_eq!(vars[2].value, "east");
    let local: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("local.local.json")).unwrap()).unwrap();
    assert_eq!(local, serde_json::json!({"region":"east","token":""}));
    assert!(!root.0.join(".conductor/local.json").exists());
    assert!(!unignored_files(&root.0).contains(".local.json"));
}

#[test]
fn sharing_a_private_environment_only_publishes_reviewed_values() {
    use crate::commands::models::PrivateEnvironmentAction as Action;
    let root = Scratch::new();
    let mut db = test_connection();
    connect(&mut db, &root.0, true, None).unwrap();
    let dir = root.0.join(".conductor/variables/environments");
    let path = dir.join("dev.local.json");
    fs::write(
        &path,
        br#"{"url":"original","bucket":"personal","token":{"value":"hidden","sensitive":true}}"#,
    )
    .unwrap();
    refresh_all(&mut db).unwrap();
    let env = read_environments(&db).unwrap().pop().unwrap();
    let share = |key: &str, value: &str| Action::Share {
        keys: ["url", "bucket", "token"].map(String::from).into(),
        environment_id: env.id.clone(),
        name: env.name.clone(),
        values: BTreeMap::from([(key.into(), value.into())]),
    };
    assert!(values::private::apply(&mut db, share("url", "stale")).is_err());

    let mut stale = share("token", "hidden");
    if let Action::Share { keys, .. } = &mut stale {
        keys.remove("bucket");
    }
    assert!(values::private::apply(&mut db, stale).is_err());
    let shared = dir.join("dev.json");
    assert!(!shared.exists());
    values::private::apply(&mut db, share("token", "hidden")).unwrap();
    let text = fs::read_to_string(shared).unwrap();
    assert!(!text.contains("original") && !text.contains("personal") && text.contains("hidden"));
    let published: serde_json::Value = serde_json::from_str(&text).unwrap();
    for key in ["url", "bucket"] {
        assert_eq!(published.get(key), Some(&serde_json::Value::Null));
    }
    let local = fs::read_to_string(path).unwrap();
    assert!(local.contains("original") && local.contains("personal") && !local.contains("hidden"));
    let envs = read_environments(&db).unwrap();
    assert_eq!(envs.len(), 1);
    assert!(envs[0].private_file.is_none());
}

#[test]
fn send_notices_the_first_environment_override_before_focus_refresh() {
    let root = Scratch::new();
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let env = add_environment(&mut db, &cid, "Example");
    refresh_all(&mut db).unwrap();
    fs::write(
        root.0
            .join(".conductor/variables/environments/example.local.json"),
        br#"{"token":"new"}"#,
    )
    .unwrap();
    refresh_private_for_send(&mut db, &cid, Some(&env)).unwrap();
    assert_eq!(private_token(&db, &env).as_deref(), Some("new"));
}

#[test]
fn presentation_changes_do_not_invalidate_review_or_change_the_published_value() {
    let root = Scratch::new();
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let target = values::target(&db, &VariableTarget::Collection { collection_id: cid })
        .unwrap()
        .unwrap();
    let data = root.0.join(".conductor");
    let file = data.join(values::LOCAL);
    fs::write(&file, br#"{"host":"fixture"}"#).unwrap();
    let preview = values::preview_share(&db, &target, "host").unwrap();
    fs::write(&file, br#"{"host":{"value":"fixture","sensitive":true}}"#).unwrap();
    values::edit_shared(
        &db,
        &target,
        "host",
        SharedVariableChange::MakeShared { preview },
    )
    .unwrap();
    let published: serde_json::Value =
        serde_json::from_slice(&fs::read(data.join(values::COLLECTION)).unwrap()).unwrap();
    assert_eq!(published["host"], "fixture");
    assert!(!file.exists());
}

#[test]
fn removing_a_public_default_checks_the_reviewed_value_and_keeps_private_overrides() {
    let root = Scratch::new();
    let mut db = test_connection();
    let scope = VariableTarget::Collection {
        collection_id: connect(&mut db, &root.0, true, None).unwrap().collection_id,
    };
    let target = values::target(&db, &scope).unwrap().unwrap();
    let dir = root.0.join(".conductor/variables/collection");
    let shared = dir.join("collection.json");
    let local = dir.join("collection.local.json");
    fs::write(&shared, br#"{"region":"east","other":"keep"}"#).unwrap();
    fs::write(&local, br#"{"region":"north"}"#).unwrap();
    let remove = |previous: &str| {
        values::edit_shared(
            &db,
            &target,
            "region",
            SharedVariableChange::Remove {
                previous: previous.into(),
            },
        )
    };
    assert!(remove("west").is_err());
    remove("east").unwrap();
    refresh_all(&mut db).unwrap();
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(shared).unwrap()).unwrap();
    assert_eq!(saved, serde_json::json!({"other":"keep"}));
    assert_eq!(fs::read(local).unwrap(), br#"{"region":"north"}"#);
    let rows = read_variables(&db, &scope).unwrap();
    let region = rows.iter().find(|row| row.key == "region").unwrap();
    assert_eq!(region.value, "north");
    assert!(!region.presentation.as_ref().unwrap().fixed_key);
}

#[test]
fn explicit_environment_delete_removes_both_files_without_resurrection() {
    use crate::commands::variables::delete_environment_files;
    let root = Scratch::new();
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let environment_id = add_environment(&mut db, &cid, "dev");
    let dir = root.0.join(".conductor/variables/environments");
    fs::write(dir.join("dev.local.json"), br#"{"host":"mine"}"#).unwrap();
    fs::write(dir.join("dev-2.local.json"), b"{}").unwrap();
    refresh_all(&mut db).unwrap();
    delete_environment_files(&mut db, environment_id).unwrap();
    refresh_all(&mut db).unwrap();
    assert!(!dir.join("dev.json").exists());
    assert!(!dir.join("dev.local.json").exists());
    let envs = read_environments(&db).unwrap();
    assert_eq!(envs.len(), 1);
    assert_eq!(envs[0].name, "dev-2");
}

#[test]
fn visibility_round_trip_keeps_flat_values_and_only_publishes_reviewed_defaults() {
    use crate::commands::models::PrivateEnvironmentAction as Action;
    let root = Scratch::new();
    let mut db = test_connection();
    connect(&mut db, &root.0, true, None).unwrap();
    let dir = root.0.join(".conductor/variables/environments");
    let local = dir.join("dev.local.json");
    let shared = dir.join("dev.json");
    fs::write(&local, br#"{"host":"team","sa":"mine"}"#).unwrap();
    refresh_all(&mut db).unwrap();
    let share = |environment_id, values| Action::Share {
        environment_id,
        name: "dev".into(),
        keys: ["host", "sa"].map(String::from).into(),
        values,
    };
    let original = read_environments(&db).unwrap().remove(0).id;
    let public = values::private::apply(
        &mut db,
        share(
            original,
            BTreeMap::from([("host".into(), "team".into()), ("sa".into(), "mine".into())]),
        ),
    )
    .unwrap();
    let target = values::target(
        &db,
        &VariableTarget::Environment {
            environment_id: public.clone(),
        },
    )
    .unwrap()
    .unwrap();
    values::edit_shared(
        &db,
        &target,
        "sa",
        SharedVariableChange::MakePrivate {
            previous: "mine".into(),
        },
    )
    .unwrap();
    refresh_all(&mut db).unwrap();
    let private = values::private::apply(
        &mut db,
        Action::Move {
            environment_id: public,
        },
    )
    .unwrap();
    assert!(!shared.exists());
    let json = |path: &Path| {
        serde_json::from_slice::<serde_json::Value>(&fs::read(path).unwrap()).unwrap()
    };
    assert_eq!(json(&local), serde_json::json!({"host":"team","sa":"mine"}));
    let again = values::private::apply(
        &mut db,
        share(private, BTreeMap::from([("host".into(), "team".into())])),
    )
    .unwrap();
    assert_eq!(json(&shared), serde_json::json!({"host":"team","sa":null}));
    assert_eq!(json(&local), serde_json::json!({"sa":"mine"}));
    assert_eq!(read_environments(&db).unwrap()[0].id, again);
}

#[test]
fn local_null_blocks_a_public_default_and_can_be_reset_in_both_scopes() {
    use crate::commands::{models::VariableRemoval, variables::load_variable_context};
    let root = Scratch::new();
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let request = add(&mut db, &cid, "Local override", None);
    let env = add_environment(&mut db, &cid, "dev");
    fixtures::variable(&db, &VariableTarget::Global, "token", "fallback");
    let dir = root.0.join(".conductor/variables");
    for (stem, scope, selected) in [
        (
            "collection/collection",
            VariableTarget::Collection {
                collection_id: cid.clone(),
            },
            None,
        ),
        (
            "environments/dev",
            VariableTarget::Environment {
                environment_id: env.clone(),
            },
            Some(env.as_str()),
        ),
    ] {
        fs::write(dir.join(format!("{stem}.json")), br#"{"token":"team"}"#).unwrap();
        fs::write(dir.join(format!("{stem}.local.json")), br#"{"token":null}"#).unwrap();
        refresh_all(&mut db).unwrap();
        let context = load_variable_context(&db, &request, selected).unwrap();
        assert_eq!(context.get("token"), None);
        let rows = read_variables(&db, &scope).unwrap();
        assert_eq!(
            rows[0].presentation.as_ref().unwrap().removal,
            VariableRemoval::UseShared
        );
        let target = values::target(&db, &scope).unwrap().unwrap();
        values::edit(
            &db,
            &[(
                target,
                &VariableChange {
                    target: scope,
                    baseline: Some(rows),
                    upserts: vec![],
                    deletes: vec!["token".into()],
                },
            )],
        )
        .unwrap();
        assert_eq!(
            load_variable_context(&db, &request, selected)
                .unwrap()
                .get("token")
                .as_deref(),
            Some("team")
        );
    }
}

#[test]
fn new_private_keys_append_null_in_file_order_in_both_shared_scopes() {
    let root = Scratch::new();
    let mut db = test_connection();
    let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let environment_id = add_environment(&mut db, &id, "jkl");
    for (scope, path) in [
        (
            VariableTarget::Environment { environment_id },
            "variables/environments/jkl.json",
        ),
        (
            VariableTarget::Collection { collection_id: id },
            values::COLLECTION,
        ),
    ] {
        let file = root.0.join(".conductor").join(path);
        fs::write(&file, br#"{"z":"default","b":null}"#).unwrap();
        refresh_all(&mut db).unwrap();
        let change = VariableChange {
            target: scope.clone(),
            baseline: Some(vec![]),
            deletes: vec![],
            upserts: vec![crate::commands::models::VariableEntry {
                key: "apiUrl".into(),
                value: "private-url".into(),
                enabled: true,
                sensitive: false,
                origin: None,
                presentation: None,
                required_secret: None,
            }],
        };
        let target = values::target(&db, &scope).unwrap().unwrap();
        values::edit(&db, &[(target, &change)]).unwrap();
        assert_eq!(
            fs::read(&file).unwrap(),
            br#"{"z":"default","b":null,"apiUrl":null}"#
        );
        for _ in 0..2 {
            let rows = read_variables(&db, &scope).unwrap();
            assert_eq!(
                rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
                ["z", "b", "apiUrl"]
            );
            assert_eq!(rows[2].value, "private-url");
            refresh_all(&mut db).unwrap();
        }
    }
}
