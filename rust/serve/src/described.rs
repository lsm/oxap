use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use oxap_inference_serve::{Runner, CODE_MODEL_NOT_FOUND, PROFILE, PROTOCOL, VERSION};
use oxap_provider::{
    CompatOptions, ListedModel, AZURE_OPENAI_RESPONSES_API, OPENAI_CODEX_RESPONSES_API,
    OPENAI_RESPONSES_API,
};
use serde_json::{json, Map, Value};

pub(crate) const DESCRIBE: &str = "provider.describe.request";
pub(crate) const MODELS: &str = "provider.models.list.request";
const PROFILE_REVISION: &str = "ea5e5b9b29dc27a3e84eb6fe6a0f5055fb437988";

fn wire(api: &str) -> Option<&'static str> {
    match api {
        "openai-completions" => Some("openai-chat-completions"),
        "anthropic-messages" => Some("anthropic-messages"),
        OPENAI_RESPONSES_API | AZURE_OPENAI_RESPONSES_API | OPENAI_CODEX_RESPONSES_API => {
            Some(OPENAI_RESPONSES_API)
        }
        "google-generative-ai" => Some("other:google-generative-ai"),
        "google-gemini-cli" => Some("other:google-gemini-cli"),
        "ollama" => Some("other:ollama-chat"),
        _ => None,
    }
}

fn named(component: &str) -> (&str, Option<&str>) {
    match component.strip_prefix("other:") {
        Some(id) => ("other", Some(id)),
        None => (component, None),
    }
}

fn served(runner: &Runner) -> impl Iterator<Item = (&ListedModel, &'static str)> {
    runner
        .models
        .iter()
        .filter_map(|listed| Some((listed, wire(&listed.model.api)?)))
}

fn set_positive(target: &mut Value, key: &str, value: u32) {
    if value > 0 {
        target[key] = json!(value);
    }
}

fn compatibility(options: &CompatOptions) -> Map<String, Value> {
    [
        ("max_tokens_field", json!(options.max_tokens_field)),
        ("supports_store", json!(options.supports_store)),
        (
            "supports_developer_role",
            json!(options.supports_developer_role),
        ),
        (
            "supports_reasoning_effort",
            json!(options.supports_reasoning_effort),
        ),
        ("supports_strict_mode", json!(options.supports_strict_mode)),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_null())
    .map(|(name, value)| (name.into(), value))
    .collect()
}

fn providers(runner: &Runner) -> Vec<Value> {
    let mut described = Vec::new();
    let mut seen = Vec::new();
    for (listed, wire) in served(runner) {
        let model = &listed.model;
        if seen.contains(&(model.provider.as_str(), wire)) {
            continue;
        }
        seen.push((model.provider.as_str(), wire));
        let (context, output) = served(runner)
            .filter(|(other, other_wire)| {
                other.model.provider == model.provider && *other_wire == wire
            })
            .fold((0, 0), |(context, output), (other, _)| {
                (
                    context.max(other.model.context_window),
                    output.max(other.model.max_tokens),
                )
            });
        let (named_wire, wire_id) = named(wire);
        let mut descriptor = json!({"id": model.provider, "wire": named_wire,
            "framing": if model.api == "ollama" { "ndjson" } else { "sse" },
            "endpoint": model.base_url.clone().unwrap_or_default(),
            "snapshot_policies": ["never"], "answers_sync": true, "credential_grant": "none",
            "grant_kinds": [],
            "allows_anonymous": model.allows_anonymous, "round_trips_carry": false});
        if let Some(id) = wire_id {
            descriptor["wire_id"] = json!(id);
        }
        if crate::grant::SUPPORTED {
            descriptor["credential_grant"] = json!("out_of_band");
            descriptor["grant_kinds"] = json!(["static"]);
        }
        if let Some(options) = &model.compat {
            let facts = compatibility(options);
            if !facts.is_empty() {
                descriptor["compatibility"] = Value::Object(facts);
            }
        }
        set_positive(&mut descriptor, "context_window", context);
        set_positive(&mut descriptor, "max_output_tokens", output);
        described.push(descriptor);
    }
    described
}

fn entry(listed: &ListedModel, wire: &str) -> Value {
    let model = &listed.model;
    let mut capabilities = vec!["chat", "streaming", "tools"];
    let mut inputs = vec!["text"];
    if listed.image_input {
        capabilities.push("vision");
        inputs.push("image");
    }
    if model.reasoning {
        capabilities.push("reasoning");
    }
    let auth_status = if model.allows_anonymous {
        "authenticated"
    } else {
        "unknown"
    };
    let mut entry = json!({"model_ref": format!("{}/{wire}@{}", model.provider, model.id),
        "model_id": model.id, "provider_id": model.provider, "wire": named(wire).0,
        "capabilities": capabilities, "auth_status": auth_status,
        "input_modalities": inputs, "output_modalities": ["text"]});
    if !listed.name.is_empty() {
        entry["display_name"] = json!(listed.name);
    }
    set_positive(&mut entry, "context_window", model.context_window);
    set_positive(&mut entry, "max_output_tokens", model.max_tokens);
    for (key, value) in &listed.published {
        entry[key] = value.clone();
    }
    entry
}

fn models(runner: &Runner, provider: Option<&str>) -> Vec<Value> {
    served(runner)
        .filter(|(listed, _)| provider.is_none_or(|wanted| listed.model.provider == wanted))
        .map(|(listed, wire)| entry(listed, wire))
        .collect()
}

fn revision(runner: &Runner) -> String {
    let mut hasher = DefaultHasher::new();
    json!([providers(runner), models(runner, None)])
        .to_string()
        .hash(&mut hasher);
    format!("{}+{:016x}", env!("CARGO_PKG_VERSION"), hasher.finish())
}

pub(crate) fn answer(runner: &Runner, id: &str, kind: &str, payload: &Value) -> String {
    let (kind, payload) = if kind == DESCRIBE {
        let payload = json!({"providers": providers(runner), "protocol_versions": [VERSION],
            "profile_revision": PROFILE_REVISION});
        ("provider.describe.response", payload)
    } else {
        let provider = payload.get("provider_id").and_then(Value::as_str);
        if provider.is_some_and(|wanted| {
            !served(runner).any(|(listed, _)| listed.model.provider == wanted)
        }) {
            let refused = runner
                .ids
                .error(Some(id), CODE_MODEL_NOT_FOUND, "no such provider");
            return refused.to_json();
        }
        let payload = json!({"models": models(runner, provider), "catalog": {"complete": false}});
        ("provider.models.list.response", payload)
    };
    json!({"protocol": PROTOCOL, "version": VERSION, "profile": PROFILE, "type": kind,
        "id": runner.ids.next(), "in_reply_to": id, "capability_revision": revision(runner),
        "payload": payload})
    .to_string()
}
