//! Format 2 wire types and strict JSON decoding.
use super::super::{input as invalid, values};
use super::validation::{validate_manifest, validate_request, validate_shared};
use crate::{
    commands::models::{
        ApiKeyLocation, AuthConfig, AuthType, BodyField, BodyFieldType, BodyMode, FileBody,
        GraphqlBody, KeyValue, RequestBody,
    },
    storage::StorageError,
};
use serde::{
    de::{self, MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use serde_json::{value::RawValue, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    ops::Range,
};

// Borrow the JSON tokens from the input so edits can copy untouched members,
// including their key spelling and whitespace, byte for byte.
pub(in super::super) struct JsonMember {
    pub key: String,
    pub separator: Range<usize>,
    pub value: Range<usize>,
}

struct Members<'a, F>(&'a [u8], F);

impl<'de, T, F: Fn(JsonMember) -> T> Visitor<'de> for Members<'de, F> {
    type Value = Vec<T>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let offset = |token: &RawValue| token.get().as_ptr() as usize - self.0.as_ptr() as usize;
        let mut members = Vec::new();
        let mut previous = 1;
        while let Some((key, value)) = map.next_entry::<&RawValue, &RawValue>()? {
            let start = offset(value);
            let end = start + value.get().len();
            members.push((self.1)(JsonMember {
                key: serde_json::from_str(key.get()).map_err(serde::de::Error::custom)?,
                separator: previous..offset(key),
                value: start..end,
            }));
            previous = end;
        }
        Ok(members)
    }
}

pub(in super::super) fn json_members<T>(
    bytes: &[u8],
    map: impl Fn(JsonMember) -> T,
) -> Result<Vec<T>, StorageError> {
    Ok(serde_json::Deserializer::from_slice(bytes).deserialize_map(Members(bytes, map))?)
}

const DUPLICATE_KEY: &str = "duplicate JSON key ";

pub(in super::super) fn unique_keys<'de, D, T>(
    deserializer: D,
) -> Result<indexmap::IndexMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Unique<T>(std::marker::PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for Unique<T> {
        type Value = indexmap::IndexMap<String, T>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a JSON object with unique keys")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut entries = indexmap::IndexMap::new();
            while let Some(key) = map.next_key::<String>()? {
                match entries.entry(key) {
                    indexmap::map::Entry::Vacant(entry) => {
                        entry.insert(map.next_value()?);
                    }
                    indexmap::map::Entry::Occupied(entry) => {
                        return Err(duplicate_key(entry.key()));
                    }
                }
            }
            Ok(entries)
        }
    }

    deserializer.deserialize_map(Unique(std::marker::PhantomData))
}

fn duplicate_key<E: de::Error>(key: &str) -> E {
    E::custom(format_args!("{DUPLICATE_KEY}{key:?}"))
}

const CONFLICT_MARKERS: &str = "Git conflict markers";

pub(in super::super) fn decode_json<'de, T: Deserialize<'de>>(
    bytes: &'de [u8],
) -> Result<T, StorageError> {
    serde_json::from_slice(bytes).map_err(|error| {
        if bytes.split(|byte| *byte == b'\n').any(|line| {
            let line = line.trim_ascii_start();
            line.starts_with(b"<<<<<<<") || line.starts_with(b">>>>>>>")
        }) {
            invalid(CONFLICT_MARKERS)
        } else {
            error.into()
        }
    })
}

pub(in super::super) fn at_path(path: &str, error: StorageError) -> StorageError {
    if matches!(&error, StorageError::InvalidInput(message) if message == CONFLICT_MARKERS) {
        invalid(format!("Resolve the git conflict in {path}, then refresh."))
    } else {
        invalid(format!("{path}: {error}"))
    }
}

