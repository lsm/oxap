#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use oxap_tools::mcp_oauth::{discover, safe_url, Error, Metadata, ResponseError};
use serde_json::{json, Value};

type Route = Box<dyn Fn(&str, &str) -> (u16, String, String) + Send + Sync>;

struct Server {
    origin: String,
    paths: Arc<Mutex<Vec<String>>>,
}

fn serve(route: impl Fn(&str, &str) -> (u16, String, String) + Send + Sync + 'static) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let paths = Arc::new(Mutex::new(Vec::new()));
    let route: Arc<Route> = Arc::new(Box::new(route));
    let seen = paths.clone();
    let base = origin.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let route = route.clone();
            let seen = seen.clone();
            let base = base.clone();
            thread::spawn(move || {
                let mut data = Vec::new();
                let mut buffer = [0; 4096];
                while !data.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = stream.read(&mut buffer).unwrap_or(0);
                    if read == 0 {
                        return;
                    }
                    data.extend_from_slice(&buffer[..read]);
                }
                let text = String::from_utf8_lossy(&data).to_string();
                let path = text.split(' ').nth(1).unwrap_or("").to_string();
                seen.lock().unwrap().push(path.clone());
                let (status, extra, body) = route(&base, &path);
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body.as_bytes());
            });
        }
    });
    Server { origin, paths }
}

fn ok(value: Value) -> (u16, String, String) {
    (200, String::new(), value.to_string())
}

fn documents(
    resource: impl Fn(&str) -> Value + Send + Sync + 'static,
    server: impl Fn(&str) -> Value + Send + Sync + 'static,
) -> Server {
    serve(move |origin, path| match path {
        "/resource" => ok(resource(origin)),
        "/.well-known/oauth-authorization-server" => ok(server(origin)),
        _ => (404, String::new(), String::new()),
    })
}

fn resource_doc(origin: &str) -> Value {
    json!({"resource": format!("{origin}/mcp"), "authorization_servers": [origin]})
}

fn server_doc(origin: &str) -> Value {
    json!({
        "issuer": origin,
        "authorization_endpoint": format!("{origin}/authorize"),
        "token_endpoint": format!("{origin}/token"),
    })
}

fn run(server: &Server) -> Result<Metadata, Error> {
    let challenge = format!(
        "Bearer realm=\"one,two\", resource_metadata=\"{}/resource\"",
        server.origin
    );
    discover(&format!("{}/mcp", server.origin), &challenge)
}

fn requests(server: &Server) -> usize {
    server.paths.lock().unwrap().len()
}

#[test]
fn discover_returns_the_resource_and_its_authorization_server() {
    let server = documents(
        |origin| {
            let mut doc = resource_doc(origin);
            doc["scopes_supported"] = json!(["read", "write"]);
            doc
        },
        |origin| {
            let mut doc = server_doc(origin);
            doc["registration_endpoint"] = json!(format!("{origin}/register"));
            doc["code_challenge_methods_supported"] = json!(["plain", "S256"]);
            doc
        },
    );
    let metadata = run(&server).unwrap();
    let origin = &server.origin;
    assert_eq!(metadata.resource, format!("{origin}/mcp"));
    assert_eq!(metadata.issuer, *origin);
    assert_eq!(
        metadata.authorization_endpoint,
        format!("{origin}/authorize")
    );
    assert_eq!(metadata.token_endpoint, format!("{origin}/token"));
    assert_eq!(
        metadata.registration_endpoint,
        Some(format!("{origin}/register"))
    );
    assert_eq!(metadata.scope.as_deref(), Some("read write"));
    assert_eq!(
        *server.paths.lock().unwrap(),
        ["/resource", "/.well-known/oauth-authorization-server"]
    );
}

#[test]
fn discover_prefers_the_challenge_scope_and_inserts_the_well_known_path_before_the_issuer_path() {
    let server = serve(|origin, path| match path {
        "/resource" => ok(json!({
            "resource": format!("{origin}/mcp"),
            "authorization_servers": [format!("{origin}/tenant")],
            "scopes_supported": ["ignored"],
        })),
        "/.well-known/oauth-authorization-server/tenant" => {
            let mut doc = server_doc(origin);
            doc["issuer"] = json!(format!("{origin}/tenant"));
            ok(doc)
        }
        _ => (404, String::new(), String::new()),
    });
    let challenge = format!(
        "Bearer scope=\"files:read\", resource_metadata=\"{}/resource\"",
        server.origin
    );
    let metadata = discover(&format!("{}/mcp", server.origin), &challenge).unwrap();
    assert_eq!(metadata.scope.as_deref(), Some("files:read"));
    assert_eq!(metadata.issuer, format!("{}/tenant", server.origin));
    assert_eq!(metadata.registration_endpoint, None);
}

