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
    for line in path.read_text().replace("\x00", "").splitlines():
        checksum, payload = line.split(" ", 1)
        assert f"{zlib.crc32(payload.encode()):08x}" == checksum, f"torn record: {line}"
        kept.append(json.loads(payload))
    return kept


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--hub", required=True)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir)
    output.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="oap-run-withdraw."))
    history = root / "sessions.jsonl"
    runs = Path(str(history) + ".runs")
    hub = Hub([str(Path(args.hub).resolve()), "serve", "--stdio", "--session-history", str(history)], root)
    session = "run-withdraw"
    try:
        reply = hub.call("open", adapter="memory", request=envelope("session.open.request", {"session_id": session}))
        assert reply.get("result", {}).get("type") == "session.open.response", reply
        hub.call("events", session_id=session)

        def submit(delivery, text):
            reply = hub.call("submit", session_id=session, request=envelope("session.message.submit.request", {
                "session_id": session, "delivery": delivery, "messages": [{"role": "user", "content": text}]}))
            assert (reply.get("result") or {}).get("type") == "session.message.submit.response", reply
            return reply["result"]["payload"]["run_id"]

        def cancel(run):
            reply = hub.call("cancel", session_id=session, request={**envelope("run.cancel.request", {"session_id": session, "run_id": run}), "run_id": run})
            assert "error" not in reply, reply
            hub.event("run.cancelled", run)

        running = submit("auto", "first")
        hub.event("action.permission.requested", running)
        withdrawn = submit("queue", "withdraw me")
        crashed = runs.read_bytes()
        for run in (withdrawn, running):
            cancel(run)
        reply = hub.call("close", session_id=session)
        assert "error" not in reply, reply
        runs.write_bytes(crashed)

        def reopen(named):
            return hub.call("open", adapter="memory", request=envelope("session.open.request", {
                "session_id": session, "reopen": True, "withdraw_held": named}))

        refused = reopen(["run-never-admitted"])
        unchanged = runs.read_bytes() == crashed
        reply = reopen([withdrawn])
        assert reply.get("result", {}).get("type") == "session.open.response", reply
        reopened = reply["result"]["payload"]
        recovery = reopened.get("recovery") or {}
        pairs = recovery.get("redelivered_runs") or []
        after = records(runs)
        reply = hub.call("close", session_id=session)
        assert "error" not in reply, reply
    finally:
        code = hub.stop()
    (output / "refused.json").write_text(json.dumps(refused, indent=2))
    (output / "reopen-state.json").write_text(json.dumps(reopened, indent=2))
    (output / "after-reopen.json").write_text(json.dumps(after, indent=2))
    actions = [(record["action"], record["run_id"]) for record in after]
    error = refused.get("error") or {}
    print(f"hub exit={code}, running={running}, withdrawn={withdrawn}")
    print(f"unknown withdrawal: code={error.get('code')} message={error.get('message')!r} run file unchanged={unchanged}")
    print(f"reopen status={reopened.get('status')} active_runs={reopened.get('active_runs')}")
    print(f"redelivered_runs={pairs}")
    print(f"records after reopen={len(after)}: {actions}")
    assert code == 0, code
    assert error.get("code") == "invalid_request" and "run-never-admitted" in error.get("message", ""), refused
    assert unchanged, "a refused reopen touched the run file"
    assert pairs == [{"previous_run_id": withdrawn, "root_run_id": withdrawn, "withdrawn": True}], pairs
    assert recovery.get("interrupted_runs") == [
        {"run_id": running, "cause": "restart", "settled_by": "inferred"}], recovery
    assert reopened.get("status") == "idle", reopened
    assert not reopened.get("active_runs"), reopened
    settled = {run for action, run in actions if action == "settled"}
    still_open = [run for action, run in actions if action == "admitted" and run not in settled]
    assert still_open == [], actions
    print("PASS")


if __name__ == "__main__":
    main()
