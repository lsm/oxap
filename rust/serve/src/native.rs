use std::sync::Arc;

use oxap_adapter::runtime::Runtime;
use oxap_adapter::Adapter;
use serde_json::Value;

use crate::provider::Served;

#[cfg(not(unix))]
pub(crate) fn adapter(
    _: &Arc<Served>,
    _: &str,
    _: &[String],
    _: Option<&Value>,
    _: Option<String>,
    _: Runtime,
) -> Result<Arc<dyn Adapter>, String> {
    Err("unavailable: the native Rust agent loop needs a Unix host".into())
}

#[cfg(unix)]
pub(crate) fn adapter(
    served: &Arc<Served>,
    model: &str,
    environment: &[String],
    tool_sources: Option<&Value>,
    home: Option<String>,
    runtime: Runtime,
) -> Result<Arc<dyn Adapter>, String> {
    use oxap_agent::{Config, ProviderStreamer};
    use oxap_provider::{ContentPart, TextPart, ToolResult};
    use oxap_tools::{mcp::ServerConfig, permission, tool};

    served.wait(0, std::time::Duration::from_secs(30));
    let runner = served.runner();
    let mut listed = runner.models.iter().map(|listed| &listed.model);
    let model = listed
        .find(|listed| oxap_adapter_oxap::model_ref(listed) == model)
        .ok_or("model names a model the catalog does not list")?;
    let root = std::env::current_dir().map_err(|err| format!("working directory: {err}"))?;
    let current = served.clone();
    let streamer = Arc::new(ProviderStreamer::new(move || current.runner()));
    let config = Config {
        tools: tool::tools(),
        ..Config::new(model.clone(), streamer)
    };
    let allowed = environment.iter().filter_map(|entry| entry.split_once('='));
    let sources = tool_sources
        .and_then(Value::as_object)
        .into_iter()
        .flatten();
    let remotes = sources.filter(|(_, source)| source["kind"] == "remote");
    let remotes = remotes.map(|(id, source)| ServerConfig {
        name: id.clone(),
        endpoint: source["endpoint"].as_str().map(str::to_owned),
        ..ServerConfig::default()
    });
    let mut adapter = oxap_adapter_oxap::Adapter::new(config, |call, cancel| {
        let cancelled = || cancel.is_cancelled();
        tool::execute_cancellable(call, None, &cancelled).unwrap_or_else(|| ToolResult {
            tool_call_id: call.id.clone(),
            tool_name: call.name.clone(),
            parts: vec![ContentPart::Text(TextPart {
                text: "Tool execution failed: ToolNotFound".into(),
            })],
            is_error: true,
            ..ToolResult::default()
        })
    })
    .with_runtime(runtime)
    .with_models(
        runner
            .models
            .iter()
            .map(|listed| oxap_provider::Model {
                name: listed.name.clone(),
                ..listed.model.clone()
            })
            .collect(),
    )
    .with_workspace_root(root.to_string_lossy())
    .with_source_environment(
        allowed
            .map(|(name, value)| (name.into(), value.into()))
            .collect(),
    )
    .with_remote_sources(remotes.collect());
    if let Some(home) = home.filter(|home| !home.is_empty()) {
        adapter = adapter.with_permission_store(permission::home_permissions_path(home.as_ref()));
    }
    Ok(Arc::new(adapter))
}
