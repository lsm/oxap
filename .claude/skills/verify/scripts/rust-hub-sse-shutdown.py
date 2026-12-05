#!/usr/bin/env python3
"""Watch a live Rust Hub SSE stream announce a graceful shutdown and then its force escalation."""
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


def envelope(kind, session, payload):
    return {"protocol": "oxap", "version": "0.2",
            "profile": "oxap.agent-control-core", "type": kind,
            "id": str(uuid.uuid4()), "session_id": session, "payload": payload}


def post(port, path, body):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    connection.request("POST", path, json.dumps(body), {"Content-Type": "application/json"})
    response = connection.getresponse()
    data = response.read()
    connection.close()
    assert response.status == 200, (path, response.status, data)
    return json.loads(data)


def watch(port, session, frames):
    seen = queue.Queue()

    def read():
        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
        connection.request("GET", f"/sessions/{session}/events")
        response = connection.getresponse()
        frame = {}
        for raw in response:
            line = raw.decode().rstrip("\r\n")
            frames.write(line + "\n")
            frames.flush()
            if not line:
                if "data" in frame:
                    seen.put(frame)
                frame = {}
            elif line.startswith("id: "):
                frame["id"] = line[4:]
            elif line.startswith("event: "):
                frame["event"] = line[7:]
            elif line.startswith("data: "):
                frame["data"] = json.loads(line[6:])
        seen.put(None)
    threading.Thread(target=read, daemon=True).start()
    return seen


def announcement(seen):
    deadline = time.monotonic() + 15
    while True:
        frame = seen.get(timeout=max(0.1, deadline - time.monotonic()))
        assert frame is not None, "the stream ended before endpoint.shutdown.started"
        data = frame["data"]
        if data.get("type") == "endpoint.shutdown.started":
            assert data["id"].startswith("oxap-shutdown-"), data
            assert "id" not in frame, f"the announcement carries an SSE id: {frame}"
            for member in ("sequence", "session_id", "run_id"):
                assert member not in data, f"the announcement carries {member}: {data}"
            return data["payload"]
        assert "event" in frame or isinstance(data.get("sequence"), int), f"unsequenced frame: {frame}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hub", required=True)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="oxap-hub-sse-shutdown."))
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    env = {"PATH": os.environ["PATH"], "HOME": str(root / "home"), "NODE_ENV": "test"}
    errors = (output / "hub-stderr.txt").open("w")
    hub = subprocess.Popen([str(Path(args.hub).resolve()), "serve", f"--addr=127.0.0.1:{port}"],
                           env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                           stderr=errors)
    session = "sse-shutdown"
    frames = (output / "frames.txt").open("w")
    try:
        deadline = time.monotonic() + 30
        while True:
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                break
            except OSError:
                assert time.monotonic() < deadline and hub.poll() is None, "hub did not listen"
                time.sleep(0.05)
        post(port, "/adapters/memory/sessions",
             envelope("session.open.request", session, {"session_id": session}))
        seen = watch(port, session, frames)
        time.sleep(0.2)
        post(port, f"/sessions/{session}/submit", envelope(
            "session.message.submit.request", session,
            {"session_id": session, "delivery": "auto",
             "messages": [{"role": "user", "content": "run"}]}))
        graceful = post(port, "/shutdown", {"mode": "graceful"})
        assert graceful["outcome"] == "draining", graceful
        first = announcement(seen)
        assert first == {"mode": "graceful"}, first
        forced = post(port, "/shutdown", {"mode": "force"})
        assert forced["outcome"] == "stopping", forced
        second = announcement(seen)
        assert second == {"mode": "force"}, second
        exited = hub.wait(timeout=15)
        print(f"graceful answer: {graceful['outcome']}; announced {json.dumps(first)}")
        print(f"force answer: {forced['outcome']}; announced {json.dumps(second)}")
        print(f"hub exit: {exited}")
        assert exited == 0, exited
        print("PASS the Rust Hub SSE stream carried endpoint.shutdown.started for graceful and then force, with no id, sequence, session or run")
    finally:
        if hub.poll() is None:
            hub.kill()
            hub.wait(timeout=5)
        frames.close()
        errors.close()


if __name__ == "__main__":
    main()
