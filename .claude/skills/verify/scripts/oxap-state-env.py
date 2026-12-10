#!/usr/bin/env python3
"""Drives a real `oxap serve --config` to show that it reads only the .oxap state
directory and OXAP_* settings, and refuses to start over legacy-only state.
Usage: oxap-state-env.py <oxap binary>."""
import http.server
import json
import pathlib
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import uuid


class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        self.reply("application/json", json.dumps({"data": [{"id": "probe-model"}]}).encode())

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        self.server.hits += 1
        chunks = [{"choices": [{"index": 0, "delta": {"role": "assistant", "content": "ok"}, "finish_reason": None}]},
                  {"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]}]
        body = "".join("data: " + json.dumps(dict(c, id="probe", object="chat.completion.chunk", model="probe-model")) + "\n\n" for c in chunks)
        self.reply("text/event-stream", (body + "data: [DONE]\n\n").encode())

    def reply(self, kind, body):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def model_server():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
    server.hits = 0
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def envelope(kind, payload, **head):
    return {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
            "type": kind, "id": str(uuid.uuid4()), "payload": payload, **head}


def write_state(directory, server, work):
    directory.mkdir(parents=True)
    port = server.server_address[1]
    (directory / "providers.json").write_text(json.dumps({"providers": [{"id": "probe", "api": "openai-completions",
        "base_url": f"http://127.0.0.1:{port}/v1", "auth": "none", "models": ["probe-model"]}]}))
    (directory / "config.json").write_text(json.dumps({"model": "probe-model", "provider": "probe", "api": "openai-completions", "workspace": str(work)}))


def one_turn(binary, root, home, work, extra, settings):
    (root / "hub.json").write_text(json.dumps({"agent": {"stdio": "multi_session", "session_history": str(root / "sessions.jsonl"),
                                                          "adapters": {"loop": {"type": "oxap"}}}}))
    environment = {"PATH": "/usr/bin:/bin", "NODE_ENV": "test", "HOME": str(home), "TMPDIR": str(root),
                   "OXAP_KEYCHAIN_SERVICE": "oxap-probe-" + uuid.uuid4().hex, **extra}
    command = [str(binary), "serve", "--config", str(root / "hub.json")]
    process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                               env=environment, cwd=work, text=True, bufsize=1)
    replies, events, number = queue.Queue(), queue.Queue(), [0]

    def read():
        for line in process.stdout:
            message = json.loads(line)
            (events if message.get("event") == "envelope" else replies).put(message)

    def call(op, **fields):
        number[0] += 1
        process.stdin.write(json.dumps({"id": number[0], "op": op, **fields}) + "\n")
        process.stdin.flush()
        while True:
            reply = replies.get(timeout=30)
            if reply.get("id") == number[0]:
                if not reply["ok"]:
                    raise RuntimeError(json.dumps(reply)[:300])
                return reply["result"]

    threading.Thread(target=read, daemon=True).start()
    try:
        metadata = {"oxap": {"permission_mode": "bypass", "workspace_root": str(work)}, **settings}
        try:
            call("open", adapter="loop", request=envelope("session.open.request", {"session_id": "probe", "metadata": metadata}))
        except RuntimeError as refused:
            return "open refused: " + ("InvalidSubmission" if "InvalidSubmission" in str(refused) else str(refused))
        call("events", session_id="probe")
        payload = {"session_id": "probe", "delivery": "auto", "messages": [{"role": "user", "content": "go"}]}
        call("submit", session_id="probe", request=envelope("session.message.submit.request", payload, session_id="probe"))
        while True:
            kind = events.get(timeout=30)["envelope"]["type"]
            if kind in ("run.completed", "run.failed"):
                return kind
    finally:
        process.terminate()
        process.wait(timeout=10)


def case(binary, name, layout, extra=lambda root: {}, settings={}):
    root = pathlib.Path(tempfile.mkdtemp(prefix="oxap-state-env-"))
    home, work = root / "home", root / "work"
    work.mkdir()
    servers = {}
    try:
        for directory in layout:
            servers[directory] = model_server()
            write_state(home / directory, servers[directory], work)
        settled = one_turn(binary, root, home, work, extra(root), settings)
        hits = {directory: server.hits for directory, server in servers.items()}
        present = sorted(p.name for p in home.iterdir())
        dumps = sorted(p.name for p in root.glob("*.payload"))
        print(f"{name}: {settled}; requests by state dir {hits}; home holds {present}; payload dumps {dumps}")
        return settled, hits, present, dumps
    finally:
        for server in servers.values():
            server.shutdown()
        shutil.rmtree(root, ignore_errors=True)


def legacy_only(binary, name, where):
    root = pathlib.Path(tempfile.mkdtemp(prefix="oxap-state-env-")).resolve()
    home, work = root / "home", root / "work"
    try:
        home.mkdir()
        work.mkdir()
        legacy = (home if where == "home" else work) / ".oapx"
        legacy.mkdir()
        (root / "hub.json").write_text(json.dumps({"agent": {"stdio": "multi_session", "session_history": str(root / "sessions.jsonl"),
                                                          "adapters": {"loop": {"type": "oxap"}}}}))
        environment = {"PATH": "/usr/bin:/bin", "NODE_ENV": "test", "HOME": str(home), "TMPDIR": str(root),
                       "OXAP_KEYCHAIN_SERVICE": "oxap-probe-" + uuid.uuid4().hex}
        command = [str(binary), "serve", "--config", str(root / "hub.json")]
        done = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, env=environment, cwd=work, text=True, timeout=30)
        expected = legacy.parent / ".oxap"
        named = str(legacy) in done.stderr and str(expected) in done.stderr and "migrat" in done.stderr
        untouched = not expected.exists() and sorted(p.name for p in legacy.iterdir()) == [] and not (root / "sessions.jsonl").exists()
        print(f"{name}: exit {done.returncode}, names both paths: {named}, wrote nothing: {untouched}; stderr {done.stderr.strip()!r}")
        return done.returncode != 0 and named and untouched
    finally:
        shutil.rmtree(root, ignore_errors=True)


