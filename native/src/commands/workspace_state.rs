use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::error::CommandError;
use crate::AppState;

/// The workspace determines the shape of the stored JSON.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FrontendJson(pub Value);

pub fn get_workspace_state(
    key: String,
    state: &AppState,
) -> Result<Option<FrontendJson>, CommandError> {
    Ok(state.database.with_read_connection(|connection| {
        let value_json = connection
            .query_row(
                "SELECT value_json FROM workspace_state WHERE key = ?",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;

        value_json
            .map(|value| {
                serde_json::from_str::<Value>(&value)
                    .map(FrontendJson)
                    .map_err(Into::into)
            })
            .transpose()
    })?)
}

pub fn set_workspace_state(
    key: String,
    value: FrontendJson,
    state: &AppState,
) -> Result<(), CommandError> {
    let now = Utc::now().to_rfc3339();
    Ok(state.database.with_connection(|connection| {
        connection.execute(
            "INSERT INTO workspace_state (key, value_json, updated_at)
                 VALUES (?, ?, ?)
                 ON CONFLICT(key) DO UPDATE SET
                    value_json = excluded.value_json,
                    updated_at = excluded.updated_at",
            params![key, value.0.to_string(), now],
        )?;
        Ok(())
    })?)
}
