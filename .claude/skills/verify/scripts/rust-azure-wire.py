#!/usr/bin/env python3
"""Drive a configured Responses model through the Rust provider stdio endpoint."""
import argparse
import json
import os
import shutil
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from threading import Thread

ROOT = Path(__file__).resolve().parents[4]


class Peer(BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        rejected = self.headers.get("authorization") == "Bearer fixture-rejected"
        self.server.observed.append({
            "path": self.path,
            "api_key": self.headers.get("api-key") == "fixture-credential",
            "bearer_sent": "authorization" in self.headers,
            "fixture_bearer": self.headers.get("authorization") == "Bearer fixture-credential",
            "fixture_account": self.headers.get("chatgpt-account-id") == "fixture-account",
            "rejected_bearer": rejected,
            "old_account": self.headers.get("chatgpt-account-id") == "fixture-old-account",
            "account_sent": "chatgpt-account-id" in self.headers,
            "version": self.headers.get("version"),
            "body": body,
        })
        if rejected:
            self.send_error(self.server.rejection_status)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        events = [
            {"type": "response.output_item.added", "output_index": 0,
             "item": {"type": "message", "id": "msg_fixture"}},
            {"type": "response.output_text.delta", "output_index": 0, "delta": "hello"},
            {"type": "response.completed", "response": {"status": "completed",
                                                        "usage": {"input_tokens": 3, "output_tokens": 2}}},
        ]
        for event in events:
            self.wfile.write(f"data: {json.dumps(event)}\n\n".encode())

    def log_message(self, *_):
        pass


def build(output):
    (output / "src").mkdir(parents=True)
    project = '[package]\nname = "azure-wire"\nversion = "0.0.0"\nedition = "2021"\n\n[dependencies]\n'
    for crate in ("auth", "inference-serve", "provider", "provider-catalog", "serve"):
        path = json.dumps(str(ROOT / "rust" / crate))
        project += f"oxap-{crate} = {{ path = {path} }}\n"
    (output / "Cargo.toml").write_text(project)
    shutil.copyfile(ROOT / "rust/Cargo.lock", output / "Cargo.lock")
    shutil.copyfile(Path(__file__).with_name("fixtures") / "rust-azure-wire.rs", output / "src/main.rs")
    target = Path(os.environ.get("CARGO_TARGET_DIR", output / "target")).resolve()
    made = subprocess.run(["cargo", "build", "--target-dir", str(target)], cwd=output,
                          capture_output=True, text=True, timeout=600)
    (output / "build.log").write_text(made.stdout + made.stderr)
    print(f"build_exit={made.returncode}", flush=True)
    made.check_returncode()
    return target / "debug/azure-wire"


def frame(kind, ident, payload):
    return json.dumps({"protocol": "oxap", "version": "0.2", "profile": "oxap.model-provider-core",
                       "type": kind, "id": ident, "payload": payload}) + "\n"


def probe_import(binary, output, env, base_url, inference):
    cli_home = output / "cli"
    cli_home.mkdir(parents=True)
    original = json.dumps({"tokens": {"access_token": "fixture.eyJleHAiOjF9.expired",
                                     "refresh_token": "fixture-refresh",
                                     "account_id": "fixture-old-account"}})
    (cli_home / "auth.json").write_text(original)
    imported = subprocess.run(
        [str(binary), base_url, "codex-imported"],
        input=inference, text=True, capture_output=True, timeout=15, cwd=output,
        env=dict(env, HOME=str(output), CODEX_HOME=str(cli_home)),
    )
    return {"exit": imported.returncode, "persisted": (output / ".oxap").exists(),
            "replies": [json.loads(line) for line in imported.stdout.splitlines()]}


def probe(binary, output, codex):
    home = output / "home"
    home.mkdir()
    provider = "openai-codex" if codex else "azure"
    ref = f"{provider}/openai-responses@fixture-deployment"
    path = "/backend-api/codex" if codex else "/openai/v1"
    request = frame("provider.describe.request", "describe", {})
    request += frame("provider.models.list.request", "list", {"provider_id": provider})
    create = {
        "model_ref": ref, "messages": [{"role": "user", "content": "hi"}],
        "tools": [{"name": "fixture_tool", "description": "fixture", "input_schema": {"type": "object"}}],
    }
    if not codex:
        create["max_output_tokens"] = 17
    inference = frame("inference.create.request", "create", create)
    request += inference
    if codex:
        request += frame("inference.create.request", "capped", dict(create, max_output_tokens=17))
        cli_home = home / "codex-cli"
        cli_home.mkdir()
        (cli_home / "version.json").write_text('{"latest_version":"1.2.3"}\n')
    with HTTPServer(("127.0.0.1", 0), Peer) as peer:
        peer.observed = []
        thread = Thread(target=peer.serve_forever)
        thread.start()
        try:
            base_url = f"http://127.0.0.1:{peer.server_port}{path}"
            env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "NODE_ENV": "test"}
            if codex:
                env["CODEX_HOME"] = str(cli_home)
            result = subprocess.run(
                [str(binary), base_url, "codex" if codex else "azure"],
                input=request, text=True, capture_output=True, timeout=15, cwd=home, env=env,
            )
            if codex:
                stored_posts = len(peer.observed)
                blocked = subprocess.run(
                    [str(binary), base_url, "codex-withheld"],
                    input=inference, text=True, capture_output=True, timeout=15, cwd=home, env=env,
                )
                blocked_posts = len(peer.observed) - stored_posts
                grant_request = frame("inference.create.request", "grant-inference",
                                      dict(create, credential_ref=f"grant:{provider}:1"))
                granted = subprocess.run(
                    [str(binary), base_url, "codex-granted"],
                    input=grant_request, text=True, capture_output=True, timeout=15, cwd=home, env=env,
                )
                grant_posts = len(peer.observed) - stored_posts - blocked_posts
                rejected = {}
                for status in (401, 403):
                    peer.rejection_status = status
                    start = len(peer.observed)
                    retried = subprocess.run(
                        [str(binary), base_url, "codex-rejected"],
                        input=inference, text=True, capture_output=True, timeout=15, cwd=home, env=env,
                    )
                    rejected[status] = {
                        "exit": retried.returncode,
                        "replies": [json.loads(line) for line in retried.stdout.splitlines()],
                        "posts": peer.observed[start:],
                    }
                start = len(peer.observed)
                imported = probe_import(binary, output / "imported-home", env, base_url, inference)
                imported["posts"] = len(peer.observed) - start
        finally:
            peer.shutdown()
            thread.join()
        posts = peer.observed
    replies = [json.loads(line) for line in result.stdout.splitlines()]
    results = {"replies": replies, "posts": posts}
    if codex:
        results["withheld"] = [json.loads(line) for line in blocked.stdout.splitlines()]
        results["granted"] = [json.loads(line) for line in granted.stdout.splitlines()]
        results["rejected"] = rejected
        results["imported"] = imported
    (output / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    (output / "stderr.log").write_text(result.stderr)
    described = replies[0].get("payload", {}).get("providers", [])
    listed = replies[1].get("payload", {}).get("models", [])
    last = next(reply for reply in replies if reply["type"] in {"inference.completed", "inference.failed"})
    sent = posts[0] if posts else {}
    body = sent.get("body", {})
    checks = {
        "described": len(described) == 1 and described[0].get("wire") == "openai-responses"
        and "wire_id" not in described[0],
        "listed": [entry["model_ref"] for entry in listed] == [ref],
        "request": sent.get("path") == f"{path}/responses"
        and (sent["fixture_bearer"] and sent["fixture_account"] and not sent["api_key"]
             if codex else sent["api_key"] and not sent["bearer_sent"]),
        "body": body.get("model") == "fixture-deployment" and (
            "max_output_tokens" not in body and body.get("store") is False
            and body.get("instructions") == "You are a helpful coding assistant."
            if codex else body.get("max_output_tokens") == 17 and body.get("tools", [{}])[0].get("strict") is True
        ),
        "terminal": last["type"] == "inference.completed" and "hello" in json.dumps(last["payload"]),
    }
    if codex:
        failure = results["withheld"][-1]
        cap = next(reply["payload"] for reply in replies if reply.get("in_reply_to") == "capped")
        checks["output_cap_refused"] = (cap.get("accepted") is False
                                        and cap["error"]["code"] == "unsupported_feature")
        checks["client_version"] = sent.get("version") == "1.2.3"
        checks["untrusted_origin"] = (blocked.returncode == 0 and blocked_posts == 0
                                      and failure["type"] == "inference.failed"
                                      and failure["payload"]["error"]["code"] == "credential_missing")
        grant_terminal = results["granted"][-1]
        checks["public_grant_reference"] = (granted.returncode == 0 and stored_posts == 1 and grant_posts == 1
                                             and posts[1]["fixture_bearer"]
                                             and not posts[1]["account_sent"]
                                             and posts[1]["version"] == "1.2.3"
                                             and grant_terminal["type"] == "inference.completed")
        for status, retry in rejected.items():
            attempts = retry["posts"]
            checks[f"renew_after_{status}"] = (
                retry["exit"] == 0 and len(attempts) == 2
                and attempts[0]["rejected_bearer"] and attempts[0]["old_account"]
                and attempts[1]["fixture_bearer"] and attempts[1]["fixture_account"]
                and retry["replies"][-1]["type"] == "inference.completed"
            )
        imported_terminal = imported["replies"][-1]
        checks["expired_import_stays_read_only"] = (
            imported["exit"] == 0 and not imported["persisted"] and imported["posts"] == 0
            and imported_terminal["type"] == "inference.failed"
            and imported_terminal["payload"]["error"]["code"] == "credential_expired"
        )
    else:
        checks["request"] = checks["request"] and len(posts) == 1
    print(f"endpoint_exit={result.returncode} posts={len(posts)} terminal={last['type']} {checks}")
    print(f"passed={sum(checks.values())}/{len(checks)}")
    return int(result.returncode != 0 or not all(checks.values()))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--codex", action="store_true")
    args = parser.parse_args()
    if args.codex and sys.platform != "linux":
        parser.error("the Codex renewal fixture requires the Linux file store")
    output = args.output_dir.resolve()
    output.mkdir()
    return probe(build(output / "consumer"), output, args.codex)


if __name__ == "__main__":
    raise SystemExit(main())
