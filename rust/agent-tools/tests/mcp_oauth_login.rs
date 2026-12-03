#![cfg(unix)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use oxap_auth::Pkce;
use oxap_tools::mcp_oauth_login::{login, Error};
use serde_json::{json, Value};

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    content_type: String,
    body: String,
}

type Route = dyn Fn(&str, &Seen) -> (u16, String, String) + Send + Sync;

struct Server {
    origin: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    fn endpoint(&self) -> String {
        format!("{}/mcp", self.origin)
    }

    fn request(&self, path: &str) -> Option<Seen> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .find(|seen| seen.path == path)
            .cloned()
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Seen> {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    let split = loop {
        if let Some(at) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        let read = stream.read(&mut buffer).ok().filter(|read| *read > 0)?;
        data.extend_from_slice(&buffer[..read]);
    };
    let head = String::from_utf8_lossy(&data[..split]).to_string();
    let header = |name: &str| {
        head.lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim().to_string())
            .unwrap_or_default()
    };
    let length: usize = header("content-length").parse().unwrap_or(0);
    let mut body = data[split + 4..].to_vec();
    while body.len() < length {
        let read = stream.read(&mut buffer).ok().filter(|read| *read > 0)?;
        body.extend_from_slice(&buffer[..read]);
    }
    let mut first = head.lines().next()?.split(' ');
    Some(Seen {
        method: first.next()?.to_string(),
        path: first.next()?.to_string(),
        content_type: header("content-type"),
        body: String::from_utf8_lossy(&body).to_string(),
    })
}

fn serve(route: impl Fn(&str, &Seen) -> (u16, String, String) + Send + Sync + 'static) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let route: Arc<Route> = Arc::new(route);
    let (log, base) = (seen.clone(), origin.clone());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let (route, log, base) = (route.clone(), log.clone(), base.clone());
            thread::spawn(move || {
                let Some(request) = read_request(&mut stream) else {
                    return;
                };
                log.lock().unwrap().push(request.clone());
                let (status, extra, body) = route(&base, &request);
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body.as_bytes());
            });
        }
    });
    Server { origin, seen }
}

fn authorization_server(
    edit: impl Fn(&str, &str, Value) -> Value + Send + Sync + 'static,
) -> Server {
    serve(move |origin, request| {
        let (status, extra, value) = match request.path.as_str() {
            "/mcp" => (
                401,
                format!("WWW-Authenticate: Bearer resource_metadata=\"{origin}/resource\"\r\n"),
                json!({}),
            ),
            "/resource" => (
                200,
                String::new(),
                json!({
                    "resource": format!("{origin}/mcp"),
                    "authorization_servers": [origin],
                    "scopes_supported": ["files"],
                }),
            ),
            "/.well-known/oauth-authorization-server" => (
                200,
                String::new(),
                json!({
                    "issuer": origin,
                    "authorization_endpoint": format!("{origin}/authorize"),
                    "token_endpoint": format!("{origin}/token"),
                    "registration_endpoint": format!("{origin}/register"),
                    "code_challenge_methods_supported": ["S256"],
                }),
            ),
            "/register" => (
                201,
                String::new(),
                json!({"client_id": "client 1", "token_endpoint_auth_method": "none"}),
            ),
            "/token" => (
                200,
                String::new(),
                json!({
                    "access_token": "access-1",
                    "token_type": "bearer",
                    "refresh_token": "refresh-1",
                    "expires_in": 60,
                }),
            ),
            _ => (404, String::new(), json!({})),
        };
        (
            status,
            extra,
            edit(origin, &request.path, value).to_string(),
        )
    })
}

fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            out.push(u8::from_str_radix(&value[index + 1..index + 3], 16).unwrap());
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn params(encoded: &str) -> HashMap<String, String> {
    encoded
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (key.to_string(), decode(value)))
        .collect()
}

