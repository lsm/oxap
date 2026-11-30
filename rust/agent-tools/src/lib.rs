#![doc = include_str!("../README.md")]

pub mod text;
#[cfg(unix)]
pub mod workspace;
mod wyhash;

#[cfg(unix)]
pub use workspace::Error;
