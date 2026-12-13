use super::*;
use crate::commands::{
    models::{SharedVariableChange, VariableChange, VariableTarget},
    variables::{read_environments, read_variables},
};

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
        &mut db,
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
    let mut remove = |previous: &str| {
        values::edit_shared(
            &mut db,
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
        &mut db,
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
            db.unchecked_transaction().unwrap(),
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
        values::edit(db.unchecked_transaction().unwrap(), &[(target, &change)]).unwrap();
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
