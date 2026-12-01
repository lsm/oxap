use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    OpenAiResponses,
    AnthropicMessages,
    OpenAiChat,
}

impl Wire {
    pub fn as_str(self) -> &'static str {
        match self {
            Wire::OpenAiResponses => "openai-responses",
            Wire::AnthropicMessages => "anthropic-messages",
            Wire::OpenAiChat => "openai-chat-completions",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceClass {
    DocumentedControl,
    CompatibilityCandidate,
    DocumentedConfiguration,
}

impl EvidenceClass {
    pub fn as_str(self) -> &'static str {
        match self {
            EvidenceClass::DocumentedControl => "documented-control",
            EvidenceClass::CompatibilityCandidate => "compatibility-candidate",
            EvidenceClass::DocumentedConfiguration => "documented-configuration",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub id: String,
    pub wire: Wire,
    pub base_url: String,
    pub path: String,
    pub model: String,
    pub evidence_class: EvidenceClass,
    pub source_url: String,
    pub qualification: String,
}

struct Row(
    &'static str,
    Wire,
    &'static str,
    &'static str,
    &'static str,
    EvidenceClass,
    &'static str,
    &'static str,
);

const ZAI_CHINA_CODING_PLAN: [Row; 4] = [
    Row(
        "zai-cn-responses-control",
        Wire::OpenAiResponses,
        "https://open.bigmodel.cn/api/v1",
        "/responses",
        "glm-5.3",
        EvidenceClass::DocumentedControl,
        "https://docs.bigmodel.cn/cn/coding-plan/tool/codex",
        "Codex configuration explicitly documents this base, Responses wire, and model; the composed /responses URL is inferred.",
    ),
    Row(
        "zai-cn-responses-glm-5.3-flash",
        Wire::OpenAiResponses,
        "https://open.bigmodel.cn/api/v1",
        "/responses",
        "glm-5.3-flash",
        EvidenceClass::CompatibilityCandidate,
        "https://docs.bigmodel.cn/cn/coding-plan/latest-model.md",
        "The model is documented for China Coding Plan, but its exact Codex Responses combination is not.",
    ),
    Row(
        "zai-cn-anthropic",
        Wire::AnthropicMessages,
        "https://open.bigmodel.cn/api/anthropic",
        "/v1/messages",
        "glm-5.3-flash[1m]",
        EvidenceClass::DocumentedConfiguration,
        "https://docs.bigmodel.cn/cn/coding-plan/tool/claude",
        "Claude Code configuration explicitly documents this base and model alias.",
    ),
    Row(
        "zai-cn-chat",
        Wire::OpenAiChat,
        "https://open.bigmodel.cn/api/coding/paas/v4",
        "/chat/completions",
        "glm-5.3-flash",
        EvidenceClass::CompatibilityCandidate,
        "https://docs.bigmodel.cn/cn/coding-plan/quick-start.md",
        "The Chat Completions base and model availability are documented separately. Observed 2026-10-04 with the owner's key, identically on this base and on https://api.z.ai/api/coding/paas/v4: the base lists this model; reasoning is on by default and returns as message.reasoning_content; thinking {type: enabled|disabled} is accepted (disabled stops reasoning on glm-5.3, while glm-4.5-air still reasons briefly); enable_thinking is refused with code 1210; reasoning_effort is accepted; an assistant turn replayed with its reasoning_content is accepted, which is what the vendor's Thinking Mode guide asks of the Coding Plan's preserved thinking (https://docs.z.ai/guides/capabilities/thinking-mode).",
    ),
];

pub fn zai_china_coding_plan() -> Vec<Preset> {
    ZAI_CHINA_CODING_PLAN
        .iter()
        .map(
            |&Row(id, wire, base_url, path, model, evidence_class, source_url, qualification)| {
                Preset {
                    id: id.into(),
                    wire,
                    base_url: base_url.into(),
                    path: path.into(),
                    model: model.into(),
                    evidence_class,
                    source_url: source_url.into(),
                    qualification: qualification.into(),
                }
            },
        )
        .collect()
}

pub fn zai_preset(id: &str) -> Result<Preset, String> {
    zai_china_coding_plan()
        .into_iter()
        .find(|preset| preset.id == id)
        .ok_or_else(|| format!("provider: unknown Z.ai preset {id:?}"))
}

pub fn validate_preset(preset: &Preset) -> Result<(), String> {
    let rest = preset
        .base_url
        .strip_prefix("https://")
        .or_else(|| preset.base_url.strip_prefix("http://"));
    let authority = rest.map(|rest| rest.split('/').next().unwrap_or(""));
    let valid_base = matches!(authority, Some(a) if !a.is_empty() && !a.contains('@'))
        && !preset.base_url.contains(['?', '#']);
    if !valid_base {
        return Err("provider: preset has an invalid base URL".into());
    }
    if preset.id.is_empty()
        || preset.model.is_empty()
        || !preset.path.starts_with('/')
        || preset.path.contains(['?', '#'])
    {
        return Err("provider: preset is incomplete".into());
    }
    Ok(())
}

pub fn evidence_request_body(preset: &Preset) -> Value {
    let messages = json!([{"role": "user", "content": "Reply with OK."}]);
    match preset.wire {
        Wire::OpenAiResponses => {
            json!({"model": preset.model, "input": "Reply with OK.", "stream": true})
        }
        Wire::AnthropicMessages => {
            json!({"model": preset.model, "max_tokens": 8, "messages": messages, "stream": true})
        }
        Wire::OpenAiChat => {
            json!({"model": preset.model, "messages": messages, "max_tokens": 8, "stream": true})
        }
    }
}

pub fn inspect_evidence_sse(wire: Wire, data: &str) -> Result<(Vec<String>, bool), String> {
    let mut events = Vec::new();
    let mut event = String::new();
    let mut completed = false;
    for line in data.lines() {
        if let Some(name) = line.strip_prefix("event: ") {
            event = name.trim().to_string();
            if !event.is_empty() {
                events.push(event.clone());
            }
        } else if let Some(value) = line.strip_prefix("data: ") {
            let value = value.trim();
            if value == "[DONE]" {
                completed = wire == Wire::OpenAiChat;
                continue;
            }
            let parsed: Value = serde_json::from_str(value).unwrap_or(Value::Bool(false));
            let kind = match &parsed {
                Value::Null => "",
                Value::Object(fields) => match fields.get("type") {
                    None | Some(Value::Null) => "",
                    Some(Value::String(kind)) => kind.as_str(),
                    Some(_) => return Err("provider: malformed SSE JSON".into()),
                },
                _ => return Err("provider: malformed SSE JSON".into()),
            };
            if event.is_empty() && !kind.is_empty() {
                events.push(kind.to_string());
            }
            if (wire == Wire::OpenAiResponses && kind == "response.completed")
                || (wire == Wire::AnthropicMessages && kind == "message_stop")
            {
                completed = true;
            }
        } else if line.is_empty() {
            event.clear();
        }
    }
    Ok((events, completed))
}
