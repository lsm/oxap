use std::cell::{Cell, RefCell};
use std::io;
use std::time::{SystemTime, UNIX_EPOCH};

use oxap_auth::copilot::{self, CopilotTransport};
use oxap_auth::{LoginError, ProviderAuth};
use serde_json::{json, Value};

const CLIENT_ID: &str = "Iv1.b507a08c87ecfe98";
const POST_HEADERS: &str =
    "accept: application/json, content-type: application/x-www-form-urlencoded";
const EXPIRES_AT: i64 = 2_000_000_000;
const MARGIN_MS: i64 = 5 * 60 * 1000;

const MODELS: [&str; 19] = [
    "gpt-4o",
    "gpt-4.1",
    "gpt-5",
    "gpt-5-mini",
    "gpt-5.1",
    "gpt-5.1-codex",
    "gpt-5.1-codex-max",
    "gpt-5.1-codex-mini",
    "gpt-5.2",
    "gpt-5.2-codex",
    "claude-haiku-4.5",
    "claude-opus-4.5",
    "claude-opus-4.6",
    "claude-sonnet-4",
    "claude-sonnet-4.5",
    "gemini-2.5-pro",
    "gemini-3-flash-preview",
    "gemini-3-pro-preview",
    "grok-code-fast-1",
];
const POLICY_HEADERS: &str = "authorization: Bearer tid=1;exp=1;proxy-ep=proxy.business.githubcopilot.com;sku=x, content-type: application/json, openai-intent: chat-policy, x-interaction-type: chat-policy, x-github-api-version: 2026-08-01";

type Get = (String, Vec<(String, String)>);

struct FakeGitHub {
    device: String,
    polls: Vec<&'static str>,
    token: (u16, String),
    cancel_at_poll: Option<usize>,
    cancel_after_checks: Option<usize>,
    refused: Vec<&'static str>,
    posts: RefCell<Vec<(String, String, String)>>,
    policies: RefCell<Vec<(String, String, String)>>,
    gets: RefCell<Vec<Get>>,
}

impl FakeGitHub {
    fn new(polls: Vec<&'static str>, token: &str) -> Self {
        Self {
            device: json!({
                "device_code": "dev-1",
                "user_code": "ABCD-1234",
                "verification_uri": "https://github.com/login/device",
                "expires_in": 900,
                "interval": 0,
            })
            .to_string(),
            polls,
            token: (200, token.to_owned()),
            cancel_at_poll: None,
            cancel_after_checks: None,
            refused: Vec::new(),
            posts: RefCell::new(Vec::new()),
            policies: RefCell::new(Vec::new()),
            gets: RefCell::new(Vec::new()),
        }
    }

    fn poll_count(&self) -> usize {
        self.posts.borrow().len().saturating_sub(1)
    }

    fn login(&self, domain: &str) -> (Result<ProviderAuth, LoginError>, Vec<(String, String)>) {
        let shown = RefCell::new(Vec::new());
        let checks = Cell::new(0);
        let cancelled = || {
            if self.poll_count() >= 1 {
                checks.set(checks.get() + 1);
            }
            self.cancel_at_poll
                .is_some_and(|at| self.poll_count() >= at)
                || self.cancel_after_checks.is_some_and(|at| checks.get() > at)
        };
        let result = copilot::login_device(
            self,
            domain,
            |url, instructions| {
                shown
                    .borrow_mut()
                    .push((url.to_owned(), instructions.to_owned()))
            },
            &cancelled,
        );
        (result, shown.into_inner())
    }
}

impl CopilotTransport for FakeGitHub {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &str) -> io::Result<(u16, String)> {
        let first = self.posts.borrow().is_empty();
        let headers = headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect::<Vec<_>>()
            .join(", ");
        if let Some((_, model)) = url
            .strip_suffix("/policy")
            .and_then(|rest| rest.rsplit_once("/models/"))
        {
            self.policies
                .borrow_mut()
                .push((url.to_owned(), headers, body.to_owned()));
            let status = if self.refused.contains(&model) {
                403
            } else {
                200
            };
            return Ok((status, "{}".to_owned()));
        }
        self.posts
            .borrow_mut()
            .push((url.to_owned(), headers, body.to_owned()));
        if first {
            return Ok((200, self.device.clone()));
        }
        let index = (self.poll_count() - 1).min(self.polls.len() - 1);
        Ok((200, self.polls[index].to_owned()))
    }

    fn get(&self, url: &str, headers: &[(&str, &str)]) -> io::Result<(u16, String)> {
        let headers = headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        self.gets.borrow_mut().push((url.to_owned(), headers));
        Ok(self.token.clone())
    }
}

