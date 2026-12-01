use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use oxap_auth::anthropic;
use oxap_auth::{LoginError, OAuthTokens, TokenTransport};
use serde_json::Value;

const TOKEN_URL: &str = "https://console.anthropic.com/v1/oauth/token";
const AUTHORIZE: &str =
    "https://claude.ai/oauth/authorize?code=true&client_id=9d1c250a-e61b-44d9-88ed-5944d1962f5e&redirect_uri=";

struct FakeTokenEndpoint {
    status: u16,
    reply: &'static str,
    posts: RefCell<Vec<(String, Value)>>,
}

impl FakeTokenEndpoint {
    fn answering(status: u16, reply: &'static str) -> Self {
        Self {
            status,
            reply,
            posts: RefCell::new(Vec::new()),
        }
    }

    fn only_body(&self) -> Value {
        let posts = self.posts.borrow();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].0, TOKEN_URL);
        posts[0].1.clone()
    }
}

impl TokenTransport for FakeTokenEndpoint {
    fn post(&self, url: &str, content_type: &str, body: &str) -> io::Result<(u16, String)> {
        assert_eq!(content_type, "application/json");
        self.posts
            .borrow_mut()
            .push((url.to_owned(), serde_json::from_str(body).unwrap()));
        Ok((self.status, self.reply.to_owned()))
    }
}

fn granted() -> FakeTokenEndpoint {
    FakeTokenEndpoint::answering(
        200,
        r#"{"access_token":"sk-ant-oat01-a","refresh_token":"r-1","expires_in":3600}"#,
    )
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn param<'a>(url: &'a str, key: &str) -> &'a str {
    let start = url.find(key).unwrap() + key.len();
    url[start..].split('&').next().unwrap()
}

fn assert_expires_in(tokens: &OAuthTokens, before: i64, seconds: i64) {
    let lifetime = seconds * 1000 - 5 * 60 * 1000;
    assert!(tokens.expires >= before + lifetime);
    assert!(tokens.expires <= now_ms() + lifetime);
}

#[test]
fn pasted_login_shows_the_console_redirect_and_exchanges_the_code_and_state_from_a_pasted_callback_url(
) {
    let endpoint = granted();
    let shown = RefCell::new(String::new());
    let before = now_ms();
    let tokens = anthropic::login_pasted(&endpoint, |url| {
        *shown.borrow_mut() = url.to_owned();
        "https://console.anthropic.com/oauth/code/callback#code=abc123&state=xyz".to_owned()
    })
    .unwrap();

    let url = shown.into_inner();
    assert!(url.starts_with(&format!(
        "{AUTHORIZE}https://console.anthropic.com/oauth/code/callback&scope=org:create_api_key%20user:profile%20user:inference&response_type=code&code_challenge="
    )));
    assert!(url.contains("&code_challenge_method=S256&state="));
    let body = endpoint.only_body();
    assert_eq!(body["grant_type"], "authorization_code");
    assert_eq!(body["client_id"], "9d1c250a-e61b-44d9-88ed-5944d1962f5e");
    assert_eq!(body["code"], "abc123");
    assert_eq!(body["state"], "xyz");
    assert_eq!(
        body["redirect_uri"],
        "https://console.anthropic.com/oauth/code/callback"
    );
    assert_eq!(body["code_verifier"], param(&url, "&state="));
    assert_eq!(tokens.access, "sk-ant-oat01-a");
    assert_eq!(tokens.refresh, "r-1");
    assert_expires_in(&tokens, before, 3600);
}

