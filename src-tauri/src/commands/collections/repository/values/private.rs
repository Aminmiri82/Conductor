use super::super::{read_link, refresh_locked, Changes, Delivery, Watch};
use super::*;
use crate::commands::models::PrivateEnvironmentAction as Action;

pub(in super::super) fn id(cid: &str, path: &str) -> String {
    format!("{cid}/private/{path}")
}

// Every local file without a shared sibling is a complete environment.
// Keep its bytes out of repository_files and the shared projection.
pub(in super::super) fn cache(
    connection: &Connection,
    cid: &str,
    files: &Files,
    local: &LocalValues,
    changes: &mut Changes,
) -> Result<(), StorageError> {
    let mut statement=connection.prepare(
        "SELECT id, private_file FROM environments WHERE collection_id=? AND private_file IS NOT NULL"
    )?;
    let mut old = statement
        .query_map([cid], |row| {
            Ok((row.get::<_, String>(1)?, row.get::<_, String>(0)?))
        })?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let now = chrono::Utc::now().to_rfc3339();
    for (stem, entries) in &local.environments {
        if files.contains_key(&format!("{ENVIRONMENTS}/{stem}.json")) {
            continue;
        }
        let path = local_path(Some(stem));
        old.remove(&path);
        let scope = id(cid, &path);
        let name = local.names.get(stem).unwrap_or(stem);
        if connection.execute(
            "INSERT INTO environments(id, collection_id, name, private_file, created_at, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, updated_at=excluded.updated_at
             WHERE name IS NOT excluded.name",
            params![scope,cid,name,path,now],
        )?>0 {changes.environments.push(scope.clone());}
        changes.variables |= cache_scope(
            connection,
            cid,
            &scope,
            &BTreeMap::new(),
            &BTreeSet::new(),
            Some(&entries.0),
            None,
        )?;
    }
    for scope in old.into_values() {
        connection.execute(
            "DELETE FROM repository_variables WHERE scope_id=?",
            [&scope],
        )?;
        connection.execute("DELETE FROM environments WHERE id=?", [&scope])?;
        changes.environments.push(scope);
        changes.variables = true;
    }
    Ok(())
}

fn create(root: &Path, name: &str, mut entries: Entries) -> Result<String, StorageError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(input("Enter an environment name."));
    }
    let mut slugs = format::Slugs::default();
    for path in format::list(root, ENVIRONMENTS)? {
        if let Some(base) = path
            .strip_suffix(".local.json")
            .or_else(|| path.strip_suffix(".json"))
        {
            slugs.reserve(base);
        }
    }
    let path = local_path(Some(environment_stem(&slugs.file(ENVIRONMENTS, name))));
    if name != private_stem(&path) {
        entries.insert("$name".into(), LocalValue::Plain(name.into()));
    }
    write_file(root, &path, None, &Entries::new(), &entries)?;
    Ok(path)
}

