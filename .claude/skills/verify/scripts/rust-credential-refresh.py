#!/usr/bin/env python3
"""Refresh a stored Codex login from several threads at once against a fake token server."""
import argparse
import json
from pathlib import Path
import subprocess
from rust_workspace import TARGET, pin

ROOT = Path(__file__).resolve().parents[4]

MANIFEST = '''[package]
name = "credential-refresh"
version = "0.0.0"
edition = "2021"
publish = false

[dependencies]
oxap-auth = { path = "%s" }
tempfile = "3"

[workspace]
'''

CONSUMER = r'''use std::collections::BTreeMap;
use std::io;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use oxap_auth::{codex, AuthStore, Interaction, Keychain, KeychainError, RefreshLock, TokenTransport, KEYCHAIN_ACCOUNT};

struct Memory(Mutex<BTreeMap<String, String>>);

impl Keychain for Memory {
    fn read(&self, _: &str, account: &str) -> Result<Option<String>, KeychainError> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn write(&self, _: &str, account: &str, data: &str, _: Interaction) -> Result<(), KeychainError> {
        println!("write {account}");
        self.0.lock().unwrap().insert(account.into(), data.into());
        Ok(())
    }
    fn delete(&self, _: &str, _: &str, _: Interaction) -> Result<(), KeychainError> {
        Ok(())
    }
}

struct Server(String);

impl TokenTransport for Server {
    fn post(&self, url: &str, _: &str, body: &str) -> io::Result<(u16, String)> {
        println!("post {url} {body}");
        thread::sleep(Duration::from_millis(300));
        let status = if self.0.contains("invalid_grant") { 400 } else { 200 };
        Ok((status, self.0.clone()))
    }
}

fn main() {
    let reply = std::env::args().nth(1).unwrap();
    let home = tempfile::tempdir().unwrap();
    let start = r#"{"openai":{"api_key":"synthetic-openai"},"openai-codex":{"refresh":"old-refresh","access":"old-access","expires":0,"provider_data":"{\"accountId\":\"acct\"}"}}"#;
    let keychain = Memory(Mutex::new(BTreeMap::from([(KEYCHAIN_ACCOUNT.to_owned(), start.to_owned())])));
    let server = Server(reply);
    let lock = RefreshLock::default();
    thread::scope(|scope| {
        let workers: Vec<_> = (0..6)
            .map(|_| {
                scope.spawn(|| {
                    lock.refresh_stored(home.path(), &keychain, "throwaway", "openai-codex", |token, data| {
                        codex::refresh(&server, token, data)
                    })
                })
            })
            .collect();
        for worker in workers {
            match worker.join().unwrap() {
                Ok(oxap_auth::ProviderAuth::OAuth { access, .. }) => println!("result {access}"),
                Ok(_) => println!("result of the wrong kind"),
                Err(error) => println!("error {error}"),
            }
        }
    });
    let stored = AuthStore::parse(&keychain.0.lock().unwrap()[KEYCHAIN_ACCOUNT]).unwrap();
    println!("stored {}", stored.to_json());
    println!("file {}", home.path().join(".oxap").exists());
}
'''

GRANTED = '{"access_token":"new-access","refresh_token":"new-refresh","expires_in":3600}'
REFUSED = '{"error":"invalid_grant"}'
KEYCHAIN = "auth.shared.json"
BODY = '{"client_id":"app_EMoamEEZ73f0CkXaXp7hrann","grant_type":"refresh_token","refresh_token":"old-refresh"}'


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
    return TARGET / "debug/credential-refresh"


def run(binary, reply):
    result = subprocess.run([str(binary), reply], capture_output=True, text=True, timeout=60)
    lines = result.stdout.splitlines()
    print(f"run: exit {result.returncode} lines {len(lines)}")
    return lines


def stored(lines):
    found = [line[len("stored "):] for line in lines if line.startswith("stored ")]
    return json.loads(found[0]) if found else None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    output = args.output_dir.resolve()
    output.mkdir(parents=True)
    binary = build(output)

    granted = run(binary, GRANTED)
    refused = run(binary, REFUSED)
    renewed = stored(granted) or {}
    kept = stored(refused) or {}
    checks = {
        "granted_asks_the_server_once": [l for l in granted if l.startswith("post ")]
        == [f"post https://auth.openai.com/oauth/token {BODY}"],
        "granted_writes_back_once": granted.count(f"write {KEYCHAIN}") == 1,
        "every_caller_gets_the_renewed_login": granted.count("result new-access") == 6,
        "renewed_login_is_stored_with_its_data": renewed.get("openai-codex", {}).get("access") == "new-access"
        and renewed["openai-codex"].get("refresh") == "new-refresh"
        and renewed["openai-codex"].get("provider_data") == '{"accountId":"acct"}',
        "other_provider_is_untouched": renewed.get("openai") == {"api_key": "synthetic-openai"},
        "refused_asks_the_server_once": len([l for l in refused if l.startswith("post ")]) == 1,
        "every_caller_sees_the_refusal": len([l for l in refused if l.startswith("error ")]) == 6,
        "refused_writes_nothing": not any(l.startswith("write ") for l in refused)
        and kept.get("openai-codex", {}).get("access") == "old-access",
        "no_file_is_written": "file false" in granted and "file false" in refused,
    }
    results = {"granted": granted, "refused": refused, "checks": checks, "pass": all(checks.values())}
    (output / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(checks, indent=2))
    print(f"pass: {results['pass']}")
    if not results["pass"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
