from importlib import import_module
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile

envelope = import_module("rust-stdio-submit").envelope


def check(process, home):
    events = []

    def receive():
        assert select.select([process.stdout], [], [], 15)[0], "Rust hub did not reply"
        line = json.loads(process.stdout.readline())
        print(json.dumps(line, sort_keys=True))
        return line

    def record(line):
        if line.get("event") == "envelope" and line["envelope"].get("sequence"):
            events.append(line["envelope"])

    def call(ident, op, **fields):
        request = {"id": ident, "op": op, **fields}
        process.stdin.write(json.dumps(request).encode() + b"\n")
        while True:
            line = receive()
            if "ok" in line:
                assert line["id"] == ident and line["ok"], line
                return line["result"]
            record(line)

    call(1, "open", adapter="claude", request=envelope(
        "session.open.request", "open"))
    call(5, "events", session_id="s")
    submission = call(2, "submit", session_id="s", request=envelope(
        "session.message.submit.request", "submit", delivery="auto",
        messages=[{"role": "user", "content": "hello"}]))
    terminals = {"run.completed", "run.failed", "run.cancelled"}
    while not events or events[-1]["type"] not in terminals:
        record(receive())
    state = call(3, "state", session_id="s")
    call(4, "close", session_id="s")
    process.stdin.close()
    code = process.wait(timeout=15)
    for line in process.stdout:
        record(json.loads(line))
    assert [event["type"] for event in events] == [
        "run.started", "action.call.requested", "action.call.started",
        "user.input.requested", "run.status.updated", "run.compaction.started",
        "action.call.cancelled", "user.input.resolved", "run.compaction.ended",
        "run.completed",
    ], events
    assert all(event["run_id"] == submission["run_id"]
               and event["sequence"] == index for index, event in enumerate(events, 1))
    assert events[6]["in_reply_to"] == events[2]["id"]
    assert events[7]["in_reply_to"] == events[3]["id"]
    assert events[7]["payload"]["status"] == "cancelled"
    ended = events[8]["payload"]
    assert ended["compaction_id"] == events[5]["payload"]["compaction_id"]
    assert ended["outcome"] == "failed"
    assert ended["error"]["code"] == "claude_compaction_unreported"
    assert state["type"] == "session.state.response", state
    assert state["payload"]["status"] == "idle", state
    assert state["payload"]["transcript_cursor"] == "10", state
    assert code == 0 and (home / "eof").is_file(), code
    print(f"Rust hub exit {code}; checked {len(events)} ordered events and one native reply")


def main():
    binary = Path(sys.argv[1]).resolve()
    repo = Path(__file__).resolve().parents[4]
    catalog = json.loads((repo / "harnesses/claude-code.json").read_text())
    corpus = next(item["corpus"] for item in catalog["versions"] if item["status"] == "current")
    with tempfile.TemporaryDirectory(prefix="oxap-claude-terminal.") as directory:
        home = Path(directory).resolve()
        env = {
            "PATH": os.environ["PATH"], "HOME": str(home), "TMPDIR": str(home), "NODE_ENV": "test",
            "MODE": "admission-terminal-cleanup",
            "FIXTURE": str(repo / corpus / "admission-corroboration/native.jsonl"),
        }
        config = home / "hub.json"
        config.write_text(json.dumps({"adapters": {"claude": {
            "type": "claude",
            "executable": str(repo / "rust/adapter/claude/tests/session_open_peer.py"),
            "model": "claude-test", "unrestricted_tools": True, "working_directory": str(home),
            "environment": list(env),
        }}}))
        with subprocess.Popen(
            [binary, "serve", "--stdio", f"--config={config}"],
            cwd=home, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
        ) as process:
            try:
                check(process, home)
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=15)


if __name__ == "__main__":
    main()
