use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

pub const DEFAULT_CALLBACK_WAIT: Duration = Duration::from_secs(10 * 60);

const CALLBACK_PATH: &str = "/callback";
const POLL: Duration = Duration::from_millis(100);
const REQUEST_READ: Duration = Duration::from_secs(2);
const MAX_REQUEST_LINE: usize = 8192;

const DONE_PAGE: &str = "<!doctype html><meta charset=\"utf-8\"><title>Signed in</title><p>Signed in. You can close this tab.</p>";
const FAILED_PAGE: &str = "<!doctype html><meta charset=\"utf-8\"><title>Sign-in failed</title><p>Sign-in failed. Return to the application and try again.</p>";

#[derive(Debug, thiserror::Error)]
pub enum CallbackError {
    #[error("no OAuth callback arrived before the deadline")]
    TimedOut,
    #[error("the sign-in was cancelled")]
    Cancelled,
    #[error("the OAuth callback carried no authorization code")]
    Refused,
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub struct CallbackListener {
    listener: TcpListener,
    port: u16,
    path: String,
}

impl CallbackListener {
    pub fn open() -> io::Result<Self> {
        Self::open_at(0, CALLBACK_PATH)
    }

    pub fn open_at(port: u16, path: &str) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        Ok(Self {
            listener,
            port,
            path: path.to_owned(),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://localhost:{}{}", self.port, self.path)
    }

    pub fn wait_for_code(
        &self,
        expected_state: &str,
        cancelled: &dyn Fn() -> bool,
        wait: Duration,
    ) -> Result<String, CallbackError> {
        let deadline = Instant::now() + wait;
        loop {
            if Instant::now() >= deadline {
                return Err(CallbackError::TimedOut);
            }
            if let Some(code) = self.take(expected_state, cancelled)? {
                return Ok(code);
            }
        }
    }

    pub fn take(
        &self,
        expected_state: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<String>, CallbackError> {
        if cancelled() {
            return Err(CallbackError::Cancelled);
        }
        let Ok((mut stream, _)) = self.listener.accept() else {
            thread::sleep(POLL);
            return Ok(None);
        };
        stream.set_nonblocking(false)?;
        if cancelled() {
            respond(&mut stream, "409 Conflict", FAILED_PAGE);
            return Err(CallbackError::Cancelled);
        }
        answer(&mut stream, &self.path, expected_state, cancelled)
    }
}

fn answer(
    stream: &mut TcpStream,
    callback: &str,
    expected_state: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<String>, CallbackError> {
    let line = read_request_line(stream, cancelled)?;
    let Some(target) = line.as_deref().and_then(request_target) else {
        respond(stream, "400 Bad Request", FAILED_PAGE);
        return Ok(None);
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != callback {
        respond(stream, "404 Not Found", "");
        return Ok(None);
    }
    if query_value(query, "state").as_deref() != Some(expected_state) {
        respond(stream, "400 Bad Request", FAILED_PAGE);
        return Ok(None);
    }
    match query_value(query, "code") {
        Some(code) if !code.is_empty() => {
            respond(stream, "200 OK", DONE_PAGE);
            Ok(Some(code))
        }
        _ => {
            respond(stream, "400 Bad Request", FAILED_PAGE);
            Err(CallbackError::Refused)
        }
    }
}

fn read_request_line(
    stream: &mut TcpStream,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<String>, CallbackError> {
    let deadline = Instant::now() + REQUEST_READ;
    let mut buffer = [0u8; MAX_REQUEST_LINE];
    let mut filled = 0;
    while filled < buffer.len() {
        if let Some(end) = buffer[..filled].windows(2).position(|pair| pair == b"\r\n") {
            return Ok(Some(String::from_utf8_lossy(&buffer[..end]).into_owned()));
        }
        if cancelled() {
            return Err(CallbackError::Cancelled);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || stream.set_read_timeout(Some(remaining.min(POLL))).is_err() {
            return Ok(None);
        }
        match stream.read(&mut buffer[filled..]) {
            Ok(0) => return Ok(None),
            Ok(read) => filled += read,
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) => {}
            Err(_) => return Ok(None),
        }
    }
    Ok(None)
}

fn request_target(line: &str) -> Option<&str> {
    let mut parts = line.split(' ');
    if parts.next()? != "GET" {
        return None;
    }
    let target = parts.next()?;
    parts.next()?.starts_with("HTTP/1.").then_some(target)
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(name, _)| *name == key)
        .map(|(_, value)| percent_decode(value))
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let escaped = (byte == b'%')
            .then(|| value.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match (byte, escaped) {
            (b'+', _) => out.push(b' '),
            (_, Some(decoded)) => {
                out.push(decoded);
                index += 2;
            }
            _ => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
}
