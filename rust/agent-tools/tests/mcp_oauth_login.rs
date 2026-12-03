#![cfg(unix)]

use std::cell::Cell;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use oxap_auth::{Interaction, Keychain, KeychainError, Pkce, KEYCHAIN_ACCOUNT};
use oxap_tools::mcp_oauth_credentials::CredentialStore;
use oxap_tools::mcp_oauth_login::{login, Error};
use reqwest::Url;
use serde_json::{json, Value};

type Bodies = Arc<Mutex<Vec<(String, String)>>>;

#[derive(Default)]
struct MemoryKeychain {
    data: Mutex<Option<String>>,
    busy: Cell<bool>,
}

impl Keychain for MemoryKeychain {
    fn read(&self, _: &str, account: &str) -> Result<Option<String>, KeychainError> {
        if self.busy.replace(false) {
            return Err(KeychainError::Busy);
        }
        if account == KEYCHAIN_ACCOUNT {
            return Ok(self.data.lock().unwrap().clone());
        }
        Ok(None)
    }

    fn write(
        &self,
        _: &str,
        account: &str,
        data: &str,
        _: Interaction,
    ) -> Result<(), KeychainError> {
        assert_eq!(account, KEYCHAIN_ACCOUNT);
        *self.data.lock().unwrap() = Some(data.to_owned());
        Ok(())
    }

    fn delete(&self, _: &str, _: &str, _: Interaction) -> Result<(), KeychainError> {
        unreachable!()
    }
}

struct Server {
    origin: String,
    bodies: Bodies,
}

fn serve(
    registration: Value,
    token: Value,
    mcp_status: u16,
    registration_endpoint: bool,
) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let bodies: Bodies = Arc::default();
    let seen = bodies.clone();
    let base = origin.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let (path, body) = read_request(&mut stream);
            let refreshing = body.starts_with("grant_type=refresh_token&");
            seen.lock().unwrap().push((path.clone(), body));
            let (status, extra, reply) = match path.as_str() {
                "/mcp" => (
                    mcp_status,
                    format!("WWW-Authenticate: Bearer resource_metadata=\"{base}/resource\"\r\n"),
                    json!({"jsonrpc": "2.0", "id": 1, "result": {}}),
                ),
                "/resource" => (
                    200,
                    String::new(),
                    json!({"resource": format!("{base}/mcp"), "authorization_servers": [base], "scopes_supported": ["read", "write"]}),
                ),
                "/.well-known/oauth-authorization-server" => {
                    let mut doc = json!({
                        "issuer": base,
                        "authorization_endpoint": format!("{base}/authorize?tenant=a"),
                        "token_endpoint": format!("{base}/token"),
                    });
                    if registration_endpoint {
                        doc["registration_endpoint"] = json!(format!("{base}/register"));
                    }
                    (200, String::new(), doc)
                }
                "/register" => (201, String::new(), registration.clone()),
                "/token" if refreshing => (
                    200,
                    String::new(),
                    json!({"access_token": "renewed", "token_type": "Bearer", "expires_in": 3600, "refresh_token": "rotated"}),
                ),
                "/token" => (200, String::new(), token.clone()),
                _ => (404, String::new(), json!({})),
            };
            let reply = reply.to_string();
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
                reply.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    Server { origin, bodies }
}

fn read_request(stream: &mut TcpStream) -> (String, String) {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    let end = loop {
        if let Some(at) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
        let read = stream.read(&mut buffer).unwrap_or(0);
        if read == 0 {
            return (String::new(), String::new());
        }
        data.extend_from_slice(&buffer[..read]);
    };
    let head = String::from_utf8_lossy(&data[..end]).to_string();
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    while data.len() < end + length {
        let read = stream.read(&mut buffer).unwrap_or(0);
        if read == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..read]);
    }
    let path = head.split(' ').nth(1).unwrap_or("").to_string();
    let body = String::from_utf8_lossy(&data[end..]).to_string();
    (path, body)
}

fn public_client() -> Value {
    json!({"client_id": "client-1", "token_endpoint_auth_method": "none"})
}

fn bearer() -> Value {
    json!({"access_token": "access-1", "token_type": "bearer", "refresh_token": "refresh-1", "expires_in": 3600})
}

fn sign_in(
    server: &Server,
    shown: &mut Vec<String>,
) -> Result<oxap_tools::mcp_oauth_login::Credentials, Error> {
    login(&format!("{}/mcp", server.origin), &mut |url| {
        complete_callback(url, shown)
    })
}

