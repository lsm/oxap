#!/usr/bin/env python3
"""Saves always answers from two `oxap serve --config` processes and two Rust processes
into one permissions.json at the same time, and requires every answer to be kept.
Usage: shared-permission-store.py <oxap binary> <permission_save example>."""
import concurrent.futures
import fcntl
import http.server
import importlib.util
import json
import pathlib
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import uuid

spec = importlib.util.spec_from_file_location("wake", pathlib.Path(__file__).with_name("shell-job-wake.py"))
wake = importlib.util.module_from_spec(spec)
spec.loader.exec_module(wake)

ZIG_ANSWERS = 25
EARLIER = {"tool_name": "Shell", "operation": "shell", "command": "touch earlier", "decision": "deny"}


class Model(http.server.BaseHTTPRequestHandler):
    """Asks for the command named by the last user message, then ends the turn."""
    workspace = ""
    log_message = wake.Model.log_message
    do_GET = wake.Model.do_GET
    reply = wake.Model.reply

    def do_POST(self):
        last = json.loads(self.rfile.read(int(self.headers["Content-Length"])))["messages"][-1]
        delta, finish = {"role": "assistant", "content": "ok"}, "stop"
        if last["role"] == "user":
            content = last["content"]
            command = content if isinstance(content, str) else content[-1]["text"]
            arguments = json.dumps({"command": command, "description": "probe", "workspace_root": self.workspace})
            delta = {"role": "assistant", "tool_calls": [{"index": 0, "id": "call_" + uuid.uuid4().hex[:12], "type": "function",
                     "function": {"name": "Shell", "arguments": arguments}}]}
            finish = "tool_calls"
        chunks = [{"choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
                  {"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]}]
        body = "".join("data: " + json.dumps(dict(c, id="probe", object="chat.completion.chunk", model="probe-model")) + "\n\n" for c in chunks)
        self.reply("text/event-stream", (body + "data: [DONE]\n\n").encode())


def answer(hub, command):
    payload = {"session_id": "probe", "delivery": "auto", "messages": [{"role": "user", "content": command}]}
    hub.call("submit", session_id="probe", request=wake.envelope("session.message.submit.request", payload, session_id="probe"))
    _, asked = hub.until(wake.is_type("action.permission.requested", "run.completed", "run.failed"), 30)
    assert asked["type"] == "action.permission.requested", asked
    given = asked["payload"]
    reply = {key: given[key] for key in ("interaction_id", "requested_by", "responded_by", "session_id", "run_id")}
    reply.update(granted=True, choice_id="approve_always")
    hub.call("resolve", session_id="probe", request=wake.envelope("action.permission.resolve.request", reply,
                                                                 session_id="probe", run_id=given["run_id"]))


def settle(hub, timeout=30):
    _, ended = hub.until(wake.is_type("run.completed", "run.failed"), timeout)
    assert ended["type"] == "run.completed", ended


def zig_session(hub, name, start):
    start.wait()
    commands = [f"true {name}-{number}" for number in range(ZIG_ANSWERS)]
    for command in commands:
        answer(hub, command)
        settle(hub)
    return {command: "allow" for command in commands}


def rust_session(process, name, start, stop):
    start.wait()
    saved = {}
    while not stop.is_set():
        command = f"true {name}-{len(saved)}"
        process.stdin.write(command + "\n")
        process.stdin.flush()
        assert process.stdout.readline() == "saved\n", f"{name} could not save"
        saved[command] = "deny"
    return saved


def waits_for_lock(hub, store):
    """Holds the lock Rust takes and requires the Zig save to wait for it."""
    with open(f"{store}.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        answer(hub, "true locked")
        try:
            settle(hub, 2)
            waited = False
        except queue.Empty:
            waited = True
    if waited:
        settle(hub)
    print(f"lock: the Zig save {'waited for it' if waited else 'IGNORED it'}")
    return waited


def main():
    binary, saver = (pathlib.Path(argument).resolve() for argument in sys.argv[1:3])
    root = pathlib.Path(tempfile.mkdtemp(prefix="oxap-shared-permissions-")).resolve()
    home, work = root / "home", root / "work"
    (home / ".oxap").mkdir(parents=True)
    work.mkdir()
    Model.workspace = str(work)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    (home / ".oxap" / "providers.json").write_text(json.dumps({"providers": [{"id": "probe", "api": "openai-completions",
        "base_url": f"http://127.0.0.1:{server.server_address[1]}/v1", "auth": "none", "models": ["probe-model"]}]}))
    (home / ".oxap" / "config.json").write_text(json.dumps({"model": "probe-model", "provider": "probe", "api": "openai-completions", "workspace": str(work)}))
    (root / "hub.json").write_text(json.dumps({"agent": {"stdio": "multi_session", "session_history": "", "adapters": {"loop": {"type": "oxap"}}}}))
    store = home / ".oxap" / "permissions.json"
    store.write_text(json.dumps({"decisions": [EARLIER]}))
    environment = {"PATH": "/usr/bin:/bin", "HOME": str(home), "TMPDIR": str(root), "OXAP_KEYCHAIN_SERVICE": "oxap-probe-" + uuid.uuid4().hex}
    hubs, savers, stop = [], [], threading.Event()
    try:
        for _ in range(2):
            hub = wake.Hub(binary, root, environment, work)
            hubs.append(hub)
            metadata = {"oxap": {"permission_mode": "ask", "workspace_root": str(work)}}
            hub.call("open", adapter="loop", request=wake.envelope("session.open.request", {"session_id": "probe", "metadata": metadata}))
            hub.call("events", session_id="probe")
            savers.append(subprocess.Popen([saver, store], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=environment, text=True))
        waited = waits_for_lock(hubs[0], store)
        start = threading.Barrier(4)
        expected = {"touch earlier": "deny", "true locked": "allow"}
        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            rust = [pool.submit(rust_session, process, f"rust{i}", start, stop) for i, process in enumerate(savers)]
            zig = [pool.submit(zig_session, hub, f"zig{i}", start) for i, hub in enumerate(hubs)]
            try:
                for session in zig:
                    expected.update(session.result())
            finally:
                stop.set()
            for session in rust:
                expected.update(session.result())
        saved = {entry["command"]: entry["decision"] for entry in json.loads(store.read_text())["decisions"]}
        lost = [command for command in expected if saved.get(command) != expected[command]]
        zig_lost = sum(command.startswith("true zig") for command in lost)
        print(f"answers: {len(expected)} given, {len(lost)} lost ({zig_lost} Zig, {len(lost) - zig_lost} other)")
        passed = waited and saved == expected
        print("PASS" if passed else "FAIL")
        return not passed
    finally:
        for process in savers + [hub.process for hub in hubs]:
            process.terminate()
            process.wait(timeout=10)
        server.shutdown()
        server.server_close()
        shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
