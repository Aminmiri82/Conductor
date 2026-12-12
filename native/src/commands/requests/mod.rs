mod auth;
mod body;
mod curl;
mod postman_scripts;
mod pretty_json;
mod resolver;
mod response_files;
mod sender;
mod store;

use rusqlite::{Connection, Transaction};

use crate::{
    commands::{
        collections::repository,
        models::{AuthConfig, RequestDetail},
        variables::{load_variable_context, VariableContext},
    },
    storage::StorageError,
};

pub use curl::request_as_curl;
pub use response_files::{
    discard_responses, get_response_body, save_response_body, ResponseBodies,
};
pub use sender::{resolve_request, send_request};
pub use store::SaveRequestResult;
#[cfg(test)]
pub(crate) use store::{add_request, store_request};
pub use store::{
    create_request, duplicate_request, get_request, save_repository_request_as_new, save_request,
};

#[derive(Clone, Copy)]
enum RequestPurpose {
    Preview,
    Send,
    CurlTemplate,
    CurlWithValues,
}

/// Sending and copying resolved cURL must agree even if an external editor
/// rotated a token since the last workspace refresh.
fn resolve_for_use(
    state: &crate::AppState,
    request: &RequestDetail,
    environment_id: Option<&str>,
    purpose: RequestPurpose,
) -> Result<(VariableContext, resolver::ResolvedRequest), StorageError> {
    let read_context = |connection: &rusqlite::Connection| {
        // Placement, inherited auth, variables, and the private file's cache
        // stamp must come from the same database snapshot.
        let snapshot = connection.unchecked_transaction()?;
        let (variables, inherited_auth) =
            read_request_context(&snapshot, request, environment_id, purpose)?;
        let resolved = resolver::resolve_request_with_context(request, inherited_auth, &variables);
        let uses_private = resolved
            .variable_values
            .keys()
            .chain(&resolved.unresolved_variables)
            .any(|key| variables.relies_on_private_repository_value(key));
        let uses_linked_variables = request.repository_revision.is_some()
            && (!resolved.variable_values.is_empty() || !resolved.unresolved_variables.is_empty());
        let refresh = (uses_private || uses_linked_variables)
            && repository::private_needs_refresh_for_send(
                &snapshot,
                &request.collection_id,
                environment_id,
            )?;
        snapshot.commit()?;
        Ok((variables, resolved, refresh))
    };
    let (mut variables, mut resolved, mut refresh) =
        state.database.with_read_connection(read_context)?;
    if refresh {
        state.database.with_connection(|connection| {
            repository::refresh_private_for_send(connection, &request.collection_id, environment_id)
        })?;
        (variables, resolved, refresh) = state.database.with_read_connection(read_context)?;
        if refresh {
            return Err(StorageError::InvalidInput(
                "A .local.json file changed during resolution. Try again.".into(),
            ));
        }
    }
    Ok((variables, resolved))
}

fn request_context(
    connection: &Connection,
    request: &RequestDetail,
    environment_id: Option<&str>,
    purpose: RequestPurpose,
) -> Result<(VariableContext, Option<AuthConfig>), StorageError> {
    let snapshot = connection.unchecked_transaction()?;
    let context = read_request_context(&snapshot, request, environment_id, purpose)?;
    snapshot.commit()?;
    Ok(context)
}

fn read_request_context(
    snapshot: &Transaction<'_>,
    request: &RequestDetail,
    environment_id: Option<&str>,
    purpose: RequestPurpose,
) -> Result<(VariableContext, Option<AuthConfig>), StorageError> {
    let require_current = matches!(
        purpose,
        RequestPurpose::Send | RequestPurpose::CurlWithValues
    );
    let inherited_auth = auth::inherited_auth_for_request(snapshot, request, require_current)?;
    let mut variables = match purpose {
        RequestPurpose::CurlTemplate => VariableContext::nothing(),
        // A ⌘-copied cURL is meant to run as is, so it gets secrets too.
        RequestPurpose::Send | RequestPurpose::Preview | RequestPurpose::CurlWithValues => {
            load_variable_context(snapshot, request, environment_id)?
        }
    };
    if matches!(purpose, RequestPurpose::Preview) {
        variables.apply_preview_masks(snapshot, &request.collection_id, environment_id)?;
    }
    Ok((variables, inherited_auth))
}

/// Stored JSON columns are read leniently: one that no longer parses reads as
/// absent instead of making the request unopenable.
fn parse_json_optional<T: serde::de::DeserializeOwned>(value: &str) -> Option<T> {
    serde_json::from_str(value).ok()
}