pub(crate) fn apply(connection: &mut Connection, action: Action) -> Result<String, StorageError> {
    let scope = match &action {
        Action::Create { collection_id, .. } => VariableTarget::Collection {
            collection_id: collection_id.clone(),
        },
        Action::Copy { environment_id, .. }
        | Action::Share { environment_id, .. }
        | Action::Move { environment_id }
        | Action::Rename { environment_id, .. }
        | Action::Delete { environment_id } => VariableTarget::Environment {
            environment_id: environment_id.clone(),
        },
    };
    let target =
        target(connection, &scope)?.ok_or_else(|| input("Choose a repository collection."))?;
    let root = &target.root;
    let cid = &target.collection_id;
    let _lock = lock_root(root)?;
    read_manifest(root, Some(&target.manifest_id))?;
    let link = read_link(connection, cid)?.ok_or_else(|| input("Repository disconnected."))?;
    ensure_ignore(root)?;
    let mut shared_id = None;
    let deleting = matches!(action, Action::Delete { .. });
    let file = if let Some(file) = target.private_file.as_deref() {
        check_standalone(root, file)?;
        let (bytes, mut entries) = read_file(root, file)?;
        let bytes = bytes.ok_or_else(|| input("Private environment no longer exists."))?;
        match action {
            Action::Copy { name, .. } => {
                entries.remove("$name");
                create(root, &name, entries)?
            }
            Action::Share {
                name, keys, values, ..
            } => {
                let stem = private_stem(file);
                let actual = entries.get("$name").map_or(stem, |n| n.fields().0);
                if name != actual {
                    return Err(input(
                        "The environment name changed. Refresh and try again.",
                    ));
                }
                check_private(root, &[file])?;
                let mut remaining = entries.clone();
                remaining.remove("$name");
                if !remaining.keys().eq(keys.iter()) {
                    return Err(input("Variable names changed. Review them again."));
                }
                for (key, value) in &values {
                    if !format::valid_variable_key(key)
                        || entries.get(key).map(|v| v.fields().0) != Some(value.as_str())
                    {
                        return Err(input(format!(
                            "The value for {key:?} changed. Review it again."
                        )));
                    }
                    remaining.remove(key);
                }
                let env = format::Environment {
                    id: uuid::Uuid::new_v4().to_string(),
                    name,
                    values,
                    secrets: remaining.keys().cloned().collect(),
                };
                format::validate_environment(&env)?;
                let shared = format!("{ENVIRONMENTS}/{stem}.json");
                if format::read(root, file)?.as_deref() != Some(&bytes) {
                    return Err(input("Local values changed. Review them again."));
                }
                format::replace(root, &shared, None, Some(&format::encode(&env)?))?;
                format::sync_directories(root, [shared.as_str()])?;
                write_override(root, file, Some(&bytes), &entries, &remaining)?;
                shared_id = Some(local_id(cid, &env.id));
                file.into()
            }
            Action::Delete { .. } => {
                format::replace(root, file, Some(&bytes), None)?;
                format::sync_directories(root, [file])?;
                file.into()
            }
            Action::Rename { name, .. } if !name.trim().is_empty() => {
                let before = entries.clone();
                entries.insert("$name".into(), LocalValue::Plain(name.trim().into()));
                write_file(root, file, Some(&bytes), &before, &entries)?;
                file.into()
            }
            _ => return Err(input("Invalid private environment action.")),
        }
    } else if let Action::Create { name, .. } = action {
        create(root, &name, Entries::new())?
    } else {
        let paths = environment_paths(connection, cid)?;
        let (path, bytes, env) = target.read_environment(&paths)?;
        let stem = environment_stem(path);
        let local = local_path(Some(stem));
        let (prior, overrides) = read_file(root, &local)?;
        let mut entries: Entries = env
            .values
            .into_iter()
            .map(|(key, value)| (key, LocalValue::Plain(value)))
            .collect();
        entries.extend(overrides.clone());
        for key in env.secrets {
            let (value, enabled, _) = entries
                .get(&key)
                .map(LocalValue::fields)
                .unwrap_or(("", true, true));
            entries.insert(key, LocalValue::required(value.into(), enabled));
        }
        match action {
            Action::Copy { name, .. } => {
                entries.remove("$name");
                create(root, &name, entries)?
            }
            Action::Move { .. } => {
                check_private(root, &[&local])?;
                if env.name != stem {
                    entries.insert("$name".into(), LocalValue::Plain(env.name));
                } else {
                    entries.remove("$name");
                }
                // Until the shared file is removed this is a recoverable override.
                write_file(root, &local, prior.as_deref(), &overrides, &entries)?;
                format::replace(root, path, Some(&bytes), None)?;
                format::sync_directories(root, [path])?;
                local
            }
            _ => return Err(input("Choose a private environment.")),
        }
    };
    let (_, watch) = refresh_locked(
        connection,
        cid,
        &link,
        Watch::read(root),
        Delivery::Deferred,
    )?;
    let result = shared_id.unwrap_or_else(|| id(cid, &file));
    if watch.is_none()
        || (!deleting
            && !connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM environments WHERE id=?)",
                [&result],
                |r| r.get::<_, bool>(0),
            )?)
    {
        return Err(input(
            "Environment changed on disk. Check repository issues and refresh.",
        ));
    }
    Ok(result)
}

pub(super) fn check_standalone(root: &Path, file: &str) -> Result<(), StorageError> {
    if !format::private_filename(file)
        || file == LOCAL
        || format::read(root, &format!("{ENVIRONMENTS}/{}.json", private_stem(file)))?.is_some()
    {
        return Err(input(
            "Environment changed on disk. Refresh before editing.",
        ));
    }
    check_private(root, &[file])
}
