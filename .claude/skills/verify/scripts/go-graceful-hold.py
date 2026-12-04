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
    parser.add_argument("--goxap")
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir)
    output.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="oap-go-graceful-hold."))
    history = root / "sessions.jsonl"
    runs = Path(str(history) + ".runs")
    goxap = args.goxap
    if goxap is None:
        goxap = str(root / "goxap")
        built = subprocess.run(["go", "build", "-o", goxap, "./go/cmd/goxap"], capture_output=True, text=True)
        assert built.returncode == 0, built.stderr
    hub = Hub([str(Path(goxap).resolve()), "hub", "--stdio", "--session-history", str(history)], root)
    session = "graceful-hold"
    try:
        reply = hub.call("open", adapter="memory", request=envelope("session.open.request", {"session_id": session}))
        assert reply.get("result", {}).get("type") == "session.open.response", reply
        hub.call("events", session_id=session)

        def submit(delivery, text):
            reply = hub.call("submit", session_id=session, request=envelope("session.message.submit.request", {
                "session_id": session, "delivery": delivery, "messages": [{"role": "user", "content": text}]}))
            assert (reply.get("result") or {}).get("type") == "session.message.submit.response", reply
            return reply["result"]["payload"]["run_id"]

        running = submit("auto", "first")
        hub.event("action.permission.requested", running)
        queued = submit("queue", "keep me")
        answer = hub.call("shutdown", request={"mode": "graceful"})
        announced = next(value for value in hub.event("endpoint.shutdown.started", None).values()
                         if isinstance(value, dict) and value.get("type") == "endpoint.shutdown.started")
        carrier = hub.event("run.cancelled", queued)
        cancelled = next(value for value in carrier.values()
                         if isinstance(value, dict) and value.get("type") == "run.cancelled")
        refused = hub.call("submit", session_id=session, request=envelope("session.message.submit.request", {
            "session_id": session, "delivery": "queue", "messages": [{"role": "user", "content": "too late"}]}))
        reply = hub.call("cancel", session_id=session, request={**envelope("run.cancel.request", {"session_id": session, "run_id": running}), "run_id": running})
        assert "error" not in reply, reply
        hub.event("run.cancelled", running)
    finally:
        code = hub.stop()
    after = records(runs)
    (output / "shutdown-answer.json").write_text(json.dumps(answer, indent=2))
    (output / "run-records.json").write_text(json.dumps(after, indent=2))
    result = answer.get("result") or {}
    actions = [(record["action"], record["run_id"]) for record in after]
    settled = {run for action, run in actions if action == "settled"}
    still_open = [record for record in after if record["action"] == "admitted" and record["run_id"] not in settled]
    print(f"hub exit={code}, running={running}, queued={queued}")
    print(f"shutdown outcome={result.get('outcome')} held={result.get('held')} lost={result.get('lost')}")
    print(f"held run.cancelled payload={cancelled['payload']}")
    print(f"hub stderr={(root / 'hub-stderr.txt').read_text().strip()!r}")
    print(f"endpoint.shutdown.started={announced}")
    print(f"submit after shutdown: {(refused.get('error') or {}).get('code')}")
    print(f"records after exit={len(after)}: {actions}")
    assert code == 0, code
    assert result.get("outcome") == "draining", answer
    assert result.get("held") == [{"session_id": session, "run_id": queued}], answer
    assert not result.get("lost"), answer
    assert announced["payload"] == {"mode": "graceful", "held": [{"session_id": session, "run_id": queued}]}, announced
    assert "sequence" not in announced and "session_id" not in announced, announced
    assert (refused.get("error") or {}).get("code") == "shutting_down", refused
    assert [record["run_id"] for record in still_open] == [queued], actions
    kept = json.loads(still_open[0]["request"])
    assert kept["messages"][0]["content"] == "keep me", kept
    print("PASS")


if __name__ == "__main__":
    main()
