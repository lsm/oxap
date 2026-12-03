#!/usr/bin/env python3
"""Exercise credential grants on a built Rust hub and a loopback provider."""

import http.server
import json
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile
import threading
import time
import uuid


GRANT = "provider.credential.grant"
FIXTURE_VALUE = b"loopback-fixture"


class Provider(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        authorized = self.headers.get("Authorization") == "Bearer " + FIXTURE_VALUE.decode()
        self.server.authorization.append(authorized)
        self.send_response(200 if authorized else 401)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        if authorized:
            self.wfile.write(
                b'data: {"choices":[{"index":0,"delta":{"content":"hi"},"finish_reason":null}]}\n\n'
                b'data: {"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\n'
                b"data: [DONE]\n\n"
            )


def send(hub, kind, request, **payload):
    frame = dict(protocol="oxap", version="0.2", profile="oxap.model-provider-core",
                 id=request, type=kind, payload=payload)
    hub.stdin.write(json.dumps(frame).encode() + b"\n")


def receive(hub, kind, request=None):
    if not select.select([hub.stdout], [], [], 10)[0]:
        raise RuntimeError(f"timed out waiting for {kind}")
    line = hub.stdout.readline()
    if not line:
        raise RuntimeError(f"hub exited before sending {kind}")
    frame = json.loads(line)
    assert frame["type"] == kind, (kind, frame["type"])
    if request is not None:
        assert frame["in_reply_to"] == request
    return frame["payload"]


def channel(hub, request, **options):
    send(hub, GRANT + ".request", request, provider_id="deepseek", nonce=request, **options)
    answer = receive(hub, GRANT + ".channel", request)
    assert answer["nonce"] == request
    path = Path(answer["channel"])
    assert path.stat().st_mode & 0o777 == 0o600
    assert path.parent.stat().st_mode & 0o777 == 0o700
    return path


def deliver(path, nonce, value=FIXTURE_VALUE):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as delivery:
        delivery.settimeout(5)
        delivery.connect(str(path))
        delivery.sendall(nonce.encode() + b"\n" + value)


def hub_process(binary, provider, home):
    env = {
        "PATH": "/usr/bin:/bin",
        "NODE_ENV": "test",
        "HOME": home,
        "TMPDIR": home,
        "OXAP_KEYCHAIN_SERVICE": f"rust-hub-grants-{uuid.uuid4()}",
        "DEEPSEEK_BASE_URL": f"http://127.0.0.1:{provider.server_port}",
    }
    return subprocess.Popen([binary, "serve", "provider", "--stdio"], env=env,
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)


def verify(binary, provider, home):
    with hub_process(binary, provider, home) as hub:
        try:
            path = channel(hub, "grant")
            deliver(path, "grant")
            result = receive(hub, GRANT + ".response", "grant")
            assert result["accepted"] is True and result["expires_at_ms"] > 0
            assert not path.parent.exists()
            send(hub, "inference.create.request", "create",
                 model_ref="deepseek/openai-chat-completions@deepseek-v4-pro",
                 credential_ref=result["credential_ref"], messages=[{"role": "user", "content": "hi"}])
            assert receive(hub, "inference.create.response", "create")["accepted"] is True
            for kind in ("started", "part.started", "part.delta", "part.ended", "completed"):
                receive(hub, "inference." + kind)
            assert provider.authorization == [True]
            print("grant accepted, socket removed, loopback inference completed with granted authorization")

            overflow = channel(hub, "overflow", ttl_ms=(1 << 63) - 1)
            deliver(overflow, "overflow")
            refusal = receive(hub, GRANT + ".response", "overflow")
            assert refusal["accepted"] is False
            assert refusal["error"]["code"] == "invalid_request"
            assert not overflow.parent.exists()
            print("unrepresentable expiry refused, socket removed")

            bad_value = channel(hub, "bad-value")
            deliver(bad_value, "bad-value", b"\xff")
            refusal = receive(hub, GRANT + ".response", "bad-value")
            assert refusal["accepted"] is False
            assert refusal["error"]["code"] == "credential_rejected"
            message = refusal["error"]["message"]
            print(f"invalid UTF-8: {message}")
            assert message == "the credential value must be valid UTF-8"
            assert not bad_value.parent.exists()

            pending = channel(hub, "pending")
            hub.stdin.close()
            refusal = receive(hub, GRANT + ".response", "pending")
            assert refusal["accepted"] is False
            assert refusal["error"]["code"] == "credential_rejected"
            assert not pending.parent.exists()
            code = hub.wait(timeout=10)
            print(f"pending grant refused at EOF, socket removed, hub exit={code}")
            assert code == 0
        finally:
            if hub.poll() is None:
                hub.kill()


def verify_malformed(binary, provider, home):
    with hub_process(binary, provider, home) as hub:
        try:
            pending = channel(hub, "malformed")
            hub.stdin.write(b"not json\n")
            code = hub.wait(timeout=10)
            removed = not pending.parent.exists()
            print(f"malformed input: hub exit={code} socket removed={removed}")
            assert code == 1 and removed
            refusal = receive(hub, GRANT + ".response", "malformed")
            assert refusal["accepted"] is False
            assert refusal["error"]["code"] == "credential_rejected"
        finally:
            if hub.poll() is None:
                hub.kill()


def verify_stalled_output(binary, provider, home):
    with hub_process(binary, provider, home) as hub:
        try:
            pending = channel(hub, "stalled")
            send(hub, "provider.describe.request", "x" * (512 * 1024))
            for index in range(64):
                send(hub, "provider.describe.request", f"queued-{index}")
            hub.stdin.close()
            started = time.monotonic()
            try:
                code = hub.wait(timeout=15)
            except subprocess.TimeoutExpired:
                raise AssertionError("hub did not exit within 15 seconds of EOF") from None
            removed = not pending.parent.exists()
            print(f"stalled stdout: hub exit={code} elapsed={time.monotonic() - started:.2f}s "
                  f"socket removed={removed}")
            assert code == 1 and removed
        finally:
            if hub.poll() is None:
                hub.kill()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="oxg.", dir=os.path.realpath("/tmp")) as home:
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Provider) as provider:
            provider.authorization = []
            thread = threading.Thread(target=provider.serve_forever)
            thread.start()
            try:
                verify_malformed(sys.argv[1], provider, home)
                verify(sys.argv[1], provider, home)
                verify_stalled_output(sys.argv[1], provider, home)
                print("grants accepted=1 refused=4 stalled shutdowns=1 inferences completed=1 failures=0")
            finally:
                provider.shutdown()
                thread.join()
