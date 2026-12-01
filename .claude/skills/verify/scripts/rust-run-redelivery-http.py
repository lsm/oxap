import argparse
import http.client
import json
import os
from pathlib import Path
import queue
import socket
import subprocess
import tempfile
import threading
import time
import uuid
import zlib


def envelope(kind, payload):
    return {"protocol": "open-agent-protocol", "version": "0.1",
            "profile": "open-agent-protocol.agent-control-core", "type": kind,
            "id": str(uuid.uuid4()), "session_id": payload["session_id"], "payload": payload}


def records(path):
    if not path.exists():
        return []
    kept = []
    for line in path.read_text().splitlines():
        checksum, payload = line.split(" ", 1)
        assert f"{zlib.crc32(payload.encode()):08x}" == checksum, f"torn record: {line}"
        kept.append(json.loads(payload))
    return kept


class Client:
    def __init__(self, port):
        self.port = port

    def post(self, path, body):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=30)
        connection.request("POST", path, json.dumps(body), {"Content-Type": "application/json"})
        response = connection.getresponse()
        data = response.read()
        connection.close()
        assert 200 <= response.status < 300, (path, response.status, data)
        return json.loads(data) if data.strip() else None

    def watch(self, session):
        seen = queue.Queue()

        def read():
            connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
            connection.request("GET", f"/sessions/{session}/events")
            response = connection.getresponse()
            for raw in response:
                line = raw.decode().strip()
                if line.startswith("data:"):
                    seen.put(json.loads(line[5:]))
        threading.Thread(target=read, daemon=True).start()
        return seen


def until(seen, kind, run):
    deadline = time.monotonic() + 30
    while True:
        event = seen.get(timeout=max(0.1, deadline - time.monotonic()))
        if event.get("type") == kind and event.get("run_id") == run:
            return event


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--hub", required=True)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir)
    output.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="oap-run-redelivery-http."))
    history = root / "sessions.jsonl"
    runs = Path(str(history) + ".runs")
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    env = {"PATH": os.environ["PATH"], "HOME": str(root / "home"), "NODE_ENV": "test"}
    errors = (root / "hub-stderr.txt").open("w")
    hub = subprocess.Popen([str(Path(args.hub).resolve()), "serve", f"--addr=127.0.0.1:{port}",
                            "--session-history", str(history)], env=env, stdin=subprocess.DEVNULL,
                           stdout=subprocess.DEVNULL, stderr=errors)
    client = Client(port)
    session = "run-redelivery-http"
    try:
        deadline = time.monotonic() + 30
        while True:
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                break
            except OSError:
                assert time.monotonic() < deadline and hub.poll() is None, "hub did not listen"
                time.sleep(0.05)
        client.post("/adapters/memory/sessions", envelope("session.open.request", {"session_id": session}))
        first = client.watch(session)

        def submit(delivery, text):
            return client.post(f"/sessions/{session}/submit", envelope("session.message.submit.request", {
                "session_id": session, "delivery": delivery,
                "messages": [{"role": "user", "content": text}]}))["payload"]["run_id"]

        def cancel(seen, run):
            client.post(f"/sessions/{session}/cancel", {**envelope("run.cancel.request", {"session_id": session, "run_id": run}), "run_id": run})
            until(seen, "run.cancelled", run)

        running = submit("auto", "first")
        until(first, "action.permission.requested", running)
        queued = submit("queue", "second")
        crashed = runs.read_bytes()
        for run in (queued, running):
            cancel(first, run)
        client.post(f"/sessions/{session}/close", {})
        runs.write_bytes(crashed)
        reopened = client.post("/adapters/memory/sessions", envelope(
            "session.open.request", {"session_id": session, "reopen": True, "subscribe": True}))["payload"]
        recovery = reopened.get("recovery") or {}
        carrier = ((recovery.get("redelivered_runs") or [{}])[0]).get("run_id")
        second = client.watch(session)
        until(second, "action.permission.requested", carrier)
        cancel(second, carrier)
        after = records(runs)
    finally:
        client.post("/shutdown", {}) if hub.poll() is None else None
        code = hub.wait(timeout=30)
        errors.close()
    (output / "reopen-state.json").write_text(json.dumps(reopened, indent=2))
    print(f"hub exit after POST /shutdown={code}, running={running}, queued={queued}, carrier={carrier}")
    print(f"reopen status={reopened.get('status')} redelivered_runs={recovery.get('redelivered_runs')}")
    print(f"records after the carrier settled={len(after)}")
    assert recovery.get("redelivered_runs") == [
        {"previous_run_id": queued, "run_id": carrier, "root_run_id": queued}], recovery
    assert carrier not in (None, queued, running), carrier
    assert after == [], after
    assert code == 0, code
    print("PASS")


if __name__ == "__main__":
    main()
