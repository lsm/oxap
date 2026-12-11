#!/usr/bin/env python3
"""Drive the Rust Codex logins with curl as the browser and fake OpenAI endpoints."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import subprocess
from urllib.parse import parse_qs, urlsplit
from rust_workspace import TARGET, pin

ROOT = Path(__file__).resolve().parents[4]

MANIFEST = '''[package]
name = "codex-login"
version = "0.0.0"
edition = "2021"
publish = false

[dependencies]
oxap-auth = { path = "%s" }

[workspace]
'''

CONSUMER = r'''use std::cell::Cell;
use std::io::{self, Write};
use std::time::Duration;

use oxap_auth::{codex, ProviderAuth, TokenTransport};

struct Fake(u16, String);

impl TokenTransport for Fake {
    fn post(&self, url: &str, content_type: &str, body: &str) -> io::Result<(u16, String)> {
        println!("post {url} {content_type} {body}");
        Ok((self.0, self.1.clone()))
    }
}

struct Device(Cell<u32>, String, u32);

impl TokenTransport for Device {
    fn post(&self, url: &str, content_type: &str, body: &str) -> io::Result<(u16, String)> {
        println!("post {url} {content_type} {body}");
        if url.ends_with("/deviceauth/usercode") {
            return Ok((200, r#"{"device_auth_id":"dev-verify","user_code":"VRFY-0001","interval":"0"}"#.into()));
        }
        if url.ends_with("/deviceauth/token") {
            self.0.set(self.0.get() + 1);
            if self.0.get() < self.2 {
                return Ok((403, "{}".into()));
            }
            return Ok((200, r#"{"authorization_code":"device-code","code_verifier":"device-verifier"}"#.into()));
        }
        Ok((200, self.1.clone()))
    }
}

fn main() {
    let mode = std::env::args().nth(1).unwrap();
    let status = if mode == "refused" { 400 } else { 200 };
    let fake = Fake(status, std::env::args().nth(2).unwrap());
    let approve_at = if mode == "combined" { u32::MAX } else { 3 };
    let device = Device(Cell::new(0), std::env::args().nth(2).unwrap(), approve_at);
    let outcome = match mode.as_str() {
        "combined" => codex::login_browser_or_device(
            &device,
            Some(0),
            |url, instructions| {
                println!("authorize {url}");
                println!("instructions {instructions}");
                io::stdout().flush().unwrap();
            },
            &|| false,
            Duration::from_secs(30),
        ),
        "device" => codex::login_device(
            &device,
            |url, instructions| println!("device {url} {instructions}"),
            &|| false,
            Duration::from_secs(30),
        ),
        "browser" => codex::login_loopback(
            &fake,
            0,
            |url| {
                println!("authorize {url}");
                io::stdout().flush().unwrap();
            },
            &|| false,
            Duration::from_secs(30),
        ),
        _ => codex::refresh(&fake, "verify-refresh", Some("{\"account_id\":\"kept\"}")),
    };
    match outcome {
        Ok(ProviderAuth::OAuth { access, refresh, provider_data, .. }) => {
            println!("tokens {access} {refresh} {}", provider_data.unwrap_or_default())
        }
        Ok(_) => println!("tokens of the wrong kind"),
        Err(error) => println!("error {error}"),
    }
}
'''

GRANT = '{"access_token":"acc-verify","refresh_token":"ref-verify","expires_in":3600,"account_id":"acct-verify"}'
ROTATE = '{"access_token":"acc-2"}'
REFUSAL = '{"error":"invalid_grant","error_description":"secret detail"}'
TOKEN_URL = "https://auth.openai.com/oauth/token"
USER_CODE_URL = "https://auth.openai.com/api/accounts/deviceauth/usercode"
DEVICE_TOKEN_URL = "https://auth.openai.com/api/accounts/deviceauth/token"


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
    return TARGET / "debug/codex-login"


def run(binary, mode, reply):
    child = subprocess.Popen([str(binary), mode, reply], stdout=subprocess.PIPE, text=True)
    try:
        url = None
        early = []
        if mode in ("browser", "combined"):
            while not (line := child.stdout.readline()).startswith("authorize "):
                if not line:
                    raise SystemExit(f"{mode}: exited before showing an authorize URL: {early}")
                early.append(line.rstrip("\n"))
            url = line.split(" ", 1)[1].strip()
            query = parse_qs(urlsplit(url).query)
            callback = f"{query['redirect_uri'][0]}?code=verify-code&state={query['state'][0]}"
            result = subprocess.run(["curl", "-s", "-w", "\n%{http_code}", callback],
                                    capture_output=True, text=True, timeout=30)
            print(f"browser: curl exit {result.returncode} status {result.stdout.splitlines()[-1]}")
        rest = early + child.stdout.read().splitlines()
        child.wait(timeout=30)
    finally:
        if child.poll() is None:
            child.kill()
            child.wait()
    print(f"{mode}: exit {child.returncode} lines {len(rest)}")
    post = next((line.split(" ", 3) for line in rest if line.startswith("post ")), None)
    return {
        "lines": rest,
        "authorize": url,
        "token_url": post[1] if post else None,
        "content_type": post[2] if post else None,
        "body": post[3] if post else None,
        "outcome": rest[-1] if rest else "",
    }


def s256(verifier):
    return base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    output = args.output_dir.resolve()
    output.mkdir(parents=True)
    binary = build(output)

    browser = run(binary, "browser", GRANT)
    rotated = run(binary, "refresh", ROTATE)
    refused = run(binary, "refused", REFUSAL)
    device = run(binary, "device", GRANT)
    device_posts = [line.split(" ", 3)[1:] for line in device["lines"] if line.startswith("post ")]
    combined = run(binary, "combined", GRANT)
    combined_query = parse_qs(urlsplit(combined["authorize"]).query)
    combined_exchanges = [parse_qs(line.split(" ", 3)[3]) for line in combined["lines"]
                          if line.startswith(f"post {TOKEN_URL} ")]

    query = parse_qs(urlsplit(browser["authorize"]).query)
    form = parse_qs(browser["body"])
    checks = {
        "authorize_is_codex": browser["authorize"].startswith("https://auth.openai.com/oauth/authorize?")
        and query["originator"] == ["codex_cli_rs"]
        and query["codex_cli_simplified_flow"] == ["true"],
        "redirect_is_localhost_auth_callback": query["redirect_uri"][0].startswith("http://localhost:")
        and query["redirect_uri"][0].endswith("/auth/callback"),
        "exchange_is_a_form_with_the_same_redirect": browser["content_type"] == "application/x-www-form-urlencoded"
        and form["grant_type"] == ["authorization_code"]
        and form["code"] == ["verify-code"]
        and form["redirect_uri"] == query["redirect_uri"],
        "verifier_matches_challenge": s256(form["code_verifier"][0]) == query["code_challenge"][0],
        "login_keeps_account": browser["outcome"]
        == 'tokens acc-verify ref-verify {"account_id":"acct-verify","source":"openai-codex"}',
        "refresh_is_json_refresh_grant": rotated["content_type"] == "application/json"
        and json.loads(rotated["body"]) == {
            "client_id": query["client_id"][0], "grant_type": "refresh_token", "refresh_token": "verify-refresh"},
        "refresh_keeps_token_and_account": rotated["outcome"] == 'tokens acc-2 verify-refresh {"account_id":"kept"}',
        "every_exchange_posts_to_token_url": {browser["token_url"], rotated["token_url"], refused["token_url"]}
        == {TOKEN_URL},
        "device_shows_code_at_codex_device_page": "device https://auth.openai.com/codex/device Enter code: VRFY-0001"
        in device["lines"],
        "device_polls_until_approved": [post[0] for post in device_posts]
        == [USER_CODE_URL, DEVICE_TOKEN_URL, DEVICE_TOKEN_URL, DEVICE_TOKEN_URL, TOKEN_URL]
        and all(json.loads(post[2]) == {"device_auth_id": "dev-verify", "user_code": "VRFY-0001"}
                for post in device_posts[1:4]),
        "device_exchanges_grant_with_device_redirect": parse_qs(device_posts[-1][2]) == {
            "grant_type": ["authorization_code"], "code": ["device-code"],
            "redirect_uri": ["https://auth.openai.com/deviceauth/callback"],
            "client_id": [query["client_id"][0]], "code_verifier": ["device-verifier"]},
        "device_login_keeps_account": device["outcome"]
        == 'tokens acc-verify ref-verify {"account_id":"acct-verify","source":"openai-codex"}',
        "combined_offers_browser_and_device_code": combined["authorize"].startswith(
            "https://auth.openai.com/oauth/authorize?")
        and "instructions Open this URL in a browser on this computer. On another device, open "
        "https://auth.openai.com/codex/device and enter code VRFY-0001 instead." in combined["lines"],
        "combined_finishes_through_browser": len(combined_exchanges) == 1
        and combined_exchanges[0]["code"] == ["verify-code"]
        and combined_exchanges[0]["redirect_uri"] == combined_query["redirect_uri"]
        and s256(combined_exchanges[0]["code_verifier"][0]) == combined_query["code_challenge"][0]
        and combined["outcome"]
        == 'tokens acc-verify ref-verify {"account_id":"acct-verify","source":"openai-codex"}',
        "refusal_names_code_only": refused["outcome"] == "error the token endpoint refused the grant: invalid_grant",
    }
    results = {"browser": browser, "rotated": rotated, "refused": refused, "device": device,
               "combined": combined, "checks": checks,
               "pass": all(checks.values())}
    (output / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(checks, indent=2))
    print(f"pass: {results['pass']}")
    if not results["pass"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
