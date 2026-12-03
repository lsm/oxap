#[cfg(unix)]
use oxap_auth::{keychain_service, SystemKeychain};
#[cfg(unix)]
use oxap_protocol::{
    ToolSourceAttachment, TOOL_SOURCE_MCP, TOOL_SOURCE_PROCESS, TOOL_SOURCE_REMOTE,
};
#[cfg(unix)]
use oxap_provider::{ContentPart, ToolCall};
#[cfg(unix)]
use oxap_tools::mcp::ServerConfig;
#[cfg(unix)]
use oxap_tools::{mcp::bridge::Bridge, mcp_oauth_credentials::CredentialStore};
#[cfg(unix)]
use serde_json::json;

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let endpoint = args
        .next()
        .ok_or("missing endpoint")?
        .into_string()
        .map_err(|_| "endpoint must be UTF-8")?;
    if endpoint == "--attachments" {
        let args: Vec<_> = args.collect();
        let [endpoint, python, script] = args.as_slice() else {
            return Err("expected an endpoint, Python executable and script".into());
        };
        return attachments(
            endpoint.to_str().ok_or("endpoint must be UTF-8")?,
            python.to_str().ok_or("Python path must be UTF-8")?,
            script.to_str().ok_or("script must be UTF-8")?,
        );
    }
    let mode = args.next();
    if mode.as_ref().is_some_and(|mode| mode == "--login") {
        let home = std::path::PathBuf::from(args.next().ok_or("missing state home")?);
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
    println!("{}", call(&mut bridge, "mcp_remote_echo")?);
    Ok(())
}

#[cfg(unix)]
fn attachments(
    endpoint: &str,
    python: &str,
    script: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let process = ToolSourceAttachment {
        id: "local".into(),
        kind: TOOL_SOURCE_PROCESS.into(),
        display_name: "Local probe".into(),
        protocol: TOOL_SOURCE_MCP.into(),
        command: python.into(),
        args: vec!["-u".into(), "-c".into(), script.into()],
        environment: vec!["MCP_ALLOWED".into(), "MCP_EXPLICIT=explicit".into()],
        ..Default::default()
    };
    let remote = ToolSourceAttachment {
        id: "remote".into(),
        kind: TOOL_SOURCE_REMOTE.into(),
        protocol: TOOL_SOURCE_MCP.into(),
        endpoint: endpoint.into(),
        ..Default::default()
    };
    let allowed = [
        ("MCP_ALLOWED".into(), "allowed".into()),
        ("MCP_EXPLICIT".into(), "inherited".into()),
    ]
    .into();
    let configured = [ServerConfig {
        name: remote.id.clone(),
        endpoint: Some(endpoint.into()),
        headers: vec![("X-MCP-Verify".into(), "attachment".into())],
        ..Default::default()
    }];
    let wrong_remote = ToolSourceAttachment {
        endpoint: format!("{endpoint}/other"),
        ..remote.clone()
    };
    let refused = Bridge::from_attachments(&[wrong_remote], &allowed, &configured)
        .err()
        .ok_or("unregistered endpoint was accepted")?;
    assert_eq!(refused.source_id, "remote");
    assert_eq!(
        refused.detail,
        "no matching remote tool source is configured"
    );
    let unlisted = ToolSourceAttachment {
        environment: vec!["MCP_UNLISTED".into()],
        ..process.clone()
    };
    let refused = Bridge::from_attachments(&[unlisted], &allowed, &configured)
        .err()
        .ok_or("unlisted environment was accepted")?;
    assert_eq!(refused.source_id, "local");
    assert_eq!(refused.field.as_deref(), Some("MCP_UNLISTED"));
    for environment in [
        ["MCP_ALLOWED", "MCP_ALLOWED=other"],
        ["MCP_ALLOWED=first", "MCP_ALLOWED=second"],
    ] {
        let duplicate = ToolSourceAttachment {
            environment: environment.map(str::to_owned).into(),
            ..process.clone()
        };
        let refused = Bridge::from_attachments(&[duplicate], &allowed, &configured)
            .err()
            .ok_or("duplicate environment name was accepted")?;
        assert_eq!(refused.source_id, "local");
        assert_eq!(refused.field.as_deref(), Some("MCP_ALLOWED"));
    }
    println!("refused=unregistered,unlisted-env,duplicate-env");

    let expected = [process.descriptor(), remote.descriptor()];
    let (mut bridge, descriptors) =
        Bridge::from_attachments(&[process, remote], &allowed, &configured)?;
    assert_eq!(descriptors, expected);
    bridge.discover()?;
    for (source, tool) in [("local", "mcp_local_probe"), ("remote", "mcp_remote_echo")] {
        assert_eq!(bridge.source_for_tool(tool), Some(source));
    }
    println!("sources={},{}", descriptors[0].id, descriptors[1].id);
    println!("local={}", call(&mut bridge, "mcp_local_probe")?);
    println!("remote={}", call(&mut bridge, "mcp_remote_echo")?);
    Ok(())
}

#[cfg(unix)]
fn call(bridge: &mut Bridge, name: &str) -> Result<String, Box<dyn std::error::Error>> {
    let result = bridge.call(
        &ToolCall {
            id: "example".into(),
            name: name.into(),
            arguments: json!({"text":"hello"}).to_string(),
            thought_signature: None,
        },
        &|| false,
    )?;
    match result.parts.as_slice() {
        [ContentPart::Text(part)] if !result.is_error => Ok(part.text.clone()),
        _ => Err("unexpected tool result".into()),
    }
}

#[cfg(not(unix))]
fn main() {}
