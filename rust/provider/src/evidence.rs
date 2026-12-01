use std::io::Read;
use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::header::CONTENT_TYPE;
use reqwest::redirect::Policy;

use crate::zai::{evidence_request_body, inspect_evidence_sse, validate_preset, Preset, Wire};

const MAX_EVIDENCE_RESPONSE: u64 = 1 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceResult {
    pub preset_id: String,
    pub wire: Wire,
    pub model: String,
    pub status_code: u16,
    pub media_type: String,
    pub events: Vec<String>,
    pub completed: bool,
}

pub fn run_evidence(
    preset: &Preset,
    credential: &str,
    timeout: Duration,
) -> (EvidenceResult, Result<(), String>) {
    let mut result = EvidenceResult {
        preset_id: preset.id.clone(),
        wire: preset.wire,
        model: preset.model.clone(),
        status_code: 0,
        media_type: String::new(),
        events: Vec::new(),
        completed: false,
    };
    let outcome = send(preset, credential, timeout, &mut result);
    (result, outcome)
}

fn send(
    preset: &Preset,
    credential: &str,
    timeout: Duration,
    result: &mut EvidenceResult,
) -> Result<(), String> {
    validate_preset(preset)?;
    if credential.is_empty() {
        return Err("provider: an explicit credential is required".into());
    }
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(timeout)
        .build()
        .map_err(|error| format!("provider: evidence client: {error}"))?;
    let url = format!("{}{}", preset.base_url.trim_end_matches('/'), preset.path);
    let request = client
        .post(url)
        .header(CONTENT_TYPE, "application/json")
        .body(evidence_request_body(preset).to_string());
    let request = match preset.wire {
        Wire::AnthropicMessages => request
            .header("x-api-key", credential)
            .header("anthropic-version", "2023-06-01"),
        _ => request.header("Authorization", format!("Bearer {credential}")),
    };
    let response = request
        .send()
        .map_err(|error| format!("provider: evidence request failed: {error}"))?;
    result.status_code = response.status().as_u16();
    result.media_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or("")
        .trim()
        .to_string();
    let mut data = Vec::new();
    response
        .take(MAX_EVIDENCE_RESPONSE + 1)
        .read_to_end(&mut data)
        .map_err(|error| format!("provider: read evidence response: {error}"))?;
    if data.len() as u64 > MAX_EVIDENCE_RESPONSE {
        return Err("provider: evidence response exceeded 1 MiB".into());
    }
    if !(200..300).contains(&result.status_code) {
        return Err(format!(
            "provider: evidence endpoint returned HTTP {}",
            result.status_code
        ));
    }
    if result.media_type != "text/event-stream" {
        return Err(format!(
            "provider: expected text/event-stream, got {:?}",
            result.media_type
        ));
    }
    let text = String::from_utf8_lossy(&data);
    let (events, completed) = inspect_evidence_sse(preset.wire, &text)?;
    result.events = events;
    result.completed = completed;
    if !completed {
        return Err("provider: stream ended without a completion marker".into());
    }
    Ok(())
}
