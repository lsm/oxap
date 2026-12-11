#![doc = include_str!("../README.md")]
#![cfg(unix)]

mod adapter;
mod cwd;
mod input;
mod permission;
mod projection;
#[cfg(test)]
mod projection_race;
mod provided;
mod replay;
mod saved;
mod session;
mod settings;
#[cfg(test)]
mod task_race;
mod tools;
mod transcript;

pub use adapter::Adapter;
pub use permission::PermissionMode;
pub use projection::RunEvents;
pub use session::model_ref;

pub const ENDPOINT_ID: &str = "oxap.agent";
pub const CAPABILITY_REVISION: &str = "oxap-agent-rust-v8";
pub const NATIVE_SOURCE: &str = "oxap";
