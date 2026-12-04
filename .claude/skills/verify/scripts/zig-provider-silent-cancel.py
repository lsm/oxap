import http.server
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import uuid

PROFILE = "oxap.model-provider-core"
MODEL_REF = "deepseek/openai-chat-completions@deepseek-v4-pro"
release = threading.Event()
seen = []


class SilentProvider(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_GET(self):
        seen.append("GET " + self.path)
        body = json.dumps({"object": "list", "data": [{"id": "deepseek-v4-pro", "object": "model", "context_length": 128000, "max_output_tokens": 8192, "supports_reasoning": True, "supports_image_in": False}]}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        seen.append("POST " + self.path)
        self.rfile.read(int(self.headers.get("content-length", "0")))
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("transfer-encoding", "chunked")
        self.end_headers()
        chunk = {"id": "x", "object": "chat.completion.chunk", "created": 1, "model": "deepseek-v4-pro", "choices": [{"index": 0, "delta": {"role": "assistant", "content": "hel"}, "finish_reason": None}]}
        line = b"data: " + json.dumps(chunk).encode() + b"\n\n"
        self.wfile.write(b"%x\r\n%s\r\n" % (len(line), line))
        self.wfile.flush()
        release.wait(60)
        self.close_connection = True


def envelope(kind, ident, inference=None, payload=None):
    value = {"protocol": "oxap", "version": "0.2", "profile": PROFILE, "type": kind, "id": ident, "payload": payload or {}}
    if inference:
        value["inference_id"] = inference
    return value


def main():
    binary = sys.argv[1]
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), SilentProvider)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    home = tempfile.mkdtemp(prefix="oap-silent-cancel.")
    os.makedirs(os.path.join(home, ".oxap"))
    with open(os.path.join(home, ".oxap", "auth.json"), "w") as stored:
        json.dump({"deepseek": {"api_key": "sk-oap-verify"}}, stored)
    service = "makai-test-" + uuid.uuid4().hex
    env = {
        "HOME": home,
        "PATH": "/usr/bin:/bin",
        "NODE_ENV": "test",
        "OXAP_KEYCHAIN_SERVICE": service,
        "DEEPSEEK_BASE_URL": "http://127.0.0.1:%d" % server.server_address[1],
    }
    config = os.path.join(home, "provider.json")
    with open(config, "w") as document:
        json.dump({"provider": {"stdio": "raw"}}, document)
    child = subprocess.Popen([binary, "serve", "--config", config], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)
    lines = []

    def read():
        for raw in child.stdout:
            try:
                lines.append(json.loads(raw))
            except ValueError:
                pass

    threading.Thread(target=read, daemon=True).start()

    def send(value):
        child.stdin.write(json.dumps(value).encode() + b"\n")
        child.stdin.flush()

    def until(match, seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            for line in list(lines):
                if match(line):
                    return line
            time.sleep(0.05)
        return None

    verdict = 1
    try:
        answer = None
        for attempt in range(50):
            ident = "c%d" % attempt
            send(envelope("inference.create.request", ident, payload={"model_ref": MODEL_REF, "messages": [{"role": "user", "content": "hi"}]}))
            answer = until(lambda e: e.get("in_reply_to") == ident, 10)
            if not answer or "not loaded" not in json.dumps(answer.get("payload")):
                break
            time.sleep(0.2)
        print("create:", json.dumps(answer and answer.get("payload")))
        inference = answer and answer.get("inference_id")
        if not inference:
            return 2
        delta = until(lambda e: e.get("type") == "inference.part.delta", 10)
        print("delta seen:", delta is not None)
        send(envelope("inference.cancel.request", "x1", inference))
        cancelled = until(lambda e: e.get("in_reply_to") == "x1", 5)
        print("cancel:", json.dumps(cancelled and cancelled.get("payload")))
        started = time.monotonic()
        settled = until(lambda e: e.get("type") in ("inference.failed", "inference.completed"), 5)
        print("terminal:", json.dumps(settled and {"type": settled["type"], "payload": settled["payload"]}))
        print("seconds to settle after cancel: %.2f" % (time.monotonic() - started))
        print("provider still silent:", not release.is_set())
        code = settled and settled.get("payload", {}).get("error", {}).get("code")
        verdict = 0 if code == "aborted" else 1
    finally:
        release.set()
        child.stdin.close()
        try:
            child.wait(15)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()
        print("provider requests:", seen)
        print("oxap exit:", child.returncode)
        server.shutdown()
        if sys.platform == "darwin":
            subprocess.run(["security", "delete-generic-password", "-s", service], capture_output=True)
    print("verdict:", "PASS" if verdict == 0 else "FAIL")
    return verdict


if __name__ == "__main__":
    sys.exit(main())
