#!/usr/bin/env python3
"""Verify Linux provider stdio against a loopback TLS peer."""
import argparse
import http.server
import json
from pathlib import Path
import runpy
import select
import ssl
import subprocess
import sys
import tempfile
import threading
import time

send = runpy.run_path(str(Path(__file__).with_name("rust-hub-grants.py")))["send"]

MODEL = "claude-sonnet-4-6"
ACCESS = "sk-ant-oat-fixture"
RENEWED = "sk-ant-oat-renewed"
REFRESH = "fixture-refresh"
ROTATED = "fixture-rotated"

def event(kind, **body):
    return f"event: {kind}\ndata: " + json.dumps({"type": kind, **body}) + "\n\n"

STREAM = (event("message_start", message={"id": "msg_fixture", "role": "assistant", "type": "message",
                                        "model": MODEL, "content": [], "usage": {"input_tokens": 1, "output_tokens": 0}})
          + event("content_block_start", index=0, content_block={"type": "text", "text": ""})
          + event("content_block_delta", index=0, delta={"type": "text_delta", "text": "hi"})
          + event("content_block_stop", index=0)
          + event("message_delta", delta={"stop_reason": "end_turn"}, usage={"output_tokens": 1})
          + event("message_stop"))


class Peer(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, body, content_type="application/json", status=200):
        data = (json.dumps(body) if content_type == "application/json" else body).encode()
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_CONNECT(self):
        if self.path not in {"console.anthropic.com:443", "api.anthropic.com:443"}:
            self.send_error(502)
            return
        self.connection.sendall(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        original = self.rfile, self.wfile
        with self.server.tls.wrap_socket(self.connection, server_side=True) as tunnel:
            self.connection = tunnel
            self.rfile = tunnel.makefile("rb")
            self.wfile = tunnel.makefile("wb")
            try:
                self.handle_one_request()
            finally:
                self.rfile.close()
                self.wfile.close()
                self.rfile, self.wfile = original

    def do_GET(self):
        if self.path.split("?")[0] != "/v1/models":
            self.send_error(404)
            return
        self.reply({"data": [{"id": MODEL, "display_name": "Fixture model"}]})

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == "/v1/oauth/token":
            correct = body.get("refresh_token") == REFRESH and body.get("grant_type") == "refresh_token"
            self.server.refreshes.append(correct)
            if correct and not self.server.refuse:
                self.reply({"access_token": RENEWED, "refresh_token": ROTATED, "expires_in": 3600})
            else:
                self.reply({"error": "invalid_grant"}, status=400)
        elif self.path == "/v1/messages":
            correct = self.headers.get("Authorization") == f"Bearer {RENEWED}"
            self.server.inferences.append(correct)
            if correct:
                self.reply(STREAM, "text/event-stream")
            else:
                self.reply({"error": {"type": "authentication_error", "message": "stale"}}, status=401)
        else:
            self.send_error(404)


def receive(hub):
    if not select.select([hub.stdout], [], [], 10)[0]:
        raise RuntimeError("timed out waiting for a provider frame")
    line = hub.stdout.readline()
    if not line:
        raise RuntimeError("provider quit before sending its frame")
    return json.loads(line)


def write_login(path, expires):
    path.write_text(json.dumps({"anthropic": {"refresh": REFRESH, "access": ACCESS, "expires": expires}}))


def probe(binary, server, ca, zig=False, refuse=False):
    server.refreshes, server.inferences = [], []
    server.refuse = refuse
    with tempfile.TemporaryDirectory(prefix="oap-provider-refresh-") as directory:
        home = Path(directory)
        store = home / ".oxap" / "auth.json"
        store.parent.mkdir()
        write_login(store, int(time.time() * 1000) + 600_000)
        proxy = f"http://127.0.0.1:{server.server_port}"
        env = {"HOME": directory, "PATH": "/usr/bin:/bin", "NODE_ENV": "test",
               "HTTP_PROXY": proxy, "HTTPS_PROXY": proxy, "SSL_CERT_FILE": str(ca)}
        config = home / "service.json"
        config.write_text('{"provider":{"stdio":"raw"}}')
        flags = ["--config", str(config)] if zig else ["provider", "--stdio"]
        with subprocess.Popen([binary, "serve", *flags], env=env, cwd=home,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, bufsize=0) as hub:
            try:
                send(hub, "provider.describe.request", "desc")
                described = receive(hub)
                loaded = any(p["id"] == "anthropic" for p in described["payload"]["providers"])
                write_login(store, 0)
                cases = ("first",) if refuse else ("first", "second")
                results = [infer(hub, case) for case in cases]
                persisted = json.loads(store.read_text())["anthropic"]
                saved = persisted["access"] == RENEWED and persisted["refresh"] == ROTATED and persisted["expires"] > 0
                hub.stdin.close()
                status = hub.wait(timeout=10)
                print(f"{Path(binary).name}: refusal={refuse} exit={status} loaded={loaded} "
                      f"results={results} refreshes={server.refreshes} "
                      f"renewed_requests={server.inferences} saved={saved}", flush=True)
                if status != 0 or not loaded or server.refreshes != [True]:
                    return False
                if refuse:
                    return (results == ["credential_expired"] and not server.inferences
                            and persisted == {"access": ACCESS, "refresh": REFRESH, "expires": 0})
                return results == ["completed"] * 2 and server.inferences == [True, True] and saved
            finally:
                if hub.poll() is None:
                    hub.kill()


def infer(hub, case):
    send(hub, "inference.create.request", case, model_ref=f"anthropic/anthropic-messages@{MODEL}",
         messages=[{"role": "user", "content": "hi"}])
    answer = receive(hub)
    assert answer["type"] == "inference.create.response" and answer["in_reply_to"] == case
    if not answer["payload"]["accepted"]:
        return answer["payload"]["error"]["code"]
    ident = answer["inference_id"]
    for _ in range(20):
        frame = receive(hub)
        assert frame["inference_id"] == ident
        if frame["type"] == "inference.completed":
            return "completed"
        if frame["type"] == "inference.failed":
            return frame["payload"]["error"]["code"]
    return "no terminal"


def main():
    if sys.platform != "linux":
        raise SystemExit("The parity fixture uses a disposable Linux trust bundle.")
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--ca", type=Path, required=True)
    args.add_argument("--cert", type=Path, required=True)
    args.add_argument("--key", type=Path, required=True)
    args.add_argument("rust")
    args.add_argument("--zig")
    options = args.parse_args()
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Peer) as server:
        server.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        server.tls.load_cert_chain(options.cert, options.key)
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            ca = options.ca.resolve()
            rust = str(Path(options.rust).resolve())
            results = [probe(rust, server, ca), probe(rust, server, ca, refuse=True)]
            if options.zig:
                results.append(probe(str(Path(options.zig).resolve()), server, ca, zig=True))
        finally:
            server.shutdown()
            worker.join()
    print(f"passed={sum(results)}/{len(results)}")
    return int(not all(results))


if __name__ == "__main__":
    raise SystemExit(main())
