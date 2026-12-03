#[cfg(unix)]
use oxap_provider::{ContentPart, ToolCall};
#[cfg(unix)]
use oxap_tools::mcp::bridge::Bridge;
#[cfg(unix)]
use serde_json::json;

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = std::env::args().nth(1).ok_or("missing endpoint")?;
    let mut bridge = Bridge::default();
    bridge.load_config_json(&json!([{"name":"remote", "endpoint":endpoint}]).to_string())?;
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
