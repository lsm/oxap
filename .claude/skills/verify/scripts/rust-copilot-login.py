#!/usr/bin/env python3
"""Drive the Rust GitHub Copilot device login and refresh against a fake GitHub."""
import argparse
import json
from pathlib import Path
import subprocess
from rust_workspace import TARGET, pin

ROOT = Path(__file__).resolve().parents[4]

MANIFEST = '''[package]
name = "copilot-login"
version = "0.0.0"
edition = "2021"
publish = false

[dependencies]
oxap-auth = { path = "%s" }

[workspace]
'''

CONSUMER = r'''use std::cell::Cell;
use std::io;

use oxap_auth::copilot::{self, CopilotTransport};
use oxap_auth::ProviderAuth;

struct Fake(Cell<u32>, String);

impl CopilotTransport for Fake {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &str) -> io::Result<(u16, String)> {
        let headers: Vec<String> = headers.iter().map(|h| format!("{}={}", h.0, h.1)).collect();
        println!("post {url} {} {body}", headers.join(","));
        if url.ends_with("/login/device/code") {
            return Ok((200, r#"{"device_code":"dev-verify","user_code":"VRFY-0001","verification_uri":"https://github.com/login/device","expires_in":60,"interval":0}"#.into()));
        }
        self.0.set(self.0.get() + 1);
        match self.0.get() {
            1 | 2 => Ok((200, r#"{"error":"authorization_pending"}"#.into())),
            _ => Ok((200, r#"{"access_token":"gho_verify"}"#.into())),
        }
    }

    fn get(&self, url: &str, headers: &[(&str, &str)]) -> io::Result<(u16, String)> {
        let auth = headers.iter().find(|h| h.0 == "authorization").map_or("", |h| h.1);
        println!("get {url} {auth}");
        Ok((200, self.1.clone()))
    }
}

fn main() {
    let mode = std::env::args().nth(1).unwrap();
    let fake = Fake(Cell::new(0), std::env::args().nth(2).unwrap());
    let outcome = match mode.as_str() {
        "github" => copilot::login_device(&fake, "", |url, text| println!("show {url} {text}"), &|| false),
        "enterprise" => copilot::login_device(&fake, "ghe.example.com", |_, _| {}, &|| false),
        _ => copilot::refresh(&fake, "gho_kept", Some(r#"{"enterpriseUrl":"https://ghe.example.com"}"#)),
    };
    match outcome {
        Ok(ProviderAuth::OAuth { access, refresh, expires, provider_data }) => {
            println!("tokens {access} {refresh} {expires} {}", provider_data.unwrap_or_default())
        }
        Ok(_) => println!("tokens of the wrong kind"),
        Err(error) => println!("error {error}"),
    }
}
'''

PROXIED = '{"token":"tid=v;exp=1;proxy-ep=proxy.business.githubcopilot.com","expires_at":2000000000}'
RAW = '"tid=v;exp=2000000000"'
EXPIRES = 2000000000 * 1000 - 5 * 60 * 1000
GRANT = "urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code"


def build(output):
    project = output / "consumer"
    (project / "src").mkdir(parents=True)
    (project / "Cargo.toml").write_text(MANIFEST % (ROOT / "rust/auth"))
    (project / "src/main.rs").write_text(CONSUMER)
    pin(project)
    result = subprocess.run(["cargo", "build", "-q", "--target-dir", str(TARGET)], cwd=project, capture_output=True, text=True, timeout=600)
    (output / "build.err").write_text(result.stderr)
    print(f"build: exit {result.returncode}")
    if result.returncode != 0:
        raise SystemExit(f"build failed; see {output}")
    return TARGET / "debug/copilot-login"


def run(binary, mode, reply):
    result = subprocess.run([str(binary), mode, reply], capture_output=True, text=True, timeout=60)
    lines = result.stdout.splitlines()
    print(f"{mode}: exit {result.returncode} lines {len(lines)}")
    return lines


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    output = args.output_dir.resolve()
    output.mkdir(parents=True)
    binary = build(output)

    github = run(binary, "github", PROXIED)
    enterprise = run(binary, "enterprise", RAW)
    refreshed = run(binary, "refresh", PROXIED)
    form = "accept=application/json,content-type=application/x-www-form-urlencoded"
    poll = f"post https://github.com/login/oauth/access_token {form} client_id=Iv1.b507a08c87ecfe98&device_code=dev-verify&grant_type={GRANT}"
    checks = {
        "github_shows_code_on_device_page": "show https://github.com/login/device Enter code: VRFY-0001" in github,
        "github_requests_device_code_as_form": github[0]
        == f"post https://github.com/login/device/code {form} client_id=Iv1.b507a08c87ecfe98&scope=user%3Aemail",
        "github_polls_until_granted": github[2:5] == [poll, poll, poll],
        "github_trades_token_at_api_github": github[5]
        == "get https://api.github.com/copilot_internal/v2/token Bearer gho_verify",
        "github_keeps_proxy_base_url": github[-1]
        == f'tokens tid=v;exp=1;proxy-ep=proxy.business.githubcopilot.com gho_verify {EXPIRES} '
        '{"baseUrl":"https://api.business.githubcopilot.com"}',
        "enterprise_uses_its_domain": enterprise[0].startswith("post https://ghe.example.com/login/device/code ")
        and enterprise[1].startswith("post https://ghe.example.com/login/oauth/access_token ")
        and "get https://ghe.example.com/copilot_internal/v2/token Bearer gho_verify" in enterprise,
        "enterprise_reads_raw_token_and_default_base_url": enterprise[-1]
        == f'tokens tid=v;exp=2000000000 gho_verify {EXPIRES} '
        '{"baseUrl":"https://api.individual.githubcopilot.com","enterpriseUrl":"https://ghe.example.com"}',
        "refresh_asks_recorded_enterprise_only": refreshed[:-1]
        == ["get https://ghe.example.com/copilot_internal/v2/token Bearer gho_kept"],
        "refresh_keeps_github_token_and_data": refreshed[-1]
        == f'tokens tid=v;exp=1;proxy-ep=proxy.business.githubcopilot.com gho_kept {EXPIRES} '
        '{"enterpriseUrl":"https://ghe.example.com"}',
    }
    results = {"github": github, "enterprise": enterprise, "refresh": refreshed, "checks": checks,
               "pass": all(checks.values())}
    (output / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(checks, indent=2))
    print(f"pass: {results['pass']}")
    if not results["pass"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
