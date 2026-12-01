use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};

pub const PROTOCOL: &str = "open-agent-protocol";
pub const VERSION: &str = "0.1";
pub const PROFILE: &str = "open-agent-protocol.model-provider-core";

pub const CODE_PROTOCOL_VIOLATION: &str = "protocol_violation";
pub const CODE_PROVIDER_UNAVAILABLE: &str = "provider_unavailable";

#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    pub kind: String,
    pub id: String,
    pub in_reply_to: Option<String>,
    pub inference_id: Option<String>,
    pub sequence: Option<u64>,
    pub payload: Value,
}

impl Envelope {
    pub fn to_value(&self) -> Value {
        let mut out = Map::new();
        out.insert("protocol".into(), json!(PROTOCOL));
        out.insert("version".into(), json!(VERSION));
        out.insert("profile".into(), json!(PROFILE));
        out.insert("type".into(), json!(self.kind));
        out.insert("id".into(), json!(self.id));
        if let Some(reply) = &self.in_reply_to {
            out.insert("in_reply_to".into(), json!(reply));
        }
        if let Some(inference) = &self.inference_id {
            out.insert("inference_id".into(), json!(inference));
        }
        if let Some(sequence) = self.sequence {
            out.insert("sequence".into(), json!(sequence));
        }
        out.insert("payload".into(), self.payload.clone());
        Value::Object(out)
    }
}

#[derive(Debug, Default)]
pub struct Ids {
    issued: AtomicU64,
}

impl Ids {
    pub(crate) fn next(&self) -> String {
        format!("e{}", self.issued.fetch_add(1, Ordering::Relaxed) + 1)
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
