#!/usr/bin/env python3
"""Run the four public SDKs against a runtime that still answers on the retired 0.1 wire."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[4]
EXPECTED = "open-agent-protocol 0.1, not oxap 0.2"

RUNTIME = r'''
import json, sys
mode = sys.argv[1]
retired, current = ("open-agent-protocol", "0.1"), ("oxap", "0.2")
for line in sys.stdin:
    request = json.loads(line)
    kind = request["type"]
    handshake = kind in ("protocol.initialize.request", "capabilities.request")
    protocol, version = retired if mode == "handshake" or not handshake else current
    profile = protocol + "." + request["profile"].split(".", 1)[1]
    payload = {"models": []}
    if kind == "protocol.initialize.request":
        payload = {"protocol_version": version, "profile": protocol + ".agent-control-core",
                   "endpoint": {"id": "retired-runtime"}}
    elif kind == "capabilities.request":
        payload = {"capability_revision": "rev", "endpoint": {"id": "retired-runtime"}, "features": {}}
    frame = {"protocol": protocol, "version": version, "profile": profile,
             "type": kind.removesuffix(".request") + ".response", "id": "host-" + request["id"],
             "in_reply_to": request["id"], "capability_revision": "rev", "payload": payload}
    print(json.dumps(frame), flush=True)
'''

GO = r'''package main

import (
	"context"
	"fmt"
	"os"

	"github.com/lsm/oxap/go/sdk"
)

func main() {
	ctx := context.Background()
	client, err := sdk.New(ctx, &sdk.Options{BinaryPath: os.Args[1], Args: os.Args[2:]})
	if err != nil {
		fmt.Println("refused:", err)
		return
	}
	defer client.Close()
	if _, err := client.Models.List(ctx, sdk.ListModelsRequest{}); err != nil {
		fmt.Println("refused:", err)
		return
	}
	fmt.Println("accepted")
}
'''

TS = r'''
const { createOxapClient } = await import(process.argv[2]);
let client;
try {
  client = await createOxapClient({ command: process.argv[3], args: process.argv.slice(4) });
  await client.models.list();
  console.log("accepted");
} catch (error) {
  console.log("refused:", error.code, error.message);
} finally {
  await client?.close();
}
'''

PYTHON = r'''
import asyncio, sys
from oxap_sdk import connect

async def main():
    try:
        async with connect(command=sys.argv[1], args=sys.argv[2:]) as client:
            await client.models.list()
            print("accepted")
    except Exception as exc:
        print("refused:", getattr(exc, "code", None), exc)

asyncio.run(main())
'''

RUST_TOML = '''[package]
name = "retired-wire-consumer"
version = "0.0.0"
edition = "2021"
publish = false

[workspace]

[dependencies]
oxap-sdk = { path = "%s" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
'''

RUST = r'''
use oxap_sdk::{ClientBuilder, ListModelsRequest};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let client = match ClientBuilder::new().command(&args[0]).args(args[1..].to_vec()).connect().await {
        Ok(client) => client,
        Err(err) => return println!("refused: {err}"),
    };
    match client.models().list(ListModelsRequest::default()).await {
        Ok(_) => println!("accepted"),
        Err(err) => println!("refused: {err}"),
    }
    client.close().await;
}
'''


def run(command, output, label, cwd=ROOT, env=None):
    result = subprocess.run(command, cwd=cwd, capture_output=True, text=True, timeout=600, env=env)
    (output / f"{label}.out").write_text(result.stdout)
    (output / f"{label}.err").write_text(result.stderr)
    if result.returncode != 0:
        sys.exit(f"{label} exited {result.returncode}: {result.stderr[-2000:]}")
    return result.stdout.strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--python-sdk", default=shutil.which("python3.11") or sys.executable)
    output = Path(parser.parse_args().output_dir).resolve()
    args = parser.parse_args()
    output.mkdir(parents=True, exist_ok=False)
    runtime = output / "runtime.py"
    runtime.write_text(RUNTIME)
    (output / "go").mkdir()
    (output / "go/main.go").write_text(GO)
    run(["go", "build", "-o", str(output / "go/consumer"), str(output / "go/main.go")], output, "go-build")
    run(["npm", "run", "build:sdk"], output, "ts-build")
    (output / "consumer.mjs").write_text(TS)
    (output / "consumer.py").write_text(PYTHON)
    consumers = {
        "go": [str(output / "go/consumer")],
        "typescript": ["node", str(output / "consumer.mjs"), str(ROOT / "dist/src/oxap_client.js")],
        "python": [args.python_sdk, str(output / "consumer.py")],
    }
    if shutil.which("cargo"):
        from rust_workspace import TARGET, pin
        crate = output / "rust"
        (crate / "src").mkdir(parents=True)
        (crate / "Cargo.toml").write_text(RUST_TOML % (ROOT / "rust/sdk"))
        (crate / "src/main.rs").write_text(RUST)
        pin(crate)
        run(["cargo", "build", "--quiet", "--manifest-path", str(crate / "Cargo.toml"),
             "--target-dir", str(TARGET)], output, "rust-build")
        consumers["rust"] = [str(TARGET / "debug/retired-wire-consumer")]
    else:
        print("SKIP rust: cargo is not on PATH", flush=True)
    env = {**os.environ, "PYTHONPATH": str(ROOT / "sdk/python/src")}
    failures = 0
    for name, consumer in consumers.items():
        for mode in ("handshake", "reply"):
            seen = run(consumer + [sys.executable, str(runtime), mode], output, f"{name}-{mode}", env=env)
            passed = seen.startswith("refused:") and EXPECTED in seen
            failures += not passed
            print(f"{'PASS' if passed else 'FAIL'} {name} {mode}: {seen}", flush=True)
    print(f"failures: {failures}", flush=True)
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
