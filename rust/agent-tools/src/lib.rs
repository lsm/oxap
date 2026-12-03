#![doc = include_str!("../README.md")]

#[cfg(unix)]
pub mod artifact;
#[cfg(unix)]
pub mod edit;
#[cfg(unix)]
pub mod jobs;
#[cfg(unix)]
pub mod mcp;
#[cfg(unix)]
pub mod mcp_http;
#[cfg(unix)]
pub mod mcp_oauth;
#[cfg(unix)]
pub mod mcp_oauth_credentials;
#[cfg(unix)]
pub mod mcp_oauth_login;
#[cfg(unix)]
pub mod permission;
#[cfg(unix)]
pub mod process;
#[cfg(unix)]
pub mod read;
#[cfg(unix)]
pub mod registry;
#[cfg(unix)]
pub mod shell;
#[cfg(unix)]
mod spill;
pub mod text;
#[cfg(unix)]
pub mod tool;
#[cfg(unix)]
pub mod workspace;
#[cfg(unix)]
pub mod write;
mod wyhash;

#[cfg(unix)]
pub use workspace::Error;
