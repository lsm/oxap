#!/usr/bin/env python3
"""Check Anthropic stream settlements through the Rust provider stdio endpoint."""

import json
import select
import socket
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path


def frame(kind, request, **payload):
    return json.dumps({
        "protocol": "oxap", "version": "0.2", "profile": "oxap.model-provider-core",
        "type": kind, "id": request, "payload": payload,
    }).encode() + b"\n"


class Peer(BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        self.server.requests.append(self.path)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(self.server.body) + self.server.truncated))
        self.end_headers()
        self.wfile.write(self.server.body)

    def log_message(self, *_):
        pass


def run(binary, peer, home):
    env = {
        "PATH": "/usr/bin:/bin", "NODE_ENV": "test", "TMPDIR": home,
        "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{peer.server_port}",
    }
    grant = "provider.credential.grant"
    with subprocess.Popen(
        [binary, "serve", "provider", "--stdio"], cwd=home, env=env, bufsize=0,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    ) as hub:
        try:
            hub.stdin.write(frame(grant + ".request", "grant", provider_id="anthropic", nonce="grant"))
            channel = receive(hub, grant + ".channel")["channel"]
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as delivery:
                delivery.settimeout(5)
                delivery.connect(channel)
                delivery.sendall(b"grant\nloopback-fixture")
            credential = receive(hub, grant + ".response")["credential_ref"]
            stdout, stderr = hub.communicate(frame(
                "inference.create.request", "create",
                model_ref="anthropic/anthropic-messages@claude-sonnet-4-5",
                credential_ref=credential, messages=[{"role": "user", "content": "hi"}],
            ), timeout=15)
            return hub.returncode, [json.loads(line) for line in stdout.splitlines()], stderr
        finally:
            if hub.poll() is None:
                hub.kill()


def receive(hub, kind):
    assert select.select([hub.stdout], [], [], 10)[0], f"timed out waiting for {kind}"
    response = json.loads(hub.stdout.readline())
    assert response["type"] == kind, response
    return response["payload"]


def verify(binary):
    progress = (
        b'data: {"type":"content_block_start","index":0,"content_block":{"type":"text"}}\n\n'
        b'data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"partial"}}\n\n'
        b'data: {"type":"content_block_stop","index":0}\n\n'
    )
    tail = b'data: {"type":"error","error":{"message":"late API failure"}}'
    raw = b'{"type":"error","error":{"message":"raw API failure"}}'
    cases = (
        ("unterminated", progress + tail, False, "late API failure", True),
        ("read failure", progress + tail, True, "read error", True),
        ("raw body", raw, False, "raw API failure", False),
        ("clean EOF", progress, False, None, True),
    )
    with tempfile.TemporaryDirectory(prefix="oxa.", dir="/tmp") as home, \
            HTTPServer(("127.0.0.1", 0), Peer) as peer:
        thread = threading.Thread(target=peer.serve_forever)
        thread.start()
        try:
            for name, body, truncated, reason, has_progress in cases:
                peer.body, peer.truncated, peer.requests = body, truncated, []
                code, replies, stderr = run(binary, peer, home)
                expected = ["create.response", "started"]
                if has_progress:
                    expected.extend(["part.started", "part.delta", "part.ended"])
                expected.append("failed" if reason else "completed")
                kinds = [reply["type"].removeprefix("inference.") for reply in replies]
                print(f"{name}: exit={code} posts={len(peer.requests)} events={kinds}", flush=True)
                assert code == 0, stderr.decode()
                assert peer.requests == ["/v1/messages"], peer.requests
                assert kinds == expected, replies
                if has_progress:
                    assert replies[3]["payload"]["delta"] == "partial", replies[3]
                if reason:
                    failure = replies[-1]["payload"]["error"]
                    assert failure["code"] == "provider_unavailable" and failure["message"] == reason, failure
                    print(f"  {failure['code']}: {failure['message']}")
        finally:
            peer.shutdown()
            thread.join()
    print(f"passed={len(cases)}/{len(cases)}")


if __name__ == "__main__":
    verify(str(Path(sys.argv[1]).resolve()))
