#!/usr/bin/env python3
"""Open sessions on a live Rust Hub and a live Go hub through oxap-client."""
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


def open_request(name, session):
    envelope = {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
                "type": "session.open.request", "id": f"reference-{name}", "payload": {}}
    if session:
        envelope["session_id"] = session
        envelope["payload"]["session_id"] = session
    return envelope


def reference(base):
    status, opened = fetch(base, "/adapters/memory/sessions", open_request("named", "s-reference"))
    assert status == 200, opened
    lines = [f"opened\t{opened['payload']['session_id']}\tmemory"]
    status, minted = fetch(base, "/adapters/memory/sessions", open_request("minted", None))
    minted_id = minted.get("payload", {}).get("session_id", "")
    fresh = status == 200 and minted_id not in ("", "s-reference")
    lines.append(f"minted\t{str(fresh).lower()}\tmemory")
    for name, adapter in (("duplicate", "memory"), ("unknown", "ghost%3Fx")):
        status, refused = fetch(base, f"/adapters/{adapter}/sessions", open_request(name, "s-reference"))
        lines.append(f"{name}\t{status}\t{refused['payload']['error']['code']}")
    return lines


def probe(name, command, discover, output, root):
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
        seen = run([str(discover), f"127.0.0.1:{port}", "memory", "s-client", "ghost?x"],
                   output / f"{name}-open.log").splitlines()
        expected = [line.replace("s-reference", "s-client") for line in reference(base)]
        (output / f"{name}.json").write_text(json.dumps({"client": seen, "reference": expected}, indent=2))
        assert seen == expected, f"{name}: client and reference disagree; see {name}.json"
        validated = run([str(discover), f"127.0.0.1:{port}", "memory", "s-validated", "ghost?x",
                         "validate"], output / f"{name}-open-validated.log").splitlines()
        validated_expected = [line.replace("s-client", "s-validated") for line in expected]
        (output / f"{name}-validated.json").write_text(
            json.dumps({"client": validated, "reference": validated_expected}, indent=2))
        assert validated == validated_expected, f"{name}: validating client disagrees; see {name}-validated.json"
        print(f"{name}: " + " | ".join(seen))
        print(f"{name} validated: " + " | ".join(validated))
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
         "--example", "open", "--target-dir", str(target)], output / "cargo.log")
    goxap = output / "goxap"
    run(["go", "build", "-o", str(goxap), "./go/cmd/goxap"], output / "go.log", cwd=ROOT)
    discover = target / "debug/examples/open"
    with tempfile.TemporaryDirectory(prefix="oap-client-open-") as temporary:
        root = Path(temporary)
        config = root / "hub.json"
        config.write_text(json.dumps({"adapters": {"memory": {"type": "memory"}}}))
        probe("rust", [str(target / "debug/oxap-rust-hub"), "serve", f"--config={config}"],
              discover, output, root)
        probe("go", [str(goxap), "serve", f"--config={config}"], discover, output, root)
    print("PASS oxap-client opened named and minted sessions and read typed open refusals from the Rust and Go hubs, with and without envelope validation")


if __name__ == "__main__":
    main()
