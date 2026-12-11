use std::time::Instant;

use chrono::Utc;
use reqwest::{
    header::{HeaderMap, HeaderName, HeaderValue},
    Method, Url,
};
use tauri::State;
use uuid::Uuid;

use crate::commands::{
    collections::repository,
    error::CommandError,
    models::{
        KeyValue, RequestDetail, ResolvedRequestPreview, ResponseBodyFormat, ResponseHeader,
        SendRequestInput, SendRequestResult, VariableTarget,
    },
    variables::save_script_variables,
};
use crate::{storage::StorageError, AppState};

use super::postman_scripts::ScriptVariableScope;
use super::{
    auth, body, postman_scripts, pretty_json, read_request_context, request_context, resolver,
    response_files, RequestPurpose,
};

#[tauri::command(async)]
#[specta::specta]
pub fn resolve_request(
    request: RequestDetail,
    environment_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<ResolvedRequestPreview, CommandError> {
    let (variables, inherited_auth) = state.database.with_read_connection(|connection| {
        request_context(
            connection,
            &request,
            environment_id.as_deref(),
            RequestPurpose::Preview,
        )
    })?;
    let resolved = resolver::resolve_request_with_context(&request, inherited_auth, &variables);
    Ok(ResolvedRequestPreview {
        inherited_auth: resolved.inherited_auth,
        unresolved_variables: resolved.unresolved_variables,
        variable_values: resolved.variable_values,
    })
}
#[tauri::command]
#[specta::specta]
pub async fn send_request(
    input: SendRequestInput,
    state: State<'_, AppState>,
) -> Result<SendRequestResult, CommandError> {
    send(&state, input).await
}

pub(crate) async fn send(
    state: &AppState,
    input: SendRequestInput,
) -> Result<SendRequestResult, CommandError> {
    let read_context = |connection: &rusqlite::Connection| {
        // Placement, inherited auth, variables, and the private file's cache
        // stamp must come from the same database snapshot.
        let snapshot = connection.unchecked_transaction()?;
        let (variables, inherited_auth) = read_request_context(
            &snapshot,
            &input.request,
            input.environment_id.as_deref(),
            RequestPurpose::Send,
        )?;
        let resolved =
            resolver::resolve_request_with_context(&input.request, inherited_auth, &variables);
        let uses_private = resolved
            .variable_values
            .keys()
            .chain(&resolved.unresolved_variables)
            .any(|key| variables.relies_on_private_repository_value(key));
        let uses_linked_variables = input.request.repository_revision.is_some()
            && (!resolved.variable_values.is_empty() || !resolved.unresolved_variables.is_empty());
        let refresh = (uses_private || uses_linked_variables)
            && repository::private_needs_refresh_for_send(
                &snapshot,
                &input.request.collection_id,
                input.environment_id.as_deref(),
            )?;
        snapshot.commit()?;
        Ok((variables, resolved, refresh))
    };
    let (mut variables, mut resolved, mut refresh) =
        state.database.with_read_connection(read_context)?;
    if refresh {
        state.database.with_connection(|connection| {
            repository::refresh_private_for_send(
                connection,
                &input.request.collection_id,
                input.environment_id.as_deref(),
            )
        })?;
        (variables, resolved, refresh) = state.database.with_read_connection(read_context)?;
        if refresh {
            return Err(StorageError::InvalidInput(
                "A .local.json file changed during Send. Try again.".into(),
            )
            .into());
        }
    }
    if !resolved.unresolved_variables.is_empty() {
        return Err("request has unresolved variables".into());
    }

    let query_pairs = resolved
        .query
        .iter()
        .filter(|query| query.enabled && !query.key.is_empty())
        .map(|query| (query.key.clone(), query.value.clone()))
        .collect::<Vec<_>>();
    let request_url = if resolved.query.is_empty() {
        resolved.url.clone()
    } else {
        url_without_query(&resolved.url)?
    };

    let method = Method::from_bytes(input.request.method.as_bytes()).map_err(CommandError::msg)?;
    let mut builder = state.http_client.request(method, request_url);
    if !query_pairs.is_empty() {
        builder = builder.query(&query_pairs);
    }

    let mut headers = build_headers(&resolved.headers)?;
    if let Some(body) = resolved.body.as_ref() {
        body::insert_default_content_type(&mut headers, body);
    }
    builder = builder.headers(headers);

    let auth_to_apply = input
        .request
        .auth
        .as_ref()
        .or(resolved.inherited_auth.as_ref());
    builder = auth::apply_auth(builder, auth_to_apply, &variables)?;

    if let Some(body) = resolved.body.as_ref() {
        builder = body::apply_body(builder, body).await?;
    }

    let started = Instant::now();
    let response = builder.send().await?;
    let duration_ms = started.elapsed().as_millis();
    let status = response.status();
    let response_headers = response.headers().clone();
    let content_type = response_headers
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(ToString::to_string);
    let headers = response_headers
        .iter()
        .map(|(key, value)| ResponseHeader {
            key: key.to_string(),
            value: value.to_str().unwrap_or_default().to_string(),
        })
        .collect::<Vec<_>>();
    let content_disposition = response_headers
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|value| value.to_str().ok());
    let raw_body = response.bytes().await?;
    let body_bytes = raw_body.len();
    let history_id = Uuid::new_v4().to_string();
    let (body_format, script_writes) =
        if response_files::is_binary_body(&raw_body, content_type.as_deref()) {
            state
                .response_bodies
                .insert(&input.request.id, &history_id, &raw_body)?;
            let script_writes = postman_scripts::collect_postman_script_variables(
                input.request.test_script.as_ref(),
                None,
            );
            (ResponseBodyFormat::Binary, script_writes)
        } else {
            let body_text = response_text(raw_body);
            // Scripts read the raw text, before it is replaced by the pretty copy.
            let script_writes = postman_scripts::collect_postman_script_variables(
                input.request.test_script.as_ref(),
                Some(&body_text),
            );
            let (body, body_format) = format_response_body(body_text);
            state
                .response_bodies
                .insert(&input.request.id, &history_id, body.as_bytes())?;
            (body_format, script_writes)
        };
    let download_file_name = response_files::download_file_name(
        content_disposition,
        content_type.as_deref(),
        body_format,
    );
    let now = Utc::now().to_rfc3339();
    let mut updated_variables = Vec::new();
    let mut variable_warnings = Vec::new();

    // Most sends have no script writes; they must not wait on the write lock.
    if !script_writes.is_empty() {
        state.database.with_connection(|connection| {
            let tx = connection.transaction()?;
            let mut writes = Vec::with_capacity(script_writes.len());
            for variable in &script_writes {
                let target = match variable.scope {
                    ScriptVariableScope::Collection => VariableTarget::Collection {
                        collection_id: input.request.collection_id.clone(),
                    },
                    ScriptVariableScope::Environment => match input.environment_id.as_deref() {
                        Some(environment_id) => VariableTarget::Environment {
                            environment_id: environment_id.to_string(),
                        },
                        None => {
                            variable_warnings.push(format!(
                                "Skipped environment variable '{}' because no environment is active",
                                variable.key
                            ));
                            continue;
                        }
                    },
                };
                writes.push((target, variable.key.as_str(), variable.value.as_str()));
                updated_variables.push(KeyValue {
                    key: variable.key.clone(),
                    value: variable.value.clone(),
                    enabled: true,
                });
            }

            save_script_variables(&tx, &writes, &now)?;
            tx.commit()?;
            Ok(())
        })?;
    }

    Ok(SendRequestResult {
        history_id,
        status_code: status.as_u16(),
        duration_ms,
        headers,
        body_bytes,
        body_content_type: content_type,
        body_format,
        download_file_name,
        updated_variables,
        variable_warnings,
    })
}
/// Takes the bytes without copying them when they are valid UTF-8, which is
/// almost every text response.
fn response_text(raw_body: bytes::Bytes) -> String {
    String::from_utf8(raw_body.into())
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}
fn format_response_body(body_text: String) -> (String, ResponseBodyFormat) {
    match pretty_json::pretty_print(&body_text) {
        Some(pretty) => (pretty, ResponseBodyFormat::Json),
        None => (body_text, ResponseBodyFormat::Text),
    }
}
/// Repeated names are all sent (two `Cookie` rows send two headers).
fn build_headers(rows: &[KeyValue]) -> Result<HeaderMap, CommandError> {
    let mut headers = HeaderMap::new();
    for header in rows.iter().filter(|header| header.enabled) {
        if header.key.trim().is_empty() {
            continue;
        }
        let name = HeaderName::from_bytes(header.key.as_bytes())?;
        let value = HeaderValue::from_str(&header.value)?;
        headers.append(name, value);
    }
    Ok(headers)
}
fn url_without_query(url: &str) -> Result<String, CommandError> {
    let mut parsed = Url::parse(url).map_err(CommandError::msg)?;
    parsed.set_query(None);
    Ok(parsed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::variables::load_variable_context;
    use crate::fixtures::{self, TestApp};
    use crate::test_server::TestServer;
    use serde_json::{json, Value};

    #[test]
    fn repeated_header_rows_are_all_sent() {
        let row = |key: &str, value: &str| KeyValue {
            key: key.to_string(),
            value: value.to_string(),
            enabled: true,
        };

        let headers = build_headers(&[
            row("Accept", "text/html"),
            row("accept", "application/json"),
        ])
        .expect("valid headers");

        let accept = headers.get_all("accept").iter().collect::<Vec<_>>();
        assert_eq!(accept, ["text/html", "application/json"]);
    }

    #[test]
    fn pretty_json_body_keeps_the_key_order_the_server_sent() {
        let raw = r#"{"schemaVersion":1,"generatedAt":"now","products":[{"productId":"a","manufacturer":"ST","breakPrice1":2.9}]}"#;

        let (body, format) = format_response_body(raw.to_string());

        assert_eq!(format, ResponseBodyFormat::Json);
        let keys = [
            "schemaVersion",
            "generatedAt",
            "products",
            "productId",
            "manufacturer",
            "breakPrice1",
        ];
        let positions = keys.map(|key| body.find(&format!("\"{key}\"")).expect("key present"));
        assert!(positions.is_sorted(), "keys out of server order:\n{body}");
    }

    /// What every send test needs: a collection, an environment, and a saved
    /// request inside a folder with the given auth.
    fn seed_request(app: &TestApp, folder_auth: Value) -> (String, String, String) {
        app.seed(|connection| {
            let collection = fixtures::collection(connection);
            let environment = fixtures::environment(connection, &collection);
            let folder = fixtures::folder(connection, &collection, None);
            fixtures::folder_auth(connection, &folder, folder_auth);
            let request = fixtures::request(connection, &collection, Some(&folder));
            (collection, environment, request.request_id)
        })
    }

    fn send_now(app: &TestApp, request: Value, environment_id: &str) -> SendRequestResult {
        let input = SendRequestInput {
            request: serde_json::from_value(request).unwrap(),
            environment_id: Some(environment_id.to_string()),
        };
        tauri::async_runtime::block_on(send(&app.state, input)).unwrap()
    }

    // A perf budget (see "Budgets In Tests" in
    // docs/01-architecture/01-performance.md): what crosses IPC to the
    // webview for a 1 MB minified JSON response, the send's result and then
    // the body read for it, about 5% over the 1,566,136 bytes measured. The
    // body crosses pretty-printed as raw UTF-8, so it is about 1.55 times the
    // response; raise this only when the growth is deliberate.
    const LARGE_JSON_RESPONSE_IPC_BYTES_BUDGET: usize = 1_645_000;

    #[test]
    fn a_large_json_response_reaches_the_webview_within_its_payload_budget() {
        // Shaped like scripts/echo/echo-server.ts's `_json` responses, which the
        // perf harness sends.
        let items = (0..)
            .map(|id| {
                json!({
                    "id": id,
                    "name": format!("Item {id}"),
                    "email": format!("user{id}@example.com"),
                    "active": id % 3 != 0,
                    "tags": ["alpha", "beta", format!("tag-{}", id % 17)],
                    "score": (id * 7919) % 1000,
                })
                .to_string()
            })
            .scan(2, |length, item| {
                (*length < 1_000_000).then(|| {
                    *length += item.len() + 1;
                    item
                })
            })
            .collect::<Vec<_>>();
        let response = format!("[{}]", items.join(","));
        let server = TestServer::replying(200, "application/json", response);
        let app = TestApp::new();
        let (collection, environment, request_id) = seed_request(&app, json!(null));

        let result = send_now(
            &app,
            json!({
                "id": request_id,
                "collectionId": collection,
                "name": "Large response",
                "method": "GET",
                "url": format!("{}/large", server.url),
                "headers": [],
                "query": [],
                "pathParams": [],
            }),
            &environment,
        );

        assert_eq!(result.body_format, ResponseBodyFormat::Json);
        // The result, then the body the viewer reads for it.
        let body = app
            .state
            .response_bodies
            .read_text(&result.history_id)
            .unwrap();
        let bytes = serde_json::to_vec(&result).unwrap().len() + body.0.len();
        assert!(
            bytes <= LARGE_JSON_RESPONSE_IPC_BYTES_BUDGET,
            "a {} byte JSON response is {bytes} bytes for the webview, over the budget of {LARGE_JSON_RESPONSE_IPC_BYTES_BUDGET}",
            result.body_bytes,
        );
    }

    #[test]
    fn a_send_puts_variables_inherited_auth_query_rows_and_body_on_the_wire() {
        let server = TestServer::replying(201, "application/json", r#"{"id":7}"#);
        let app = TestApp::new();
        let (collection, environment, request_id) =
            seed_request(&app, json!({ "authType": "bearer", "token": "{{token}}" }));
        app.seed(|connection| {
            let target = VariableTarget::Environment {
                environment_id: environment.clone(),
            };
            fixtures::variable(connection, &target, "baseUrl", &server.url);
            fixtures::variable(connection, &target, "token", "secret-token");
        });

        let result = send_now(
            &app,
            json!({
                "id": request_id,
                "collectionId": collection,
                "name": "Create item",
                "method": "POST",
                "url": "{{baseUrl}}/items",
                "headers": [],
                "query": [
                    { "key": "page", "value": "2" },
                    { "key": "draft", "value": "true", "enabled": false }
                ],
                "pathParams": [],
                "body": { "mode": "raw", "raw": "{\"owner\":\"{{token}}\"}", "rawLanguage": "json" }
            }),
            &environment,
        );

        assert_eq!(result.status_code, 201);
        let received = server.only_request();
        assert_eq!(received.method, "POST");
        assert_eq!(received.target, "/items?page=2");
        assert_eq!(
            received.header("authorization"),
            Some("Bearer secret-token")
        );
        assert_eq!(received.header("content-type"), Some("application/json"));
        assert_eq!(&received.body[..], br#"{"owner":"secret-token"}"#);
    }

    #[test]
    fn a_send_never_uses_an_old_token_when_the_private_file_is_malformed() {
        use std::fs;

        let server = TestServer::replying(200, "application/json", "{}");
        let app = TestApp::new();
        let root = std::env::temp_dir().join(format!("conductor-send-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let private_path = root.join(".conductor/variables/collection/collection.local.json");
        let (collection_id, request_id) = app.seed(|connection| {
            let source = fixtures::collection(connection);
            fixtures::variable(
                connection,
                &VariableTarget::Collection {
                    collection_id: source.clone(),
                },
                "token",
                "previous-token",
            );
            fixtures::request(connection, &source, None);
            let preview = repository::publish_preview(connection, &source).unwrap();
            let published =
                repository::connect(connection, &root, true, Some((&source, &preview))).unwrap();
            let request_id = connection
                .query_row(
                    "SELECT request_id FROM collection_nodes WHERE collection_id = ?",
                    [&published.collection_id],
                    |row| row.get::<_, String>(0),
                )
                .unwrap();
            (published.collection_id, request_id)
        });
        let send_to_server = |auth| {
            tauri::async_runtime::block_on(send(
                &app.state,
                SendRequestInput {
                    request: RequestDetail {
                        id: request_id.clone(),
                        collection_id: collection_id.clone(),
                        method: "GET".into(),
                        url: server.url.clone(),
                        auth: serde_json::from_value(auth).unwrap(),
                        ..RequestDetail::default()
                    },
                    environment_id: None,
                },
            ))
        };
        let auth = json!({ "authType": "bearer", "token": "{{token}}" });

        fs::write(&private_path, br#"{"token":"rotated-token",}"#).unwrap();
        for _ in 0..2 {
            let result = send_to_server(auth.clone());
            assert!(
                matches!(result, Err(error) if error.to_string().contains("local.json")),
                "sending with the cached token should require repairing local.json"
            );
        }

        send_to_server(json!(null)).unwrap();
        assert_eq!(server.only_request().header("authorization"), None);
        fs::write(&private_path, br#"{"token":"rotated-token"}"#).unwrap();
        send_to_server(auth).unwrap();
        assert_eq!(
            server.only_request().header("authorization"),
            Some("Bearer rotated-token")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_removed_repository_draft_cannot_send_to_its_old_url() {
        let server = TestServer::replying(200, "application/json", "{}");
        let app = TestApp::new();
        let (collection_id, _, request_id) = seed_request(
            &app,
            json!({ "authType": "bearer", "token": "{{folderToken}}" }),
        );
        app.seed(|connection| {
            connection
                .execute(
                    "UPDATE collections SET auth_json = ? WHERE id = ?",
                    rusqlite::params![
                        json!({ "authType": "bearer", "token": "{{collectionToken}}" }).to_string(),
                        collection_id,
                    ],
                )
                .unwrap();
            fixtures::variable(
                connection,
                &VariableTarget::Collection {
                    collection_id: collection_id.clone(),
                },
                "collectionToken",
                "different-credential",
            );
            connection
                .execute("DELETE FROM requests WHERE id = ?", [&request_id])
                .unwrap();
        });
        let result = tauri::async_runtime::block_on(send(
            &app.state,
            SendRequestInput {
                request: RequestDetail {
                    id: request_id,
                    collection_id,
                    repository_revision: Some("opened-revision".into()),
                    method: "GET".into(),
                    url: server.url.clone(),
                    ..RequestDetail::default()
                },
                environment_id: None,
            },
        ));

        assert!(
            matches!(result, Err(error) if error.to_string().contains("Recover the draft")),
            "removed draft should require recovery"
        );
    }

    #[test]
    fn a_query_request_sends_its_method_and_body() {
        let server = TestServer::replying(200, "application/json", "[]");
        let app = TestApp::new();
        let (collection, environment, request_id) =
            seed_request(&app, json!({ "authType": "noauth" }));

        send_now(
            &app,
            json!({
                "id": request_id,
                "collectionId": collection,
                "name": "Search",
                "method": "QUERY",
                "url": format!("{}/items", server.url),
                "headers": [],
                "query": [],
                "pathParams": [],
                "body": { "mode": "raw", "raw": "{\"name\":\"shoe\"}", "rawLanguage": "json" }
            }),
            &environment,
        );

        let received = server.only_request();
        assert_eq!(received.method, "QUERY");
        assert_eq!(&received.body[..], br#"{"name":"shoe"}"#);
    }

    #[test]
    fn a_response_that_is_not_json_comes_back_exactly_as_sent() {
        let raw = "{\"almost\": json,\n  but not}";
        let server = TestServer::replying(200, "application/json", raw);
        let app = TestApp::new();
        let (collection, environment, request_id) =
            seed_request(&app, json!({ "authType": "noauth" }));

        let result = send_now(
            &app,
            json!({
                "id": request_id,
                "collectionId": collection,
                "name": "Broken JSON",
                "method": "GET",
                "url": server.url,
                "headers": [],
                "query": [],
                "pathParams": []
            }),
            &environment,
        );

        assert_eq!(result.body_format, ResponseBodyFormat::Text);
        let body = app.state.response_bodies.read_text(&result.history_id);
        assert_eq!(body.unwrap().0, raw.as_bytes());
    }

    #[test]
    fn a_test_script_saves_a_response_value_for_the_next_request() {
        let server = TestServer::replying(200, "application/json", r#"{"access_token":"fresh"}"#);
        let app = TestApp::new();
        let (collection, environment, request_id) =
            seed_request(&app, json!({ "authType": "noauth" }));

        let result = send_now(
            &app,
            json!({
                "id": request_id,
                "collectionId": collection,
                "name": "Log in",
                "method": "POST",
                "url": format!("{}/login", server.url),
                "headers": [],
                "query": [],
                "pathParams": [],
                "testScript": { "exec": [
                    "var jsonData = pm.response.json();",
                    "pm.collectionVariables.set(\"token\", jsonData.access_token);"
                ] }
            }),
            &environment,
        );

        assert_eq!(result.updated_variables.len(), 1);
        let next_request = RequestDetail {
            collection_id: collection,
            ..RequestDetail::default()
        };
        let variables = app
            .state
            .database
            .with_read_connection(|connection| {
                load_variable_context(connection, &next_request, Some(&environment))
            })
            .unwrap();
        assert_eq!(variables.get("token").as_deref(), Some("fresh"));
    }
}
