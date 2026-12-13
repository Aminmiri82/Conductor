use super::{format::*, paths::*, validation::*};
use crate::commands::models::KeyValue;
use serde_json::Value;
use std::{fs, path::PathBuf};
use uuid::Uuid;

const REQUEST_ID: &str = "cc09ff96-52a8-411a-9c1b-188801196f11";
const FOLDER_ID: &str = "84c0986c-7aea-4208-aca0-2183f58c4b5e";

fn request() -> Request {
    let input = format!(
        r#"{{"id":"{REQUEST_ID}","name":"Health check","position":1024,
                "method":"GET","url":"{{{{baseUrl}}}}/health"}}"#
    );
    parse_request(input.as_bytes()).unwrap()
}

struct Repository(PathBuf);

impl Repository {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("conductor-format-{}", Uuid::new_v4()));
        fs::create_dir_all(root.join(".conductor")).unwrap();
        Self(root)
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn hand_edited_request_round_trips_after_its_first_canonical_save() {
    let mut request = request();
    let auth = serde_json::json!({"authType": "bearer", "token": "{{token}}"});
    request.auth = Some(serde_json::from_value(auth.clone()).unwrap());
    let bytes = encode(&request).unwrap();

    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["auth"],
        auth
    );
    assert_eq!(request.name, "Health check");
    assert_eq!(request.url, "{{baseUrl}}/health");
    assert!(bytes.ends_with(b"\n"));
    assert_eq!(encode(&parse_request(&bytes).unwrap()).unwrap(), bytes);
}

#[test]
fn environment_values_and_secret_keys_keep_file_order() {
    let input = br#"{"z":"last","a":"first","y-secret":null,"b-secret":null}"#;
    let encode_dev = |bytes: &[u8]| {
        let env = parse_variables(bytes).unwrap();
        encode(&shared_map(&env.values, &env.secrets, &env.order)).unwrap()
    };
    let bytes = encode_dev(input);
    let json = std::str::from_utf8(&bytes).unwrap();
    assert!(json.find("\"z\"").unwrap() < json.find("\"a\"").unwrap());
    assert!(json.find("y-secret").unwrap() < json.find("b-secret").unwrap());
    assert_eq!(encode_dev(&bytes), bytes);
}

#[test]
fn manifest_rejects_bad_folder_graphs_and_future_versions() {
    let input = format!(
        r#"{{"conductorFormat":2,"id":"{REQUEST_ID}","name":"API","folders":[
                {{"id":"{FOLDER_ID}","name":"Nested","parentId":"{FOLDER_ID}"}}]}}"#
    );
    let error = parse_manifest(input.as_bytes()).unwrap_err();
    assert!(error.to_string().contains("cycle"));
    let input = input.replace("conductorFormat\":2", "conductorFormat\":3");
    let error = parse_manifest(input.as_bytes()).unwrap_err();
    assert!(error.to_string().contains("unsupported conductorFormat 3"));
}