fn oauth(auth: ProviderAuth) -> (String, String, i64, Option<Value>) {
    match auth {
        ProviderAuth::OAuth {
            access,
            refresh,
            expires,
            provider_data,
        } => (
            access,
            refresh,
            expires,
            provider_data.map(|data| serde_json::from_str(&data).unwrap()),
        ),
        other => panic!("not an OAuth credential: {other:?}"),
    }
}

const PENDING: &str = r#"{"error":"authorization_pending"}"#;
const GRANTED: &str = r#"{"access_token":"gho_user","token_type":"bearer"}"#;

fn proxied_token() -> String {
    json!({
        "token": "tid=1;exp=1;proxy-ep=proxy.business.githubcopilot.com;sku=x",
        "expires_at": EXPIRES_AT,
    })
    .to_string()
}

#[test]
fn device_login_on_github_com_polls_until_granted_and_trades_the_github_token_for_a_copilot_token()
{
    let github = FakeGitHub::new(vec![PENDING, PENDING, GRANTED], &proxied_token());
    let (result, shown) = github.login("");
    let (access, refresh, expires, provider_data) = oauth(result.unwrap());

    assert_eq!(
        shown,
        [(
            "https://github.com/login/device".to_owned(),
            "Enter code: ABCD-1234".to_owned()
        )]
    );
    let poll = format!(
        "client_id={CLIENT_ID}&device_code=dev-1&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"
    );
    let token_url = "https://github.com/login/oauth/access_token".to_owned();
    assert_eq!(
        *github.posts.borrow(),
        [
            (
                "https://github.com/login/device/code".to_owned(),
                POST_HEADERS.to_owned(),
                format!("client_id={CLIENT_ID}&scope=user%3Aemail")
            ),
            (token_url.clone(), POST_HEADERS.to_owned(), poll.clone()),
            (token_url.clone(), POST_HEADERS.to_owned(), poll.clone()),
            (token_url, POST_HEADERS.to_owned(), poll),
        ]
    );
    let gets = github.gets.borrow();
    assert_eq!(gets.len(), 1);
    assert_eq!(
        gets[0].0,
        "https://api.github.com/copilot_internal/v2/token"
    );
    for header in [
        ("authorization", "Bearer gho_user"),
        ("accept", "application/json"),
        ("editor-version", "vscode/1.107.0"),
        ("editor-plugin-version", "copilot-chat/0.35.0"),
        ("user-agent", "GitHubCopilotChat/0.35.0"),
        ("copilot-integration-id", "vscode-chat"),
    ] {
        assert!(
            gets[0]
                .1
                .contains(&(header.0.to_owned(), header.1.to_owned())),
            "missing {header:?}"
        );
    }
    assert_eq!(
        access,
        "tid=1;exp=1;proxy-ep=proxy.business.githubcopilot.com;sku=x"
    );
    assert_eq!(refresh, "gho_user");
    assert_eq!(expires, EXPIRES_AT * 1000 - MARGIN_MS);
    assert_eq!(
        *github.policies.borrow(),
        MODELS
            .iter()
            .map(|model| (
                format!("https://api.business.githubcopilot.com/models/{model}/policy"),
                POLICY_HEADERS.to_owned(),
                r#"{"state": "enabled"}"#.to_owned()
            ))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        provider_data,
        Some(json!({
            "baseUrl": "https://api.business.githubcopilot.com",
            "models": MODELS,
        }))
    );
}

#[test]
fn device_login_on_an_enterprise_domain_uses_its_endpoints_and_records_it_with_the_default_base_url(
) {
    let github = FakeGitHub::new(vec![GRANTED], " \"tid=9;exp=2000000000\"\n");
    let (result, _) = github.login("ghe.example.com");
    let (access, _, expires, provider_data) = oauth(result.unwrap());

    let posts = github.posts.borrow();
    assert_eq!(posts[0].0, "https://ghe.example.com/login/device/code");
    assert_eq!(
        posts[1].0,
        "https://ghe.example.com/login/oauth/access_token"
    );
    assert_eq!(
        github.gets.borrow()[0].0,
        "https://ghe.example.com/copilot_internal/v2/token"
    );
    assert_eq!(access, "tid=9;exp=2000000000");
    assert_eq!(expires, EXPIRES_AT * 1000 - MARGIN_MS);
    assert_eq!(github.policies.borrow().len(), MODELS.len());
    assert!(github
        .policies
        .borrow()
        .iter()
        .all(|(url, _, _)| url.starts_with("https://api.individual.githubcopilot.com/models/")));
    assert_eq!(
        provider_data,
        Some(json!({
            "enterpriseUrl": "https://ghe.example.com",
            "baseUrl": "https://api.individual.githubcopilot.com",
            "models": MODELS,
        }))
    );
}

