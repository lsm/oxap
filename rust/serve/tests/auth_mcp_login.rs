#![cfg(unix)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

fn login(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxap-rust-hub"))
        .args(["auth", "mcp-login"])
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("NODE_ENV", "test")
        .current_dir(home)
        .output()
        .unwrap()
}

#[test]
fn mcp_login_requires_exactly_one_endpoint_flag() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        &[][..],
        &["--endpoint"],
        &["--endpoint=http://localhost/mcp"],
        &["--endpoint", "http://localhost/mcp", "--json"],
    ] {
        let output = login(home.path(), args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("auth mcp-login --endpoint <url>"));
        assert!(stderr.ends_with("error: InvalidArgument\n"));
    }
    assert!(!home.path().join(".oxap").exists());
}

#[test]
fn mcp_login_refuses_an_insecure_endpoint_without_saving() {
    let home = tempfile::tempdir().unwrap();
    let output = login(home.path(), &["--endpoint", "http://example.invalid/mcp"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, b"error: InvalidOAuthUrl\n");
    assert!(!home.path().join(".oxap").exists());
}

#[test]
fn mcp_login_reports_when_a_source_does_not_require_oauth() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/mcp", listener.local_addr().unwrap());
    std::thread::scope(|scope| {
        let login = scope.spawn(|| login(home.path(), &["--endpoint", &endpoint]));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !login.is_finished() && std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut request = [0; 4096];
                    assert_ne!(stream.read(&mut request).unwrap(), 0);
                    let body = r#"{"jsonrpc":"2.0","id":1,"result":{}}"#;
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("{error}"),
            }
        }
        let output = login.join().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert_eq!(output.stderr, b"error: OAuthNotRequired\n");
    });
    assert!(!home.path().join(".oxap").exists());
}
