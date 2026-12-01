use std::io;

use crate::oauth::{LoginError, TokenTransport};
use crate::store::ProviderAuth;

pub trait CopilotTransport: TokenTransport {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> io::Result<(u16, String)>;
}

pub fn login_device(
    _transport: &dyn CopilotTransport,
    _domain: &str,
    _show: impl FnOnce(&str, &str),
    _cancelled: &dyn Fn() -> bool,
) -> Result<ProviderAuth, LoginError> {
    Err(LoginError::Malformed)
}

pub fn refresh(
    _transport: &dyn CopilotTransport,
    _github_token: &str,
    _provider_data: Option<&str>,
) -> Result<ProviderAuth, LoginError> {
    Err(LoginError::Malformed)
}