#[test]
fn literal_credentials_cannot_be_encoded_as_a_shared_request() {
    let mut request = request();
    request.auth =
        Some(serde_json::from_str(r#"{"authType":"bearer","token":"literal-token"}"#).unwrap());
    assert!(validate_request(&mut request).is_err());
    request.auth.as_mut().unwrap().token = Some("{{token}}".into());
    request.headers.push(KeyValue {
        key: "Authorization".into(),
        value: "Bearer literal-token".into(),
        enabled: true,
    });
    assert!(validate_request(&mut request).is_err());
    request.headers[0].value = "Bearer {{token}}".into();
    validate_request(&mut request).unwrap();
}

#[test]
fn cookie_and_vendor_credential_headers_require_variable_references() {
    let mut request = request();
    for key in ["Cookie", "cOoKiE", "X-Goog-Api-Key", "X-Amz-Security-Token"] {
        request.headers = vec![KeyValue {
            key: key.into(),
            value: "session=fixture-token".into(),
            enabled: false,
        }];
        assert!(validate_request(&mut request)
            .unwrap_err()
            .to_string()
            .contains(key));
        request.headers[0].value = "{{credential}}".into();
        validate_request(&mut request).unwrap();
    }
}

#[test]
fn repository_auth_reports_the_expected_field_for_each_auth_type() {
    let mut value = serde_json::to_value(request()).unwrap();
    for (auth, expected) in [
        (
            serde_json::json!({"authType":"bearer","value":"{{token}}"}),
            "token",
        ),
        (
            serde_json::json!({"authType":"basic","token":"{{token}}"}),
            "username",
        ),
        (
            serde_json::json!({"authType":"apikey","token":"{{token}}"}),
            "value",
        ),
    ] {
        value["auth"] = auth;
        let error = parse_request(&serde_json::to_vec(&value).unwrap())
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown field"), "{error}");
        assert!(
            error.split_once("expected").unwrap().1.contains(expected),
            "{error}"
        );
    }
}

#[test]
fn repository_requests_report_duplicate_keys_inside_scripts() {
    let mut bytes = encode(&request()).unwrap();
    let object_end = bytes.iter().rposition(|byte| *byte == b'}').unwrap();
    bytes.splice(
        object_end..object_end,
        br#", "testScript": [{"nested":{"item":1,"it\u0065m":2}}]"#
            .iter()
            .copied(),
    );
    let error = parse_request(&bytes).unwrap_err().to_string();
    assert!(error.contains(r#"duplicate JSON key "item""#), "{error}");
}

#[test]
fn repository_auth_and_headers_report_unknown_fields() {
    let request = request();
    let mut value = serde_json::to_value(request).unwrap();
    value["auth"] = serde_json::json!({"authType":"bearer","tokne":"{{token}}"});
    let parse = |value: &Value| parse_request(&serde_json::to_vec(value).unwrap());
    assert!(parse(&value).unwrap_err().to_string().contains("tokne"));
    value["auth"] = serde_json::json!({"authType":"beare","token":"{{token}}"});
    assert!(parse(&value).unwrap_err().to_string().contains("beare"));
    value["auth"] =
        serde_json::json!({"authType":"apikey","key":"key","value":"{{token}}","addTo":"qurey"});
    assert!(parse(&value).unwrap_err().to_string().contains("qurey"));
    value["auth"] = serde_json::json!({"authType":"unsupported"});
    assert!(parse(&value).is_ok());
    value["auth"] = serde_json::json!({"authType":"bearer","token":"{{token}}"});
    value["headers"] =
        serde_json::json!([{"key":"Accept","value":"application/json","enabld":true}]);
    assert!(parse(&value).unwrap_err().to_string().contains("enabld"));
    value["headers"] = serde_json::json!([{"key":"Accept","value":"application/json"}]);
    assert!(parse(&value).unwrap().headers[0].enabled);
}

#[test]
fn strips_upload_paths_even_from_inconsistent_hand_edits() {
    let mut request = request();
    request.body = Some(
            serde_json::from_str(
                r#"{"mode":"formdata","formData":[{"key":"file","value":"","filePath":"/private/form.txt"}],
                    "file":{"path":"/private/body.txt"}}"#,
            )
            .unwrap(),
        );
    validate_request(&mut request).unwrap();
    let json = String::from_utf8(encode(&request).unwrap()).unwrap();

    assert!(!json.contains("/private/"));
}

#[test]
fn request_name_cannot_choose_a_path_outside_its_directory() {
    let Repository(root) = &Repository::new();
    let relative = Slugs::default().file("requests", "../../CON | Health ☀");

    assert_eq!(relative, "requests/con-health.json");
    replace(root, &relative, None, Some(b"new")).unwrap();
    for path in [
        "../escape.json",
        "requests/../escape.json",
        "requests/..\\escape.json",
        "requests/wanted.json:alternate.json",
        "requests/aux.backup.json",
        "requests/Com3.json",
    ] {
        assert!(replace(root, path, None, Some(b"unsafe")).is_err());
    }
    assert_eq!(
        read(root, &relative).unwrap().as_deref(),
        Some(b"new".as_slice())
    );
}

#[test]
fn readable_groups_reserve_root_and_report_nonportable_directories() {
    let Repository(root) = &Repository::new();
    let mut slugs = Slugs::default();
    slugs.reserve("requests/root");
    assert_eq!(slugs.file("requests", "ROOT"), "requests/root-2.json");
    assert_eq!(slugs.file("requests", "CON"), "requests/con-2.json");
    assert_eq!(slugs.file("requests", "Lpt3"), "requests/lpt3-2.json");

    let path = "requests/users/admin.json";
    replace(root, path, None, Some(b"{}")).unwrap();
    assert_eq!(list(root, "requests").unwrap(), [path]);
    let requests = root.join(".conductor/requests");
    fs::rename(requests.join("users"), requests.join("renaming")).unwrap();
    fs::rename(requests.join("renaming"), requests.join("Users")).unwrap();
    let paths = list(root, "requests").unwrap();
    assert_eq!(paths, ["requests/Users"]);
    assert!(validate_readable_path(&paths[0])
        .unwrap_err()
        .to_string()
        .contains("requests/Users"));
}

#[test]
fn stale_replacements_and_deletions_keep_the_external_edit() {
    let Repository(root) = &Repository::new();
    let path = "requests/request.json";
    replace(root, path, None, Some(b"old")).unwrap();
    fs::write(root.join(".conductor").join(path), b"changed").unwrap();

    assert!(replace(root, path, Some(b"old"), Some(b"app edit")).is_err());
    assert!(replace(root, path, None, Some(b"new request")).is_err());
    assert!(replace(root, path, Some(b"old"), None).is_err());
    assert_eq!(
        read(root, path).unwrap().as_deref(),
        Some(b"changed".as_slice())
    );
    replace(root, path, Some(b"changed"), Some(b"app edit")).unwrap();
    replace(root, path, Some(b"app edit"), None).unwrap();
    assert!(read(root, path).unwrap().is_none());
}

#[cfg(unix)]
#[test]
fn refusing_symlink_files_and_directories_keeps_external_files_intact() {
    use std::os::unix::fs::symlink;

    let Repository(root) = &Repository::new();
    let external = root.join("outside");
    fs::create_dir(&external).unwrap();
    fs::write(external.join("target.json"), b"keep").unwrap();

    let requests = root.join(".conductor/requests");
    symlink(&external, &requests).unwrap();
    assert!(list(root, "requests").is_err());
    assert!(replace(root, "requests/target.json", None, Some(b"unsafe")).is_err());
    fs::remove_file(&requests).unwrap();
    fs::create_dir(&requests).unwrap();
    symlink(external.join("target.json"), requests.join("linked.json")).unwrap();
    assert_eq!(list(root, "requests").unwrap(), ["requests/linked.json"]);
    assert!(read(root, "requests/linked.json").is_err());
    assert!(replace(root, "requests/linked.json", None, Some(b"unsafe")).is_err());
    assert_eq!(fs::read(external.join("target.json")).unwrap(), b"keep");
}
