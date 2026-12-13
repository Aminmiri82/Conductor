//! Reconstruct shared JSON from the current SQLite workspace.
use super::super::{
    files::{
        format::{self, Environment, Folder, Manifest, Request},
        paths, validation,
    },
    input,
    linking::credentials::Credentials,
    remote_id, values,
};
use super::{request_key, Entity, File, Files, StoredFiles, MANIFEST};
use crate::storage::StorageError;
use rusqlite::{Connection, OptionalExtension, Row};
use serde::{de::DeserializeOwned, Deserialize};
use std::{collections::HashSet, path::Path};
use uuid::Uuid;

// Project only shared data. Local overrides are never serialized here.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in super::super) struct Placement<'a> {
    pub parent_id: Option<&'a str>,
    #[serde(default)]
    move_generation: u32,
}

const REQUEST_PROJECTION: &str = "SELECT n.id, n.parent_id, n.name, n.sort_order, n.auth_json,
            r.id, r.method, r.url, r.headers_json, r.query_json, r.path_params_json,
            r.auth_json, r.body_json, r.pre_request_script_json, r.test_script_json
     FROM collection_nodes n LEFT JOIN requests r ON r.id = n.request_id";

fn project_request(
    row: &Row<'_>,
    connection: &Connection,
    id: &str,
    previous: Option<Placement<'_>>,
    collection_name: Option<&str>,
    credentials: Option<&mut Credentials>,
) -> Result<Request, StorageError> {
    let parent_node_id: Option<String> = row.get(1)?;
    let parent_id = parent_node_id.as_deref().map(|id| remote_id(id).into());
    let move_generation = match previous {
        Some(previous) if previous.parent_id != parent_id.as_deref() => previous
            .move_generation
            .checked_add(1)
            .ok_or_else(|| input("Request move generation is exhausted."))?,
        Some(previous) => previous.move_generation,
        None => 0,
    };
    let mut request = Request {
        id: remote_id(id).into(),
        parent_id,
        move_generation,
        name: row.get(2)?,
        position: row.get(3)?,
        method: row.get(6)?,
        url: row.get(7)?,
        headers: decode(row.get(8)?)?,
        query: decode(row.get(9)?)?,
        path_params: decode(row.get(10)?)?,
        auth: format::project_auth(decode_optional(row.get(11)?)?),
        body: decode_optional(row.get(12)?)?,
        pre_request_script: decode_optional(row.get(13)?)?,
        test_script: decode_optional(row.get(14)?)?,
    };
    if let Some(credentials) = credentials {
        credentials.request(&mut request);
    }
    if let Err(error) = validation::validate_request(&mut request) {
        let folder: Option<String> = connection
            .query_row(
                "SELECT name FROM collection_nodes WHERE id = ?",
                [parent_node_id],
                |row| row.get(0),
            )
            .optional()?;
        let collection_name = match (folder, collection_name) {
            (Some(folder), _) => folder,
            (None, Some(name)) => name.into(),
            (None, None) => connection.query_row(
                "SELECT c.name FROM collections c JOIN requests r ON r.collection_id = c.id WHERE r.id = ?",
                [id],
                |row| row.get(0),
            )?,
        };
        return Err(input(format!(
            "Request {:?} in {collection_name:?}: {error}",
            request.name
        )));
    }
    Ok(request)
}

pub(in super::super) fn project_one_request(
    connection: &Connection,
    id: &str,
    previous: Placement<'_>,
) -> Result<Request, StorageError> {
    let mut statement =
        connection.prepare_cached(&format!("{REQUEST_PROJECTION} WHERE n.request_id = ?"))?;
    let mut rows = statement.query([id])?;
    let row = rows
        .next()?
        .ok_or_else(|| input("The request was removed."))?;
    project_request(row, connection, id, Some(previous), None, None)
}

