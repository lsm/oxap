import argparse
import json
import os
from pathlib import Path
import queue
import subprocess
import tempfile
import threading
import uuid
import zlib


def envelope(kind, payload):
    return {"protocol": "oxap", "version": "0.2",
            "profile": "oxap.agent-control-core", "type": kind,
            "id": str(uuid.uuid4()), "session_id": payload["session_id"], "payload": payload}


class Hub:
    def __init__(self, command, root):
        self.errors = (root / "hub-stderr.txt").open("w")
        (root / "home").mkdir()
        env = {"PATH": os.environ["PATH"], "HOME": str(root / "home"), "NODE_ENV": "test"}
        self.process = subprocess.Popen(command, cwd=Path.cwd(), env=env, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=self.errors, text=True)
        self.lines = queue.Queue()
        self.seen = []
        self.number = 0
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.process.stdout:
            self.lines.put(json.loads(line))
        self.lines.put(None)

    def call(self, op, **fields):
        self.number += 1
        self.process.stdin.write(json.dumps({"id": self.number, "op": op, **fields}) + "\n")
        self.process.stdin.flush()
        return self.until(lambda line: line.get("id") == self.number)

    def until(self, match):
        for line in self.seen:
            if match(line):
                return line
        while True:
            line = self.lines.get(timeout=60)
            assert line is not None, "hub exited; inspect hub-stderr.txt"
            self.seen.append(line)
            if match(line):
                return line

    def event(self, kind, run):
        def carried(line):
            return any(isinstance(value, dict) and value.get("type") == kind and value.get("run_id") == run
                       for value in line.values())
        return self.until(carried)

    def stop(self):
        self.process.stdin.close()
        code = self.process.wait(timeout=30)
        self.errors.close()
        return code


def records(path):
    if not path.exists():
        return []
    kept = []
    for line in path.read_text().splitlines():
        checksum, payload = line.split(" ", 1)
        assert f"{zlib.crc32(payload.encode()):08x}" == checksum, f"torn record: {line}"
        kept.append(json.loads(payload))
    return kept


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--oxap", default="zig/zig-out/bin/oxap")
    parser.add_argument("--shutdown", action="store_true")
    arguments = parser.parse_args()
    output = Path(arguments.output_dir)
    output.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="oap-run-records."))
    history = root / "sessions.jsonl"
    runs = Path(str(history) + ".runs")
    config = root / "server.json"
    config.write_text(json.dumps({"agent": {"stdio": "multi_session", "session_history": str(history),
                                            "adapters": {"memory": {"type": "memory"}}}}))
    hub = Hub([str(Path(arguments.oxap).resolve()), "serve", "--config", str(config)], root)
    session = "run-records"
    try:
        reply = hub.call("open", adapter="memory", request=envelope("session.open.request", {"session_id": session}))
        assert reply.get("result", {}).get("type") == "session.open.response", reply
        hub.call("events", session_id=session)

        def submit(delivery, text):
            reply = hub.call("submit", session_id=session, request=envelope("session.message.submit.request", {
                "session_id": session, "delivery": delivery, "messages": [{"role": "user", "content": text}]}))
            assert reply.get("result", {}).get("type") == "session.message.submit.response", reply
            return reply["result"]["payload"]["run_id"]

        running = submit("auto", "first")
        hub.event("action.permission.requested", running)
        queued = submit("queue", "second")
        while_open = records(runs)
        if arguments.shutdown:
            reply = hub.call("shutdown", request={"mode": "graceful"})
            assert reply.get("result", {}).get("outcome") == "draining", reply
            assert reply["result"].get("held") == [{"session_id": session, "run_id": queued}], reply
            assert "lost" not in reply["result"], reply
            announced = hub.until(lambda line: (line.get("envelope") or {}).get("type") == "endpoint.shutdown.started")["envelope"]
            print(f"endpoint.shutdown.started={announced}")
            assert announced["payload"] == {"mode": "graceful", "held": [{"session_id": session, "run_id": queued}]}, announced
            assert "sequence" not in announced and "session_id" not in announced, announced
            hub.event("run.cancelled", queued)
        else:
            for run in (queued, running):
                reply = hub.call("cancel", session_id=session, request={**envelope("run.cancel.request", {"session_id": session, "run_id": run}), "run_id": run})
                assert "error" not in reply, reply
                hub.event("run.cancelled", run)
    finally:
        code = hub.stop()
    after = records(runs)
    (output / "while-open.json").write_text(json.dumps(while_open, indent=2))
    (output / "after-exit.json").write_text(json.dumps(after, indent=2))
    actions = [(record["action"], record["run_id"]) for record in while_open]
    print(f"hub exit={code}")
    print(f"records while open={len(while_open)}: {actions}")
    prompt = next((json.loads(r["request"]) for r in while_open if r["run_id"] == queued and r.get("request")), None)
    assert code == 0, code
    assert actions == [("admitted", running), ("started", running), ("admitted", queued)], actions
    assert prompt and prompt["messages"][0]["content"] == "second", prompt
    settled = {record["run_id"] for record in after if record["action"] == "settled"}
    still_open = sorted({record["run_id"] for record in after} - settled)
    print(f"runs open after the hub exited={still_open}")
    assert still_open == (sorted([running, queued]) if arguments.shutdown else []), after
    print("PASS")


if __name__ == "__main__":
    main()