fn approve(url: &str) {
    let query = params(url.split_once('?').unwrap().1);
    let redirect = &query["redirect_uri"];
    let port = redirect
        .trim_start_matches("http://localhost:")
        .split('/')
        .next()
        .unwrap()
        .to_string();
    let target = format!("/callback?code=code%2F1&state={}", query["state"]);
    thread::spawn(move || {
        let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        let request = format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
    });
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[test]
fn login_registers_a_public_client_and_exchanges_the_code_with_its_pkce_verifier() {
    let server = authorization_server(|_, _, value| value);
    let endpoint = server.endpoint();
    let origin = server.origin.clone();
    let mut shown = Vec::new();
    let before = now_ms();
    let login = login(&endpoint, &mut |url| {
        shown.push(url.to_string());
        approve(url);
    })
    .unwrap();
    assert_eq!(login.access, "access-1");
    assert_eq!(login.refresh, "refresh-1");
    assert!(login.expires >= before + 60_000 && login.expires <= now_ms() + 60_000);
    let data: Value = serde_json::from_str(&login.provider_data).unwrap();
    assert_eq!(
        data,
        json!({
            "issuer": origin,
            "client_id": "client 1",
            "token_endpoint": format!("{origin}/token"),
            "resource": endpoint,
            "scope": "files",
        })
    );

    assert_eq!(shown.len(), 1);
    let (base, query) = shown[0].split_once('?').unwrap();
    assert_eq!(base, format!("{origin}/authorize"));
    let query = params(query);
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["client_id"], "client 1");
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["resource"], endpoint);
    assert_eq!(query["scope"], "files");
    assert!(query["redirect_uri"].starts_with("http://localhost:"));
    assert!(query["redirect_uri"].ends_with("/callback"));
    assert_eq!(URL_SAFE_NO_PAD.decode(&query["state"]).unwrap().len(), 32);

    let registration = server.request("/register").unwrap();
    assert_eq!(registration.method, "POST");
    assert_eq!(registration.content_type, "application/json");
    let registration: Value = serde_json::from_str(&registration.body).unwrap();
    assert_eq!(registration["client_name"], "oxap");
    assert_eq!(
        registration["redirect_uris"],
        json!([query["redirect_uri"]])
    );
    assert_eq!(
        registration["grant_types"],
        json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(registration["response_types"], json!(["code"]));
    assert_eq!(registration["token_endpoint_auth_method"], "none");

    let token = server.request("/token").unwrap();
    assert_eq!(token.method, "POST");
    assert_eq!(token.content_type, "application/x-www-form-urlencoded");
    let form = params(&token.body);
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["client_id"], "client 1");
    assert_eq!(form["redirect_uri"], query["redirect_uri"]);
    assert_eq!(form["code"], "code/1");
    assert_eq!(form["resource"], endpoint);
    let octets: [u8; 32] = URL_SAFE_NO_PAD
        .decode(&form["code_verifier"])
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(
        Pkce::from_octets(&octets).challenge,
        query["code_challenge"]
    );
}

#[test]
fn login_keeps_a_token_without_lifetime_or_refresh_token() {
    let server = authorization_server(|_, path, value| match path {
        "/token" => json!({"access_token": "access-1", "token_type": "Bearer"}),
        _ => value,
    });
    let login = login(&server.endpoint(), &mut approve).unwrap();
    assert_eq!(login.refresh, "");
    assert_eq!(login.expires, i64::MAX);
}

#[test]
fn login_refuses_an_endpoint_that_does_not_ask_for_oauth() {
    let server = serve(|_, _| {
        (
            200,
            String::new(),
            json!({"jsonrpc": "2.0", "id": 1, "result": {}}).to_string(),
        )
    });
    let result = login(&server.endpoint(), &mut |_| panic!("no browser"));
    assert!(matches!(result, Err(Error::NotRequired)), "{result:?}");
}

#[test]
fn login_refuses_an_authorization_server_without_registration() {
    let server = authorization_server(|_, path, mut value| {
        if path == "/.well-known/oauth-authorization-server" {
            value
                .as_object_mut()
                .unwrap()
                .remove("registration_endpoint");
        }
        value
    });
    let result = login(&server.endpoint(), &mut |_| panic!("no browser"));
    assert!(
        matches!(result, Err(Error::RegistrationUnavailable)),
        "{result:?}"
    );
    assert!(server.request("/register").is_none());
}

#[test]
fn login_refuses_a_registered_client_that_must_authenticate() {
    let server = authorization_server(|_, path, value| match path {
        "/register" => {
            json!({"client_id": "c", "token_endpoint_auth_method": "client_secret_basic"})
        }
        _ => value,
    });
    let result = login(&server.endpoint(), &mut |_| panic!("no browser"));
    assert!(
        matches!(result, Err(Error::UnsupportedClient)),
        "{result:?}"
    );
}

#[test]
fn login_refuses_a_token_that_is_not_bearer() {
    let server = authorization_server(|_, path, value| match path {
        "/token" => json!({"access_token": "a", "token_type": "mac"}),
        _ => value,
    });
    let result = login(&server.endpoint(), &mut approve);
    assert!(matches!(result, Err(Error::UnsupportedToken)), "{result:?}");
}

#[test]
fn login_refuses_a_negative_token_lifetime() {
    let server = authorization_server(|_, path, value| match path {
        "/token" => json!({"access_token": "a", "token_type": "Bearer", "expires_in": -1}),
        _ => value,
    });
    let result = login(&server.endpoint(), &mut approve);
    assert!(matches!(result, Err(Error::Response)), "{result:?}");
}

#[test]
fn login_debug_output_hides_the_tokens() {
    let server = authorization_server(|_, _, value| value);
    let login = login(&server.endpoint(), &mut approve).unwrap();
    let shown = format!("{login:?}");
    assert!(!shown.contains("access-1"), "{shown}");
    assert!(!shown.contains("refresh-1"), "{shown}");
}
