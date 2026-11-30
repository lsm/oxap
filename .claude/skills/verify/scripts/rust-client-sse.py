#!/usr/bin/env python3
"""Read a live Rust Hub event stream through the oxap-client SSE reader."""
import argparse
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import threading
import time
import urllib.request
import uuid

ROOT = Path(__file__).resolve().parents[4]


def envelope(kind, payload, **head):
    return {"protocol": "open-agent-protocol", "version": "0.1",
            "profile": "open-agent-protocol.agent-control-core", "type": kind,
            "id": str(uuid.uuid4()), "payload": payload, **head}


def reference(raw):
    frames, event, data, last_id = [], "", None, None
    text = raw.decode().replace("\r\n", "\n").replace("\r", "\n").removeprefix("﻿")
    for line in text.split("\n")[:-1]:
        if line == "":
            if data is not None:
                frames.append((event or "message", last_id or "-", data))
            event, data, last_id = "", None, None
        elif not line.startswith(":"):
            name, _, value = line.partition(":")
            value = value.removeprefix(" ")
            if name == "event":
                event = value
            elif name == "data":
                data = value if data is None else data + "\n" + value
            elif name == "id" and "\0" not in value:
                last_id = value
    return frames


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    target = output / "target"
    build = subprocess.run(["cargo", "build", "--locked", "--manifest-path", str(ROOT / "rust/Cargo.toml"),
                            "-p", "oxap-serve", "--bin", "oap-rust-hub", "-p", "oxap-client",
                            "--example", "sse_frames", "--target-dir", str(target)],
                           capture_output=True, text=True)
    (output / "build.log").write_text(build.stdout + build.stderr)
    assert build.returncode == 0, "cargo build failed; see build.log"
    hub, reader = target / "debug/oap-rust-hub", target / "debug/examples/sse_frames"
    with tempfile.TemporaryDirectory(prefix="oap-client-sse-") as temporary:
        root = Path(temporary)
        config = root / "hub.json"
        config.write_text(json.dumps({"adapters": {"memory": {"type": "memory"}}}))
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        base = f"http://127.0.0.1:{port}"
        environment = {"PATH": "/usr/bin:/bin", "HOME": str(root), "TMPDIR": str(root)}
        log = (output / "hub.log").open("w")
        process = subprocess.Popen([str(hub), "serve", f"--addr=127.0.0.1:{port}", f"--config={config}"],
                                   env=environment, stdout=log, stderr=log, start_new_session=True)
        curl = stream = None
        try:
            def request(path, payload=None):
                data = json.dumps(payload).encode() if payload is not None else None
                req = urllib.request.Request(base + path, data=data,
                                             headers={"Content-Type": "application/json"})
                with urllib.request.urlopen(req, timeout=10) as response:
                    body = response.read()
                    return json.loads(body) if body else None

            deadline = time.monotonic() + 15
            while True:
                try:
                    request("/adapters")
                    break
                except OSError:
                    assert process.poll() is None, "hub exited"
                    assert time.monotonic() < deadline, "hub never listened"
                    time.sleep(0.05)
            session = "client-sse"
            request("/adapters/memory/sessions", envelope(
                "session.open.request", {"session_id": session, "subscribe": True}))
            raw = output / "events.sse"
            curl = subprocess.Popen(["curl", "-sN", f"{base}/sessions/{session}/events"],
                                    stdout=subprocess.PIPE)
            stream = subprocess.Popen([str(reader)], stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE)

            def tee():
                try:
                    with raw.open("wb") as copy:
                        while chunk := os.read(curl.stdout.fileno(), 65536):
                            copy.write(chunk)
                            copy.flush()
                            stream.stdin.write(chunk)
                            stream.stdin.flush()
                except (BrokenPipeError, ValueError):
                    pass
                finally:
                    try:
                        stream.stdin.close()
                    except BrokenPipeError:
                        pass

            copier = threading.Thread(target=tee, daemon=True)
            copier.start()
            time.sleep(0.5)
            reply = request(f"/sessions/{session}/submit", envelope(
                "session.message.submit.request",
                {"session_id": session, "delivery": "auto",
                 "messages": [{"role": "user", "content": "run"}]}, session_id=session))
            assert reply["payload"]["accepted"], reply
            frames, deadline = [], time.monotonic() + 15
            while not any("interaction" in line[2] for line in frames):
                assert time.monotonic() < deadline, frames
                line = stream.stdout.readline().decode()
                assert line, "reader ended before the gate event"
                frames.append(tuple(line.rstrip("\n").split("\t", 2)))
            curl.terminate()
            curl.wait(timeout=5)
            copier.join(timeout=5)
            stream.wait(timeout=5)
            expected = reference(raw.read_bytes())[:len(frames)]
            (output / "frames.json").write_text(json.dumps(
                {"reader": frames, "reference": expected}, indent=2))
            assert frames == expected, "reader and reference disagree; see frames.json"
            types = [json.loads(data).get("type", data) if data.startswith("{") else data
                     for _, _, data in frames]
            print(f"frames={len(frames)} events={sorted({event for event, _, _ in frames})}")
            print(f"types={types}")
            print("PASS oxap-client read the live Rust Hub stream frame for frame as the reference parser did")
        finally:
            for child in (curl, stream):
                if child and child.poll() is None:
                    child.kill()
                    child.wait(timeout=5)
            process.terminate()
            try:
                process.wait(timeout=15)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=5)
            log.close()


if __name__ == "__main__":
    main()