pub(in super::super) fn decode_local_json<'de, T: Deserialize<'de>>(
    path: &str,
    bytes: &'de [u8],
) -> Result<T, StorageError> {
    match decode_json(bytes) {
        Ok(document) if bytes.trim_ascii_start().starts_with(b"{") => Ok(document),
        Ok(_) => Err(invalid(format!("{path}: expected a JSON object."))),
        Err(StorageError::Json(error)) => {
            // Most serde diagnostics can contain a private value. Duplicate errors
            // quote the key alone, so they can identify the edit that needs attention.
            let diagnostic = error.to_string();
            if diagnostic.starts_with(DUPLICATE_KEY) || diagnostic.starts_with("duplicate field `")
            {
                return Err(invalid(format!(
                    "{path}: invalid local values, {diagnostic}."
                )));
            }
            Err(invalid(format!(
                "{path}: invalid local values at line {}, column {}.",
                error.line(),
                error.column()
            )))
        }
        Err(error) => Err(at_path(path, error)),
    }
}

pub(in super::super) fn write_separator(output: &mut Vec<u8>, bytes: &[u8], needs_comma: bool) {
    match (needs_comma, bytes.iter().position(|byte| *byte == b',')) {
        (true, None) => {
            output.push(b',');
            output.extend_from_slice(bytes);
        }
        (false, Some(comma)) => {
            output.extend_from_slice(&bytes[..comma]);
            output.extend_from_slice(&bytes[comma + 1..]);
        }
        _ => output.extend_from_slice(bytes),
    }
}

pub(in super::super) const READABLE_FORMAT: u32 = 2;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in super::super) struct Manifest {
    pub conductor_format: u32,
    pub id: String,
    pub name: String,
    #[serde(
        default,
        deserialize_with = "strict_auth",
        skip_serializing_if = "Option::is_none"
    )]
    pub auth: Option<AuthConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<Folder>,
    #[serde(skip)]
    pub values: BTreeMap<String, String>,
    #[serde(skip)]
    pub secrets: BTreeSet<String>,
    #[serde(skip)]
    pub order: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in super::super) struct Folder {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub position: i64,
    #[serde(
        default,
        deserialize_with = "strict_auth",
        skip_serializing_if = "Option::is_none"
    )]
    pub auth: Option<AuthConfig>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in super::super) struct Request {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub position: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub move_generation: u32,
    pub method: String,
    pub url: String,
    #[serde(
        default,
        deserialize_with = "strict_headers",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub headers: Vec<KeyValue>,
    #[serde(
        default,
        deserialize_with = "strict_headers",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub query: Vec<KeyValue>,
    #[serde(
        default,
        deserialize_with = "strict_headers",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub path_params: Vec<KeyValue>,
    #[serde(
        default,
        deserialize_with = "strict_auth",
        skip_serializing_if = "Option::is_none"
    )]
    pub auth: Option<AuthConfig>,
    #[serde(
        default,
        deserialize_with = "strict_body",
        skip_serializing_if = "Option::is_none"
    )]
    pub body: Option<RequestBody>,
    #[serde(
        default,
        deserialize_with = "strict_script",
        skip_serializing_if = "Option::is_none"
    )]
    pub pre_request_script: Option<Value>,
    #[serde(
        default,
        deserialize_with = "strict_script",
        skip_serializing_if = "Option::is_none"
    )]
    pub test_script: Option<Value>,
}

#[derive(Clone, Debug)]
pub(in super::super) struct Environment {
    pub id: String,
    pub name: String,
    pub values: BTreeMap<String, String>,
    pub secrets: BTreeSet<String>,
    pub order: Vec<String>,
}

pub(in super::super) fn shared_map<'a>(
    values: &'a BTreeMap<String, String>,
    secrets: &'a BTreeSet<String>,
    order: &'a [String],
) -> indexmap::IndexMap<&'a str, Option<&'a str>> {
    let mut result = indexmap::IndexMap::with_capacity(values.len() + secrets.len());
    for key in order.iter().chain(values.keys()).chain(secrets) {
        let value = values.get(key);
        if value.is_some() || secrets.contains(key) {
            result.insert(key.as_str(), value.map(String::as_str));
        }
    }
    result
}

