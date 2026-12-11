#!/usr/bin/env python3
"""Drive a served Rust oxap session whose large tool result overflows a loopback provider."""
import argparse
import http.server
import json
import os
from pathlib import Path
import queue
import subprocess
import tempfile
import threading
import uuid

from rust_workspace import TARGET

ROOT = Path(__file__).resolve().parents[4]
LIMIT = 6000
NOT_KEPT = "(the new input did not fit the model's context window and was not kept)"
WITHHELD = "[This tool result was too large for the model's context window and was withheld.]"


def provider(requests):
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            self.reply("application/json", json.dumps({"data": [{"id": "fixture"}]}))

        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["content-length"])))
            messages = body["messages"]
            tools = [m.get("content") or "" for m in messages if m["role"] == "tool"]
            tools = [t if isinstance(t, str) else json.dumps(t) for t in tools]
            requests.append({"tool_result_bytes": [len(t) for t in tools],
                             "withheld": sum(WITHHELD in t for t in tools)})
            prompts = [len(json.dumps(m.get("content"))) for m in messages if m["role"] == "user"]
            if sum(map(len, tools)) > LIMIT or max(prompts, default=0) > LIMIT:
                self.send_response(400)
                error = json.dumps({"error": {"message": "prompt is too long"}})
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(error)))
                self.end_headers()
                self.wfile.write(error.encode())
                return
            if tools:
                delta = {"content": "recovered"}
                reason = "stop"
            else:
                system = messages[0]["content"]
                root = next(line.removeprefix("Default workspace root: ") for line in system.splitlines()
                            if line.startswith("Default workspace root: "))
                arguments = {"description": "read it", "workspace_root": root, "path": "big.txt"}
                delta = {"tool_calls": [{"index": 0, "id": "call-read", "type": "function",
                                         "function": {"name": "Read", "arguments": json.dumps(arguments)}}]}
                reason = "tool_calls"
            frames = [{"choices": [{"delta": delta}]}, {"choices": [{"delta": {}, "finish_reason": reason}]}]
            self.reply("text/event-stream", "".join(f"data: {json.dumps(f)}\n\n" for f in frames) + "data: [DONE]\n\n")

        def reply(self, kind, text):
            self.send_response(200)
            self.send_header("content-type", kind)
            self.send_header("content-length", str(len(text.encode())))
            self.end_headers()
            self.wfile.write(text.encode())

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    output = Path(parser.parse_args().output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    build = subprocess.run(["cargo", "build", "--manifest-path", str(ROOT / "rust/Cargo.toml"),
                            "-p", "oxap-serve", "--bin", "oxap-rust-hub"], capture_output=True, text=True)
    (output / "build.log").write_text(build.stdout + build.stderr)
    assert build.returncode == 0, "cargo build failed; see build.log"
    requests = []
    server = provider(requests)
    with tempfile.TemporaryDirectory(prefix="oxap-withhold-") as home:
        home = Path(home)
        (home / "big.txt").write_text("x" * 20000)
        config = home / "service.json"
        config.write_text(json.dumps({"agent": {"stdio": "multi_session", "adapters": {
            "native": {"type": "oxap", "model": "openai/openai-completions@fixture"}}}}))
        environment = {"PATH": os.environ["PATH"], "HOME": str(home),
                       "OXAP_KEYCHAIN_SERVICE": f"oxap-test-{uuid.uuid4()}",
                       "OPENAI_API_KEY": "fixture",
                       "OPENAI_BASE_URL": f"http://127.0.0.1:{server.server_address[1]}"}
        hub = subprocess.Popen([str(TARGET / "debug/oxap-rust-hub"), "serve", "--config", str(config)],
                               cwd=home, env=environment, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=(output / "hub.log").open("w"), text=True)
        lines = queue.Queue()
        threading.Thread(target=lambda: [lines.put(json.loads(line)) for line in hub.stdout], daemon=True).start()
        seen = []

        def send(op, number, request):
            hub.stdin.write(json.dumps({"id": number, "op": op, **request}) + "\n")
            hub.stdin.flush()

        def until(wanted):
            while True:
                line = lines.get(timeout=20)
                seen.append(line)
                if wanted(line):
                    return line

        def envelope(kind, payload):
            return {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
                    "type": kind, "id": kind, "session_id": "s", "payload": payload}

        try:
            send("open", 1, {"adapter": "native", "request": envelope("session.open.request", {"session_id": "s"})})
            until(lambda line: line.get("id") == 1 and "ok" in line)
            send("events", 2, {"session_id": "s"})
            until(lambda line: line.get("id") == 2 and "ok" in line)
            def ask(number, text):
                message = {"role": "user", "content": [{"type": "text", "text": text}]}
                send("submit", number, {"session_id": "s", "request": envelope(
                    "session.message.submit.request", {"session_id": "s", "delivery": "auto", "messages": [message]})})
                return until(lambda line: line.get("envelope", {}).get("type", "")
                             in ("run.completed", "run.failed", "run.cancelled"))

            terminal = ask(3, "read big.txt")
            refused = ask(4, "y" * (LIMIT + 1))
            after = ask(5, "and now?")
        finally:
            hub.kill()
            hub.wait()
            server.shutdown()
    (output / "events.jsonl").write_text("".join(json.dumps(line) + "\n" for line in seen))
    (output / "requests.json").write_text(json.dumps(requests, indent=1))
    text = json.dumps([line for line in seen if line.get("envelope", {}).get("type") in ("content.delta", "run.completed")])
    print(json.dumps({"terminal": terminal["envelope"]["type"], "requests": requests,
                      "answered_recovered": "recovered" in text,
                      "oversized_prompt": refused["envelope"]["type"],
                      "said_not_kept": NOT_KEPT in json.dumps(refused),
                      "after_refusal": after["envelope"]["type"]}))
    assert terminal["envelope"]["type"] == "run.completed", terminal
    assert [r["withheld"] for r in requests][:3] == [0, 0, 1], requests
    assert "recovered" in text
    assert refused["envelope"]["type"] == "run.failed" and NOT_KEPT in json.dumps(refused), refused
    assert after["envelope"]["type"] == "run.completed", after


if __name__ == "__main__":
    main()