fn complete_callback(url: &str, shown: &mut Vec<String>) {
    shown.push(url.to_string());
    let url = Url::parse(url).unwrap();
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
            .unwrap()
    };
    let callback = format!(
        "{}?state={}&code=abc%2F123",
        param("redirect_uri"),
        param("state")
    );
    thread::spawn(move || {
        let callback = Url::parse(&callback).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", callback.port().unwrap())).unwrap();
        let request = format!(
            "GET {}?{} HTTP/1.1\r\nHost: localhost\r\n\r\n",
            callback.path(),
            callback.query().unwrap()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let _ = stream.read_to_end(&mut Vec::new());
    });
}

fn body(server: &Server, path: &str) -> String {
    let bodies = server.bodies.lock().unwrap();
    bodies
        .iter()
        .find(|(seen, _)| seen == path)
        .unwrap()
        .1
        .clone()
}

fn form(body: &str) -> Vec<(String, String)> {
    reqwest::Url::parse(&format!("http://x/?{body}"))
        .unwrap()
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect()
}

#[test]
fn login_registers_a_public_client_and_exchanges_the_code_with_its_verifier() {
    let server = serve(public_client(), bearer(), 401, true);
    let origin = server.origin.clone();
    let mut shown = Vec::new();
    let credentials = sign_in(&server, &mut shown).unwrap();
    assert_eq!(credentials.access, "access-1");
    assert_eq!(credentials.refresh, "refresh-1");
    assert_eq!(credentials.client_id, "client-1");
    assert_eq!(credentials.issuer, origin);
    assert_eq!(credentials.token_endpoint, format!("{origin}/token"));
    assert_eq!(credentials.resource, format!("{origin}/mcp"));
    assert_eq!(credentials.scope.as_deref(), Some("read write"));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    assert!((credentials.expires - now - 3_600_000).abs() < 60_000);

    let shown = Url::parse(&shown[0]).unwrap();
    assert_eq!(shown.path(), "/authorize");
    let query = form(shown.query().unwrap());
    let param = |name: &str| {
        query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(param("tenant").as_deref(), Some("a"));
    assert_eq!(param("response_type").as_deref(), Some("code"));
    assert_eq!(param("client_id").as_deref(), Some("client-1"));
    assert_eq!(param("code_challenge_method").as_deref(), Some("S256"));
    assert_eq!(param("resource"), Some(format!("{origin}/mcp")));
    assert_eq!(param("scope").as_deref(), Some("read write"));
    let redirect = param("redirect_uri").unwrap();
    assert!(redirect.starts_with("http://localhost:"));

    let registration: Value = serde_json::from_str(&body(&server, "/register")).unwrap();
    assert_eq!(registration["redirect_uris"], json!([redirect]));
    assert_eq!(registration["token_endpoint_auth_method"], "none");
    assert_eq!(
        registration["grant_types"],
        json!(["authorization_code", "refresh_token"])
    );

    let token = form(&body(&server, "/token"));
    let field = |name: &str| {
        token
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .unwrap()
    };
    assert_eq!(field("grant_type"), "authorization_code");
    assert_eq!(field("client_id"), "client-1");
    assert_eq!(field("redirect_uri"), redirect);
    assert_eq!(field("code"), "abc/123");
    assert_eq!(field("resource"), format!("{origin}/mcp"));
    let octets: [u8; 32] = URL_SAFE_NO_PAD
        .decode(field("code_verifier"))
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(
        Some(Pkce::from_octets(&octets).challenge),
        param("code_challenge")
    );
}

#[test]
fn login_refuses_an_mcp_server_that_does_not_ask_for_oauth() {
    let server = serve(public_client(), bearer(), 200, true);
    let mut shown = Vec::new();
    assert!(matches!(
        sign_in(&server, &mut shown),
        Err(Error::NotRequired)
    ));
    assert!(shown.is_empty());
}

#[test]
fn login_refuses_an_authorization_server_without_registration() {
    let server = serve(public_client(), bearer(), 401, false);
    let mut shown = Vec::new();
    assert!(matches!(
        sign_in(&server, &mut shown),
        Err(Error::RegistrationUnavailable)
    ));
    assert!(shown.is_empty());
}

#[test]
fn login_refuses_a_registered_client_that_is_not_public() {
    let registration =
        json!({"client_id": "client-1", "token_endpoint_auth_method": "client_secret_basic"});
    let server = serve(registration, bearer(), 401, true);
    let mut shown = Vec::new();
    assert!(matches!(sign_in(&server, &mut shown), Err(Error::Client)));
    assert!(shown.is_empty());
}

#[test]
fn login_refuses_a_token_that_is_not_bearer() {
    let token = json!({"access_token": "access-1", "token_type": "mac"});
    let server = serve(public_client(), token, 401, true);
    let mut shown = Vec::new();
    assert!(matches!(sign_in(&server, &mut shown), Err(Error::Token)));
    assert_eq!(shown.len(), 1);
}

#[test]
fn login_without_expires_in_never_expires() {
    let token = json!({"access_token": "access-1", "token_type": "Bearer"});
    let server = serve(public_client(), token, 401, true);
    let credentials = sign_in(&server, &mut Vec::new()).unwrap();
    assert_eq!(credentials.refresh, "");
    assert_eq!(credentials.expires, i64::MAX);
}

#[test]
fn login_refuses_a_negative_expires_in() {
    let token = json!({"access_token": "access-1", "token_type": "Bearer", "expires_in": -1});
    let server = serve(public_client(), token, 401, true);
    assert!(matches!(
        sign_in(&server, &mut Vec::new()),
        Err(Error::Response)
    ));
}

#[test]
fn stored_login_renews_expired_and_rejected_tokens_for_the_same_endpoint() {
    renews_stored_login(&MemoryKeychain::default(), false);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_file_backed_login_renews_expired_and_rejected_tokens() {
    renews_stored_login(&oxap_auth::SystemKeychain, true);
}

fn renews_stored_login(keychain: &dyn Keychain, file_backed: bool) {
    let mut token = bearer();
    token["expires_in"] = json!(0);
    let server = serve(public_client(), token, 401, true);
    let endpoint = format!("{}/mcp", server.origin);
    let home = tempfile::tempdir().unwrap();
    let store = || CredentialStore {
        home: home.path(),
        keychain,
        service: "fixture",
    };
    store()
        .login(&endpoint, &mut |url| {
            complete_callback(url, &mut Vec::new())
        })
        .unwrap();
    assert_eq!(oxap_auth::auth_file(home.path()).exists(), file_backed);
    assert!(store()
        .access(&format!("{endpoint}/other"), None)
        .unwrap()
        .is_none());
    assert!(store()
        .access(&endpoint, None)
        .unwrap()
        .is_some_and(|token| token == "renewed"));
    assert!(store()
        .access(&endpoint, Some("access-1"))
        .unwrap()
        .is_some_and(|token| token == "renewed"));
    assert!(store()
        .access(&endpoint, Some("renewed"))
        .unwrap()
        .is_some_and(|token| token == "renewed"));

    let bodies = server.bodies.lock().unwrap();
    let refreshes: Vec<_> = bodies
        .iter()
        .filter(|(path, body)| path == "/token" && body.starts_with("grant_type=refresh_token&"))
        .map(|(_, body)| form(body))
        .collect();
    assert_eq!(refreshes.len(), 2);
    for (refresh, expected) in refreshes.iter().zip(["refresh-1", "rotated"]) {
        let contains = |key: &str, value: &str| refresh.iter().any(|(k, v)| k == key && v == value);
        assert!(contains("refresh_token", expected));
        assert!(contains("resource", &endpoint));
        assert!(contains("client_id", "client-1"));
    }
}

#[test]
fn an_unreadable_keychain_prevents_renewal_from_a_stale_file() {
    let server = serve(public_client(), bearer(), 401, true);
    let endpoint = format!("{}/mcp", server.origin);
    let home = tempfile::tempdir().unwrap();
    let keychain = MemoryKeychain::default();
    let store = CredentialStore {
        home: home.path(),
        keychain: &keychain,
        service: "fixture",
    };
    store
        .login(&endpoint, &mut |url| {
            complete_callback(url, &mut Vec::new())
        })
        .unwrap();
    let auth_file = oxap_auth::auth_file(home.path());
    std::fs::create_dir_all(auth_file.parent().unwrap()).unwrap();
    let data = json!({
        "issuer": server.origin,
        "client_id": "client-1",
        "token_endpoint": format!("{}/token", server.origin),
        "resource": endpoint,
    });
    let stale = json!({
        (format!("mcp:{endpoint}")): {
            "access": "stale-access", "refresh": "stale-refresh",
            "expires": 0, "provider_data": data.to_string(),
        }
    });
    std::fs::write(auth_file, stale.to_string()).unwrap();
    server.bodies.lock().unwrap().clear();
    keychain.busy.set(true);

    assert!(matches!(
        store.access(&endpoint, None),
        Err(Error::Save(oxap_auth::SaveError::Keychain(
            KeychainError::Busy
        )))
    ));
    assert!(store
        .access(&endpoint, None)
        .unwrap()
        .is_some_and(|token| token == "access-1"));
    assert!(server.bodies.lock().unwrap().is_empty());
}
