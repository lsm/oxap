use std::fs;
use std::path::Path;

use oxap_auth::{auth_file, keychain_service_in, AuthStore, ProviderAuth, KEYCHAIN_SERVICE};

const ZIG_WRITTEN: &str = "{\n  \"plain\": {\"api_key\":\"synthetic-plain\"},\n  \"regional\": {\"api_key\":\"synthetic-regional\",\"region\":\"china\"},\n  \"signed-in\": {\"refresh\":\"synthetic-refresh\",\"access\":\"synthetic-access\",\"expires\":1767225600000,\"provider_data\":\"account:synthetic\"},\n  \"unused\": {\"note\":\"neither kind\"}\n}\n";

fn write_state(home: &Path, dir: &str, content: &str) {
    fs::create_dir_all(home.join(dir)).unwrap();
    fs::write(home.join(dir).join("auth.json"), content).unwrap();
}

fn expected() -> AuthStore {
    let mut store = AuthStore::default();
    store.providers.insert(
        "plain".into(),
        ProviderAuth::ApiKey {
            key: "synthetic-plain".into(),
            region: None,
        },
    );
    store.providers.insert(
        "regional".into(),
        ProviderAuth::ApiKey {
            key: "synthetic-regional".into(),
            region: Some("china".into()),
        },
    );
    store.providers.insert(
        "signed-in".into(),
        ProviderAuth::OAuth {
            refresh: "synthetic-refresh".into(),
            access: "synthetic-access".into(),
            expires: 1_767_225_600_000,
            provider_data: Some("account:synthetic".into()),
        },
    );
    store
}

#[test]
fn reads_every_credential_kind_zig_writes_and_skips_entries_of_neither_kind() {
    let home = tempfile::tempdir().unwrap();
    write_state(home.path(), ".oxap", ZIG_WRITTEN);
    assert_eq!(AuthStore::load_file(home.path()).unwrap(), expected());
}

#[test]
fn written_json_reads_back_to_the_same_store() {
    let store = expected();
    assert_eq!(AuthStore::parse(&store.to_json()).unwrap(), store);
}

#[test]
fn legacy_state_directory_is_read_only_while_the_new_one_is_absent() {
    let home = tempfile::tempdir().unwrap();
    write_state(home.path(), ".oapx", ZIG_WRITTEN);
    assert_eq!(auth_file(home.path()), home.path().join(".oapx/auth.json"));
    assert_eq!(AuthStore::load_file(home.path()).unwrap(), expected());

    fs::create_dir(home.path().join(".oxap")).unwrap();
    assert_eq!(auth_file(home.path()), home.path().join(".oxap/auth.json"));
    assert_eq!(
        AuthStore::load_file(home.path()).unwrap(),
        AuthStore::default()
    );
}

#[test]
fn legacy_name_that_is_a_file_is_not_state() {
    let home = tempfile::tempdir().unwrap();
    fs::write(home.path().join(".oapx"), "").unwrap();
    assert_eq!(auth_file(home.path()), home.path().join(".oxap/auth.json"));
}

#[test]
fn missing_file_is_an_empty_store_and_an_unreadable_one_is_an_error() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        AuthStore::load_file(home.path()).unwrap(),
        AuthStore::default()
    );
    fs::create_dir_all(home.path().join(".oxap/auth.json")).unwrap();
    assert!(AuthStore::load_file(home.path()).is_err());
}

#[test]
fn malformed_entry_names_the_provider_without_its_secret() {
    for content in [
        r#"{"broken":{"api_key":7}}"#,
        r#"{"broken":{"api_key":"synthetic-secret","region":null}}"#,
        r#"{"broken":{"refresh":"synthetic-secret","expires":1}}"#,
        r#"{"broken":{"refresh":"synthetic-secret","access":"synthetic-secret","expires":"soon"}}"#,
        r#"{"broken":"synthetic-secret"}"#,
    ] {
        let message = AuthStore::parse(content).unwrap_err().to_string();
        assert!(message.contains("\"broken\""), "{message}");
        assert!(!message.contains("synthetic-secret"), "{message}");
    }
    let debug = format!("{:?}", expected());
    assert!(!debug.contains("synthetic"), "{debug}");
}

#[test]
fn non_object_store_is_refused() {
    assert!(AuthStore::parse("[]").is_err());
    assert!(AuthStore::parse("{").is_err());
}

#[test]
fn keychain_service_prefers_the_first_non_empty_override() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    };
    assert_eq!(keychain_service_in(env(&[])), KEYCHAIN_SERVICE);
    assert_eq!(
        keychain_service_in(env(&[("OAPX_KEYCHAIN_SERVICE", "old")])),
        "old"
    );
    assert_eq!(
        keychain_service_in(env(&[
            ("OXAP_KEYCHAIN_SERVICE", "new"),
            ("OAPX_KEYCHAIN_SERVICE", "old")
        ])),
        "new"
    );
    assert_eq!(
        keychain_service_in(env(&[
            ("OXAP_KEYCHAIN_SERVICE", ""),
            ("OAPX_KEYCHAIN_SERVICE", "old")
        ])),
        "old"
    );
    assert_eq!(
        keychain_service_in(env(&[("OAPX_KEYCHAIN_SERVICE", "")])),
        KEYCHAIN_SERVICE
    );
}