def legacy_stateless(binary):
    root = pathlib.Path(tempfile.mkdtemp(prefix="oxap-state-env-")).resolve()
    home, work = root / "home", root / "work"
    trace = pathlib.Path(__file__).resolve().parents[4] / "fixtures" / "valid" / "core-completed.json"
    try:
        (home / ".oapx").mkdir(parents=True)
        (work / ".oapx").mkdir(parents=True)
        environment = {"PATH": "/usr/bin:/bin", "NODE_ENV": "test", "HOME": str(home), "TMPDIR": str(root)}
        done = subprocess.run([str(binary), "validate", str(trace)], stdin=subprocess.DEVNULL, capture_output=True,
                              env=environment, cwd=work, text=True, timeout=30)
        untouched = not (home / ".oxap").exists() and not (work / ".oxap").exists()
        print(f"stateless command over old state: oxap validate exit {done.returncode}, created no .oxap: {untouched}; stderr {done.stderr.strip()!r}")
        return done.returncode == 0 and untouched
    finally:
        shutil.rmtree(root, ignore_errors=True)


def empty_token(binary):
    root = pathlib.Path(tempfile.mkdtemp(prefix="oxap-state-env-"))
    try:
        (root / "home").mkdir()
        environment = {"PATH": "/usr/bin:/bin", "NODE_ENV": "test", "HOME": str(root / "home"), "TMPDIR": str(root),
                       "OXAP_KEYCHAIN_SERVICE": "oxap-probe-" + uuid.uuid4().hex,
                       "OXAP_PROVIDER_SERVICE_URL": "http://127.0.0.1:9", "OXAP_PROVIDER_SERVICE_SECURITY": "loopback",
                       "OXAP_PROVIDER_SERVICE_TOKEN": ""}
        config = root / "server.json"
        config.write_text(json.dumps({"agent": {"stdio": "raw", "adapter": "loop", "adapters": {"loop": {"type": "oxap"}}}}))
        done = subprocess.run([str(binary), "serve", "--config", str(config)], stdin=subprocess.DEVNULL, capture_output=True,
                              env=environment, cwd=root, text=True, timeout=30)
        refused = "InvalidProviderServiceToken" in done.stderr
        print(f"empty new token: exit {done.returncode}, refused as invalid: {refused}")
        return done.returncode != 0 and refused
    finally:
        shutil.rmtree(root, ignore_errors=True)


def main():
    binary = pathlib.Path(sys.argv[1]).resolve()
    assert case(binary, "new home", [".oxap"])[:3] == ("run.completed", {".oxap": 1}, [".oxap"])
    assert legacy_only(binary, "old home", "home")
    assert legacy_only(binary, "old workspace", "workspace")
    assert legacy_stateless(binary)
    assert case(binary, "both", [".oxap", ".oapx"])[:3] == ("run.completed", {".oxap": 1, ".oapx": 0}, [".oapx", ".oxap"])
    both = lambda root: {"OXAP_DEBUG_PROVIDER_PAYLOAD": str(root / "new.payload"), "OAPX_DEBUG_PROVIDER_PAYLOAD": str(root / "old.payload")}
    assert case(binary, "both env names", [".oxap"], both)[3] == ["new.payload"]
    old = lambda root: {"OAPX_DEBUG_PROVIDER_PAYLOAD": str(root / "old.payload")}
    assert case(binary, "old env name", [".oxap"], old)[3] == []
    empty = lambda root: {"OXAP_DEBUG_PROVIDER_PAYLOAD": "", "OAPX_DEBUG_PROVIDER_PAYLOAD": str(root / "old.payload")}
    assert case(binary, "empty new env name", [".oxap"], empty)[3] == []
    retired = {"oapx": {"permission_mode": "ask", "workspace_root": "/"}}
    assert case(binary, "retired oapx metadata", [".oxap"], settings=retired)[:2] == ("run.completed", {".oxap": 1})
    assert empty_token(binary)
    print("ok")

if __name__ == "__main__":
    main()
