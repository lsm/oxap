#!/usr/bin/env python3
"""Steer a running memory run through oxap-client on a live Rust Hub and a live Go hub, with the event stream opened first, and check the stream carries the steer's settlement and still ends at the terminal."""
import argparse
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[4]


def run(command, log, **kwargs):
    result = subprocess.run(command, capture_output=True, text=True, timeout=600, **kwargs)
    log.write_text(result.stdout + result.stderr)
    assert result.returncode == 0, f"{command[0]} exited {result.returncode}; see {log.name}"
    return result.stdout


def check(label, seen):
    assert seen and seen[0] == "admitted\tsteered", f"{label}: steer admission {seen[:1]}"
    assert seen[-1] == "end", f"{label}: the stream did not end cleanly: {seen}"
    rows = [line.split("\t") for line in seen[1:-1]]
    settled = [kind for kind, named, _ in rows if named == "steer"]
    assert len(settled) == 1, f"{label}: steer settlements naming the steer: {settled}"
    assert rows[-1][0] == "run.cancelled", f"{label}: last event {rows[-1]}"
    sequences = [int(sequence) for _, _, sequence in rows]
    assert sequences == list(range(1, len(rows) + 1)), f"{label}: sequences {sequences}"


def probe(name, command, example, output, root):
    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        port = reservation.getsockname()[1]
    environment = {"PATH": "/usr/bin:/bin", "HOME": str(root), "TMPDIR": str(root)}
    log = (output / f"{name}-hub.log").open("w")
    process = subprocess.Popen(command + [f"--addr=127.0.0.1:{port}"], env=environment,
                               stdout=log, stderr=log, start_new_session=True)
    try:
        deadline = time.monotonic() + 15
        while True:
            try:
                urllib.request.urlopen(f"http://127.0.0.1:{port}/adapters", timeout=5).read()
                break
            except OSError:
                assert process.poll() is None, f"{name} hub exited"
                assert time.monotonic() < deadline, f"{name} hub never listened"
                time.sleep(0.05)
        seen = run([str(example), f"127.0.0.1:{port}", "memory", "s-steer"],
                   output / f"{name}-steer.log").splitlines()
        (output / f"{name}.json").write_text(json.dumps(seen, indent=2))
        print(f"{name}: " + " | ".join(seen))
        return seen
    finally:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait(timeout=5)
        log.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    target = output / "target"
    run(["cargo", "build", "--locked", "--manifest-path", str(ROOT / "rust/Cargo.toml"),
         "-p", "oxap-serve", "--bin", "oxap-rust-hub", "-p", "oxap-client",
         "--example", "steer", "--target-dir", str(target)], output / "cargo.log")
    goxap = output / "goxap"
    run(["go", "build", "-o", str(goxap), "./go/cmd/goxap"], output / "go.log", cwd=ROOT)
    example = target / "debug/examples/steer"
    with tempfile.TemporaryDirectory(prefix="oap-client-steer-") as temporary:
        root = Path(temporary)
        config = root / "hub.json"
        config.write_text(json.dumps({"adapters": {"memory": {"type": "memory"}}}))
        rust = probe("rust", [str(target / "debug/oxap-rust-hub"), "serve", f"--config={config}"],
                     example, output, root)
        go = probe("go", [str(goxap), "serve", f"--config={config}"], example, output, root)
    check("rust", rust)
    check("go", go)
    assert rust == go, "Rust and Go hubs disagree; see rust.json and go.json"
    print("PASS oxap-client steered a running memory run, its open stream carried exactly one settlement naming the steer, and ended at run.cancelled with contiguous sequences, on the Rust and Go hubs")


if __name__ == "__main__":
    main()
