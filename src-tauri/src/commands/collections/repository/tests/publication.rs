use super::*;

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
    let path = paths::list(&root.0, "variables/environments")
        .unwrap()
        .into_iter()
        .find(|path| !paths::private_filename(path))
        .unwrap();
    let shared = format::parse_variables(&paths::read(&root.0, &path).unwrap().unwrap()).unwrap();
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
