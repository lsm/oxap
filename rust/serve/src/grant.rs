pub const SUPPORTED: bool = cfg!(oxap_grant_channel);

#[cfg(oxap_grant_channel)]
mod channel;
#[cfg(oxap_grant_channel)]
pub use channel::{Channel, Refusal, ARRIVAL, VALUE_LIMIT};
