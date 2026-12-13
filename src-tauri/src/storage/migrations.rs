use rusqlite::Connection;

use super::StorageError;

/// The current schema, for new databases. Keep it in step with the
/// upgrades below.
const INITIAL_SCHEMA: &str = include_str!("schema/001_initial.sql");
const ENVIRONMENT_COLLECTIONS: &str = include_str!("schema/002_environment_collections.sql");
const REPOSITORY_COLLECTIONS: &str = include_str!("schema/003_repository_collections.sql");

/// Upgrades are keyed on the schema's shape, not `user_version`: earlier
/// builds numbered their own migrations up to 3 before the schema was reset
/// to `001_initial.sql`, so a version number says nothing about the tables.
pub fn run(connection: &Connection) -> Result<(), StorageError> {
    let current_version =
        connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;

    if current_version < 1 {
        let tx = connection.unchecked_transaction()?;
        tx.execute_batch(INITIAL_SCHEMA)?;
        tx.pragma_update(None, "user_version", 1)?;
        tx.commit()?;
        return Ok(());
    }

    let (has_environment_owner, has_repository_links, has_private_files, has_transitions, has_positions) = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('environments') WHERE name = 'collection_id'),
                EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'repository_links'),
                EXISTS(SELECT 1 FROM pragma_table_info('environments') WHERE name = 'private_file'),
                EXISTS(SELECT 1 FROM pragma_table_info('variables') WHERE name = 'required_secret'),
                EXISTS(SELECT 1 FROM pragma_table_info('repository_variables') WHERE name = 'position')",
        [],
        |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?, row.get::<_,bool>(2)?,row.get::<_,bool>(3)?,row.get::<_,bool>(4)?)),
    )?;
    if !has_environment_owner {
        rebuild_without_foreign_keys(
            connection,
            "environment_collections",
            ENVIRONMENT_COLLECTIONS,
        )?;
    }

    if !has_repository_links {
        let tx = connection.unchecked_transaction()?;
        tx.execute_batch(REPOSITORY_COLLECTIONS)?;
        tx.commit()?;
    }

    if !has_private_files {
        let tx = connection.unchecked_transaction()?;
        tx.execute_batch(include_str!("schema/004_private_environments.sql"))?;
        tx.commit()?;
    }
    if !has_transitions {
        let tx = connection.unchecked_transaction()?;
        tx.execute_batch(include_str!("schema/005_environment_transitions.sql"))?;
        tx.commit()?;
    }
    if !has_positions {
        let tx = connection.unchecked_transaction()?;
        tx.execute_batch(
            "ALTER TABLE repository_variables ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
                          UPDATE repository_links SET watch_stamp=NULL;",
        )?;
        tx.commit()?;
    }
    Ok(())
}

