use super::super::files::{paths, validation};
use std::collections::{BTreeMap, HashSet};

use rusqlite::Connection;

use crate::{commands::models::AuthConfig, storage::StorageError};

use super::super::files::format::Request;

/// Exists only during publication. Neither preview IPC nor staged files receive the values.
pub(in super::super) struct Credentials {
    reserved: HashSet<String>,
    pub values: BTreeMap<String, String>,
}

impl Credentials {
    pub fn new(connection: &Connection, source: &str) -> Result<Self, StorageError> {
        // An environment override would silently replace a generated collection secret.
        let mut query = connection.prepare(
            "SELECT key FROM variables WHERE collection_id = ?1 OR scope = 'global'
             OR environment_id IN (SELECT id FROM environments WHERE collection_id = ?1)",
        )?;
        let reserved = query
            .query_map([source], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(Self {
            reserved,
            values: BTreeMap::new(),
        })
    }

    pub fn auth(&mut self, name: &str, id: &str, auth: &mut Option<AuthConfig>) {
        let Some(auth) = auth else { return };
        for (field, slot) in [
            ("username", &mut auth.username),
            ("password", &mut auth.password),
            ("token", &mut auth.token),
            ("api-key", &mut auth.value),
        ] {
            if let Some(value) = slot {
                if let Some(reference) = self.extract(name, id, field, value) {
                    *value = reference;
                }
            }
        }
    }

    pub fn request(&mut self, request: &mut Request) {
        self.auth(&request.name, &request.id, &mut request.auth);
        for (index, header) in request.headers.iter_mut().enumerate() {
            let Some(value) = validation::header_credential(header) else {
                continue;
            };
            let field = format!("{}-{}", paths::slug(&header.key), index + 1);
            if let Some(reference) = self.extract(&request.name, &request.id, &field, value) {
                // Preserve the original authorization scheme, casing and spacing.
                let end = header.value.trim_end().len();
                header
                    .value
                    .replace_range(end - value.len()..end, &reference);
            }
        }
    }

    fn extract(&mut self, name: &str, id: &str, field: &str, value: &str) -> Option<String> {
        if value.is_empty() || validation::references_only(value) {
            return None;
        }
        // Resolution is single-pass. Keep references live and replace only the
        // text between them, including any delimiters and whitespace.
        let mut rest = value;
        let mut template = String::new();
        while let Some((literal, after)) = rest.split_once("{{") {
            let (key, tail) = after.split_once("}}")?;
            self.push_literal(name, id, field, literal, &mut template);
            template.push_str("{{");
            template.push_str(key);
            template.push_str("}}");
            rest = tail;
        }
        self.push_literal(name, id, field, rest, &mut template);
        Some(template)
    }

    fn push_literal(
        &mut self,
        name: &str,
        id: &str,
        field: &str,
        value: &str,
        template: &mut String,
    ) {
        if value.is_empty() {
            return;
        }
        let base = format!(
            "{}-{field}-{}",
            paths::slug(name),
            id.get(..8).unwrap_or(id)
        );
        let mut key = base.clone();
        let mut suffix = 2;
        while !self.reserved.insert(key.clone()) {
            key = format!("{base}-{suffix}");
            suffix += 1;
        }
        self.values.insert(key.clone(), value.to_owned());
        template.push_str("{{");
        template.push_str(&key);
        template.push_str("}}");
    }
}
