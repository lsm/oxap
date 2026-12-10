#![doc = include_str!("../README.md")]

mod adapter;
mod projection;
mod session;

pub use adapter::Adapter;
pub use projection::RunEvents;

pub const ENDPOINT_ID: &str = "oxap.agent";
pub const CAPABILITY_REVISION: &str = "oxap-agent-rust-v1";
pub const NATIVE_SOURCE: &str = "oxap";