#[test]
fn pasted_login_reads_the_code_and_state_from_every_form_a_user_can_paste() {
    for (pasted, code, state) in [
        ("https://h/cb#code=abc123&state=xyz", "abc123", Some("xyz")),
        ("https://h/cb#code=abc123#state=xyz", "abc123", Some("xyz")),
        ("https://h/cb?code=def456&state=xyz", "def456", Some("xyz")),
        ("ghi789#mystate", "ghi789", Some("mystate")),
        ("ghi789", "ghi789", None),
        (
            " https://h/cb#code=abc123&state=xyz\r\n",
            "abc123",
            Some("xyz"),
        ),
        ("ghi789\n", "ghi789", None),
    ] {
        let endpoint = granted();
        let shown = RefCell::new(String::new());
        anthropic::login_pasted(&endpoint, |url| {
            *shown.borrow_mut() = url.to_owned();
            pasted.to_owned()
        })
        .unwrap();
        let url = shown.into_inner();
        let body = endpoint.only_body();
        assert_eq!(body["code"], code, "{pasted}");
        let verifier = param(&url, "&state=");
        assert_eq!(body["state"], state.unwrap_or(verifier), "{pasted}");
    }
}

#[test]
fn pasted_login_with_nothing_pasted_is_cancelled_without_contacting_the_token_endpoint() {
    let endpoint = granted();
    let error = anthropic::login_pasted(&endpoint, |_| " \n".to_owned()).unwrap_err();
    assert!(matches!(error, LoginError::Cancelled), "{error:?}");
    assert!(endpoint.posts.borrow().is_empty());
}

#[test]
fn loopback_login_sends_the_browser_to_a_localhost_callback_and_exchanges_the_code_with_the_same_redirect_and_state(
) {
    let endpoint = granted();
    let browser = RefCell::new(None);
    let shown = RefCell::new(String::new());
    let tokens = anthropic::login_loopback(
        &endpoint,
        |url| {
            *shown.borrow_mut() = url.to_owned();
            let redirect = param(url, "redirect_uri=http%3A%2F%2Flocalhost%3A");
            let port: u16 = redirect.split("%2F").next().unwrap().parse().unwrap();
            let target = format!(
                "/callback?code=claude-code-1&state={}",
                param(url, "&state=")
            );
            *browser.borrow_mut() = Some(thread::spawn(move || {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(stream, "GET {target} HTTP/1.1\r\n\r\n").unwrap();
                let mut page = String::new();
                let _ = stream.read_to_string(&mut page);
                page
            }));
        },
        &|| false,
        Duration::from_secs(5),
    )
    .unwrap();
    let page = browser.into_inner().unwrap().join().unwrap();
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");

    let url = shown.into_inner();
    assert!(url.starts_with(&format!("{AUTHORIZE}http%3A%2F%2Flocalhost%3A")));
    assert!(url.contains("%2Fcallback&scope=org:create_api_key%20user:profile%20user:inference&response_type=code&code_challenge="));
    let state = param(&url, "&state=");
    assert_eq!(state.len(), 43);
    let port = param(&url, "redirect_uri=http%3A%2F%2Flocalhost%3A")
        .split("%2F")
        .next()
        .unwrap();
    let body = endpoint.only_body();
    assert_eq!(body["grant_type"], "authorization_code");
    assert_eq!(body["code"], "claude-code-1");
    assert_eq!(body["state"], state);
    assert_eq!(
        body["redirect_uri"],
        format!("http://localhost:{port}/callback")
    );
    assert_eq!(body["code_verifier"].as_str().unwrap().len(), 43);
    assert_ne!(body["code_verifier"], state);
    assert_eq!(tokens.access, "sk-ant-oat01-a");
}

#[test]
fn loopback_login_that_is_cancelled_never_contacts_the_token_endpoint() {
    let endpoint = granted();
    let error =
        anthropic::login_loopback(&endpoint, |_| {}, &|| true, Duration::from_secs(5)).unwrap_err();
    assert!(matches!(error, LoginError::Callback(_)), "{error:?}");
    assert!(endpoint.posts.borrow().is_empty());
}

