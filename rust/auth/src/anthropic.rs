use std::time::Duration;

use serde_json::json;

use crate::callback::{CallbackError, CallbackListener};
use crate::oauth::{
    exchange, percent_encode, random_state, LoginError, OAuthTokens, TokenTransport,
};
use crate::pkce::Pkce;

const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const AUTHORIZE_URL: &str = "https://claude.ai/oauth/authorize";
const TOKEN_URL: &str = "https://console.anthropic.com/v1/oauth/token";
const PASTED_REDIRECT: &str = "https://console.anthropic.com/oauth/code/callback";
const SCOPES: &str = "org:create_api_key%20user:profile%20user:inference";

pub fn login_pasted(
    transport: &dyn TokenTransport,
    ask: impl FnOnce(&str) -> String,
) -> Result<OAuthTokens, LoginError> {
    let pkce = Pkce::generate()?;
    let pasted = ask(&authorize_url(
        PASTED_REDIRECT,
        &pkce.challenge,
        &pkce.verifier,
    ));
    let pasted = pasted.trim();
    if pasted.is_empty() {
        return Err(LoginError::Cancelled);
    }
    let (code, state) = read_pasted(pasted);
    let state = if state.is_empty() {
        &pkce.verifier
    } else {
        state
    };
    exchange_code(transport, code, state, PASTED_REDIRECT, &pkce.verifier)
}

pub fn login_loopback(
    transport: &dyn TokenTransport,
    show: impl FnOnce(&str),
    cancelled: &dyn Fn() -> bool,
    wait: Duration,
) -> Result<OAuthTokens, LoginError> {
    let listener = CallbackListener::open().map_err(CallbackError::Io)?;
    let redirect = listener.redirect_uri();
    let pkce = Pkce::generate()?;
    let state = random_state()?;
    show(&authorize_url(
        &percent_encode(&redirect),
        &pkce.challenge,
        &state,
    ));
    let code = listener.wait_for_code(&state, cancelled, wait)?;
    exchange_code(transport, &code, &state, &redirect, &pkce.verifier)
}

pub fn refresh(
    transport: &dyn TokenTransport,
    refresh_token: &str,
) -> Result<OAuthTokens, LoginError> {
    let body = json!({
        "grant_type": "refresh_token",
        "client_id": CLIENT_ID,
        "refresh_token": refresh_token,
    });
    exchange(transport, TOKEN_URL, &body)
}

fn authorize_url(redirect: &str, challenge: &str, state: &str) -> String {
    format!(
        "{AUTHORIZE_URL}?code=true&client_id={CLIENT_ID}&redirect_uri={redirect}&scope={SCOPES}&response_type=code&code_challenge={challenge}&code_challenge_method=S256&state={state}"
    )
}

fn exchange_code(
    transport: &dyn TokenTransport,
    code: &str,
    state: &str,
    redirect: &str,
    verifier: &str,
) -> Result<OAuthTokens, LoginError> {
    let body = json!({
        "grant_type": "authorization_code",
        "client_id": CLIENT_ID,
        "code": code,
        "state": state,
        "redirect_uri": redirect,
        "code_verifier": verifier,
    });
    exchange(transport, TOKEN_URL, &body)
}

fn read_pasted(input: &str) -> (&str, &str) {
    for (marker, state_markers) in [
        ("#code=", &["&state=", "#state="][..]),
        ("?code=", &["&state="]),
    ] {
        if let Some(at) = input.find(marker) {
            let code = input[at + marker.len()..]
                .split(['#', '&'])
                .next()
                .unwrap_or("");
            let state = state_markers
                .iter()
                .find_map(|key| input.find(key).map(|at| &input[at + key.len()..]))
                .map_or("", |rest| rest.split('&').next().unwrap_or(""));
            return (code, state);
        }
    }
    input.split_once('#').unwrap_or((input, ""))
}
