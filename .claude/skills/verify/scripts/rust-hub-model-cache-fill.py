#!/usr/bin/env python3
import json
import select
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


MODEL = "deepseek-v4-pro"
FACTS = {"cost", "family", "release_date"}


class Listing(BaseHTTPRequestHandler):
    def do_GET(self):
        body = json.dumps({"data": [{"id": MODEL}]}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def probe(binary, home, port, wait_for_metadata):
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "NODE_ENV": "test",
           "OXAP_KEYCHAIN_SERVICE": f"oap-cache-fill-{uuid.uuid4()}",
           "DEEPSEEK_BASE_URL": f"http://127.0.0.1:{port}"}
    if not wait_for_metadata:
        env["HTTPS_PROXY"] = "http://127.0.0.1:1"
    process = subprocess.Popen([binary, "serve", "provider", "--stdio"], cwd=home, env=env,
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    replies = 0
    first_listed = False
    first_revision = None
    revision = None
    facts = {}
    try:
        deadline = time.monotonic() + (12 if wait_for_metadata else 4)
        while (remaining := deadline - time.monotonic()) > 0:
            request_id = f"models-{replies + 1}"
            request = {"protocol": "oxap", "version": "0.2", "profile": "oxap.model-provider-core",
                       "type": "provider.models.list.request", "id": request_id,
                       "payload": {"provider_id": "deepseek"}}
            process.stdin.write(json.dumps(request).encode() + b"\n")
            process.stdin.flush()
            if not select.select([process.stdout], [], [], remaining)[0]:
                break
            line = process.stdout.readline()
            if not line:
                break
            reply = json.loads(line)
            if reply.get("in_reply_to") != request_id:
                break
            replies += 1
            models = reply.get("payload", {}).get("models", [])
            model = next((item for item in models if item["model_id"] == MODEL), {})
            if replies == 1:
                first_listed = bool(model)
                first_revision = reply.get("capability_revision")
            revision = reply.get("capability_revision")
            facts = {key: model[key] for key in FACTS if key in model}
            if facts.keys() == FACTS or not wait_for_metadata:
                break
            time.sleep(0.25)
    finally:
        process.stdin.close()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
        process.stdout.close()
    print(f"hub_exit={process.returncode} replies={replies} first_listed={first_listed} facts={sorted(facts)}")
    revision_ok = bool(revision) and (replies == 1 or revision != first_revision)
    return facts if process.returncode == 0 and first_listed and revision_ok else {}


def main(binary, home, port):
    state = home / ".oxap"
    state.mkdir()
    (state / "auth.json").write_text(json.dumps({"deepseek": {"api_key": "fixture"}}))
    cache = state / "model_catalog" / "models-dev.json"
    online = probe(binary, home, port, True)
    cached = json.loads(cache.read_text()) if cache.exists() else {}
    offline = probe(binary, home, port, False)
    checks = [online.keys() == FACTS,
              "deepseek" in cached.get("$sought", []) and MODEL in cached.get("deepseek", {}).get("models", {}),
              bool(online) and offline == online]
    print(f"cache_fill={sum(checks)}/{len(checks)}")
    return 0 if all(checks) else 1


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="oap-cache-fill-") as directory:
        with ThreadingHTTPServer(("127.0.0.1", 0), Listing) as server:
            thread = threading.Thread(target=server.serve_forever)
            thread.start()
            try:
                outcome = main(str(Path(sys.argv[1]).resolve()), Path(directory), server.server_port)
            finally:
                server.shutdown()
                thread.join()
    sys.exit(outcome)
