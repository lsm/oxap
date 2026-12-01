use std::cell::Cell;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use oxap_auth::{CallbackError, CallbackListener};

fn never() -> bool {
    false
}

fn send(stream: TcpStream, target: &str) -> String {
    let mut stream = stream;
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let request = format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return String::new();
    }
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    response
}

fn browse(port: u16, target: &str) -> String {
    send(TcpStream::connect(("127.0.0.1", port)).unwrap(), target)
}

fn status(response: &str) -> &str {
    response.split("\r\n").next().unwrap_or("")
}

fn dribble(port: u16, stop: Arc<AtomicBool>) {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
        return;
    };
    for byte in b"GET /callback?code=slow&state=never HTTP/1.1" {
        if stop.load(Ordering::SeqCst) || stream.write_all(&[*byte]).is_err() {
            return;
        }
        thread::sleep(Duration::from_millis(250));
    }
}

#[test]
fn listener_returns_the_code_from_a_callback_with_the_expected_state_and_tells_the_browser_it_is_done(
) {
    let listener = CallbackListener::open().unwrap();
    assert_eq!(
        listener.redirect_uri(),
        format!("http://localhost:{}/callback", listener.port())
    );
    let port = listener.port();
    let browser = thread::spawn(move || browse(port, "/callback?code=abc%2F123&state=s-1"));
    let code = listener
        .wait_for_code("s-1", &never, Duration::from_secs(5))
        .unwrap();
    let response = browser.join().unwrap();
    assert_eq!(code, "abc/123");
    assert_eq!(status(&response), "HTTP/1.1 200 OK");
    assert!(response.contains("Signed in."));
}

#[test]
fn listener_turns_away_a_wrong_state_or_path_and_keeps_waiting_for_the_right_callback() {
    let listener = CallbackListener::open().unwrap();
    let port = listener.port();
    let browsers = thread::spawn(move || {
        [
            "/callback?code=forged&state=other",
            "/favicon.ico",
            "/callback?state=s-2&code=real",
        ]
        .map(|target| browse(port, target))
    });
    let code = listener
        .wait_for_code("s-2", &never, Duration::from_secs(5))
        .unwrap();
    let [forged, elsewhere, genuine] = browsers.join().unwrap();
    assert_eq!(code, "real");
    assert_eq!(status(&forged), "HTTP/1.1 400 Bad Request");
    assert_eq!(status(&elsewhere), "HTTP/1.1 404 Not Found");
    assert_eq!(status(&genuine), "HTTP/1.1 200 OK");
}

#[test]
fn listener_fails_a_callback_with_the_expected_state_but_no_code() {
    let listener = CallbackListener::open().unwrap();
    let port = listener.port();
    let browser = thread::spawn(move || browse(port, "/callback?error=access_denied&state=s-3"));
    let outcome = listener.wait_for_code("s-3", &never, Duration::from_secs(5));
    let response = browser.join().unwrap();
    assert!(matches!(outcome, Err(CallbackError::Refused)));
    assert_eq!(status(&response), "HTTP/1.1 400 Bad Request");
}

#[test]
fn listener_tells_a_browser_that_arrives_just_after_a_cancel_that_sign_in_failed() {
    let listener = CallbackListener::open().unwrap();
    let stream = TcpStream::connect(("127.0.0.1", listener.port())).unwrap();
    let browser = thread::spawn(move || send(stream, "/callback?code=late&state=s-5"));
    for _ in 0..50 {
        let checks = Cell::new(0);
        let cancelled = || {
            checks.set(checks.get() + 1);
            checks.get() >= 2
        };
        let outcome = listener.wait_for_code("s-5", &cancelled, Duration::from_secs(5));
        assert!(matches!(outcome, Err(CallbackError::Cancelled)));
        if browser.is_finished() {
            break;
        }
    }
    let response = browser.join().unwrap();
    assert_eq!(status(&response), "HTTP/1.1 409 Conflict");
}

#[test]
fn listener_drops_a_client_that_never_finishes_its_request_line_and_then_takes_the_genuine_callback(
) {
    let listener = CallbackListener::open().unwrap();
    let port = listener.port();
    let stop = Arc::new(AtomicBool::new(false));
    let slow = thread::spawn({
        let stop = stop.clone();
        move || dribble(port, stop)
    });
    thread::sleep(Duration::from_millis(50));
    let genuine = thread::spawn(move || browse(port, "/callback?code=real&state=s-6"));
    let started = Instant::now();
    let code = listener
        .wait_for_code("s-6", &never, Duration::from_secs(10))
        .unwrap();
    let elapsed = started.elapsed();
    stop.store(true, Ordering::SeqCst);
    genuine.join().unwrap();
    slow.join().unwrap();
    assert_eq!(code, "real");
    assert!(elapsed < Duration::from_secs(4), "{elapsed:?}");
}

#[test]
fn listener_notices_a_cancel_while_a_client_is_still_sending_its_request_line() {
    let listener = CallbackListener::open().unwrap();
    let port = listener.port();
    let stop = Arc::new(AtomicBool::new(false));
    let slow = thread::spawn({
        let stop = stop.clone();
        move || dribble(port, stop)
    });
    thread::sleep(Duration::from_millis(50));
    let started = Instant::now();
    let cancelled = || started.elapsed() >= Duration::from_millis(300);
    let outcome = listener.wait_for_code("s-7", &cancelled, Duration::from_secs(10));
    let elapsed = started.elapsed();
    stop.store(true, Ordering::SeqCst);
    slow.join().unwrap();
    assert!(matches!(outcome, Err(CallbackError::Cancelled)));
    assert!(elapsed < Duration::from_secs(1), "{elapsed:?}");
}

#[test]
fn listener_stops_waiting_soon_after_the_flow_is_cancelled() {
    let listener = CallbackListener::open().unwrap();
    let started = Instant::now();
    let cancelled = || started.elapsed() >= Duration::from_millis(200);
    let outcome = listener.wait_for_code("s-4", &cancelled, Duration::from_secs(5));
    assert!(matches!(outcome, Err(CallbackError::Cancelled)));
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn listener_gives_up_when_no_callback_arrives_before_the_deadline() {
    let listener = CallbackListener::open().unwrap();
    let outcome = listener.wait_for_code("s-8", &never, Duration::from_millis(200));
    assert!(matches!(outcome, Err(CallbackError::TimedOut)));
}

#[test]
fn listener_opened_at_a_path_answers_only_that_path() {
    let listener = CallbackListener::open_at(0, "/auth/callback").unwrap();
    assert_eq!(
        listener.redirect_uri(),
        format!("http://localhost:{}/auth/callback", listener.port())
    );
    let port = listener.port();
    let browsers = thread::spawn(move || {
        [
            "/callback?code=wrong&state=s-9",
            "/auth/callback?code=right&state=s-9",
        ]
        .map(|target| browse(port, target))
    });
    let code = listener
        .wait_for_code("s-9", &never, Duration::from_secs(5))
        .unwrap();
    let [wrong, right] = browsers.join().unwrap();
    assert_eq!(code, "right");
    assert_eq!(status(&wrong), "HTTP/1.1 404 Not Found");
    assert_eq!(status(&right), "HTTP/1.1 200 OK");
}
