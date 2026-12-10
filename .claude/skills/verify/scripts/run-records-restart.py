import argparse
from contextlib import ExitStack
import importlib.util
import json
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import time


HERE = Path(__file__).resolve().parent
FIXTURE = HERE / "deepseek-native-resume.py"
spec = importlib.util.spec_from_file_location("deepseek_native_resume", FIXTURE)
resume = importlib.util.module_from_spec(spec)
spec.loader.exec_module(resume)


def started_calls(hub, count):
    deadline = time.monotonic() + 30
    seen = [line["envelope"]["type"] for line in hub.seen if "envelope" in line]
    while seen.count("action.call.started") < count:
        try:
            line = hub.lines.get(timeout=max(0.1, deadline - time.monotonic()))
        except queue.Empty as err:
            raise AssertionError(f"tool calls were not delivered: {seen}") from err
        assert line is not None, "hub exited before the tool calls"
        hub.seen.append(line)
        if "envelope" in line:
            seen.append(line["envelope"]["type"])


def left_open(text):
    records = [json.loads(line.split(" ", 1)[1]) for line in text.splitlines()]
    settled = {record["run_id"] for record in records if record["action"] == "settled"}
    return sorted({record["run_id"] for record in records} - settled)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--hub", type=Path)
    parser.add_argument("--rust-hub", type=Path)
    args = parser.parse_args()
    args.output_dir.mkdir(parents=True, exist_ok=True)
    with ExitStack() as cleanup:
        root = Path(tempfile.mkdtemp(prefix="oap-run-restart."))
        (root / "home").mkdir()
        store = root / "store"
        store.mkdir()
        if args.hub is None and args.rust_hub is None:
            goxap = root / "goxap"
            built = subprocess.run(["go", "build", "-o", str(goxap), "./go/cmd/goxap"], capture_output=True, text=True)
            assert built.returncode == 0, built.stderr
        launcher = root / "dsh"
        launcher.write_text(f"#!/bin/sh\nexec {sys.executable} -I {FIXTURE} --runtime {store}\n")
        launcher.chmod(0o700)
        registry = {"adapters": {"deepseek": {
            "type": "deepseek", "executable": str(launcher), "working_directory": str(root),
            "provider": "fixture-provider", "model": resume.PRO, "environment": ["PATH"]}}}
        history = root / "history.jsonl"
        if args.hub:
            registry = {"agent": {"stdio": "multi_session", "session_history": str(history), **registry}}
            command = [str(args.hub.resolve()), "serve", "--config", str(root / "hub.json")]
        else:
            hub = [str(args.rust_hub.resolve())] if args.rust_hub else [str(goxap)]
            command = [*hub, "serve", "--stdio", "--config", str(root / "hub.json"), "--session-history", str(history)]
        (root / "hub.json").write_text(json.dumps(registry))

        first = resume.Hub(command, root, "first")
        cleanup.callback(first.cleanup)
        resume.opened(first, "s1")
        native = resume.link(first, "s1")
        assert first.call("events", session_id="s1")["ok"]
        reply = first.call("submit", session_id="s1", request=resume.envelope("session.message.submit.request", {
            "session_id": "s1", "delivery": "auto", "messages": [{"role": "user", "content": resume.INTERRUPTED}]}))
        assert reply["ok"], reply
        cut = reply["result"]["payload"]["run_id"]
        started_calls(first, 3)
        first.process.kill()
        killed = first.process.wait(timeout=15)
        resume.wait_for_lease_release(store, native)
        before = Path(str(history) + ".runs").read_text()

        second = resume.Hub(command, root, "second")
        cleanup.callback(second.cleanup)
        reopened = resume.opened(second, "s1", reopen=True)
        recovery = reopened.get("recovery") or {}
        after = Path(str(history) + ".runs").read_text()
        assert second.call("events", session_id="s1")["ok"]
        followup = second.call("submit", session_id="s1", request=resume.envelope("session.message.submit.request", {
            "session_id": "s1", "delivery": "auto", "messages": [{"role": "user", "content": "after the restart"}]}))
        assert followup["ok"], followup
        later = followup["result"]["payload"]["run_id"]
        second.completed("s1")
        closed = second.call("close", session_id="s1")
        again = resume.opened(second, "s1", reopen=True)
        second.stop()

    (args.output_dir / "reopen-state.json").write_text(json.dumps(reopened, indent=2))
    (args.output_dir / "second-reopen-state.json").write_text(json.dumps(again, indent=2))
    (args.output_dir / "runs-before.txt").write_text(before)
    (args.output_dir / "runs-after.txt").write_text(after)
    print(f"first hub killed exit={killed}, run cut off={cut}")
    print(f"run records before reopen={len(before.splitlines())}, after reopen={len(after.splitlines())}")
    print(f"interrupted_runs={recovery.get('interrupted_runs')}")
    print(f"run after the restart={later}")
    print(f"second reopen interrupted_runs={(again.get('recovery') or {}).get('interrupted_runs')}")
    assert killed == -9, killed
    assert len(before.splitlines()) == 2, before
    assert recovery.get("recovered") is True, recovery
    assert recovery.get("interrupted_runs") == [{"run_id": cut, "cause": "restart", "settled_by": "inferred"}], recovery
    assert all(run.get("run_id") != cut for run in reopened.get("active_runs") or []), reopened
    assert left_open(after) == [], after
    assert later != cut, f"the restarted hub reused the id {cut} of the run the restart cut off"
    assert closed.get("ok"), closed
    assert not (again.get("recovery") or {}).get("interrupted_runs"), again
    print("PASS")


if __name__ == "__main__":
    main()
