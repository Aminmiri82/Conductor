use super::*;
use crate::commands::{
    models::{VariableChange, VariableTarget},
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
    assert!(values::edit(
        connection.unchecked_transaction().unwrap(),
        &[(target, &change)]
    )
    .unwrap());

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
    assert!(values::edit(
        connection.unchecked_transaction().unwrap(),
        &[(target, &change)]
    )
    .unwrap());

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
    assert!(!values::edit(
        connection.unchecked_transaction().unwrap(),
        &[(target, &change)]
    )
    .unwrap());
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
    let error = values::set_script_values(
        connection.unchecked_transaction().unwrap(),
        &[(target, "token", "app-write")],
    )
    .unwrap_err();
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

    crate::commands::collections::remove_collection(&connection, &link.collection_id).unwrap();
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
            connection.unchecked_transaction().unwrap(),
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
