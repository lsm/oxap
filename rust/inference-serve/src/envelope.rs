use oxap_protocol::{ProtocolError, ProviderErrorPayload, TYPE_PROVIDER_ERROR};
use serde::Serialize;
use serde_json::value::RawValue;
use std::sync::atomic::{AtomicU64, Ordering};

pub const PROTOCOL: &str = oxap_protocol::PROTOCOL;
pub const VERSION: &str = oxap_protocol::VERSION;
pub const PROFILE: &str = oxap_protocol::PROVIDER_PROFILE;

pub const CODE_PROTOCOL_VIOLATION: &str = "protocol_violation";
pub const CODE_PROVIDER_UNAVAILABLE: &str = "provider_unavailable";

#[derive(Clone, Debug, Serialize)]
pub struct Envelope {
    pub protocol: &'static str,
    pub version: &'static str,
    pub profile: &'static str,
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inference_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u64>,
    pub payload: Box<RawValue>,
}

impl Envelope {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[derive(Debug, Default)]
pub struct Ids {
    issued: AtomicU64,
}

impl Ids {
    pub fn next(&self) -> String {
        format!("e{}", self.issued.fetch_add(1, Ordering::Relaxed) + 1)
    }

    pub fn error(&self, in_reply_to: Option<&str>, code: &str, message: &str) -> Envelope {
        let payload = serde_json::json!(ProviderErrorPayload {
            error: ProtocolError {
                code: code.into(),
                message: message.into(),
                ..ProtocolError::default()
            },
            protocol_versions: vec![VERSION.into()],
        });
        self.reply(TYPE_PROVIDER_ERROR, in_reply_to, None, &payload)
    }

    pub fn reply(
        &self,
        kind: &str,
        in_reply_to: Option<&str>,
        inference_id: Option<&str>,
        payload: &serde_json::Value,
    ) -> Envelope {
        Envelope {
            protocol: PROTOCOL,
            version: VERSION,
            profile: PROFILE,
            kind: kind.into(),
            id: self.next(),
            in_reply_to: in_reply_to.map(Into::into),
            inference_id: inference_id.map(Into::into),
            sequence: None,
            payload: serde_json::value::to_raw_value(payload).unwrap_or_default(),
        }
    }
}

pub(crate) fn scoped(kind: &str) -> bool {
    matches!(
        kind,
        "inference.started"
            | "inference.part.started"
            | "inference.part.delta"
            | "inference.part.ended"
            | "inference.completed"
            | "inference.failed"
    )
}
