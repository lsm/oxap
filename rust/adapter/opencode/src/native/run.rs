use oxap_adapter::gojson::{raw, structure, zero};
use serde::Deserialize;

use super::{
    decode_data, Error, Event, Raw, TYPE_EXECUTION_FAILED, TYPE_EXECUTION_INTERRUPTED,
    TYPE_EXECUTION_STARTED, TYPE_EXECUTION_SUCCEEDED, TYPE_INBOX_CANCELLED, TYPE_INBOX_DELIVERED,
    TYPE_INBOX_ENQUEUED,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunObservation {
    InboxEnqueued { inbox_id: String, item_type: String },
    InboxDelivered { inbox_id: String },
    InboxCancelled { inbox_id: String },
    ExecutionStarted,
    ExecutionSucceeded,
    ExecutionFailed(SessionError),
    ExecutionInterrupted { reason: String },
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionError {
    #[serde(default, rename = "type", deserialize_with = "zero")]
    pub kind: String,
    #[serde(default, deserialize_with = "zero")]
    pub message: String,
    #[serde(default)]
    pub status: Option<i64>,
    #[serde(default, rename = "retryAfterMs")]
    pub retry_after_ms: Option<i64>,
    #[serde(default)]
    pub response: Option<ResponseBody>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ResponseBody {
    #[serde(default, deserialize_with = "zero")]
    pub body: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InboxRef {
    #[serde(rename = "sessionID")]
    _session_id: String,
    #[serde(default, rename = "inboxID", deserialize_with = "zero")]
    inbox_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InboxEnqueued {
    #[serde(rename = "sessionID")]
    _session_id: String,
    #[serde(default, rename = "inboxID", deserialize_with = "zero")]
    inbox_id: String,
    #[serde(default, deserialize_with = "structure")]
    item: InboxItem,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct InboxItem {
    #[serde(default, rename = "type", deserialize_with = "zero")]
    kind: String,
    #[serde(default, rename = "payload", deserialize_with = "raw")]
    _payload: Raw,
    #[serde(default, rename = "delivery", deserialize_with = "zero")]
    _delivery: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Execution {
    #[serde(rename = "sessionID")]
    _session_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecutionFailed {
    #[serde(rename = "sessionID")]
    _session_id: String,
    #[serde(default, deserialize_with = "structure")]
    error: SessionError,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExecutionInterrupted {
    #[serde(rename = "sessionID")]
    _session_id: String,
    #[serde(default, deserialize_with = "zero")]
    reason: String,
}

pub fn observe_run(event: &Event) -> Result<Option<RunObservation>, Error> {
    let observation = match event.kind.as_str() {
        TYPE_INBOX_ENQUEUED => {
            let data: InboxEnqueued = decode_data(event)?;
            RunObservation::InboxEnqueued {
                inbox_id: data.inbox_id,
                item_type: data.item.kind,
            }
        }
        TYPE_INBOX_DELIVERED => RunObservation::InboxDelivered {
            inbox_id: decode_data::<InboxRef>(event)?.inbox_id,
        },
        TYPE_INBOX_CANCELLED => RunObservation::InboxCancelled {
            inbox_id: decode_data::<InboxRef>(event)?.inbox_id,
        },
        TYPE_EXECUTION_STARTED => {
            decode_data::<Execution>(event)?;
            RunObservation::ExecutionStarted
        }
        TYPE_EXECUTION_SUCCEEDED => {
            decode_data::<Execution>(event)?;
            RunObservation::ExecutionSucceeded
        }
        TYPE_EXECUTION_FAILED => {
            RunObservation::ExecutionFailed(decode_data::<ExecutionFailed>(event)?.error)
        }
        TYPE_EXECUTION_INTERRUPTED => RunObservation::ExecutionInterrupted {
            reason: decode_data::<ExecutionInterrupted>(event)?.reason,
        },
        _ => return Ok(None),
    };
    Ok(Some(observation))
}
