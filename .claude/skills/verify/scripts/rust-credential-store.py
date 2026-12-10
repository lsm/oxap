#!/usr/bin/env python3
"""Check that oxap reads the credential file the Rust store writes."""
import argparse
import json
from pathlib import Path
import platform
import subprocess
import uuid
from rust_workspace import TARGET, pin

ROOT = Path(__file__).resolve().parents[4]

WRITER_MANIFEST = '''[package]
name = "credential-writer"
version = "0.0.0"
edition = "2021"
publish = false

[dependencies]
oxap-auth = { path = "%s" }

[workspace]
'''

WRITER = r'''use oxap_auth::{auth_file, AuthStore, Interaction, Keychain, KeychainError, ProviderAuth};

struct Unreachable;

impl Keychain for Unreachable {
    fn read(&self, _: &str, _: &str) -> Result<Option<String>, KeychainError> {
        Err(KeychainError::Unavailable)
    }
    fn write(&self, _: &str, _: &str, _: &str, _: Interaction) -> Result<(), KeychainError> {
        Err(KeychainError::Unavailable)
    }
    fn delete(&self, _: &str, _: &str, _: Interaction) -> Result<(), KeychainError> {
        Err(KeychainError::Unavailable)
    }
}

fn main() {
    let home = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let mut store = AuthStore::default();
    store.providers.insert("anthropic".into(), ProviderAuth::OAuth {
        refresh: "synthetic-refresh".into(),
        access: "synthetic-access".into(),
        expires: 1,
        provider_data: None,
    });
    store.providers.insert("openai".into(), ProviderAuth::ApiKey {
        key: "synthetic-key".into(),
        region: None,
    });
    if let Some(service) = std::env::args().nth(2) {
        let keychain = oxap_auth::SystemKeychain;
        let mut first = store.clone();
        let openai = first.providers.remove("openai").unwrap();
        keychain.write(&service, oxap_auth::KEYCHAIN_ACCOUNT, &first.to_json(), Interaction::Refused).unwrap();
        AuthStore::save_provider(&home, &keychain, &service, "openai", openai).unwrap();
        let loaded = AuthStore::load_default(&home, &keychain, &service).unwrap();
        println!("{}", loaded == store && !auth_file(&home).exists());
        return;
    }
    let path = auth_file(&home);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, store.to_json()).unwrap();
    let fallback = AuthStore::load_default(&home, &Unreachable, "unused").unwrap();
    println!("{}", AuthStore::load_file(&home).unwrap() == store && fallback == store);
}
'''

LISTER = r'''package main

import (
    "context"
    "fmt"
    "os"
    "time"

    "github.com/lsm/oxap/go/sdk"
)

func main() {
    client, err := sdk.New(context.Background(), &sdk.Options{BinaryPath: os.Args[1], Env: os.Environ(),
        HandshakeTimeout: 15 * time.Second, RequestTimeout: 30 * time.Second})
    if err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(2) }
    defer client.Close()
    providers, err := client.Auth.ListProviders(context.Background())
    if err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(3) }
    for _, p := range providers { fmt.Printf("%s %s\n", p.ID, p.Status) }
}
'''


def run(command, output, label, env=None, cwd=ROOT):
    result = subprocess.run(command, cwd=cwd, env=env, capture_output=True, text=True, timeout=600)
    (output / f"{label}.out").write_text(result.stdout)
    (output / f"{label}.err").write_text(result.stderr)
    print(f"{label}: exit {result.returncode}")
    if result.returncode != 0:
        raise SystemExit(f"{label} failed; see {output}")
    return result.stdout


def statuses(lister, oxap, home, service, output, label):
    env = {
        "PATH": "/usr/bin:/bin",
        "HOME": str(home),
        "USERPROFILE": str(home),
        "XDG_CONFIG_HOME": str(home),
        "CODEX_HOME": str(home / ".codex"),
        "OXAP_KEYCHAIN_SERVICE": service,
    }
    text = run([str(lister), str(oxap)], output, label, env=env)
    return dict(line.split(" ", 1) for line in text.splitlines())


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--oxap", type=Path, default=ROOT / "zig/zig-out/bin/oxap")
    parser.add_argument("--keychain", action="store_true")
    args = parser.parse_args()
    output = args.output_dir.resolve()
    output.mkdir(parents=True)
    service = f"oxap-credential-store-{uuid.uuid4()}"
    try:
        writer = output / "writer"
        (writer / "src").mkdir(parents=True)
        (writer / "Cargo.toml").write_text(WRITER_MANIFEST % (ROOT / "rust/auth"))
        (writer / "src/main.rs").write_text(WRITER)
        pin(writer)
        run(["cargo", "build", "--quiet", "--target-dir", str(TARGET)], output, "writer-build", cwd=writer)
        lister_source = output / "lister.go"
        lister_source.write_text(LISTER)
        lister = output / "lister"
        run(["go", "build", "-o", str(lister), str(lister_source)], output, "lister-build")

        empty_home = output / "empty-home"
        written_home = output / "written-home"
        empty_home.mkdir()
        written_home.mkdir()
        round_trip = run([str(TARGET / "debug/credential-writer"), str(written_home)],
                         output, "writer").strip()
        before = statuses(lister, args.oxap, empty_home, service, output, "empty")
        after = statuses(lister, args.oxap, written_home, service, output, "written")
        if args.keychain:
            keychain_home = output / "keychain-home"
            keychain_home.mkdir()
            keychain_round_trip = run([str(TARGET / "debug/credential-writer"),
                                       str(keychain_home), service], output, "keychain-writer").strip()
            keychain = statuses(lister, args.oxap, keychain_home, service, output, "keychain")
    finally:
        if platform.system() == "Darwin":
            while subprocess.run(["security", "delete-generic-password", "-s", service],
                                 capture_output=True).returncode == 0:
                pass

    expected = dict(before, anthropic="expired", openai="authenticated")
    result = {
        "rust_round_trip": round_trip,
        "empty_home": before,
        "written_home": after,
        "pass": round_trip == "true"
        and before.get("anthropic") == "login_required"
        and before.get("openai") == "login_required"
        and after == expected,
    }
    if args.keychain:
        result["keychain_round_trip"] = keychain_round_trip
        result["keychain_home"] = keychain
        result["pass"] = result["pass"] and keychain_round_trip == "true" and keychain == before
    (output / "results.json").write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps(result, indent=2))
    raise SystemExit(0 if result["pass"] else 1)


if __name__ == "__main__":
    main()
