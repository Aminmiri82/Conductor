use super::*;
use crate::commands::{
    models::{SharedVariableChange, VariableTarget},
    variables::{read_environments, read_variables},
};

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
            &mut connection,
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
            &mut connection,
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
        &mut connection,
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
        &mut connection,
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
        &mut connection,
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
            &mut connection,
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
            &mut connection,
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
    let mut make_private = |previous: &str| {
        values::edit_shared(
            &mut db,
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
        &mut connection,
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
        &mut connection,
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
        db.unchecked_transaction().unwrap(),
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
    assert!(paths::list(&root.0, "variables/environments")
        .unwrap()
        .iter()
        .all(|p| paths::private_filename(p)));
    assert!(dir.join("variables/environments/local.local.json").exists());
}
