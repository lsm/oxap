use std::io::{self, Read};
use std::time::Duration;

use reqwest::blocking::{Client, RequestBuilder};

use crate::copilot::CopilotTransport;
use crate::oauth::{TokenTransport, JSON};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REPLY_BYTES: u64 = 8192;

pub struct HttpTransport {
    client: Client,
    deadline: Duration,
}

impl HttpTransport {
    pub fn new() -> io::Result<Self> {
        Self::with_deadline(REQUEST_TIMEOUT)
    }

    fn with_deadline(deadline: Duration) -> io::Result<Self> {
        let client = Client::builder().build().map_err(io::Error::other)?;
        Ok(Self { client, deadline })
    }

    fn send(&self, request: RequestBuilder) -> io::Result<(u16, String)> {
        let response = request
            .timeout(self.deadline)
            .send()
            .map_err(io::Error::other)?;
        let status = response.status().as_u16();
        let mut body = Vec::new();
        response.take(MAX_REPLY_BYTES + 1).read_to_end(&mut body)?;
        if body.len() as u64 > MAX_REPLY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the reply is larger than 8 KiB",
            ));
        }
        let body = String::from_utf8(body)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        Ok((status, body))
    }
}

fn with_headers(mut request: RequestBuilder, headers: &[(&str, &str)]) -> RequestBuilder {
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request
}

impl TokenTransport for HttpTransport {
    fn post(&self, url: &str, content_type: &str, body: &str) -> io::Result<(u16, String)> {
        let request = self.client.post(url).body(body.to_owned());
        self.send(with_headers(
            request,
            &[("accept", JSON), ("content-type", content_type)],
        ))
    }
}

impl CopilotTransport for HttpTransport {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &str) -> io::Result<(u16, String)> {
        let request = self.client.post(url).body(body.to_owned());
        self.send(with_headers(request, headers))
    }

    fn get(&self, url: &str, headers: &[(&str, &str)]) -> io::Result<(u16, String)> {
        self.send(with_headers(self.client.get(url), headers))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;

    use super::HttpTransport;
    use crate::oauth::TokenTransport;

    #[test]
    fn a_reply_trickled_past_the_deadline_fails_even_when_each_byte_arrives_in_time() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            write!(stream, "HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\n").unwrap();
            for _ in 0..10 {
                thread::sleep(Duration::from_millis(100));
                if stream.write_all(b"x").is_err() {
                    return;
                }
            }
        });
        let transport = HttpTransport::with_deadline(Duration::from_millis(300)).unwrap();
        let reply = transport.post(&url, "application/json", "");
        server.join().unwrap();
        assert!(reply.is_err(), "{reply:?}");
    }
}
