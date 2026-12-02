use std::io::{self, Read};
use std::time::Duration;

use reqwest::blocking::{Client, RequestBuilder};

use crate::copilot::CopilotTransport;
use crate::oauth::{TokenTransport, JSON};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REPLY_BYTES: u64 = 8192;

pub struct HttpTransport {
    client: Client,
}

impl HttpTransport {
    pub fn new() -> io::Result<Self> {
        let client = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(io::Error::other)?;
        Ok(Self { client })
    }

    fn send(&self, request: RequestBuilder) -> io::Result<(u16, String)> {
        let response = request.send().map_err(io::Error::other)?;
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
