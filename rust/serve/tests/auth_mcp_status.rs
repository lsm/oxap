#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::{Command, Output};

use oxap_auth::{AuthStore, ProviderAuth};
use serde_json::json;

const ENDPOINT: &str = "https://example.invalid/mcp";
const VALID_DATA: &str = r#"{"issuer":"issuer","token_endpoint":"token","client_id":"client","resource":"https://example.invalid/mcp"}"#;

fn status(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxap-rust-hub"))
        .args(["auth", "mcp-status"])
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("NODE_ENV", "test")
        .current_dir(home)
        .output()
        .unwrap()
}

fn expect(home: &Path, stdout: &str, error: Option<&str>) {
    let output = status(home, &["--endpoint", ENDPOINT]);
    assert_eq!(output.status.code(), Some(i32::from(error.is_some())));
    assert_eq!(output.stdout, stdout.as_bytes());
    assert_eq!(
        output.stderr,
        error
            .map_or_else(String::new, |code| format!("error: {code}\n"))
            .as_bytes()
    );
}

#[test]
fn mcp_status_reports_only_current_credentials_and_refreshability() {
    let home = tempfile::tempdir().unwrap();
    let mut store = AuthStore::default();
    expect(home.path(), "", Some("AuthLoginFailed"));
    for (access, refresh, expires, stdout, error) in [
        ("synthetic-access", "", i64::MAX, "authenticated\n", None),
        (
            "synthetic-access",
            "synthetic-refresh",
            i64::MAX,
            "authenticated (refreshable)\n",
            None,
        ),
        (
            "synthetic-access",
            "synthetic-refresh",
            0,
            "",
            Some("AuthLoginFailed"),
        ),
        (
            "",
            "synthetic-refresh",
            i64::MAX,
            "",
            Some("AuthLoginFailed"),
        ),
    ] {
        store.providers.insert(
            format!("mcp:{ENDPOINT}"),
            ProviderAuth::OAuth {
                access: access.into(),
                refresh: refresh.into(),
                expires,
                provider_data: Some(VALID_DATA.into()),
            },
        );
        store.save_file(home.path()).unwrap();
        expect(home.path(), stdout, error);
        let persisted = AuthStore::load_file(home.path()).unwrap();
        assert!(persisted == store);
    }
}

#[test]
fn mcp_status_redacts_endpoint_and_invalid_metadata() {
    let home = tempfile::tempdir().unwrap();
    let output = status(
        home.path(),
        &[
            "--endpoint",
            "https://user:synthetic-secret@example.invalid/mcp",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, b"error: InvalidOAuthUrl\n");

    let mut store = AuthStore::default();
    let wrong_resource = json!({
        "issuer": "synthetic-issuer",
        "token_endpoint": "synthetic-token-endpoint",
        "client_id": "synthetic-client",
        "resource": "https://example.invalid/another"
    })
    .to_string();
    let array = json!([
        "synthetic-client",
        "synthetic-issuer",
        "synthetic-token-endpoint",
        ENDPOINT
    ])
    .to_string();
    for (data, error) in [
        (None, "AuthLoginFailed"),
        (Some("{}"), "InvalidOAuthResponse"),
        (Some(&wrong_resource), "InvalidOAuthResponse"),
        (Some(&array), "InvalidOAuthResponse"),
        (Some("{"), "UnexpectedEndOfInput"),
    ] {
        store.providers.insert(
            format!("mcp:{ENDPOINT}"),
            ProviderAuth::OAuth {
                access: "synthetic-access".into(),
                refresh: "synthetic-refresh".into(),
                expires: i64::MAX,
                provider_data: data.map(str::to_owned),
            },
        );
        store.save_file(home.path()).unwrap();
        expect(home.path(), "", Some(error));
    }
}
