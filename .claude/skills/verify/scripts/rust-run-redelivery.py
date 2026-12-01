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
    return {"protocol": "open-agent-protocol", "version": "0.1",
            "profile": "open-agent-protocol.agent-control-core", "type": kind,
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
    parser.add_argument("--hub", required=True)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir)
    output.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="oap-run-redelivery."))
    history = root / "sessions.jsonl"
    runs = Path(str(history) + ".runs")
    hub = Hub([str(Path(args.hub).resolve()), "serve", "--stdio", "--session-history", str(history)], root)
    session = "run-redelivery"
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
        crashed = runs.read_bytes()
        for run in (queued, running):
            reply = hub.call("cancel", session_id=session, request={**envelope("run.cancel.request", {"session_id": session, "run_id": run}), "run_id": run})
            assert "error" not in reply, reply
            hub.event("run.cancelled", run)
        reply = hub.call("close", session_id=session)
        assert "error" not in reply, reply
        runs.write_bytes(crashed)
        reply = hub.call("open", adapter="memory", request=envelope("session.open.request", {"session_id": session, "reopen": True, "subscribe": True}))
        assert reply.get("result", {}).get("type") == "session.open.response", reply
        reopened = reply["result"]["payload"]
        recovery = reopened.get("recovery") or {}
        carrier = ((recovery.get("redelivered_runs") or [{}])[0]).get("run_id")
        while_redelivered = records(runs)
        hub.event("action.permission.requested", carrier)
        answered = next(at for at, line in enumerate(hub.seen) if line is reply)
        started = hub.seen.index(hub.event("run.started", carrier))
        reply = hub.call("cancel", session_id=session, request={**envelope("run.cancel.request", {"session_id": session, "run_id": carrier}), "run_id": carrier})
        assert "error" not in reply, reply
        hub.event("run.cancelled", carrier)
        after = records(runs)
    finally:
        code = hub.stop()
    (output / "reopen-state.json").write_text(json.dumps(reopened, indent=2))
    (output / "while-redelivered.json").write_text(json.dumps(while_redelivered, indent=2))
    (output / "after-settled.json").write_text(json.dumps(after, indent=2))
    actions = [(record["action"], record["run_id"], record.get("replaces", ""), record.get("root", ""))
               for record in while_redelivered]
    prompt = json.loads(while_redelivered[-1]["request"]) if while_redelivered else None
    print(f"hub exit={code}, running={running}, queued={queued}, carrier={carrier}")
    print(f"reopen status={reopened.get('status')} active_runs={reopened.get('active_runs')}")
    print(f"interrupted_runs={recovery.get('interrupted_runs')}")
    print(f"redelivered_runs={recovery.get('redelivered_runs')}")
    print(f"records after reopen={len(while_redelivered)}: {actions}")
    print(f"records after the carrier settled={len(after)}")
    print(f"stdout line of the reopen response={answered}, of the carrier's run.started={started}")
    assert code == 0, code
    assert recovery.get("interrupted_runs") == [
        {"run_id": running, "cause": "restart", "settled_by": "inferred"}], recovery
    assert recovery.get("redelivered_runs") == [
        {"previous_run_id": queued, "run_id": carrier, "root_run_id": queued}], recovery
    assert carrier not in (None, queued, running), carrier
    assert answered < started, (answered, started)
    assert reopened.get("status") == "queued", reopened
    assert [(run["run_id"], run["status"], run.get("queue_position")) for run in reopened.get("active_runs") or []] == [
        (carrier, "queued", 1)], reopened
    assert actions[0] == ("admitted", carrier, queued, queued), actions
    assert prompt and prompt["messages"][0]["content"] == "second", prompt
    assert after == [], after
    print("PASS")


if __name__ == "__main__":
    main()
