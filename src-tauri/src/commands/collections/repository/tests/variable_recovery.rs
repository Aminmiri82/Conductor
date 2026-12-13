use super::*;
use crate::commands::{
    models::{SharedVariableChange, VariableTarget},
    variables::read_environments,
};

fn fail_cache_write(db: &Connection) {
    db.execute_batch(
        "CREATE TEMP TRIGGER fail_watch BEFORE UPDATE OF watch_stamp ON repository_links
         BEGIN SELECT RAISE(ABORT, 'cache write failed'); END;",
    )
    .unwrap();
}

#[test]
fn failed_share_keeps_the_value_private_and_restores_original_formatting() {
    let root = Scratch::new();
    let mut db = test_connection();
    let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let shared = root.0.join(".conductor").join(values::COLLECTION);
    let local = root.0.join(".conductor").join(values::LOCAL);
    let original = br#"{ "token" : "private" }"#;
    let placeholder = br#"{ "token" : null }"#;
    fs::write(&shared, placeholder).unwrap();
    fs::write(&local, original).unwrap();
    refresh_all(&mut db).unwrap();
    let target = values::target(
        &db,
        &VariableTarget::Collection {
            collection_id: id.clone(),
        },
    )
    .unwrap()
    .unwrap();
    let preview = values::preview_share(&db, &target, "token").unwrap();
    fail_cache_write(&db);
    let error = values::edit_shared(
        &mut db,
        &target,
        "token",
        SharedVariableChange::MakeShared { preview },
    )
    .unwrap_err();
    assert!(error.to_string().contains("cache write failed"));
    assert_eq!(fs::read(shared).unwrap(), placeholder);
    assert_eq!(fs::read(local).unwrap(), original);
    assert_eq!(private_token(&db, &id).as_deref(), Some("private"));
}

#[test]
fn failed_environment_rename_restores_both_siblings_and_the_active_environment() {
    use crate::commands::models::PrivateEnvironmentAction;
    let root = Scratch::new();
    let mut db = test_connection();
    let cid = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let environment_id = add_environment(&mut db, &cid, "Dev");
    let dir = root.0.join(".conductor/variables/environments");
    let shared = fs::read(dir.join("dev.json")).unwrap();
    fs::write(dir.join("dev.local.json"), QA_PRIVATE_BYTES).unwrap();
    refresh_all(&mut db).unwrap();
    fail_cache_write(&db);
    let error = values::private::apply(
        &mut db,
        PrivateEnvironmentAction::Rename {
            environment_id: environment_id.clone(),
            name: "QA".into(),
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("cache write failed"));
    assert_eq!(fs::read(dir.join("dev.json")).unwrap(), shared);
    assert_eq!(
        fs::read(dir.join("dev.local.json")).unwrap(),
        QA_PRIVATE_BYTES
    );
    assert!(!dir.join("qa.json").exists());
    assert!(!dir.join("qa.local.json").exists());
    assert_eq!(read_environments(&db).unwrap()[0].id, environment_id);
}

#[test]
fn failed_script_cache_update_preserves_the_original_private_file() {
    let root = Scratch::new();
    let mut db = test_connection();
    let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
    let path = root.0.join(".conductor").join(values::LOCAL);
    let original = br#"{ "token" : "old" }"#;
    fs::write(&path, original).unwrap();
    refresh_all(&mut db).unwrap();
    db.execute_batch(
        "CREATE TEMP TRIGGER fail_value BEFORE UPDATE ON repository_variables
         BEGIN SELECT RAISE(ABORT, 'cache write failed'); END;",
    )
    .unwrap();
    let target = values::target(
        &db,
        &VariableTarget::Collection {
            collection_id: id.clone(),
        },
    )
    .unwrap()
    .unwrap();
    let error = values::set_script_values(
        db.unchecked_transaction().unwrap(),
        &[(target, "token", "new")],
    )
    .unwrap_err();
    assert!(error.to_string().contains("cache write failed"));
    assert_eq!(fs::read(path).unwrap(), original);
    assert_eq!(private_token(&db, &id).as_deref(), Some("old"));
}