#[test]
fn refresh_trades_the_refresh_token_for_new_tokens() {
    let endpoint = granted();
    let before = now_ms();
    let tokens = anthropic::refresh(&endpoint, "r-0").unwrap();
    let body = endpoint.only_body();
    assert_eq!(body["grant_type"], "refresh_token");
    assert_eq!(body["client_id"], "9d1c250a-e61b-44d9-88ed-5944d1962f5e");
    assert_eq!(body["refresh_token"], "r-0");
    assert_eq!(tokens.access, "sk-ant-oat01-a");
    assert_eq!(tokens.refresh, "r-1");
    assert_expires_in(&tokens, before, 3600);
}

#[test]
fn a_token_reply_without_a_refresh_token_or_lifetime_reuses_the_access_token_for_an_hour() {
    let endpoint = FakeTokenEndpoint::answering(200, r#"{"access_token":"a-token"}"#);
    let before = now_ms();
    let tokens = anthropic::refresh(&endpoint, "r-0").unwrap();
    assert_eq!(tokens.access, "a-token");
    assert_eq!(tokens.refresh, "a-token");
    assert_expires_in(&tokens, before, 3600);
}

#[test]
fn a_token_reply_in_camel_case_is_read_like_snake_case() {
    let endpoint = FakeTokenEndpoint::answering(
        200,
        r#"{"accessToken":"camel-access","refreshToken":"camel-refresh","expiresIn":1800}"#,
    );
    let before = now_ms();
    let tokens = anthropic::refresh(&endpoint, "r-0").unwrap();
    assert_eq!(tokens.access, "camel-access");
    assert_eq!(tokens.refresh, "camel-refresh");
    assert_expires_in(&tokens, before, 1800);
}

#[test]
fn a_token_reply_with_a_past_lifetime_falls_back_to_expires_at_or_an_hour() {
    let later = now_ms() / 1000 + 7200;
    let reply: &'static str = Box::leak(
        format!(r#"{{"access_token":"a","expires_in":0,"expires_at":{later}}}"#).into_boxed_str(),
    );
    let before = now_ms();
    let tokens = anthropic::refresh(&FakeTokenEndpoint::answering(200, reply), "r").unwrap();
    assert!(tokens.expires >= before + 7200 * 1000 - 5 * 60 * 1000 - 1000);
    assert!(tokens.expires <= now_ms() + 7200 * 1000 - 5 * 60 * 1000);

    let stale = r#"{"access_token":"a","expires_in":-5,"expires_at":1}"#;
    let before = now_ms();
    let tokens = anthropic::refresh(&FakeTokenEndpoint::answering(200, stale), "r").unwrap();
    assert_expires_in(&tokens, before, 3600);
}

#[test]
fn a_refused_grant_names_the_oauth_error_and_never_shows_the_token_endpoint_reply() {
    for status in [400, 200] {
        let endpoint = FakeTokenEndpoint::answering(
            status,
            r#"{"error":"invalid_grant","error_description":"Invalid 'code' in request."}"#,
        );
        let error = anthropic::refresh(&endpoint, "r-0").unwrap_err();
        assert_eq!(
            error.to_string(),
            "the token endpoint refused the grant: invalid_grant",
            "HTTP {status}"
        );
    }
}

#[test]
fn a_token_endpoint_that_does_not_answer_200_or_answers_without_an_access_token_fails_the_login() {
    let error = anthropic::refresh(&FakeTokenEndpoint::answering(400, "{}"), "r").unwrap_err();
    assert!(matches!(error, LoginError::Status(400)), "{error:?}");
    for reply in ["not json", "[]", r#"{"refresh_token":"r"}"#] {
        let error = anthropic::refresh(&FakeTokenEndpoint::answering(200, reply), "r").unwrap_err();
        assert!(matches!(error, LoginError::Malformed), "{reply}: {error:?}");
    }
}

#[test]
fn tokens_never_appear_in_debug_output() {
    let tokens = anthropic::refresh(&granted(), "r-0").unwrap();
    let shown = format!("{tokens:?}");
    assert!(
        !shown.contains("sk-ant-oat01-a") && !shown.contains("r-1"),
        "{shown}"
    );
}
