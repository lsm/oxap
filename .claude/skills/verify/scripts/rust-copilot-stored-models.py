#!/usr/bin/env python3
"""Exercise stored Copilot model discovery and inference through the Rust hub."""

import argparse
import json
import select
import subprocess
import threading
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from tempfile import TemporaryDirectory

PROVIDER = "github-copilot"
MODEL = "gpt-5"
PUBLIC = "https://api.individual.githubcopilot.com"
PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jF1sAAAAASUVORK5CYII="


class Peer(BaseHTTPRequestHandler):
    def do_POST(self):
        self.body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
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


def success(request, status=200):
    request.send_response(status)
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


def content_probe(binary, origin, zig, label, messages, check, reply=success):
    observed = []

    def record(request):
        observed.append((request.body, request.headers.get("copilot-vision-request")))
        reply(request)

    origin.respond = record
    with TemporaryDirectory() as directory:
        home = Path(directory)
        saved(home, {"baseUrl": origin.url, "models": [MODEL]})
        config = home / "service.json"
        config.write_text('{"provider":{"stdio":"raw"}}')
        args = ["--config", str(config)] if zig else ["provider", "--stdio"]
        with subprocess.Popen([str(binary.resolve()), "serve", *args], cwd=home,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
                              env={"PATH": "/usr/bin:/bin", "HOME": directory, "NODE_ENV": "test"}) as hub:
            try:
                hub.stdin.write(envelope("inference.create", {
                    "model_ref": f"{PROVIDER}/openai-chat-completions@{MODEL}",
                    "messages": messages,
                }).encode())
                frames = []
                for _ in range(20):
                    if not select.select([hub.stdout], [], [], 10)[0]:
                        break
                    line = hub.stdout.readline()
                    if not line:
                        break
                    frame = json.loads(line)
                    frames.append(frame)
                    if frame["type"] in ("inference.completed", "inference.failed", "error"):
                        break
                    if frame["type"] == "inference.create.response" and not frame["payload"]["accepted"]:
                        break
                hub.stdin.close()
                code = hub.wait(timeout=10)
            finally:
                if hub.poll() is None:
                    hub.kill()
    terminal = frames[-1] if frames else {}
    passed = code == 0 and check(terminal, observed)
    print(f"{'Zig' if zig else 'Rust'} {label}: exit={code} frames={len(frames)} "
          f"requests={len(observed)} terminal={terminal.get('type')} "
          f"error={terminal.get('payload', {}).get('error')} pass={passed}", flush=True)
    return passed