#[test]
fn discover_rejects_a_resource_naming_another_endpoint() {
    let server = documents(
        |origin| json!({"resource": format!("{origin}/other"), "authorization_servers": [origin]}),
        server_doc,
    );
    assert!(matches!(run(&server), Err(Error::Resource)));
    assert_eq!(requests(&server), 1);
}

#[test]
fn discover_rejects_an_authorization_server_naming_another_issuer() {
    let server = documents(resource_doc, |origin| {
        let mut doc = server_doc(origin);
        doc["issuer"] = json!(format!("{origin}/wrong"));
        doc
    });
    assert!(matches!(run(&server), Err(Error::Issuer)));
    assert_eq!(requests(&server), 2);
}

#[test]
fn discover_rejects_a_plain_http_issuer_off_loopback() {
    let server = documents(
        |origin| json!({"resource": format!("{origin}/mcp"), "authorization_servers": ["http://example.com"]}),
        server_doc,
    );
    assert!(matches!(run(&server), Err(Error::Url)));
    assert_eq!(requests(&server), 1);
}

#[test]
fn discover_does_not_follow_a_redirect() {
    let server = serve(|origin, path| match path {
        "/resource" => (302, format!("Location: {origin}/target\r\n"), String::new()),
        _ => ok(resource_doc(origin)),
    });
    assert!(matches!(run(&server), Err(Error::Metadata)));
    assert_eq!(requests(&server), 1);
}

#[test]
fn discover_rejects_metadata_over_256_kib() {
    let server = documents(resource_doc, |origin| {
        let mut doc = server_doc(origin);
        doc["padding"] = json!("x".repeat(256 * 1024 + 1));
        doc
    });
    assert!(matches!(
        run(&server),
        Err(Error::Response(ResponseError::Request))
    ));
    assert_eq!(requests(&server), 2);
}

#[test]
fn discover_rejects_a_server_without_s256() {
    let server = documents(resource_doc, |origin| {
        let mut doc = server_doc(origin);
        doc["code_challenge_methods_supported"] = json!(["plain"]);
        doc
    });
    assert!(matches!(run(&server), Err(Error::Pkce)));
}

#[test]
fn discover_gives_up_on_a_server_slower_than_five_seconds() {
    let server = serve(|origin, path| {
        thread::sleep(Duration::from_secs(6));
        match path {
            "/resource" => ok(resource_doc(origin)),
            _ => ok(server_doc(origin)),
        }
    });
    assert!(matches!(
        run(&server),
        Err(Error::Response(ResponseError::Timeout))
    ));
    assert_eq!(requests(&server), 1);
}

#[test]
fn discover_rejects_a_challenge_that_is_not_bearer_or_names_no_metadata() {
    for challenge in [
        "Basic realm=\"x\"",
        "Bearer realm=\"x\"",
        "Bearer resource_metadata=\"unterminated",
        "Bearer resource_metadata=a\"b",
    ] {
        assert!(
            matches!(
                discover("http://127.0.0.1:1/mcp", challenge),
                Err(Error::Challenge)
            ),
            "{challenge}"
        );
    }
}

#[test]
fn safe_url_allows_plain_http_only_on_permitted_loopback() {
    assert!(safe_url("https://example.com/mcp", false).is_ok());
    assert!(safe_url("http://127.0.0.1:8/mcp", true).is_ok());
    assert!(safe_url("http://[::1]:8/mcp", true).is_ok());
    assert!(safe_url("https://LOCALHOST/mcp", true).is_ok());
    for value in [
        "http://example.com/mcp",
        "https://127.0.0.1/mcp",
        "https://user@example.com/mcp",
        "https://example.com/mcp#part",
        "ftp://example.com/mcp",
        "not a url",
    ] {
        assert!(matches!(safe_url(value, false), Err(Error::Url)), "{value}");
    }
}
