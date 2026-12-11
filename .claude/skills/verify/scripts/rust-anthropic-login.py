#!/usr/bin/env python3
"""Drive the Rust Anthropic login with curl as the browser and a fake token endpoint."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import subprocess
from urllib.parse import parse_qs, unquote, urlsplit
from rust_workspace import TARGET, pin

ROOT = Path(__file__).resolve().parents[4]

MANIFEST = '''[package]
name = "anthropic-login"
version = "0.0.0"
edition = "2021"
publish = false

[dependencies]
oxap-auth = { path = "%s" }

[workspace]
'''

CONSUMER = r'''use std::io::{self, BufRead, Write};
use std::time::Duration;

use oxap_auth::{anthropic, TokenTransport};

struct Fake(u16, String);

impl TokenTransport for Fake {
    fn post(&self, url: &str, _content_type: &str, body: &str) -> io::Result<(u16, String)> {
        println!("post {url} {body}");
        Ok((self.0, self.1.clone()))
    }
}

fn show(url: &str) {
    println!("authorize {url}");
    io::stdout().flush().unwrap();
}

fn main() {
    let mode = std::env::args().nth(1).unwrap();
    let status = if mode == "refresh" { 400 } else { 200 };
    let fake = Fake(status, std::env::args().nth(2).unwrap());
    let outcome = match mode.as_str() {
        "loopback" => anthropic::login_loopback(&fake, show, &|| false, Duration::from_secs(30)),
        "pasted" => anthropic::login_pasted(&fake, |url| {
            show(url);
            let mut line = String::new();
            io::stdin().lock().read_line(&mut line).unwrap();
            line
        }),
        _ => anthropic::refresh(&fake, "verify-refresh"),
    };
    match outcome {
        Ok(tokens) => println!("tokens {} {} {}", tokens.access, tokens.refresh, tokens.expires),
        Err(error) => println!("error {error}"),
    }
}
'''

GRANT = '{"access_token":"sk-ant-oat01-verify","refresh_token":"r-verify","expires_in":3600}'
REFUSAL = '{"error":"invalid_grant","error_description":"secret detail"}'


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
    return TARGET / "debug/anthropic-login"


def run(binary, mode, reply, answer):
    child = subprocess.Popen([str(binary), mode, reply], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    try:
        url = None
        if mode != "refresh":
            url = child.stdout.readline().split(" ", 1)[1].strip()
            answer(url, child)
        rest = child.stdout.read().splitlines()
        child.wait(timeout=30)
    finally:
        if child.poll() is None:
            child.kill()
            child.wait()
    print(f"{mode}: exit {child.returncode} lines {len(rest)}")
    post = next((line.split(" ", 2) for line in rest if line.startswith("post ")), None)
    return {
        "authorize": url,
        "token_url": post[1] if post else None,
        "body": json.loads(post[2]) if post else None,
        "outcome": rest[-1] if rest else "",
    }


def browse(url, child):
    query = parse_qs(urlsplit(url).query)
    callback = f"{query['redirect_uri'][0]}?code=verify-code&state={query['state'][0]}"
    result = subprocess.run(["curl", "-s", "-w", "\n%{http_code}", callback], capture_output=True, text=True, timeout=30)
    print(f"browser: curl exit {result.returncode} status {result.stdout.splitlines()[-1]}")


def paste(url, child):
    child.stdin.write("https://console.anthropic.com/oauth/code/callback#code=pasted-code&state=pasted-state\n")
    child.stdin.flush()


def s256(verifier):
    return base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    output = args.output_dir.resolve()
    output.mkdir(parents=True)
    binary = build(output)

    loopback = run(binary, "loopback", GRANT, browse)
    pasted = run(binary, "pasted", GRANT, paste)
    refused = run(binary, "refresh", REFUSAL, None)

    token_url = "https://console.anthropic.com/v1/oauth/token"
    lq = parse_qs(urlsplit(loopback["authorize"]).query)
    pq = parse_qs(urlsplit(pasted["authorize"]).query)
    checks = {
        "loopback_redirect_is_localhost_callback": lq["redirect_uri"][0].startswith("http://localhost:")
        and lq["redirect_uri"][0].endswith("/callback"),
        "loopback_exchange_repeats_redirect_and_state": loopback["body"] == {
            "grant_type": "authorization_code",
            "client_id": lq["client_id"][0],
            "code": "verify-code",
            "state": lq["state"][0],
            "redirect_uri": lq["redirect_uri"][0],
            "code_verifier": loopback["body"]["code_verifier"],
        },
        "loopback_verifier_matches_challenge": s256(loopback["body"]["code_verifier"]) == lq["code_challenge"][0],
        "loopback_tokens": loopback["outcome"].startswith("tokens sk-ant-oat01-verify r-verify "),
        "pasted_redirect_is_console": pq["redirect_uri"][0] == "https://console.anthropic.com/oauth/code/callback",
        "pasted_exchange_uses_pasted_code_and_state": pasted["body"]["code"] == "pasted-code"
        and pasted["body"]["state"] == "pasted-state"
        and s256(pasted["body"]["code_verifier"]) == pq["code_challenge"][0],
        "every_exchange_posts_to_token_url": {loopback["token_url"], pasted["token_url"], refused["token_url"]} == {token_url},
        "refresh_sends_refresh_grant": refused["body"] == {
            "grant_type": "refresh_token", "client_id": lq["client_id"][0], "refresh_token": "verify-refresh"},
        "refusal_names_code_only": refused["outcome"] == "error the token endpoint refused the grant: invalid_grant",
    }
    results = {"loopback": loopback, "pasted": pasted, "refused": refused, "checks": checks,
               "pass": all(checks.values())}
    (output / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(checks, indent=2))
    print(f"pass: {results['pass']}")
    if not results["pass"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
