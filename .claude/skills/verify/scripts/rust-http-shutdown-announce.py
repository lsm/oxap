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


def envelope(kind, payload):
    return {"protocol": "oxap", "version": "0.2",
            "profile": "oxap.agent-control-core", "type": kind,
            "id": str(uuid.uuid4()), "session_id": payload["session_id"], "payload": payload}


def post(port, path, body):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    connection.request("POST", path, json.dumps(body), {"Content-Type": "application/json"})
    response = connection.getresponse()
    data = response.read()
    connection.close()
    assert 200 <= response.status < 300, (path, response.status, data)
    return json.loads(data) if data.strip() else None


def watch(port, session, frames, log):
    def read():
        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
        connection.request("GET", f"/sessions/{session}/events")
        response = connection.getresponse()
        frame = {}
        for raw in response:
            line = raw.decode().rstrip("\r\n")
            log.write(line + "\n")
            log.flush()
            if not line:
                if "data" in frame:
                    frames.put(frame)
                frame = {}
            elif line.startswith(("id: ", "event: ", "data: ")):
                name, value = line.split(": ", 1)
                frame[name] = json.loads(value) if name == "data" else value
    threading.Thread(target=read, daemon=True).start()


def until(frames, seen, kind, run):
    deadline = time.monotonic() + 30
    while True:
        frame = frames.get(timeout=max(0.1, deadline - time.monotonic()))
        seen.append(frame)
        data = frame["data"]
        if data.get("type") == kind and data.get("run_id") == run:
            return


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--hub", required=True)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir)
    output.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="oap-http-shutdown-announce."))
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    env = {"PATH": os.environ["PATH"], "HOME": str(root / "home"), "NODE_ENV": "test"}
    errors = (output / "hub-stderr.txt").open("w")
    hub = subprocess.Popen([str(Path(args.hub).resolve()), "serve", f"--addr=127.0.0.1:{port}"],
                           env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=errors)
    session = "http-shutdown-announce"
    frames, seen = queue.Queue(), []
    log = (output / "sse.txt").open("w")
    try:
        deadline = time.monotonic() + 30
        while True:
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                break
            except OSError:
                assert time.monotonic() < deadline and hub.poll() is None, "hub did not listen"
                time.sleep(0.05)
        post(port, "/adapters/memory/sessions", envelope("session.open.request", {"session_id": session}))
        watch(port, session, frames, log)
        time.sleep(0.2)

        def submit(delivery, text):
            return post(port, f"/sessions/{session}/submit", envelope("session.message.submit.request", {
                "session_id": session, "delivery": delivery,
                "messages": [{"role": "user", "content": text}]}))["payload"]["run_id"]

        running = submit("auto", "first")
        until(frames, seen, "action.permission.requested", running)
        queued = submit("queue", "second")
        answer = post(port, "/shutdown", {"mode": "graceful"})
        post(port, f"/sessions/{session}/cancel",
             {**envelope("run.cancel.request", {"session_id": session, "run_id": running}), "run_id": running})
        until(frames, seen, "run.cancelled", running)
        code = hub.wait(timeout=30)
    finally:
        if hub.poll() is None:
            hub.kill()
            hub.wait()
        errors.close()
        log.close()
    announced = [f for f in seen if f["data"].get("type") == "endpoint.shutdown.started"]
    sequenced = [f for f in seen if f["data"].get("run_id") == running]
    print(f"shutdown answer outcome={answer.get('outcome')} lost={answer.get('lost')}")
    print(f"frames={len(seen)} announcements={len(announced)} hub exit={code}")
    for frame in announced:
        print(f"announcement id={frame.get('id')} event={frame.get('event')} data={json.dumps(frame['data'])}")
    assert answer.get("outcome") == "draining", answer
    assert len(announced) == 1, announced
    frame = announced[0]
    assert "id" not in frame and "event" not in frame, frame
    data = frame["data"]
    assert data["payload"]["mode"] == "graceful", data
    assert [run["run_id"] for run in data["payload"].get("lost", [])] == [queued], data
    for absent in ("session_id", "run_id", "sequence"):
        assert absent not in data, data
    sequences = [f["data"]["sequence"] for f in sequenced]
    assert sequences == list(range(1, len(sequences) + 1)), sequences
    assert all(f["id"] == f"{running}:{f['data']['sequence']}" for f in sequenced), sequenced
    assert seen.index(frame) < seen.index(sequenced[-1]), "announcement after the terminal"
    assert code == 0, code
    print("PASS")


if __name__ == "__main__":
    main()
