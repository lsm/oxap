#!/usr/bin/env python3
"""Drive the Rust OAuth callback listener with curl as the browser."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import subprocess
from rust_workspace import TARGET, pin

ROOT = Path(__file__).resolve().parents[4]

MANIFEST = '''[package]
name = "oauth-callback"
version = "0.0.0"
edition = "2021"
publish = false

[dependencies]
oxap-auth = { path = "%s" }

[workspace]
'''

CONSUMER = r'''use std::io::Write;
use std::time::Duration;

use oxap_auth::{CallbackError, CallbackListener, Pkce};

fn main() {
    let wait = Duration::from_millis(std::env::args().nth(1).unwrap().parse().unwrap());
    let pkce = Pkce::generate().unwrap();
    let listener = CallbackListener::open().unwrap();
    println!("{} {} {}", listener.redirect_uri(), pkce.verifier, pkce.challenge);
    std::io::stdout().flush().unwrap();
    match listener.wait_for_code("verify-state", &|| false, wait) {
        Ok(code) => println!("code {code}"),
        Err(CallbackError::TimedOut) => println!("timed-out"),
        Err(error) => println!("error {error}"),
    }
}
'''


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
    return TARGET / "debug/oauth-callback"


def browse(url, output, label):
    body = output / f"{label}.html"
    result = subprocess.run(["curl", "-s", "-o", str(body), "-w", "%{http_code}", url],
                            capture_output=True, text=True, timeout=30)
    print(f"{label}: curl exit {result.returncode} status {result.stdout}")
    return {"status": result.stdout, "body": body.read_text() if body.exists() else ""}


def session(binary, wait_ms, targets, output):
    child = subprocess.Popen([str(binary), str(wait_ms)], stdout=subprocess.PIPE, text=True)
    try:
        redirect, verifier, challenge = child.stdout.readline().split()
        base = redirect.rsplit("/", 1)[0]
        answers = {label: browse(base + target, output, label) for label, target in targets}
        outcome = child.stdout.readline().strip()
        child.wait(timeout=30)
    finally:
        if child.poll() is None:
            child.kill()
            child.wait()
    print(f"outcome: {outcome!r} exit {child.returncode}")
    return redirect, verifier, challenge, answers, outcome


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    output = args.output_dir.resolve()
    output.mkdir(parents=True)
    binary = build(output)

    redirect, verifier, challenge, answers, outcome = session(binary, 30_000, [
        ("forged", "/callback?code=forged&state=other"),
        ("elsewhere", "/favicon.ico"),
        ("genuine", "/callback?state=verify-state&code=abc%2F123"),
    ], output)
    expected_challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
    _, _, _, _, idle = session(binary, 300, [], output)

    results = {
        "redirect_uri": redirect,
        "verifier_length": len(verifier),
        "challenge_matches_s256": challenge == expected_challenge,
        "statuses": {label: answer["status"] for label, answer in answers.items()},
        "genuine_page_says_signed_in": "Signed in." in answers["genuine"]["body"],
        "outcome": outcome,
        "idle_outcome": idle,
    }
    results["pass"] = (
        redirect.startswith("http://localhost:") and redirect.endswith("/callback")
        and results["verifier_length"] == 43
        and results["challenge_matches_s256"]
        and results["statuses"] == {"forged": "400", "elsewhere": "404", "genuine": "200"}
        and results["genuine_page_says_signed_in"]
        and outcome == "code abc/123"
        and idle == "timed-out"
    )
    (output / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(results, indent=2))
    if not results["pass"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
