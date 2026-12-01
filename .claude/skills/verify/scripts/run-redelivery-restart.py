import argparse
from contextlib import ExitStack, suppress
import http.server
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile
import threading
import time


ROOT = Path(__file__).resolve().parents[4]
PROFILE = "open-agent-protocol.agent-control-core"
NATIVE = "ses_fake00000000000000"
INFO = {"id": NATIVE, "projectID": "prj_fake", "model": {"id": "fixture", "providerID": "fixture"},
        "time": {"created": 1, "updated": 1}}
HOLD = "keep working until the hub dies"
QUEUED = "queued before the crash"


class OpenCode(http.server.BaseHTTPRequestHandler):
    def send_json(self, obj):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(json.dumps(obj).encode())

    def do_GET(self):
        server = self.server
        if self.path == "/api/event":
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            self.event({"id": "evt_connected", "type": "server.connected", "data": {}})
            sent = len(server.events)
            with suppress(BrokenPipeError, ConnectionResetError):
                while not server.closing.is_set():
                    with server.changed:
                        server.changed.wait_for(lambda: len(server.events) > sent or server.closing.is_set(), 0.5)
                        fresh = server.events[sent:]
                    for event in fresh:
                        self.event(event)
                    sent += len(fresh)
        elif self.path == f"/api/session/{NATIVE}":
            self.send_json({"data": INFO})
        elif self.path == "/api/session/active":
            self.send_json({"data": {}})
        else:
            server.unknown.append(f"GET {self.path}")
            self.send_error(404)

    def do_POST(self):
        server = self.server
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])) or b"{}")
        if self.path == "/api/session":
            self.send_json({"data": INFO})
        elif self.path == f"/api/session/{NATIVE}/prompt":
            server.prompts.append({"text": request["text"], "delivery": request["delivery"]})
            self.send_json({"data": {"id": request["id"], "sessionID": NATIVE, "time": {"created": 1},
                                     "type": "user", "payload": {"text": request["text"]},
                                     "delivery": request["delivery"]}})
            if request["text"] == HOLD:
                self.emit(("inbox.delivered", {"inboxID": request["id"]}), ("step.started", {
                    "agent": "build", "model": {"id": "fixture", "providerID": "fixture"}, "started": 1}))
            elif server.hub == "second":
                self.emit(("inbox.delivered", {"inboxID": request["id"]}), ("step.started", {
                    "agent": "build", "model": {"id": "fixture", "providerID": "fixture"}, "started": 1}),
                    ("text.ended", {"ordinal": 0, "text": "re-delivered"}),
                    ("step.ended", {"finish": "stop", "cost": 0, "tokens": {
                        "input": 1, "output": 1, "reasoning": 0, "cache": {"read": 0, "write": 0}}}),
                    ("execution.succeeded", {}))
        else:
            server.unknown.append(f"POST {self.path}")
            self.send_error(404)

    def emit(self, *items):
        server = self.server
        with server.changed:
            for kind, data in items:
                server.seq += 1
                if kind not in ("inbox.delivered", "execution.succeeded"):
                    data["assistantMessageID"] = f"msg_a{len(server.prompts)}"
                server.events.append({"id": f"evt_{server.seq}", "created": server.seq, "type": f"session.{kind}",
                                      "data": {"sessionID": NATIVE, **data},
                                      "durable": {"aggregateID": NATIVE, "seq": server.seq, "version": 1}})
            server.changed.notify_all()

    def event(self, event):
        self.wfile.write(f"data: {json.dumps(event)}\n\n".encode())
        self.wfile.flush()

    def log_message(self, *_):
        pass


def envelope(kind, **payload):
    return {"type": kind, "id": f"{kind}-{time.monotonic_ns()}", "protocol": "open-agent-protocol",
            "version": "0.1", "profile": PROFILE, "session_id": "s1", "payload": {"session_id": "s1", **payload}}


