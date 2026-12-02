pub mod client;
pub mod events;
pub mod sse;

pub use client::{
    final_text, AdapterInfo, AgentServiceClient, Capabilities, Error, ModelCatalog, ServerError,
    Session, ToolCatalog, DEFAULT_PARTICIPANT,
};
pub use events::{EventStream, StreamError};
pub use sse::{Frame, Frames};
