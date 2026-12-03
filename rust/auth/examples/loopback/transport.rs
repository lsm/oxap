use std::io;

use oxap_auth::copilot::CopilotTransport;
use oxap_auth::{HttpTransport, TokenTransport};
use reqwest::Url;

pub struct LoopbackTransport {
    http: HttpTransport,
    origin: Url,
}

impl LoopbackTransport {
    pub fn new(port: u16) -> io::Result<Self> {
        Ok(Self {
            http: HttpTransport::new()?,
            origin: Url::parse(&format!("http://127.0.0.1:{port}")).map_err(io::Error::other)?,
        })
    }

    fn route(&self, provider_url: &str) -> io::Result<Url> {
        let source = Url::parse(provider_url).map_err(io::Error::other)?;
        let mut local = self.origin.clone();
        local.set_path(source.path());
        local.set_query(source.query());
        Ok(local)
    }
}

impl TokenTransport for LoopbackTransport {
    fn post(&self, url: &str, content_type: &str, body: &str) -> io::Result<(u16, String)> {
        TokenTransport::post(&self.http, self.route(url)?.as_str(), content_type, body)
    }
}

impl CopilotTransport for LoopbackTransport {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &str) -> io::Result<(u16, String)> {
        CopilotTransport::post(&self.http, self.route(url)?.as_str(), headers, body)
    }

    fn get(&self, url: &str, headers: &[(&str, &str)]) -> io::Result<(u16, String)> {
        CopilotTransport::get(&self.http, self.route(url)?.as_str(), headers)
    }
}