#[derive(Deserialize)]
struct Variables(
    #[serde(deserialize_with = "unique_keys")] indexmap::IndexMap<String, Option<String>>,
);

pub(in super::super) fn parse_variables(bytes: &[u8]) -> Result<values::Shared, StorageError> {
    let Variables(map) = decode_json(bytes)?;
    let mut values = BTreeMap::new();
    let mut secrets = BTreeSet::new();
    let order = map.keys().cloned().collect();
    for (key, value) in map {
        if let Some(value) = value {
            values.insert(key, value);
        } else {
            secrets.insert(key);
        }
    }
    validate_shared(&values, &secrets)?;
    Ok(values::Shared {
        values,
        secrets,
        order,
    })
}

// Repository input is strict while the IPC and previously stored editor data
// retain their existing decoding rules.
#[derive(Deserialize)]
#[serde(tag = "authType", rename_all = "lowercase", deny_unknown_fields)]
enum AuthFields {
    NoAuth {},
    Bearer {
        token: Option<String>,
    },
    Basic {
        username: Option<String>,
        password: Option<String>,
    },
    ApiKey {
        key: Option<String>,
        value: Option<String>,
        #[serde(rename = "addTo")]
        add_to: Option<Location>,
    },
    Unsupported {},
}

#[derive(Deserialize)]
#[serde(remote = "ApiKeyLocation", rename_all = "lowercase")]
enum StrictLocation {
    Query,
    Header,
}