#[test]
fn device_login_records_only_the_models_whose_policy_copilot_enabled() {
    let mut github = FakeGitHub::new(vec![GRANTED], &proxied_token());
    github.refused = MODELS[1..].to_vec();
    let (result, _) = github.login("");
    let (_, _, _, provider_data) = oauth(result.unwrap());

    assert_eq!(github.policies.borrow().len(), MODELS.len());
    assert_eq!(
        provider_data,
        Some(json!({
            "baseUrl": "https://api.business.githubcopilot.com",
            "models": ["gpt-4o"],
        }))
    );
}

#[test]
fn device_login_whose_every_model_policy_is_refused_records_no_models() {
    let mut github = FakeGitHub::new(vec![GRANTED], &proxied_token());
    github.refused = MODELS.to_vec();
    let (result, _) = github.login("");
    let (_, _, _, provider_data) = oauth(result.unwrap());

    assert_eq!(
        provider_data,
        Some(json!({"baseUrl": "https://api.business.githubcopilot.com"}))
    );
}

#[test]
fn device_login_refused_by_github_names_the_oauth_error_and_asks_for_no_copilot_token() {
    let github = FakeGitHub::new(vec![r#"{"error":"access_denied"}"#], &proxied_token());
    let (result, _) = github.login("");

    assert!(matches!(result, Err(LoginError::Refused(code)) if code == "access_denied"));
    assert!(github.gets.borrow().is_empty());
}

#[test]
fn device_login_whose_code_has_expired_times_out_without_polling() {
    let mut github = FakeGitHub::new(vec![GRANTED], &proxied_token());
    github.device = github
        .device
        .replace("\"expires_in\":900", "\"expires_in\":0");
    let (result, _) = github.login("");

    assert!(matches!(result, Err(LoginError::TimedOut)));
    assert_eq!(github.poll_count(), 0);
}

#[test]
fn device_login_cancelled_while_pending_stops_polling() {
    let mut github = FakeGitHub::new(vec![PENDING], &proxied_token());
    github.cancel_at_poll = Some(2);
    let (result, _) = github.login("");

    assert!(matches!(result, Err(LoginError::Cancelled)));
    assert_eq!(github.poll_count(), 2);
}

#[test]
fn device_login_told_to_slow_down_waits_before_polling_again() {
    let mut github = FakeGitHub::new(vec![r#"{"error":"slow_down"}"#, GRANTED], &proxied_token());
    github.cancel_after_checks = Some(3);
    let (result, _) = github.login("");

    assert!(matches!(result, Err(LoginError::Cancelled)));
    assert_eq!(github.poll_count(), 1);
}

#[test]
fn device_login_whose_copilot_token_request_is_refused_reports_the_status() {
    let mut github = FakeGitHub::new(vec![GRANTED], "{}");
    github.token.0 = 401;
    let (result, _) = github.login("");

    assert!(matches!(result, Err(LoginError::Status(401))));
}

#[test]
fn refresh_asks_the_recorded_enterprise_domain_and_honours_an_earlier_refresh_in() {
    let github = FakeGitHub::new(
        vec![],
        &json!({"token": "tid=2;exp=1", "expires_at": EXPIRES_AT, "refresh_in": 60}).to_string(),
    );
    let data =
        json!({"enterpriseUrl": "https://ghe.example.com", "baseUrl": "https://b"}).to_string();
    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let (access, refresh, expires, provider_data) =
        oauth(copilot::refresh(&github, "gho_user", Some(&data)).unwrap());

    let gets = github.gets.borrow();
    assert_eq!(
        gets[0].0,
        "https://ghe.example.com/copilot_internal/v2/token"
    );
    assert!(gets[0]
        .1
        .contains(&("authorization".to_owned(), "Bearer gho_user".to_owned())));
    assert_eq!(access, "tid=2;exp=1");
    assert_eq!(refresh, "gho_user");
    assert!((before + 60_000..before + 70_000).contains(&expires));
    assert_eq!(provider_data, Some(serde_json::from_str(&data).unwrap()));
}