pub(in super::super) enum Projection<'a> {
    Publish(&'a mut Credentials),
    Linked(&'a Path),
}

pub(in super::super) fn project(
    connection: &Connection,
    collection_id: &str,
    manifest_id: &str,
    stored: &StoredFiles,
    target: Projection<'_>,
) -> Result<Files, StorageError> {
    let (mut root, mut credentials) = match target {
        Projection::Publish(credentials) => (None, Some(credentials)),
        Projection::Linked(root) => (Some(root), None),
    };
    let (name, auth): (String, Option<String>) = connection.query_row(
        "SELECT name, auth_json FROM collections WHERE id = ?",
        [collection_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let shared = values::projection(connection, collection_id, collection_id)?;
    let mut manifest = Manifest {
        conductor_format: format::READABLE_FORMAT,
        id: manifest_id.to_string(),
        name,
        auth: format::project_auth(decode_optional(auth)?),
        folders: Vec::new(),
        values: shared.values,
        secrets: shared.secrets,
        order: shared.order,
    };

    let mut files = Files::new();
    let mut nodes = connection.prepare(&format!(
        "{REQUEST_PROJECTION} WHERE n.collection_id = ? ORDER BY n.id"
    ))?;
    let mut rows = nodes.query([collection_id])?;
    while let Some(row) = rows.next()? {
        if let Some(id) = row.get::<_, Option<String>>(5)? {
            let placement = stored
                .get(&request_key(remote_id(&id)))
                .map(|file| serde_json::from_slice(&file.contents))
                .transpose()?;
            let request = project_request(
                row,
                connection,
                &id,
                placement,
                Some(&manifest.name),
                credentials.as_deref_mut(),
            )?;
            put_request(&mut files, request)?;
        } else {
            let id: String = row.get(0)?;
            let parent_node_id: Option<String> = row.get(1)?;
            manifest.folders.push(Folder {
                id: remote_id(&id).into(),
                parent_id: parent_node_id.as_deref().map(|id| remote_id(id).into()),
                name: row.get(2)?,
                position: row.get(3)?,
                auth: format::project_auth(decode_optional(row.get(4)?)?),
            });
        }
    }
    if let Some(credentials) = credentials {
        credentials.auth(&manifest.name, collection_id, &mut manifest.auth);
        for folder in &mut manifest.folders {
            credentials.auth(&folder.name, &folder.id, &mut folder.auth);
        }
        manifest.secrets.extend(credentials.values.keys().cloned());
    }
    let folder_ids: HashSet<_> = manifest
        .folders
        .iter()
        .map(|folder| folder.id.as_str())
        .collect();
    for file in files.values() {
        if let Entity::Request(request) = &file.entity {
            if request
                .parent_id
                .as_deref()
                .is_some_and(|parent| !folder_ids.contains(parent))
            {
                return Err(input("Choose a folder as the request's parent."));
            }
        }
    }
    validation::validate_manifest(&manifest)?;
    put(&mut files, MANIFEST.into(), Entity::Manifest(manifest))?;

    let mut slugs = paths::Slugs::default();
    for path in stored
        .keys()
        .filter(|path| path.starts_with("variables/environments/"))
    {
        if let Some(stem) = path.strip_suffix(".json") {
            slugs.reserve(stem);
        }
    }
    let mut environments = connection.prepare(
        "SELECT e.id, e.name, f.path FROM environments e
         LEFT JOIN repository_files f ON f.kind = 'environment'
            AND f.entity_id = e.id AND f.collection_id = e.collection_id
         WHERE e.collection_id = ? AND e.archived = 0 AND e.private_file IS NULL ORDER BY e.id",
    )?;
    let mut rows = environments.query([collection_id])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let shared = values::projection(connection, collection_id, &id)?;
        let environment = Environment {
            id: Uuid::parse_str(remote_id(&id))
                .map_err(|_| StorageError::InvalidInput("Invalid environment ID.".into()))?
                .to_string(),
            name: row.get(1)?,
            values: shared.values,
            secrets: shared.secrets,
            order: shared.order,
        };
        validation::validate_environment(&environment)?;
        let path = if let Some(path) = row.get::<_, Option<String>>(2)? {
            path
        } else {
            if let Some(root) = root.take() {
                for path in paths::list(root, "variables/environments")? {
                    if let Some(stem) = path.to_ascii_lowercase().strip_suffix(".json") {
                        slugs.reserve(stem);
                    }
                }
                values::reserve_environment_paths(root, &mut slugs)?;
            }
            slugs.file("variables/environments", &environment.name)
        };
        put(&mut files, path, Entity::Environment(environment))?;
    }
    Ok(files)
}

pub(in super::super) fn put_request(
    files: &mut Files,
    request: Request,
) -> Result<(), StorageError> {
    put(
        files,
        request_key(&request.id),
        Entity::Request(Box::new(request)),
    )
}

pub(in super::super) fn put(
    files: &mut Files,
    path: String,
    entity: Entity,
) -> Result<(), StorageError> {
    let contents = entity.encode()?;
    files.insert(path, File { contents, entity });
    Ok(())
}

fn decode<T: DeserializeOwned>(value: String) -> Result<T, StorageError> {
    Ok(serde_json::from_str(&value)?)
}

fn decode_optional<T: DeserializeOwned>(value: Option<String>) -> Result<Option<T>, StorageError> {
    value.map(decode).transpose()
}