#[derive(Deserialize)]
struct Location(#[serde(with = "StrictLocation")] ApiKeyLocation);

fn strict_auth<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<AuthConfig>, D::Error> {
    let Some(auth) = Option::<AuthFields>::deserialize(deserializer)? else {
        return Ok(None);
    };
    let mut config = AuthConfig {
        auth_type: AuthType::NoAuth,
        token: None,
        username: None,
        password: None,
        key: None,
        value: None,
        add_to: None,
    };
    config.auth_type = match auth {
        AuthFields::NoAuth {} => AuthType::NoAuth,
        AuthFields::Bearer { token } => {
            config.token = token;
            AuthType::Bearer
        }
        AuthFields::Basic { username, password } => {
            config.username = username;
            config.password = password;
            AuthType::Basic
        }
        AuthFields::ApiKey { key, value, add_to } => {
            config.key = key;
            config.value = value;
            config.add_to = add_to.map(|location| location.0);
            AuthType::ApiKey
        }
        AuthFields::Unsupported {} => AuthType::Unsupported,
    };
    Ok(Some(config))
}

pub(in super::super) fn project_auth(auth: Option<AuthConfig>) -> Option<AuthConfig> {
    auth.map(|mut auth| {
        if auth.auth_type != AuthType::Bearer {
            auth.token = None;
        }
        if auth.auth_type != AuthType::Basic {
            auth.username = None;
            auth.password = None;
        }
        if auth.auth_type != AuthType::ApiKey {
            auth.key = None;
            auth.value = None;
            auth.add_to = None;
        }
        auth
    })
}

#[derive(Deserialize)]
#[serde(remote = "KeyValue", deny_unknown_fields)]
struct StrictHeader {
    key: String,
    value: String,
    #[serde(default = "default_enabled")]
    enabled: bool,
}

#[derive(Deserialize)]
struct Header(#[serde(with = "StrictHeader")] KeyValue);

fn strict_headers<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<KeyValue>, D::Error> {
    Ok(Vec::<Header>::deserialize(deserializer)?
        .into_iter()
        .map(|header| header.0)
        .collect())
}

#[derive(Deserialize)]
#[serde(remote = "RequestBody", rename_all = "camelCase", deny_unknown_fields)]
struct StrictBody {
    mode: BodyMode,
    #[serde(default)]
    raw: String,
    raw_language: Option<String>,
    #[serde(default, deserialize_with = "strict_form_data")]
    form_data: Vec<BodyField>,
    #[serde(default, deserialize_with = "strict_headers")]
    urlencoded: Vec<KeyValue>,
    #[serde(default, deserialize_with = "strict_graphql")]
    graphql: Option<GraphqlBody>,
    #[serde(default, deserialize_with = "strict_file")]
    file: Option<FileBody>,
}

#[derive(Deserialize)]
#[serde(remote = "BodyField", rename_all = "camelCase", deny_unknown_fields)]
struct StrictBodyField {
    key: String,
    value: String,
    #[serde(default = "default_enabled")]
    enabled: bool,
    #[serde(default)]
    field_type: BodyFieldType,
    file_path: Option<String>,
    content_type: Option<String>,
}

#[derive(Deserialize)]
struct FormField(#[serde(with = "StrictBodyField")] BodyField);

fn strict_form_data<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<BodyField>, D::Error> {
    Ok(Vec::<FormField>::deserialize(deserializer)?
        .into_iter()
        .map(|field| field.0)
        .collect())
}

#[derive(Deserialize)]
#[serde(remote = "GraphqlBody", deny_unknown_fields)]
struct StrictGraphql {
    #[serde(default)]
    query: String,
    #[serde(default)]
    variables: String,
}

#[derive(Deserialize)]
struct StrictGraphqlBody(#[serde(with = "StrictGraphql")] GraphqlBody);

fn strict_graphql<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<GraphqlBody>, D::Error> {
    Ok(Option::<StrictGraphqlBody>::deserialize(deserializer)?.map(|body| body.0))
}

#[derive(Deserialize)]
#[serde(remote = "FileBody", rename_all = "camelCase", deny_unknown_fields)]
struct StrictFile {
    path: Option<String>,
    content_type: Option<String>,
}

#[derive(Deserialize)]
struct StrictFileBody(#[serde(with = "StrictFile")] FileBody);

fn strict_file<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<FileBody>, D::Error> {
    Ok(Option::<StrictFileBody>::deserialize(deserializer)?.map(|body| body.0))
}

#[derive(Deserialize)]
struct Body(#[serde(with = "StrictBody")] RequestBody);

fn strict_body<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<RequestBody>, D::Error> {
    Ok(Option::<Body>::deserialize(deserializer)?.map(|body| body.0))
}

struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct JsonVisitor;

        impl<'de> Visitor<'de> for JsonVisitor {
            type Value = Value;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a JSON value")
            }

            fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
                Ok(Value::Null)
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
                Ok(value.into())
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
                Ok(value.into())
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
                Ok(value.into())
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
                Ok(value.into())
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
                Ok(value.into())
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
                let mut items = Vec::new();
                while let Some(UniqueValue(item)) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Value::Array(items))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
                let mut items = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    match items.entry(key) {
                        serde_json::map::Entry::Vacant(entry) => {
                            let UniqueValue(value) = map.next_value()?;
                            entry.insert(value);
                        }
                        serde_json::map::Entry::Occupied(entry) => {
                            return Err(duplicate_key(entry.key()));
                        }
                    }
                }
                Ok(Value::Object(items))
            }
        }

        deserializer.deserialize_any(JsonVisitor).map(Self)
    }
}

fn strict_script<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Ok(Option::<UniqueValue>::deserialize(deserializer)?.map(|value| value.0))
}

fn default_enabled() -> bool {
    true
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

pub(in super::super) fn parse_manifest(bytes: &[u8]) -> Result<Manifest, StorageError> {
    let manifest = decode_json(bytes)?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

pub(in super::super) fn parse_request(bytes: &[u8]) -> Result<Request, StorageError> {
    let mut request = decode_json(bytes)?;
    validate_request(&mut request)?;
    Ok(request)
}

pub(in super::super) fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, StorageError> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}
