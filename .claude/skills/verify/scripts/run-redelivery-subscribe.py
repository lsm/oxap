import argparse
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile
import time
import zlib


ROOT = Path(__file__).resolve().parents[4]
PROFILE = "open-agent-protocol.agent-control-core"


def envelope(kind, **payload):
    return {"type": kind, "id": f"{kind}-{time.monotonic_ns()}", "protocol": "open-agent-protocol",
            "version": "0.1", "profile": PROFILE, "session_id": "s1", "payload": {"session_id": "s1", **payload}}


def framed(record):
    payload = json.dumps(record, separators=(",", ":"))
    return f"{zlib.crc32(payload.encode()):08x} {payload}\n"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output-dir", required=True, type=Path)
    args = parser.parse_args()
    out = args.output_dir.resolve()
    out.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="oap-redelivery-subscribe.")).resolve()
    goap = root / "goap"
    built = subprocess.run(["go", "build", "-o", str(goap), "./go/cmd/goap"], cwd=ROOT, capture_output=True, text=True)
    assert built.returncode == 0, built.stderr
    (root / "hub.json").write_text(json.dumps({"adapters": {"memory": {"type": "memory"}}}))
    history = root / "history.jsonl"
    runs = Path(f"{history}.runs")
    hub = subprocess.Popen([str(goap), "hub", "--stdio", "--config", str(root / "hub.json"),
                            "--session-history", str(history)], cwd=root, stdin=subprocess.PIPE,
                           stdout=subprocess.PIPE, stderr=(out / "hub.stderr").open("wb"), bufsize=0,
                           env={"HOME": str(root), "TMPDIR": str(root), "PATH": os.defpath, "NODE_ENV": "test"})
    trace = (out / "hub.jsonl").open("wb")
    buffered = b""
    frames = []

    def read(deadline):
        nonlocal buffered
        while b"\n" not in buffered:
            ready = select.select([hub.stdout], [], [], max(0, deadline - time.monotonic()))[0]
            if not ready:
                return None
            chunk = os.read(hub.stdout.fileno(), 65536)
            assert chunk, f"hub closed output (exit={hub.poll()})"
            buffered += chunk
        line, buffered = buffered.split(b"\n", 1)
        trace.write(line + b"\n")
        frame = json.loads(line)
        frames.append(frame)
        return frame

    def call(id_, op, **fields):
        hub.stdin.write((json.dumps({"id": id_, "op": op, **fields}) + "\n").encode())
        deadline = time.monotonic() + 30
        while True:
            frame = read(deadline)
            assert frame is not None, f"no answer to {op}"
            if frame.get("id") == id_ and "event" not in frame:
                assert frame.get("ok"), frame
                return frame["result"]

    try:
        call(1, "open", adapter="memory", request=envelope("session.open.request"))
        call(2, "close", session_id="s1")
        prompt = {"session_id": "s1", "messages": [{"role": "user", "content": "kept"}], "delivery": "queue"}
        with runs.open("a") as store:
            store.write(framed({"action": "admitted", "time_ms": 1, "session_id": "s1", "run_id": "run-kept",
                                "request": json.dumps(prompt)}))
        reopened = call(3, "open", adapter="memory", request=envelope("session.open.request", reopen=True, subscribe=True))
        deadline = time.monotonic() + 10
        streamed = []
        while time.monotonic() < deadline and not any(f.get("envelope", {}).get("type") == "run.started" for f in streamed):
            frame = read(deadline)
            if frame is None:
                break
            if frame.get("event") == "envelope" and frame.get("id") == 3:
                streamed.append(frame)
    finally:
        hub.kill()
        hub.wait(timeout=15)
        trace.close()

    payload = reopened["payload"]
    pairs = (payload.get("recovery") or {}).get("redelivered_runs") or []
    carrier = pairs[0].get("run_id") if pairs else None
    first = streamed[0]["envelope"] if streamed else {}
    (out / "reopen-state.json").write_text(json.dumps(reopened, indent=2))
    print(f"redelivered_runs={pairs}")
    print(f"open-time subscription envelopes={[(f['envelope']['type'], f['envelope'].get('sequence')) for f in streamed]}")
    assert carrier and carrier != "run-kept", pairs
    assert first.get("type") == "run.started" and first.get("run_id") == carrier and first.get("sequence") == 1, (
        "the open-time subscription missed the start of the re-delivered run", first)
    print("PASS")


if __name__ == "__main__":
    main()
