import argparse
import http.client
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time
import uuid


def envelope(kind, payload, session):
    return {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
            "type": kind, "id": str(uuid.uuid4()), "session_id": session, "payload": payload}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--oxap", required=True)
    parser.add_argument("--output-dir")
    args = parser.parse_args()
    root = Path(args.output_dir or tempfile.mkdtemp(prefix="oap-zig-http-signals-"))
    root.mkdir(parents=True, exist_ok=True)
    (root / "home").mkdir(exist_ok=True)
    stderr_path = root / "oxap-stderr.txt"
    errors = stderr_path.open("w")
    env = {"PATH": os.environ["PATH"], "HOME": str(root / "home"), "NODE_ENV": "test"}
    config = root / "server.json"
    config.write_text(json.dumps({"agent": {"http": "127.0.0.1:0", "adapters": {"memory": {"type": "memory"}}}}))
    hub = subprocess.Popen([args.oxap, "serve", "--config", str(config)], env=env, stdin=subprocess.DEVNULL,
                           stdout=subprocess.PIPE, stderr=errors, text=True)
    try:
        address = hub.stdout.readline().strip().removeprefix("listening on http://")
        host, port = address.rsplit(":", 1)

        def post(path, value):
            connection = http.client.HTTPConnection(host, int(port), timeout=30)
            connection.request("POST", path, json.dumps(value), {"Content-Type": "application/json"})
            response = connection.getresponse()
            body = json.loads(response.read())
            connection.close()
            return response.status, body

        def said(wanted):
            until = time.monotonic() + 10
            while time.monotonic() < until:
                text = stderr_path.read_text()
                if wanted in text:
                    return text
                time.sleep(0.05)
            raise AssertionError(f"stderr never said {wanted!r}: {stderr_path.read_text()!r}")

        submit = envelope("session.message.submit.request", {
            "session_id": "busy", "delivery": "auto", "messages": [{"role": "user", "content": "run"}]}, "busy")
        status, opened = post("/adapters/memory/sessions", envelope("session.open.request", {"session_id": "busy"}, "busy"))
        assert status == 200, (status, opened)
        status, admitted = post("/sessions/busy/submit", submit)
        assert status == 200, (status, admitted)
        run = admitted["payload"]["run_id"]

        hub.send_signal(signal.SIGINT)
        said(f"shutting down gracefully; still active: busy/{run};")
        status, refused = post("/sessions/busy/submit", dict(submit, id=str(uuid.uuid4())))
        print(f"after first signal: submit answered {status} {refused['payload']['error']['code']}")
        assert status == 503 and refused["payload"]["error"]["code"] == "shutting_down", (status, refused)
        assert hub.poll() is None, "the first signal must drain, not stop"

        hub.send_signal(signal.SIGINT)
        code = hub.wait(timeout=30)
        text = said(f"forced shutdown; cut off: busy/{run}")
    finally:
        if hub.poll() is None:
            hub.kill()
            hub.wait()
        errors.close()
    print(f"exit={code} run={run}")
    print(text, end="")
    print("PASS")


if __name__ == "__main__":
    main()
