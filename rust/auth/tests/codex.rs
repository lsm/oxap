use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::thread;
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use oxap_auth::codex;
use oxap_auth::{LoginError, ProviderAuth, TokenTransport};
use serde_json::Value;
use sha2::{Digest, Sha256};

const TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";

struct FakeTokenEndpoint {
    status: u16,
    reply: String,
    posts: RefCell<Vec<(String, String, String)>>,
}

impl FakeTokenEndpoint {
    fn answering(status: u16, reply: &str) -> Self {
        Self {
            status,
            reply: reply.to_owned(),
            posts: RefCell::new(Vec::new()),
        }
    }

    fn only_post(&self) -> (String, String) {
        let posts = self.posts.borrow();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].0, TOKEN_URL);
        (posts[0].1.clone(), posts[0].2.clone())
    }
}

impl TokenTransport for FakeTokenEndpoint {
    fn post(&self, url: &str, content_type: &str, body: &str) -> io::Result<(u16, String)> {
        self.posts
            .borrow_mut()
            .push((url.to_owned(), content_type.to_owned(), body.to_owned()));
        Ok((self.status, self.reply.clone()))
    }
}

fn param<'a>(url: &'a str, key: &str) -> &'a str {
    let start = url.find(key).unwrap() + key.len();
    url[start..].split('&').next().unwrap()
}

fn oauth(auth: ProviderAuth) -> (String, String, Option<String>) {
    match auth {
        ProviderAuth::OAuth {
            access,
            refresh,
            provider_data,
            ..
        } => (access, refresh, provider_data),
        other => panic!("not an OAuth credential: {other:?}"),
    }
}

