import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile
import threading
import time


SESSION = "public-session"
NATIVE = "ses_fixture"
RECORD = {"data": {"id": NATIVE, "projectID": "prj_fixture",
                   "model": {"id": "recorded", "providerID": "fixture"},
                   "time": {"created": 1, "updated": 1}}}
READY = b'data: {"id":"evt_connected","type":"server.connected","data":{}}\n\n'


class Peer(BaseHTTPRequestHandler):
    def do_POST(self):
        self.server.requests.append(("POST", self.path))
        self.rfile.read(int(self.headers.get("Content-Length", "0")))
        body = json.dumps(RECORD).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.server.requests.append(("GET", self.path))
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        self.wfile.write(READY)
        self.wfile.flush()
        self.connection.settimeout(8)
        if not self.connection.recv(1):
            self.server.eof.set()

    def log_message(self, *_):
        pass


def exchange(command, root, env, requests):
    replies = {}
    frames = []
    pending = b""
    deadline = time.monotonic() + 15
    with subprocess.Popen(command, cwd=root, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE) as hub:
        try:
            for request in requests:
                hub.stdin.write((json.dumps(request) + "\n").encode())
                hub.stdin.flush()
                while request["id"] not in replies:
                    while b"\n" not in pending:
                        assert select.select([hub.stdout], [], [], max(0, deadline - time.monotonic()))[0], frames
                        chunk = os.read(hub.stdout.fileno(), 65536)
                        assert chunk, frames
                        pending += chunk
                    line, pending = pending.split(b"\n", 1)
                    frame = json.loads(line)
                    frames.append(frame)
                    if "ok" in frame:
                        replies[frame["id"]] = frame
            hub.stdin.close()
            hub.stdin = None
            _, errors = hub.communicate(timeout=5)
            assert hub.returncode == 0, errors.decode()
        finally:
            if hub.poll() is None:
                hub.kill()
                hub.wait(timeout=5)
    return replies, frames


def run(binary, runtime):
    with tempfile.TemporaryDirectory(prefix="opencode-idle-") as work, \
            ThreadingHTTPServer(("127.0.0.1", 0), Peer) as server:
        root = Path(work)
        server.requests = []
        server.eof = threading.Event()
        owner = threading.Thread(target=server.serve_forever)
        owner.start()
        try:
            registry = {"adapters": {"opencode": {"type": "opencode",
                        "endpoint": f"http://127.0.0.1:{server.server_port}",
                        "working_directory": work}}}
            command = [str(binary), "serve"]
            if runtime == "zig":
                registry = {"agent": {"stdio": "multi_session", "save_sessions": False, **registry}}
            else:
                command.append("--stdio")
            config = root / "registry.json"
            config.write_text(json.dumps(registry))
            command.append(f"--config={config}")
            request = {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
                       "type": "session.open.request", "id": "open", "session_id": SESSION,
                       "payload": {"session_id": SESSION}}
            requests = [{"id": 1, "op": "open", "adapter": "opencode", "request": request}]
            requests.extend({"id": i, "op": op, "session_id": SESSION}
                            for i, op in enumerate(("state", "close"), 2))
            env = {"PATH": "/usr/bin:/bin", "HOME": work, "TMPDIR": work, "NODE_ENV": "test",
                   "OXAP_STATE_DIR": str(root / ".oxap"), "OXAP_KEYCHAIN_SERVICE": root.name}
            replies, frames = exchange(command, root, env, requests)
            assert server.requests == [("POST", "/api/session"), ("GET", "/api/event")], server.requests
            assert all(replies[i]["ok"] for i in (1, 2, 3)), frames
            assert replies[1]["result"]["type"] == "session.open.response", frames
            state = replies[2]["result"]["payload"]
            assert (state["session_id"], state["status"], state["current_model_id"]) == (
                SESSION, "idle", "fixture/recorded"), state
            assert server.eof.wait(3), "subscription socket did not close"
            print(f"{runtime}: exit=0, replies={len(replies)}, "
                  f"native requests={len(server.requests)}, socket EOF={server.eof.is_set()}")
        finally:
            server.shutdown()
            owner.join()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--runtime", choices=("zig", "go"), default="zig")
    args = parser.parse_args()
    run(args.binary.resolve(), args.runtime)


if __name__ == "__main__":
    main()
