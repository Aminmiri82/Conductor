//! Semantic checks shared by the reader and the writer.
use super::super::input as invalid;
use super::{
    format::{Environment, Manifest, Request, READABLE_FORMAT},
    MAX_FOLDERS, MAX_FOLDER_DEPTH,
};
use crate::{
    commands::models::{AuthConfig, KeyValue},
    storage::StorageError,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

const MAX_POSITION: i64 = 9_007_199_254_740_991;

pub(in super::super) fn validate_manifest(manifest: &Manifest) -> Result<(), StorageError> {
    if manifest.conductor_format != READABLE_FORMAT {
        return Err(invalid(format!(
            "unsupported conductorFormat {}",
            manifest.conductor_format
        )));
    }
    validate_identity(&manifest.id, &manifest.name)?;
    validate_shared(&manifest.values, &manifest.secrets)?;
    validate_auth(manifest.auth.as_ref())
        .map_err(|error| invalid(format!("Collection {}: {error}", manifest.name)))?;
    if manifest.folders.len() > MAX_FOLDERS {
        return Err(invalid("collection has too many folders"));
    }

    let mut parents = HashMap::with_capacity(manifest.folders.len());
    for folder in &manifest.folders {
        validate_identity(&folder.id, &folder.name)?;
        validate_position(folder.position)?;
        validate_auth(folder.auth.as_ref())
            .map_err(|error| invalid(format!("Folder {}: {error}", folder.name)))?;
        if parents
            .insert(folder.id.as_str(), folder.parent_id.as_deref())
            .is_some()
        {
            return Err(invalid(format!("duplicate folder ID {}", folder.id)));
        }
    }
    for folder in &manifest.folders {
        let mut parent = folder.parent_id.as_deref();
        for _ in 1..MAX_FOLDER_DEPTH {
            let Some(id) = parent else {
                break;
            };
            parent = *parents
                .get(id)
                .ok_or_else(|| invalid(format!("folder {} has no parent {id}", folder.id)))?;
        }
        if parent.is_some() {
            return Err(invalid(format!(
                "folder {} has a parent cycle or exceeds {MAX_FOLDER_DEPTH} levels",
                folder.id
            )));
        }
    }
    Ok(())
}

pub(in super::super) fn validate_request(request: &mut Request) -> Result<(), StorageError> {
    validate_identity(&request.id, &request.name)?;
    validate_position(request.position)?;
    if let Some(parent_id) = &request.parent_id {
        validate_id(parent_id)?;
    }
    reqwest::Method::from_bytes(request.method.as_bytes())
        .map_err(|_| invalid("request method must be an HTTP token"))?;
    validate_auth(request.auth.as_ref())?;
    for header in &request.headers {
        if let Some(reference) = header_credential(header) {
            if !reference.is_empty() && !references_only(reference) {
                return Err(invalid(format!(
                    "{} must use a variable reference, for example {{{{token}}}}.",
                    header.key.trim()
                )));
            }
        }
    }
    if let Some(body) = &mut request.body {
        for field in &mut body.form_data {
            field.file_path = None;
        }
        if let Some(file) = &mut body.file {
            file.path = None;
        }
    }
    for script in [
        request.pre_request_script.as_mut(),
        request.test_script.as_mut(),
    ]
    .into_iter()
    .flatten()
    {
        script.sort_all_objects();
    }
    Ok(())
}

pub(in super::super) fn validate_environment(
    environment: &Environment,
) -> Result<(), StorageError> {
    validate_identity(&environment.id, &environment.name)?;
    validate_shared(&environment.values, &environment.secrets)
}

pub(in super::super) fn validate_shared(
    values: &BTreeMap<String, String>,
    secrets: &BTreeSet<String>,
) -> Result<(), StorageError> {
    if values
        .keys()
        .chain(secrets)
        .any(|key| !valid_variable_key(key))
    {
        return Err(invalid("variable keys must be nonempty and trimmed"));
    }
    if let Some(key) = secrets.iter().find(|key| values.contains_key(*key)) {
        return Err(invalid(format!(
            "the required secret {key} cannot also have a shared value"
        )));
    }
    Ok(())
}

pub(in super::super) fn valid_variable_key(key: &str) -> bool {
    !key.is_empty() && key == key.trim() && !key.chars().any(char::is_control)
}

fn validate_identity(id: &str, name: &str) -> Result<(), StorageError> {
    validate_id(id)?;
    if name.trim().is_empty() {
        return Err(invalid("name cannot be blank"));
    }
    Ok(())
}

pub(in super::super) fn validate_id(id: &str) -> Result<(), StorageError> {
    if !Uuid::parse_str(id).is_ok_and(|uuid| {
        let mut buffer = Uuid::encode_buffer();
        uuid.hyphenated().encode_lower(&mut buffer) == id
    }) {
        return Err(invalid("IDs must be lowercase hyphenated UUIDs"));
    }
    Ok(())
}

fn validate_position(position: i64) -> Result<(), StorageError> {
    if !(0..=MAX_POSITION).contains(&position) {
        return Err(invalid("position must be a nonnegative safe integer"));
    }
    Ok(())
}

fn validate_auth(auth: Option<&AuthConfig>) -> Result<(), StorageError> {
    let Some(auth) = auth else { return Ok(()) };
    for (field, value) in auth_credentials(auth) {
        if !value.is_empty() && !references_only(value) {
            return Err(invalid(format!(
                "auth {field} must use a variable reference, for example {{{{{field}}}}}."
            )));
        }
    }
    Ok(())
}

pub(in super::super) fn auth_credentials(
    auth: &AuthConfig,
) -> impl Iterator<Item = (&'static str, &str)> {
    [
        ("token", &auth.token),
        ("username", &auth.username),
        ("password", &auth.password),
        ("value", &auth.value),
    ]
    .into_iter()
    .filter_map(|(field, value)| Some((field, value.as_deref()?.trim())))
}

pub(in super::super) fn header_credential(header: &KeyValue) -> Option<&str> {
    let key = header.key.trim();
    let value = header.value.trim();
    if key.eq_ignore_ascii_case("Authorization") || key.eq_ignore_ascii_case("Proxy-Authorization")
    {
        return Some(
            value
                .split_once(char::is_whitespace)
                .filter(|(scheme, _)| {
                    scheme.eq_ignore_ascii_case("Bearer") || scheme.eq_ignore_ascii_case("Basic")
                })
                .map_or(value, |(_, credential)| credential.trim()),
        );
    }
    sensitive_key(key).then_some(value)
}

pub(in super::super) fn sensitive_key(key: &str) -> bool {
    let normalized: String = key
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|byte| char::from(byte.to_ascii_lowercase()))
        .collect();
    [
        "secret",
        "token",
        "key",
        "password",
        "passwd",
        "pwd",
        "jwt",
        "auth",
        "credential",
        "session",
        "cookie",
        "private",
        "connectionstring",
        "clientid",
    ]
    .iter()
    .any(|word| normalized.contains(word))
}

// Adjacent references resolve independently. Reject any unprotected text
// before extracting keys from a shared credential.
pub(in super::super) fn references_only(value: &str) -> bool {
    value
        .split_inclusive("}}")
        .all(|part| variable_reference(part).is_some())
}

pub(in super::super) fn credential_keys(value: &str) -> impl Iterator<Item = &str> {
    value.split_inclusive("}}").filter_map(variable_reference)
}

pub(in super::super) fn variable_reference(value: &str) -> Option<&str> {
    let key = value.strip_prefix("{{")?.strip_suffix("}}")?.trim();
    (!key.contains(['{', '}']) && valid_variable_key(key)).then_some(key)
}