fn browser_login(endpoint: &FakeTokenEndpoint) -> (Result<ProviderAuth, LoginError>, String) {
    let browser = RefCell::new(None);
    let shown = RefCell::new(String::new());
    let result = codex::login_loopback(
        endpoint,
        0,
        |url| {
            *shown.borrow_mut() = url.to_owned();
            let port: u16 = param(url, "redirect_uri=http%3A%2F%2Flocalhost%3A")
                .split("%2F")
                .next()
                .unwrap()
                .parse()
                .unwrap();
            let target = format!(
                "/auth/callback?code=browser-code&state={}",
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
    );
    if let Some(browser) = browser.into_inner() {
        assert!(browser.join().unwrap().starts_with("HTTP/1.1 200"));
    }
    (result, shown.into_inner())
}

#[test]
fn browser_login_shows_the_codex_authorize_url_and_exchanges_the_code_as_a_form_with_the_same_redirect(
) {
    let endpoint = FakeTokenEndpoint::answering(
        200,
        r#"{"access_token":"acc","refresh_token":"ref","expires_in":3600,"account_id":"account-123"}"#,
    );
    let (result, url) = browser_login(&endpoint);
    let (access, refresh, provider_data) = oauth(result.unwrap());

    assert!(url.starts_with(&format!(
        "https://auth.openai.com/oauth/authorize?response_type=code&client_id={CLIENT_ID}&redirect_uri=http%3A%2F%2Flocalhost%3A"
    )));
    assert!(url.contains("%2Fauth%2Fcallback&scope=openid%20profile%20email%20offline_access%20api.connectors.read%20api.connectors.invoke&code_challenge="));
    assert!(url.contains("&code_challenge_method=S256&id_token_add_organizations=true&codex_cli_simplified_flow=true&state="));
    assert!(url.ends_with("&originator=codex_cli_rs"));
    let port = param(&url, "redirect_uri=http%3A%2F%2Flocalhost%3A")
        .split("%2F")
        .next()
        .unwrap();

    let (content_type, body) = endpoint.only_post();
    assert_eq!(content_type, "application/x-www-form-urlencoded");
    let prefix = format!("grant_type=authorization_code&code=browser-code&redirect_uri=http%3A%2F%2Flocalhost%3A{port}%2Fauth%2Fcallback&client_id={CLIENT_ID}&code_verifier=");
    let verifier = body.strip_prefix(&prefix).unwrap();
    assert_eq!(
        URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
        param(&url, "&code_challenge=")
    );
    assert_eq!((access.as_str(), refresh.as_str()), ("acc", "ref"));
    let data: Value = serde_json::from_str(&provider_data.unwrap()).unwrap();
    assert_eq!(data["source"], "openai-codex");
    assert_eq!(data["account_id"], "account-123");
}

#[test]
fn browser_login_reads_the_account_from_the_id_token_claims() {
    let endpoint = FakeTokenEndpoint::answering(
        200,
        r#"{"access_token":"acc","refresh_token":"ref","id_token":"e30.eyJodHRwczovL2FwaS5vcGVuYWkuY29tL2F1dGgiOnsiYWNjb3VudF9pZCI6ImFjY3QtbmVzdGVkIn19.sig"}"#,
    );
    let (_, _, provider_data) = oauth(browser_login(&endpoint).0.unwrap());
    let data: Value = serde_json::from_str(&provider_data.unwrap()).unwrap();
    assert_eq!(data["account_id"], "acct-nested");
}

#[test]
fn browser_login_whose_reply_has_no_refresh_token_fails() {
    let endpoint = FakeTokenEndpoint::answering(200, r#"{"access_token":"acc"}"#);
    let error = browser_login(&endpoint).0.unwrap_err();
    assert!(matches!(error, LoginError::Malformed), "{error:?}");
}

#[test]
fn browser_login_that_is_cancelled_never_contacts_the_token_endpoint() {
    let endpoint = FakeTokenEndpoint::answering(200, "{}");
    let error =
        codex::login_loopback(&endpoint, 0, |_| {}, &|| true, Duration::from_secs(5)).unwrap_err();
    assert!(matches!(error, LoginError::Callback(_)), "{error:?}");
    assert!(endpoint.posts.borrow().is_empty());
}

#[test]
fn refresh_posts_json_and_keeps_the_refresh_token_and_account_the_reply_leaves_out() {
    let endpoint = FakeTokenEndpoint::answering(200, r#"{"access_token":"new-access"}"#);
    let old = r#"{"source":"openai-codex","account_id":"old-account"}"#;
    let (access, refresh, provider_data) =
        oauth(codex::refresh(&endpoint, "old-refresh", Some(old)).unwrap());

    let (content_type, body) = endpoint.only_post();
    assert_eq!(content_type, "application/json");
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["client_id"], CLIENT_ID);
    assert_eq!(body["grant_type"], "refresh_token");
    assert_eq!(body["refresh_token"], "old-refresh");
    assert_eq!(
        (access.as_str(), refresh.as_str(), provider_data.as_deref()),
        ("new-access", "old-refresh", Some(old))
    );
}

#[test]
fn refresh_takes_a_rotated_refresh_token_and_account() {
    let endpoint = FakeTokenEndpoint::answering(
        200,
        r#"{"access_token":"a2","refresh_token":"r2","account_id":"acct-2"}"#,
    );
    let (_, refresh, provider_data) = oauth(codex::refresh(&endpoint, "r1", None).unwrap());
    assert_eq!(refresh, "r2");
    let data: Value = serde_json::from_str(&provider_data.unwrap()).unwrap();
    assert_eq!(data["account_id"], "acct-2");
}

#[test]
fn refresh_refused_by_the_token_endpoint_names_the_oauth_error() {
    let endpoint = FakeTokenEndpoint::answering(
        400,
        r#"{"error":"invalid_grant","error_description":"secret detail"}"#,
    );
    let error = codex::refresh(&endpoint, "r1", None).unwrap_err();
    assert!(matches!(&error, LoginError::Refused(code) if code == "invalid_grant"));
    assert!(!error.to_string().contains("secret detail"));
}
