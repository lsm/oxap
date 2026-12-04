#!/usr/bin/env python3
"""Submit, cancel, list tools and models, resolve a permission and an input, read state and close sessions on a live Rust Hub and a live Go hub through oxap-client."""
import argparse
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[4]


def run(command, log, **kwargs):
    result = subprocess.run(command, capture_output=True, text=True, timeout=600, **kwargs)
    log.write_text(result.stdout + result.stderr)
    assert result.returncode == 0, f"{command[0]} failed; see {log.name}"
    return result.stdout


def fetch(base, path, envelope=None):
    data = None if envelope is None else json.dumps(envelope).encode()
    request = urllib.request.Request(base + path, data=data,
                                     headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            return response.status, json.loads(response.read())
    except urllib.error.HTTPError as error:
        return error.code, json.loads(error.read())


EXPECTED = [
    "submitted\t{session}\ttrue\tstarted\ttrue",
    "state\t{session}",
    "cancel-unknown\t404\trun_not_found",
    "cancelled\ttrue\ttrue",
    "tools\ttrue\ttrue",
    "models\ttrue\ttrue",
    "permission-resolved\ttrue",
    "input-resolved",
    "final\tThe golden script completed.",
    "closed",
    "state-closed\t404\tunknown_session",
    "close-closed\t404\tunknown_session",
]


def probe(name, command, example, output, root):
    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        port = reservation.getsockname()[1]
    base = f"http://127.0.0.1:{port}"
    environment = {"PATH": "/usr/bin:/bin", "HOME": str(root), "TMPDIR": str(root)}
    log = (output / f"{name}-hub.log").open("w")
    process = subprocess.Popen(command + [f"--addr=127.0.0.1:{port}"], env=environment,
                               stdout=log, stderr=log, start_new_session=True)
    try:
        deadline = time.monotonic() + 15
        while True:
            try:
                fetch(base, "/adapters")
                break
            except OSError:
                assert process.poll() is None, f"{name} hub exited"
                assert time.monotonic() < deadline, f"{name} hub never listened"
                time.sleep(0.05)
        for session, flag in (("s-client", []), ("s-validated", ["validate"])):
            label = name if not flag else f"{name}-validated"
            seen = run([str(example), f"127.0.0.1:{port}", "memory", session] + flag,
                       output / f"{label}-session.log").splitlines()
            (output / f"{label}.json").write_text(json.dumps(seen, indent=2))
            print(f"{label}: " + " | ".join(seen))
            results[label] = seen
    finally:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait(timeout=5)
        log.close()


results = {}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    target = output / "target"
    run(["cargo", "build", "--locked", "--manifest-path", str(ROOT / "rust/Cargo.toml"),
         "-p", "oxap-serve", "--bin", "oxap-rust-hub", "-p", "oxap-client",
         "--example", "session", "--target-dir", str(target)], output / "cargo.log")
    goxap = output / "goxap"
    run(["go", "build", "-o", str(goxap), "./go/cmd/goxap"], output / "go.log", cwd=ROOT)
    example = target / "debug/examples/session"
    with tempfile.TemporaryDirectory(prefix="oap-client-session-") as temporary:
        root = Path(temporary)
        config = root / "hub.json"
        config.write_text(json.dumps({"adapters": {"memory": {"type": "memory"}}}))
        probe("rust", [str(target / "debug/oxap-rust-hub"), "serve", f"--config={config}"],
              example, output, root)
        probe("go", [str(goxap), "serve", f"--config={config}"], example, output, root)
    for label, seen in results.items():
        session = "s-validated" if label.endswith("validated") else "s-client"
        expected = [line.format(session=session) for line in EXPECTED]
        assert seen == expected, f"{label}: {seen} is not {expected}"
    assert results["rust"] == results["go"], "Rust and Go hubs disagree; see rust.json and go.json"
    print("PASS oxap-client submitted, cancelled, listed tools and models, resolved a permission and an input, read state and closed sessions on the Rust and Go hubs, with and without envelope validation")


if __name__ == "__main__":
    main()
