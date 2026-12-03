macro_rules! protocol_name {
    () => {
        "oxap"
    };
}

mod auth;
mod capabilities;
mod codec;
mod content;
mod envelope;
mod envelope_type;
mod error;
mod feature;
mod ids;
mod interaction;
mod number;
mod provider;
mod run;
mod serde_util;
mod session;
mod submit;
mod transcript;
mod vocabulary;

pub use auth::*;
pub use capabilities::*;
pub use codec::{decode, decode_array, decode_jsonl, encode, Format};
pub use content::*;
pub use envelope::Envelope;
pub use envelope_type::EnvelopeType;
pub use error::Error;
pub use feature::*;
pub use ids::{
    AuthFlowId, CompactionId, EndpointId, EnvelopeId, InferenceId, InteractionId, MessageId,
    ParticipantId, RunId, SessionId, SubmissionId, ToolCallId, TranscriptEntryId,
};
pub use interaction::*;
pub use provider::{ProviderEnvelope, ProviderErrorPayload, PROVIDER_PROFILE, TYPE_PROVIDER_ERROR};
pub use run::*;
pub use session::*;
pub use submit::*;
pub use transcript::*;

pub const PROTOCOL: &str = protocol_name!();
pub const VERSION: &str = "0.2";
pub const PROFILE: &str = concat!(protocol_name!(), ".agent-control-core");
pub const RETIRED_PROTOCOL: &str = "open-agent-protocol";
pub const RETIRED_VERSION: &str = "0.1";
