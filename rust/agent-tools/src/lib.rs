#![doc = include_str!("../README.md")]

#[cfg(unix)]
pub mod read;
pub mod text;
#[cfg(unix)]
pub mod workspace;
mod wyhash;

#[cfg(unix)]
pub use workspace::Error;
