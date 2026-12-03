#!/usr/bin/env python3
"""Observe stored OAuth expiry through the Linux provider stdio endpoints."""
import http.server
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

from importlib.machinery import SourceFileLoader

wire = SourceFileLoader("provider_stdio", str(Path(__file__).with_name("rust-hub-grants.py"))).load_module()
MODEL = "claude-sonnet-4-6"


class Peer(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        body = json.dumps({"data": [{"id": MODEL, "display_name": "Fixture model"}]}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_CONNECT(self):
        if self.path == "console.anthropic.com:443":
            self.server.tokens += 1
        self.send_error(502)

    def do_POST(self):
        self.server.inferences += 1
        self.send_error(401)


def write_login(path, expires):
    path.write_text(json.dumps({"anthropic": {"refresh": "fixture-refresh",
                                              "access": "sk-ant-oat-fixture", "expires": expires}}))


def attempt(binary, server):
    with tempfile.TemporaryDirectory(prefix="oap-provider-refresh-") as directory:
        home = Path(directory)
        store = home / ".oxap" / "auth.json"
        store.parent.mkdir()
        write_login(store, int(time.time() * 1000) + 600_000)
        base = f"http://127.0.0.1:{server.server_port}"
        env = {"HOME": directory, "PATH": "/usr/bin:/bin", "NODE_ENV": "test",
               "HTTP_PROXY": base, "HTTPS_PROXY": base, "NO_PROXY": "127.0.0.1",
               "ANTHROPIC_BASE_URL": base}
        with subprocess.Popen([binary, "serve", "provider", "--stdio"], env=env, cwd=home,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, bufsize=0) as hub:
            try:
                wire.send(hub, "provider.describe.request", "desc")
                described = wire.receive(hub, "provider.describe.response", "desc")
                loaded = any(p["id"] == "anthropic" for p in described["providers"])
                write_login(store, 0)
                tokens, inferences = server.tokens, server.inferences
                wire.send(hub, "inference.create.request", "create",
                          model_ref=f"anthropic/anthropic-messages@{MODEL}",
                          messages=[{"role": "user", "content": "hi"}])
                answer = wire.receive(hub, "inference.create.response", "create")
                accepted = answer["accepted"]
                terminal = wire.receive(hub, "inference.failed") if accepted else answer
                code = terminal["error"]["code"]
                hub.stdin.close()
                status = hub.wait(timeout=10)
                refreshed = server.tokens - tokens
                sent = server.inferences - inferences
                print(f"{Path(binary).name}: exit={status} loaded={loaded} accepted={accepted} "
                      f"refresh_connects={refreshed} inference_posts={sent} terminal={code}", flush=True)
                return status == 0 and loaded and accepted and refreshed >= 1 and sent == 0
            finally:
                if hub.poll() is None:
                    hub.kill()


def main(binaries):
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Peer) as server:
        server.tokens = server.inferences = 0
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            passed = sum(attempt(str(Path(binary).resolve()), server) for binary in binaries)
        finally:
            server.shutdown()
            worker.join()
    print(f"passed={passed}/{len(binaries)}")
    return int(passed != len(binaries))


if __name__ == "__main__":
    if sys.platform != "linux" or not sys.argv[1:]:
        raise SystemExit("Run on Linux with the provider stdio binary paths.")
    raise SystemExit(main(sys.argv[1:]))
