#[cfg(unix)]
use oxap_auth::{keychain_service, SystemKeychain};
#[cfg(unix)]
use oxap_provider::{ContentPart, ToolCall};
#[cfg(unix)]
use oxap_tools::{mcp::bridge::Bridge, mcp_oauth_credentials::CredentialStore};
#[cfg(unix)]
use serde_json::json;

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = std::env::args().nth(1).ok_or("missing endpoint")?;
    let mode = std::env::args_os().nth(2);
    if mode.as_ref().is_some_and(|mode| mode == "--login") {
        let home =
            std::path::PathBuf::from(std::env::args_os().nth(3).ok_or("missing state home")?);
        CredentialStore {
            home: &home,
            keychain: &SystemKeychain,
            service: &keychain_service(),
        }
        .login(&endpoint, &mut |url| println!("{url}"))?;
        return Ok(());
    }
    let repeat_discovery = mode
        .as_ref()
        .is_some_and(|mode| mode == "--repeat-discovery");
    let mut bridge = match mode {
        Some(home) if !repeat_discovery => {
            Bridge::with_oauth_store(home.into(), keychain_service())
        }
        _ => Bridge::default(),
    };
    bridge.load_config_json(&json!([{"name":"remote", "endpoint":endpoint}]).to_string())?;
    if repeat_discovery {
        if bridge.discover().is_ok() || bridge.discover().is_ok() {
            return Err("expected both discoveries to fail".into());
        }
        println!("discovery_failures=2");
        return Ok(());
    }
    bridge.discover()?;
    let result = bridge.call(
        &ToolCall {
            id: "example".into(),
            name: "mcp_remote_echo".into(),
            arguments: json!({"text":"hello"}).to_string(),
            thought_signature: None,
        },
        &|| false,
    )?;
    match &result.parts[..] {
        [ContentPart::Text(part)] if !result.is_error => println!("{}", part.text),
        _ => return Err("unexpected tool result".into()),
    }
    Ok(())
}

#[cfg(not(unix))]
fn main() {}
