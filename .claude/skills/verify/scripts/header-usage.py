import http.server
import json
import pathlib
import queue
import socket
import subprocess
import sys
import tempfile
import threading
import uuid


class Provider(http.server.BaseHTTPRequestHandler):
    paths = []

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        if self.path.startswith("/override/"):
            assert "Authorization" not in self.headers
        elif self.path.endswith("/chat/completions"):
            assert "Authorization" in self.headers
        self.paths.append(self.path)
        self.send_response(400)
        if self.path.endswith("/messages"):
            self.send_header("anthropic-ratelimit-input-tokens-remaining", str(41 + len(self.paths)))
        else:
            self.send_header("X-RateLimit-Remaining-Requests", "0")
            self.send_header("x-ratelimit-reset-requests", "1m")
        self.send_header("Content-Length", "0")
        self.end_headers()


def exercise(child, rows):
    frames = queue.Queue()

    def read():
        for line in child.stdout:
            frames.put(json.loads(line))
        frames.put(None)

    threading.Thread(target=read, daemon=True).start()

    def request(kind, payload, terminal):
        frame = dict(protocol="oxap", version="0.2", profile="oxap.model-provider-core",
                     type=kind, id=uuid.uuid4().hex, payload=payload)
        child.stdin.write(json.dumps(frame) + "\n")
        child.stdin.flush()
        while True:
            reply = frames.get(timeout=10)
            assert reply and (terminal == "error" or reply["type"] != "error"), reply
            if reply["type"] == terminal:
                return reply["payload"]
            if reply["type"] == "inference.create.response":
                assert reply["payload"]["accepted"], reply

    for row in rows:
        wire = row["api"].replace("openai-completions", "openai-chat-completions")
        payload = {"model_ref": row["id"] + "/" + wire + "@fixture",
                   "messages": [{"role": "user", "content": "hello"}]}
        request("inference.create.request", payload, "inference.failed")
        result = request("provider.usage.request", {"provider_id": row["id"]}, "provider.usage.response")
        print(wire, result)
        provider, = result["providers"]
        assert provider["provider_id"] == row["id"] and provider["usage_status"] == "ok"
        meter, = provider["meters"]
        assert meter["source"] == "headers" and meter["kind"] == "rate" and not meter["stale"]
        assert "limit" not in meter and "used_percent" not in meter
        if wire == "anthropic-messages":
            assert meter["id"] == "input_tokens" and meter["remaining"] == "42" and "resets_at" not in meter
        else:
            assert meter["id"] == "requests" and meter["status"] == "exhausted" and meter["resets_at"]
    def granted(nonce):
        channel = request("provider.credential.grant.request", {"provider_id": rows[0]["id"], "nonce": nonce},
                          "provider.credential.grant.channel")["channel"]
        with socket.socket(socket.AF_UNIX) as sock:
            sock.connect(channel)
            sock.sendall((nonce + "\nfixture-" + nonce).encode())
        reply = frames.get(timeout=10)
        assert reply["type"] == "provider.credential.grant.response" and reply["payload"]["accepted"], reply
        return reply["payload"]["credential_ref"]

    first, second = granted("first"), granted("second")
    for ref in (first, second):
        request("inference.create.request", {"model_ref": rows[0]["id"] + "/anthropic-messages@fixture",
                "credential_ref": ref, "messages": [{"role": "user", "content": "hello"}]}, "inference.failed")
    for ref, expected in [(first, "45"), (second, "46"), (None, "42")]:
        query = {"provider_id": rows[0]["id"]}
        if ref:
            query["credential_ref"] = ref
        reading, = request("provider.usage.request", query, "provider.usage.response")["providers"]
        meter, = reading["meters"]
        assert meter["remaining"] == expected, reading
    for provider_id, ref in [(rows[1]["id"], first), (rows[0]["id"], "unknown")]:
        refusal = request("provider.usage.request", {"provider_id": provider_id, "credential_ref": ref}, "error")
        assert refusal["error"]["code"] == "credential_missing", refusal
    request("inference.create.request", {"model_ref": "deepseek/openai-chat-completions@fixture",
            "messages": [{"role": "user", "content": "hello"}]}, "inference.failed")
    reading, = request("provider.usage.request", {"provider_id": "deepseek"}, "provider.usage.response")["providers"]
    assert reading["usage_status"] == "ok" and reading["meters"][0]["remaining"] == "0", reading
    assert len(Provider.paths) == 6, Provider.paths


with tempfile.TemporaryDirectory() as directory, http.server.ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
    home = pathlib.Path(directory)
    rows = [dict(id="fixture-" + str(i), api=api, auth="none", models=["fixture"],
                 base_url=f"http://127.0.0.1:{server.server_port}/v1")
            for i, api in enumerate(["anthropic-messages", "openai-completions", "openai-responses"])]
    (home / ".oxap").mkdir()
    override = dict(id="deepseek", models=["fixture"], base_url=f"http://127.0.0.1:{server.server_port}/override/v1")
    (home / ".oxap/providers.json").write_text(json.dumps({"providers": rows, "overrides": [override]}))
    (home / ".oxap/auth.json").write_text(json.dumps({key: {"api_key": uuid.uuid4().hex} for key in (rows[1]["id"], "deepseek")}))
    (home / "service.json").write_text(json.dumps({"provider": {"stdio": "raw"}}))
    env = dict(HOME=directory, TMPDIR=directory, NODE_ENV="test", OXAP_KEYCHAIN_SERVICE="oxap-test-" + uuid.uuid4().hex)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        with subprocess.Popen([str(pathlib.Path(sys.argv[1]).resolve()), "serve", "--config", "service.json"],
                              env=env, cwd=home, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as child:
            try:
                exercise(child, rows)
            finally:
                child.stdin.close()
                try:
                    child.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    child.kill()
                    raise
            assert child.returncode == 0
            print("6 inference responses, 7 usage replies, 2 refusals, no extra requests, exit", child.returncode)
    finally:
        server.shutdown()
        if sys.platform == "darwin":
            subprocess.run(["security", "delete-generic-password", "-s", env["OXAP_KEYCHAIN_SERVICE"]],
                           capture_output=True, timeout=10)
