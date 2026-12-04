#!/usr/bin/env python3
"""Exercise stored Copilot model discovery and inference through the Rust hub."""

import argparse
import json
import subprocess
import threading
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory

PROVIDER = "github-copilot"
MODEL = "gpt-5"
PUBLIC = "https://api.individual.githubcopilot.com"


class Peer(BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        key = self.headers.get("Authorization", "").removeprefix("Bearer ")
        self.server.requests.append([self.path, key if key in ("original", "replacement") else "other"])
        self.server.respond(self)

    def log_message(self, *_):
        pass


@contextmanager
def peer():
    with HTTPServer(("127.0.0.1", 0), Peer) as server:
        server.url = f"http://127.0.0.1:{server.server_port}"
        server.requests = []
        server.respond = lambda request: request.send_error(500)
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join()


def success(request):
    request.send_response(200)
    request.send_header("Content-Type", "text/event-stream")
    request.end_headers()
    request.wfile.write(b'data: {"choices":[{"index":0,"delta":{"content":"hello"}}]}\n\n'
                        b'data: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\n'
                        b'data: [DONE]\n\n')


def saved(home, data, key="original"):
    path = home / ".oxap" / "auth.json"
    path.parent.mkdir(exist_ok=True)
    temp = path.with_suffix(".next")
    temp.write_text(json.dumps({PROVIDER: {"type": "oauth", "access": key,
                                          "refresh": "fixture-refresh", "expires": 4102444800000,
                                          "provider_data": json.dumps(data)}}))
    temp.chmod(0o600)
    temp.replace(path)


def envelope(kind, payload):
    return json.dumps({"protocol": "oxap", "version": "0.2", "profile": "oxap.model-provider-core",
                       "type": kind + ".request", "id": kind, "payload": payload}) + "\n"


def run(binary, label, data, origin, other, endpoint=None, ids=(), inference=None):
    with TemporaryDirectory() as tmp:
        home = Path(tmp)
        if data is not None:
            saved(home, data)
        origin.respond = success
        if inference == "changed":
            def changed(request):
                saved(home, {"baseUrl": other.url, "models": [MODEL]}, key="replacement")
                request.send_error(401)
            origin.respond = changed
        if inference == "redirect":
            def redirect(request):
                request.send_response(307)
                request.send_header("Location", other.url + "/chat/completions")
                request.end_headers()
            origin.respond = redirect
        frames = envelope("provider.describe", {}) + envelope("provider.models.list", {})
        if inference:
            frames += envelope("inference.create", {
                "model_ref": f"{PROVIDER}/openai-chat-completions@{MODEL}",
                "messages": [{"role": "user", "content": "hi"}],
            })
        origin.requests.clear()
        other.requests.clear()
        result = subprocess.run([str(binary), "serve", "provider", "--stdio"],
                                input=frames, text=True, capture_output=True, timeout=15, cwd=home,
                                env={"PATH": "/usr/bin:/bin", "HOME": str(home), "NODE_ENV": "test",
                                     "OXAP_BASE_URL": other.url})
        replies = [json.loads(line) for line in result.stdout.splitlines()]
        providers = [item for reply in replies if reply["type"] == "provider.describe.response"
                     for item in reply["payload"]["providers"] if item["id"] == PROVIDER]
        models = [item for reply in replies if reply["type"] == "provider.models.list.response"
                  for item in reply["payload"]["models"] if item["provider_id"] == PROVIDER]
        listed = [item["model_id"] for item in models]
        last = replies[-1] if replies else {}
        terminal = last.get("type")
        error = last.get("payload", {}).get("error", {}).get("code")
        limits = all(item.get("context_window") == 128000 and
                     item.get("max_output_tokens") == 16384 for item in models)
        want_ids = MODEL in listed and len(listed) > 1 if ids is None else listed == list(ids)
        passed = (result.returncode == 0 and [p["endpoint"] for p in providers] ==
                  ([endpoint] if endpoint else []) and want_ids and limits and not other.requests and
                  origin.requests == ([["/chat/completions", "original"]] if inference else []))
        if inference == "success":
            passed = passed and terminal == "inference.completed" and "hello" in json.dumps(last)
        elif inference:
            passed = passed and terminal == "inference.failed"
            if inference == "changed":
                passed = passed and error == "credential_rejected"
        print(f"{label}: exit={result.returncode} models={len(models)} "
              f"requests={len(origin.requests)} other={len(other.requests)} "
              f"terminal={terminal} code={error} pass={passed}")
        return {"case": label, "pass": passed, "exit": result.returncode, "replies": replies,
                "requests": list(origin.requests), "other_requests": list(other.requests),
                "stderr": result.stderr}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    with peer() as origin, peer() as other:
        saved_models = {"baseUrl": origin.url, "enterpriseUrl": "https://github.example",
                        "models": [MODEL, "claude-opus-4.5"]}
        cases = [
            ("stored-enterprise", saved_models, origin.url, saved_models["models"], "success"),
            ("changed-login-origin", saved_models, origin.url, saved_models["models"], "changed"),
            ("redirected-chat", saved_models, origin.url, saved_models["models"], "redirect"),
            ("legacy-public", {"models": [MODEL]}, PUBLIC, [MODEL], None),
            ("built-in-fallback", {}, PUBLIC, None, None),
            ("undeclared-enterprise", {"enterpriseUrl": "https://github.example"}, None, [], None),
            ("invalid-base", {"baseUrl": "https://example.invalid?query"}, None, [], None),
            ("logged-out", None, None, [], None),
        ]
        results = [run(args.binary.resolve(), label, data, origin, other, endpoint, ids, inference)
                   for label, data, endpoint, ids, inference in cases]
    args.output_dir.mkdir(parents=True, exist_ok=True)
    (args.output_dir / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    passed = sum(case["pass"] for case in results)
    print(f"passed={passed}/{len(results)}")
    return int(passed != len(results))


if __name__ == "__main__":
    raise SystemExit(main())
