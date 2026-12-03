#!/usr/bin/env python3
"""Send provider stdio requests through Rust to a loopback chat endpoint."""

import argparse
import json
import os
import shutil
import subprocess
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
COPILOT_HEADERS = {
    "user-agent": "GitHubCopilotChat/0.35.0",
    "editor-version": "vscode/1.107.0",
    "editor-plugin-version": "copilot-chat/0.35.0",
    "copilot-integration-id": "vscode-chat",
    "x-github-api-version": "2026-08-01",
    "openai-intent": "conversation-edits",
}


class Peer(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        headers = {key.lower(): value for key, value in self.headers.items()}
        authorization = headers.pop("authorization", None)
        credential = {
            "Bearer fixture-credential": "original",
            "Bearer fixture-renewed": "renewed",
        }.get(authorization, "unknown")
        self.server.requests.append({
            "path": self.path,
            "headers": headers,
            "credential": credential,
            "body": json.loads(body),
        })
        if self.server.statuses:
            status = self.server.statuses.pop(0)
            if status != 200:
                self.send_error(status)
                return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        self.wfile.write(
            b'data: {"choices":[{"index":0,"delta":{"content":"hello"}}]}\n\n'
            b'data: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\n'
            b'data: [DONE]\n\n'
        )

    def log_message(self, *_):
        pass


def build(output):
    project = output / "consumer"
    (project / "src").mkdir(parents=True)
    manifest = '[package]\nname = "copilot-wire"\nversion = "0.0.0"\nedition = "2021"\n\n[dependencies]\n'
    for crate in ("auth", "inference-serve", "provider", "provider-catalog", "serve"):
        path = json.dumps(str(ROOT / "rust" / crate))
        manifest += f"oxap-{crate} = {{ path = {path} }}\n"
    (project / "Cargo.toml").write_text(manifest)
    shutil.copyfile(ROOT / "rust/Cargo.lock", project / "Cargo.lock")
    shutil.copyfile(Path(__file__).parent / "fixtures/rust-copilot-wire.rs", project / "src/main.rs")
    target = Path(os.environ.get("CARGO_TARGET_DIR", project / "target")).resolve()
    build = subprocess.run(["cargo", "build", "--target-dir", str(target)],
                           cwd=project, capture_output=True, text=True, timeout=600)
    (output / "build.log").write_text(build.stdout + build.stderr)
    print(f"build_exit={build.returncode}", flush=True)
    build.check_returncode()
    return target / "debug/copilot-wire"


def request(provider, role):
    return json.dumps({
        "protocol": "oxap", "version": "0.2", "profile": "oxap.model-provider-core",
        "type": "inference.create.request", "id": "create",
        "payload": {
            "model_ref": f"{provider}/openai-chat-completions@fixture-model",
            "messages": [{"role": role, "content": "hi"}],
        },
    }) + "\n"


def probe(binary, peer, home, provider, role):
    before = len(peer.requests)
    result = subprocess.run(
        [str(binary), f"http://127.0.0.1:{peer.server_port}"], input=request(provider, role),
        text=True, capture_output=True, timeout=15, cwd=home,
        env={"PATH": "/usr/bin:/bin", "HOME": str(home), "NODE_ENV": "test"},
    )
    replies = [json.loads(line) for line in result.stdout.splitlines()]
    requests = peer.requests[before:]
    last = replies[-1] if replies else {}
    completed = last.get("type") == "inference.completed" and "hello" in json.dumps(last)
    copilot = provider == "github-copilot"
    expected = {**COPILOT_HEADERS, "x-initiator": "agent" if role == "assistant" else "user"}
    headers = requests[0]["headers"] if len(requests) == 1 else {}
    path = "/chat/completions" if copilot else "/v1/chat/completions"
    passed = (
        result.returncode == 0 and completed and len(requests) == 1 and requests[0]["path"] == path
        and requests[0]["credential"] == "original"
        and "copilot-vision-request" not in headers
        and all(headers.get(key) == (value if copilot else None) for key, value in expected.items())
    )
    print(f"{provider} {role}: exit={result.returncode} requests={len(requests)} "
          f"replies={len(replies)} terminal={last.get('type')} pass={passed}")
    return {"provider": provider, "role": role, "pass": passed, "exit": result.returncode,
            "requests": requests, "replies": replies, "stderr": result.stderr}


def probe_renewal(binary, peer, home, mode, statuses, credentials, code, exchanges, persisted):
    home.mkdir()
    before = len(peer.requests)
    peer.statuses = list(statuses)
    result = subprocess.run(
        [str(binary), f"http://127.0.0.1:{peer.server_port}", mode],
        input=request("github-copilot", "user"),
        text=True, capture_output=True, timeout=15, cwd=home,
        env={"PATH": "/usr/bin:/bin", "HOME": str(home), "NODE_ENV": "test"},
    )
    replies = [json.loads(line) for line in result.stdout.splitlines()]
    requests = peer.requests[before:]
    last = replies[-1] if replies else {}
    terminal = "inference.failed" if code else "inference.completed"
    observed_code = last.get("payload", {}).get("error", {}).get("code")
    persisted_text = str(persisted).lower()
    passed = (
        result.returncode == 0 and last.get("type") == terminal and observed_code == code
        and [request["credential"] for request in requests] == list(credentials)
        and result.stderr.strip() == f"exchanges={exchanges} persisted_renewal={persisted_text}"
    )
    print(f"{mode}: exit={result.returncode} requests={len(requests)} "
          f"terminal={last.get('type')} code={observed_code} {result.stderr.strip()} pass={passed}")
    return {"mode": mode, "pass": passed, "exit": result.returncode,
            "requests": requests, "replies": replies, "stderr": result.stderr}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--renewal", action="store_true")
    args = parser.parse_args()
    if args.renewal and os.uname().sysname != "Linux":
        parser.error("run the renewal journey on Linux with an isolated file store")
    output = args.output_dir.resolve()
    binary = build(output)
    home = output / "home"
    home.mkdir()
    with HTTPServer(("127.0.0.1", 0), Peer) as peer:
        peer.requests = []
        peer.statuses = []
        thread = threading.Thread(target=peer.serve_forever)
        thread.start()
        try:
            if args.renewal:
                cases = (
                    ("fresh", (200,), ("original",), None, 0, False),
                    ("expired", (200,), ("renewed",), None, 1, True),
                    ("refused", (401, 200), ("original", "renewed"), None, 1, True),
                    ("refused-twice", (403, 401), ("original", "renewed"), "credential_rejected", 1, True),
                    ("expired-failure", (), (), "credential_expired", 1, False),
                    ("refused-failure", (401,), ("original",), "credential_rejected", 1, False),
                )
                results = [probe_renewal(binary, peer, home / case[0], *case) for case in cases]
            else:
                results = [probe(binary, peer, home, provider, role) for provider, role in (
                    ("github-copilot", "user"), ("github-copilot", "assistant"), ("deepseek", "user"),
                )]
        finally:
            peer.shutdown()
            thread.join()
    (output / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    passed = sum(case["pass"] for case in results)
    print(f"passed={passed}/{len(results)}")
    return 0 if passed == len(results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
