use reqwest::header::{HeaderName, HeaderValue};
use rusqlite::{params, OptionalExtension};

use crate::commands::{
    collections::repository,
    error::CommandError,
    models::{ApiKeyLocation, AuthConfig, AuthType, RequestDetail},
    variables::VariableContext,
};
use crate::storage::StorageError;

use super::{parse_json_optional, resolver::resolve_text};

pub(super) fn inherited_auth_for_request(
    connection: &rusqlite::Connection,
    request: &RequestDetail,
    require_current: bool,
) -> Result<Option<AuthConfig>, StorageError> {
    let placement: Option<Option<String>> = connection
        .query_row(
            "SELECT parent_id FROM collection_nodes WHERE request_id = ? AND collection_id = ?",
            params![request.id, request.collection_id],
            |row| row.get(0),
        )
        .optional()?;
    let mut parent_id = match placement {
        Some(parent_id) => parent_id,
        None if request.repository_revision.is_some()
            || repository::linked(connection, &request.collection_id)? =>
        {
            return if require_current {
                Err(StorageError::InvalidInput(
                    "This request is no longer in the linked folder. Recover the draft to continue."
                        .into(),
                ))
            } else {
                Ok(None)
            };
        }
        None => None,
    };

    while let Some(id) = parent_id {
        let row: Option<(Option<String>, Option<String>)> = connection
            .query_row(
                "SELECT auth_json, parent_id FROM collection_nodes WHERE id = ?",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((auth_json, next_parent_id)) = row else {
            break;
        };
        if let Some(auth) = auth_json.as_deref().and_then(parse_json_optional) {
            return Ok(Some(auth));
        }
        parent_id = next_parent_id;
    }

    let collection_auth: Option<String> = connection
        .query_row(
            "SELECT auth_json FROM collections WHERE id = ?",
            params![request.collection_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(collection_auth.as_deref().and_then(parse_json_optional))
}
pub(super) fn apply_auth(
    mut builder: reqwest::RequestBuilder,
    auth: Option<&AuthConfig>,
    variables: &VariableContext,
) -> Result<reqwest::RequestBuilder, CommandError> {
    let Some(auth) = auth else {
        return Ok(builder);
    };

    match auth.auth_type {
        AuthType::Bearer => {
            if let Some(token) = auth.token.as_ref() {
                builder = builder.bearer_auth(resolve_text(token, variables).0);
            }
        }
        AuthType::Basic => {
            let username = auth
                .username
                .as_deref()
                .map(|value| resolve_text(value, variables).0)
                .unwrap_or_default();
            let password = auth
                .password
                .as_deref()
                .map(|value| resolve_text(value, variables).0);
            builder = builder.basic_auth(username, password);
        }
        AuthType::ApiKey => {
            let key = auth
                .key
                .clone()
                .unwrap_or_else(|| "Authorization".to_string());
            let value = auth
                .value
                .as_deref()
                .map(|value| resolve_text(value, variables).0)
                .unwrap_or_default();
            if auth.add_to == Some(ApiKeyLocation::Query) {
                builder = builder.query(&[(key, value)]);
            } else if !key.is_empty() {
                let name = HeaderName::from_bytes(key.as_bytes())?;
                let value = HeaderValue::from_str(&value)?;
                builder = builder.header(name, value);
            }
        }
        AuthType::NoAuth | AuthType::Unsupported => {}
    }

    Ok(builder)
}