class Hub:
    def __init__(self, command, root, label, evidence):
        self.process = subprocess.Popen(command, cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=(evidence / f"{label}.stderr").open("wb"), bufsize=0,
                                        env={"HOME": str(root), "TMPDIR": str(root), "PATH": os.defpath,
                                             "NODE_ENV": "test"})
        self.trace = (evidence / f"{label}.jsonl").open("wb")
        self.buffered = b""
        self.frames = []
        self.next = 0

    def read(self, deadline):
        while b"\n" not in self.buffered:
            ready = select.select([self.process.stdout], [], [], max(0, deadline - time.monotonic()))[0]
            assert ready, "hub timed out"
            chunk = os.read(self.process.stdout.fileno(), 65536)
            assert chunk, f"hub closed output (exit={self.process.poll()})"
            self.buffered += chunk
        line, self.buffered = self.buffered.split(b"\n", 1)
        self.trace.write(line + b"\n")
        self.trace.flush()
        frame = json.loads(line)
        self.frames.append(frame)
        return frame

    def call(self, op, **fields):
        self.next += 1
        self.process.stdin.write((json.dumps({"id": self.next, "op": op, **fields}) + "\n").encode())
        deadline = time.monotonic() + 30
        while True:
            frame = self.read(deadline)
            if frame.get("id") == self.next and "event" not in frame:
                assert frame.get("ok"), frame
                return frame["result"]

    def envelopes(self, until):
        deadline = time.monotonic() + 30
        seen = [frame["envelope"] for frame in self.frames if frame.get("event") == "envelope"]
        while not until(seen):
            frame = self.read(deadline)
            if frame.get("event") == "envelope":
                seen.append(frame["envelope"])
        return seen


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", required=True, type=Path)
    args = parser.parse_args()
    out = args.output_dir.resolve()
    out.mkdir(parents=True, exist_ok=True)
    with ExitStack() as cleanup, http.server.ThreadingHTTPServer(("127.0.0.1", 0), OpenCode) as server:
        server.events, server.prompts, server.unknown, server.seq = [], [], [], 0
        server.changed, server.closing, server.hub = threading.Condition(), threading.Event(), "first"
        threading.Thread(target=server.serve_forever, daemon=True).start()
        cleanup.callback(server.closing.set)
        root = Path(tempfile.mkdtemp(prefix="oap-redelivery.")).resolve()
        goap = root / "goap"
        built = subprocess.run(["go", "build", "-o", str(goap), "./go/cmd/goap"], cwd=ROOT, capture_output=True, text=True)
        assert built.returncode == 0, built.stderr
        (root / "hub.json").write_text(json.dumps({"adapters": {"opencode": {
            "type": "opencode", "working_directory": str(root), "endpoint": f"http://127.0.0.1:{server.server_port}"}}}))
        history = root / "history.jsonl"
        runs = Path(f"{history}.runs")
        command = [str(goap), "hub", "--stdio", "--config", str(root / "hub.json"), "--session-history", str(history)]

        first = Hub(command, root, "first", out)
        cleanup.callback(lambda: first.process.poll() is None and first.process.kill())
        first.call("open", adapter="opencode", request=envelope("session.open.request"))
        first.call("events", session_id="s1")
        running = first.call("submit", session_id="s1", request=envelope(
            "session.message.submit.request", delivery="auto", messages=[{"role": "user", "content": HOLD}]))["payload"]
        first.envelopes(lambda seen: any(e["type"] == "run.started" for e in seen))
        queued = first.call("submit", session_id="s1", request=envelope(
            "session.message.submit.request", delivery="queue", messages=[{"role": "user", "content": QUEUED}]))["payload"]
        first.process.kill()
        killed = first.process.wait(timeout=15)
        before = runs.read_text()

        server.hub = "second"
        second = Hub(command, root, "second", out)
        cleanup.callback(lambda: second.process.poll() is None and second.process.kill())
        reopened = second.call("open", adapter="opencode", request=envelope("session.open.request", reopen=True))["payload"]
        second.call("events", session_id="s1", after=0)
        recovery = reopened.get("recovery") or {}
        carrier = ((recovery.get("redelivered_runs") or [{}])[0]).get("run_id")
        events = second.envelopes(lambda seen: any(e["type"] == "run.completed" for e in seen))
        deadline = time.monotonic() + 10
        while (settled := runs.read_text()) and time.monotonic() < deadline:
            time.sleep(0.05)
        second.process.stdin.close()
        stopped = second.process.wait(timeout=15)

    (out / "reopen-state.json").write_text(json.dumps(reopened, indent=2))
    (out / "runs-before.txt").write_text(before)
    (out / "runs-after.txt").write_text(settled)
    print(f"first hub killed exit={killed}, running={running['run_id']} ({running['admission']}), "
          f"queued={queued['run_id']} ({queued['admission']})")
    print(f"run records before reopen={len(before.splitlines())}, after the re-delivered run={len(settled.splitlines())}")
    print(f"reopen status={reopened.get('status')} active_runs={reopened.get('active_runs')}")
    print(f"interrupted_runs={recovery.get('interrupted_runs')}")
    print(f"redelivered_runs={recovery.get('redelivered_runs')}")
    print(f"prompts the server saw={server.prompts}")
    print(f"second hub events={[(e['type'], e.get('run_id')) for e in events]}, exit={stopped}")
    assert killed == -9, killed
    assert queued["admission"] == "queued", queued
    assert len(before.splitlines()) == 3, before
    assert recovery.get("interrupted_runs") == [
        {"run_id": running["run_id"], "cause": "restart", "settled_by": "inferred"}], recovery
    assert recovery.get("redelivered_runs") == [
        {"previous_run_id": queued["run_id"], "run_id": carrier, "root_run_id": queued["run_id"]}], recovery
    assert carrier not in (None, queued["run_id"], running["run_id"]), carrier
    assert reopened.get("status") == "queued", reopened
    assert [(run["run_id"], run["status"]) for run in reopened.get("active_runs") or []] == [(carrier, "queued")], reopened
    assert server.prompts[-1] == {"text": QUEUED, "delivery": "queue"} and len(server.prompts) == 3, server.prompts
    assert [e["type"] for e in events][0] == "run.started" and events[0]["run_id"] == carrier, events
    assert events[-1]["type"] == "run.completed" and events[-1]["run_id"] == carrier, events
    assert settled == "", settled
    assert stopped == 0, stopped
    assert not server.unknown, server.unknown
    print("PASS")


if __name__ == "__main__":
    main()