/// SQLite's procedure for changing a table other tables reference: foreign
/// keys off (only possible outside a transaction), rebuild in a transaction,
/// check every reference still holds, then turn them back on.
fn rebuild_without_foreign_keys(
    connection: &Connection,
    name: &str,
    migration: &str,
) -> Result<(), StorageError> {
    connection.pragma_update(None, "foreign_keys", "OFF")?;
    let result = (|| {
        connection.execute_batch("BEGIN")?;
        connection.execute_batch(migration)?;
        let broken: i64 =
            connection.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })?;
        if broken > 0 {
            return Err(StorageError::InvalidInput(format!(
                "migration {name} left {broken} broken references"
            )));
        }
        connection.execute_batch("COMMIT")?;
        Ok(())
    })();
    if result.is_err() {
        // Leaves the database as it was.
        let _ = connection.execute_batch("ROLLBACK");
    }
    connection.pragma_update(None, "foreign_keys", "ON")?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrading_preserves_linked_and_ordinary_values_without_adding_requirements() {
        let db = crate::storage::test_connection();
        db.execute_batch("ALTER TABLE environments DROP COLUMN archived_path;
            ALTER TABLE variables DROP COLUMN required_secret;
            ALTER TABLE repository_variables DROP COLUMN local_required;
            ALTER TABLE repository_variables DROP COLUMN position;
            ALTER TABLE repository_links DROP COLUMN pending_changes;
            INSERT INTO collections (id, name, created_at, updated_at) VALUES ('a', 'A', '', '');
            INSERT INTO repository_links(collection_id, root, manifest_id) VALUES ('a', '/test', 'manifest');
            INSERT INTO repository_variables(collection_id, scope_id, key, value, enabled, sensitive, local, required_secret)
                VALUES ('a', 'a', 'token', 'secret', 1, 1, 1, 1);
            INSERT INTO variables(scope, key, current_value, created_at, updated_at)
                VALUES ('global', 'test', 'kept', '', '');").unwrap();
        run(&db).unwrap();
        run(&db).unwrap();
        assert!(db
            .query_row(
                "SELECT current_value='kept' AND NOT v.required_secret
            AND r.value='secret' AND r.required_secret AND NOT r.local_required AND r.position=0
            FROM variables v CROSS JOIN repository_variables r",
                [],
                |row| row.get::<_, bool>(0)
            )
            .unwrap());
    }

    #[test]
    fn private_file_upgrade_keeps_existing_environments_shared() {
        let db = Connection::open_in_memory().unwrap();
        run(&db).unwrap();
        db.execute_batch("ALTER TABLE environments DROP COLUMN private_file;")
            .unwrap();
        let collection = crate::fixtures::collection(&db);
        let id = crate::fixtures::environment(&db, &collection);
        run(&db).unwrap();
        run(&db).unwrap();
        assert!(db
            .query_row(
                "SELECT private_file IS NULL FROM environments WHERE id=?",
                [id],
                |r| r.get::<_, bool>(0)
            )
            .unwrap());
    }

    #[test]
    fn initialization_recovers_if_the_schema_was_written_before_the_version() {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(INITIAL_SCHEMA).unwrap();
        connection
            .execute(
                "INSERT INTO collections (id, name, created_at, updated_at)
                      VALUES ('kept', 'Existing collection', '', '')",
                [],
            )
            .unwrap();

        run(&connection).unwrap();

        let (version, name): (i64, String) = connection
            .query_row(
                "SELECT user_version, name FROM pragma_user_version, collections WHERE id = 'kept'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((version, name.as_str()), (1, "Existing collection"));
    }

    #[test]
    fn initialization_leaves_no_partial_schema_when_a_statement_fails() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE repository_request_groups (unexpected TEXT)")
            .unwrap();

        assert!(run(&connection).is_err());

        let (version, collections_exist): (i64, bool) = connection
            .query_row(
                "SELECT user_version, EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'collections')
                 FROM pragma_user_version",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((version, collections_exist), (0, false));
    }

    fn database_before_repository_links() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(INITIAL_SCHEMA)
            .and_then(|()| {
                connection.execute_batch(
                    "DROP TABLE repository_variables;
                     ALTER TABLE environments DROP COLUMN archived_path;
                     ALTER TABLE variables DROP COLUMN required_secret;
                     DROP TABLE repository_pending_publishes;
                     ALTER TABLE environments DROP COLUMN private_file;
                     ALTER TABLE environments DROP COLUMN archived;
                     DROP TABLE repository_request_groups;
                     DROP TABLE repository_files;
                     DROP TABLE repository_links;
                     PRAGMA user_version = 1;",
                )
            })
            .unwrap();
        connection
    }

    /// A database from before environments belonged to collections: the
    /// current schema with the old shared table put back, at the version
    /// number an earlier build left (as high as 3).
    fn shared_environments_database(user_version: i64) -> Connection {
        let connection = database_before_repository_links();
        connection
            .execute_batch(&format!(
                "DROP TABLE environments;
                     CREATE TABLE environments (
                         id TEXT PRIMARY KEY,
                         name TEXT NOT NULL,
                         created_at TEXT NOT NULL,
                         updated_at TEXT NOT NULL
                     );
                     PRAGMA user_version = {user_version};"
            ))
            .unwrap();
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .unwrap();
        connection
    }

    #[test]
    fn a_shared_environment_is_copied_into_every_collection_with_its_variables() {
        let connection = shared_environments_database(3);
        connection
            .execute_batch(
                "INSERT INTO collections (id, name, created_at, updated_at)
                 VALUES ('a', 'A', '', ''), ('b', 'B', '', '');
                 INSERT INTO environments (id, name, created_at, updated_at)
                 VALUES ('staging', 'Staging', '', '');
                 INSERT INTO variables
                     (scope, environment_id, key, current_value, sensitive, created_at, updated_at)
                 VALUES ('environment', 'staging', 'token', 'secret', 1, '', ''),
                        ('environment', 'staging', 'host', 'h', 0, '', '');
                 INSERT INTO variables (scope, collection_id, key, current_value, created_at, updated_at)
                 VALUES ('collection', 'a', 'kept', 'yes', '', '');",
            )
            .unwrap();

        run(&connection).unwrap();

        let copies = connection
            .prepare(
                "SELECT environments.collection_id, environments.name,
                        group_concat(variables.key || '=' || variables.current_value
                                     || ':' || variables.sensitive, ',')
                 FROM environments
                 JOIN (SELECT * FROM variables ORDER BY key) AS variables
                     ON variables.environment_id = environments.id
                 GROUP BY environments.id
                 ORDER BY environments.collection_id",
            )
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let expected = |collection: &str| {
            (
                collection.to_string(),
                "Staging".to_string(),
                "host=h:0,token=secret:1".to_string(),
            )
        };
        assert_eq!(copies, [expected("a"), expected("b")]);

        let others: Vec<String> = connection
            .prepare("SELECT key FROM variables WHERE scope != 'environment'")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(others, ["kept"]);

        // The next start finds the new shape and changes nothing.
        run(&connection).unwrap();
        let environments: i64 = connection
            .query_row("SELECT count(*) FROM environments", [], |row| row.get(0))
            .unwrap();
        assert_eq!(environments, 2);
    }

    /// The path a real start takes: a database file left by an earlier
    /// build is upgraded by `Database::open`, and a later start keeps it.
    #[test]
    fn an_old_database_file_is_upgraded_on_open_and_survives_a_restart() {
        let directory =
            std::env::temp_dir().join(format!("conductor-old-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let old = shared_environments_database(3);
        old.execute_batch(
            "INSERT INTO collections (id, name, created_at, updated_at) VALUES ('a', 'A', '', '');
             INSERT INTO environments (id, name, created_at, updated_at) VALUES ('e', 'E', '', '');
             INSERT INTO variables
                 (scope, environment_id, key, current_value, created_at, updated_at)
             VALUES ('environment', 'e', 'k', 'v', '', '');",
        )
        .unwrap();
        old.execute(
            "VACUUM INTO ?",
            [directory.join("conductor.sqlite3").to_str().unwrap()],
        )
        .unwrap();

        let rows = || {
            crate::storage::Database::open(&directory)
                .unwrap()
                .with_read_connection(|connection| {
                    Ok(connection.query_row(
                        "SELECT environments.collection_id, variables.key, variables.current_value
                         FROM environments JOIN variables ON variables.environment_id = environments.id",
                        [],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
                    )?)
                })
                .unwrap()
        };
        let expected = ("a".to_string(), "k".to_string(), "v".to_string());
        assert_eq!(rows(), expected);
        assert_eq!(rows(), expected);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_migrated_environment_is_deleted_with_its_collection() {
        let connection = shared_environments_database(1);
        connection
            .execute_batch(
                "INSERT INTO collections (id, name, created_at, updated_at) VALUES ('a', 'A', '', '');
                 INSERT INTO environments (id, name, created_at, updated_at) VALUES ('e', 'E', '', '');
                 INSERT INTO variables
                     (scope, environment_id, key, current_value, created_at, updated_at)
                 VALUES ('environment', 'e', 'k', 'v', '', '');",
            )
            .unwrap();
        run(&connection).unwrap();

        connection
            .execute("DELETE FROM collections WHERE id = 'a'", [])
            .unwrap();

        let left: i64 = connection
            .query_row(
                "SELECT (SELECT count(*) FROM environments) + (SELECT count(*) FROM variables)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn repository_migration_preserves_existing_collection_data() {
        let connection = database_before_repository_links();
        connection
            .execute_batch(
                "PRAGMA foreign_keys = ON;
                     INSERT INTO collections (id, name, created_at, updated_at)
                     VALUES ('col', 'Before', '', '');
                     INSERT INTO requests (id, collection_id, method, url, created_at, updated_at)
                     VALUES ('req', 'col', 'GET', '{{host}}', '', '');
                     INSERT INTO collection_nodes
                         (id, collection_id, sort_order, kind, name, request_id, created_at, updated_at)
                     VALUES ('node', 'col', 1, 'request', 'Request', 'req', '', '');
                     INSERT INTO environments (id, collection_id, name, created_at, updated_at)
                     VALUES ('env', 'col', 'Staging', '', '');
                     INSERT INTO variables
                         (scope, environment_id, key, current_value, sensitive, created_at, updated_at)
                     VALUES ('environment', 'env', 'token', 'private', 1, '', '');",
            )
            .unwrap();

        run(&connection).unwrap();
        run(&connection).unwrap();

        let stored: (String, String, String, i64, bool) = connection
            .query_row(
                "SELECT collections.name, requests.url, variables.current_value,
                        variables.sensitive, environments.archived
                 FROM collections
                 JOIN collection_nodes ON collection_nodes.collection_id = collections.id
                 JOIN requests ON requests.id = collection_nodes.request_id
                 JOIN environments ON environments.collection_id = collections.id
                 JOIN variables ON variables.environment_id = environments.id",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            stored,
            (
                "Before".to_string(),
                "{{host}}".to_string(),
                "private".to_string(),
                1,
                false,
            )
        );
    }
}
