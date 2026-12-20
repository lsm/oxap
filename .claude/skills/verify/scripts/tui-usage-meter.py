import argparse
import datetime
import http.server
import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import threading
import uuid

ROOT = pathlib.Path(__file__).resolve().parents[4]
spec = importlib.util.spec_from_file_location("pty_driver", ROOT / "scripts/tui-pty-driver.py")
driver = importlib.util.module_from_spec(spec)
spec.loader.exec_module(driver)


class Provider(http.server.BaseHTTPRequestHandler):
    posts = []

    def log_message(self, *_):
        pass

    def do_POST(self):
        Provider.posts.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
        now = datetime.datetime.now(datetime.timezone.utc)
        events = [
            {"type": "message_start", "message": {"id": "m", "type": "message", "role": "assistant", "model": "fixture",
             "content": [], "stop_reason": None, "usage": {"input_tokens": 3, "output_tokens": 1}}},
            {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}},
            {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "meter-reply"}},
            {"type": "content_block_stop", "index": 0},
            {"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 3}},
            {"type": "message_stop"},
        ]
        body = "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in events).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        for name, remaining, seconds in [("requests", 8, 8), ("input-tokens", 37, 16)]:
            reset = (now + datetime.timedelta(seconds=seconds)).strftime("%Y-%m-%dT%H:%M:%SZ")
            for field, value in [("limit", "100"), ("remaining", str(remaining)), ("reset", reset)]:
                self.send_header(f"anthropic-ratelimit-{name}-{field}", value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


parser = argparse.ArgumentParser()
parser.add_argument("binary")
parser.add_argument("--output-dir", required=True)
args = parser.parse_args()
output = pathlib.Path(args.output_dir)
output.mkdir(parents=True)
with tempfile.TemporaryDirectory() as directory, http.server.ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
    root = pathlib.Path(directory).resolve()
    (root / ".oxap").mkdir()
    (root / ".oxap/providers.json").write_text(json.dumps({"providers": [dict(
        id="meter", api="anthropic-messages", auth="none", models=["fixture"],
        base_url=f"http://127.0.0.1:{server.server_port}/v1")]}))
    (root / ".oxap/config.json").write_text(json.dumps(
        {"model": "fixture", "provider": "meter", "api": "anthropic-messages", "workspace": ""}))
    command = [str(pathlib.Path(args.binary).resolve())]
    if sys.platform == "darwin":
        profile = root / "smoke.sb"
        profile.write_text(
            '(version 1) (allow default) (deny network*) (allow network* (remote ip "localhost:*"))\n'
            '(deny mach-lookup (global-name-regex #".*[Ss]ecurity.*"))\n')
        command = ["/usr/bin/sandbox-exec", "-f", str(profile)] + command
    environment = dict(PATH="/usr/bin:/bin", HOME=directory, TMPDIR=directory, NODE_ENV="test",
                       OXAP_KEYCHAIN_SERVICE="oxap-test-" + uuid.uuid4().hex)
    os.environ.clear()
    os.environ.update(environment)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    options = argparse.Namespace(binary=command[0], width=150, height=30, fixture_text="")
    session = driver.PtySession(options, home=directory, cwd=directory, argv=command[1:], use_fixture=False)
    try:
        session.wait_for(driver.WELCOME_MARKER, 15, "welcome banner", since=0)
        session.quiesce(0.4)
        assert b"% used" not in session.visible_text()
        session.type_text("hello")
        session.send(b"\r", "submit")
        for name, marker in [("requests", b"requests 92% used"), ("input", b"input_tokens 63% used")]:
            session.wait_visible(marker, 15, name + " meter")
            (output / (name + ".txt")).write_bytes(session.visible_text())
            print("status line:", marker.decode())
        assert b"meter-reply" in session.plain
        before = len(Provider.posts)
        for _ in range(400):
            if b"% used" not in session.visible_text():
                break
            session._read_once(0.05)
        (output / "expired.txt").write_bytes(session.visible_text())
        assert b"% used" not in session.visible_text()
        (output / "requests.json").write_text(json.dumps(Provider.posts, indent=1))
        assert len(Provider.posts) == before, (before, len(Provider.posts))
        session.type_text("/quit")
        session.send(b"\r", "quit")
        code = session.wait_exit(5)
        assert code == 0, code
        print(f"status line: no meter after both resets; {before} requests before and after the last reset; exit", code)
    finally:
        (output / "screen.txt").write_bytes(session.screen_text())
        session.close()
        server.shutdown()
        if sys.platform == "darwin":
            subprocess.run(["/usr/bin/security", "delete-generic-password", "-s", environment["OXAP_KEYCHAIN_SERVICE"]],
                           capture_output=True, timeout=10)