def content_cases(binary, origin, zig):
    def completed(frame, requests):
        return frame.get("type") == "inference.completed" and len(requests) == 1

    def inline(frame, requests):
        return completed(frame, requests) and requests[0][1] == "true" and requests[0][0]["messages"] == [{
            "role": "user", "content": [{"type": "text", "text": "look"},
                                       {"type": "image_url", "image_url": {"url": f"data:image/png;base64,{PNG}"}}],
        }]

    def tool(frame, requests):
        if not completed(frame, requests):
            return False
        messages = requests[0][0]["messages"]
        if [message["role"] for message in messages] != ["user", "assistant", "tool", "tool", "tool", "user"]:
            return False
        calls = [(call["id"], call["function"]["name"], json.loads(call["function"]["arguments"]))
                 for call in messages[1]["tool_calls"]]
        first, second, third = messages[2:5]
        return (calls == [("call_a", "lookup", {"x": 1}), ("call_b", "lookup", {}), ("call_c", "lookup", {})]
                and first["tool_call_id"] == "call_a" and json.loads(first["content"]) == {"ok": True}
                and second["tool_call_id"] == "call_b" and json.loads(second["content"]) is None
                and third["tool_call_id"] == "call_c" and third["content"] == result_text
                and messages[5]["content"] == "continue")

    def refused(frame, requests):
        return not requests and frame.get("payload", {}).get("error", {}).get("code") == "unsupported_feature"

    def carry_refused(frame, requests):
        return (refused(frame, requests) and frame.get("type") == "inference.create.response"
                and "round_trips_carry" in frame["payload"]["error"]["message"])

    def result_carry_refused(frame, requests):
        return (not requests and frame.get("type") == "error" and frame.get("in_reply_to") == "inference.create"
                and frame.get("payload", {}).get("error", {}).get("code") == "invalid_request")

    result_text = 'done: "match"'
    return [
        content_probe(binary, origin, zig, "inline image", [{"role": "user", "content": [
            {"type": "text", "text": "look"}, {"type": "image", "image": {"data": PNG, "media_type": "image/png"}},
        ]}], inline),
        content_probe(binary, origin, zig, "tool results", [
            {"role": "user", "content": "start"},
            {"role": "assistant", "content": [
                {"type": "tool_call", "tool_call_id": "call_a", "name": "lookup", "arguments_json": {"x": 1}},
                {"type": "tool_call", "tool_call_id": "call_b", "name": "lookup", "arguments_json": {}},
                {"type": "tool_call", "tool_call_id": "call_c", "name": "lookup", "arguments_json": {}},
            ]},
            {"role": "tool", "content": [{"type": "tool_result", "tool_call_id": "call_a", "result": {"ok": True}}]},
            {"role": "user", "content": [{"type": "tool_result", "tool_call_id": "call_b", "result": None},
                                        {"type": "tool_result", "tool_call_id": "call_c", "result": result_text},
                                        {"type": "text", "text": "continue"}]},
        ], tool),
        content_probe(binary, origin, zig, "remote image", [{"role": "user", "content": [
            {"type": "image", "image": {"url": "https://example.invalid/image.png"}},
        ]}], refused),
        content_probe(binary, origin, zig, "unsupported carry", [{"role": "assistant", "content": [
            {"type": "tool_call", "tool_call_id": "call_a", "name": "lookup",
             "arguments_json": {}, "carry": "fixture-signature"},
        ]}], carry_refused),
        content_probe(binary, origin, zig, "carry on tool result", [
            {"role": "assistant", "content": [
                {"type": "tool_call", "tool_call_id": "call_a", "name": "lookup", "arguments_json": {}},
            ]},
            {"role": "tool", "content": [
                {"type": "tool_result", "tool_call_id": "call_a", "result": "done", "carry": "misplaced"},
            ]},
        ], result_carry_refused),
    ]


def chat_error_cases(binary, origin, zig):
    def error_reply(request, body):
        request.send_response(400)
        request.send_header("Content-Type", "application/json")
        request.send_header("Content-Length", str(len(body)))
        request.end_headers()
        request.wfile.write(body)

    def failed(message):
        def check(frame, requests):
            error = frame.get("payload", {}).get("error", {})
            return (len(requests) == 1 and frame.get("type") == "inference.failed"
                    and error.get("message") == f"{PROVIDER} request failed: {message}")
        return check

    messages = [{"role": "user", "content": "hello"}]
    detail = b'{"error":{"message":"the request was rejected"}}'
    at_limit = detail.ljust(8192)
    return [
        content_probe(binary, origin, zig, "chat HTTP 201", messages,
                      failed("HTTP 201"), lambda request: success(request, 201)),
        content_probe(binary, origin, zig, "chat HTTP 400 at 8 KiB", messages,
                      failed("HTTP 400 (the request was rejected)"),
                      lambda request: error_reply(request, at_limit)),
        content_probe(binary, origin, zig, "chat HTTP 400 above 8 KiB", messages,
                      failed("HTTP 400"), lambda request: error_reply(request, at_limit + b" ")),
    ]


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
    parser.add_argument("--zig", type=Path)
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
        parity = []
        http_errors = []
        if args.zig:
            parity = content_cases(args.binary, origin, False) + content_cases(args.zig, origin, True)
            http_errors = chat_error_cases(args.binary, origin, False) + chat_error_cases(args.zig, origin, True)
    args.output_dir.mkdir(parents=True, exist_ok=True)
    (args.output_dir / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    passed = sum(case["pass"] for case in results)
    print(f"passed={passed}/{len(results)}")
    if parity:
        print(f"content_passed={sum(parity)}/{len(parity)}")
    if http_errors:
        print(f"chat_http_passed={sum(http_errors)}/{len(http_errors)}")
    return int(passed != len(results) or not all(parity) or not all(http_errors))


if __name__ == "__main__":
    raise SystemExit(main())
