#!/usr/bin/env python3
"""Start oxap-rust-hub serve provider --stdio against a DeepSeek listener that
accepts and never answers, and require the hub to answer a describe within
three seconds and refuse a DeepSeek create as provider_unavailable.

Usage: rust-hub-silent-provider.py /absolute/path/to/oxap-rust-hub
"""
import json
import os
import select
import socket
import subprocess
import sys
import tempfile
import time
import uuid

BUDGET = 3.0


def envelope(kind, ident, payload):
    return json.dumps({"protocol": "oxap", "version": "0.2",
                       "profile": "oxap.model-provider-core", "type": kind,
                       "id": ident, "payload": payload}) + "\n"


def answer(hub, ident, deadline):
    buffered = b""
    while time.monotonic() < deadline:
        ready, _, _ = select.select([hub.stdout], [], [], 0.05)
        if not ready:
            continue
        chunk = os.read(hub.stdout.fileno(), 65536)
        if not chunk:
            break
        buffered += chunk
        while b"\n" in buffered:
            line, buffered = buffered.split(b"\n", 1)
            reply = json.loads(line)
            if reply.get("in_reply_to") == ident:
                return reply
    return None


def main():
    binary = sys.argv[1]
    silent = socket.socket()
    silent.bind(("127.0.0.1", 0))
    silent.listen(16)
    home = tempfile.mkdtemp(prefix="rust-hub-silent.")
    env = {"PATH": "/usr/bin:/bin", "HOME": home,
           "OXAP_KEYCHAIN_SERVICE": f"rust-hub-silent-{uuid.uuid4()}",
           "DEEPSEEK_API_KEY": "placeholder",
           "DEEPSEEK_BASE_URL": f"http://127.0.0.1:{silent.getsockname()[1]}"}
    started = time.monotonic()
    hub = subprocess.Popen([binary, "serve", "provider", "--stdio"], env=env,
                           stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    failures = 0
    try:
        hub.stdin.write(envelope("provider.describe.request", "d1", {}).encode())
        hub.stdin.flush()
        described = answer(hub, "d1", started + BUDGET)
        elapsed = time.monotonic() - started
        ids = [p["id"] for p in (described or {}).get("payload", {}).get("providers", [])]
        print(f"describe answered={described is not None} after={elapsed:.2f}s providers={ids}")
        failures += described is None or "deepseek" in ids
        hub.stdin.write(envelope("inference.create.request", "c1", {
            "model_ref": "deepseek/openai-chat-completions@deepseek-v4-pro",
            "messages": [{"role": "user", "content": "hi"}]}).encode())
        hub.stdin.flush()
        refused = answer(hub, "c1", time.monotonic() + BUDGET)
        code = ((refused or {}).get("payload") or {}).get("error", {}).get("code")
        print(f"create refused code={code}")
        failures += code != "provider_unavailable"
    finally:
        hub.kill()
        hub.wait()
        silent.close()
    print(f"failures={failures}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
