#!/usr/bin/env python3
"""Observe tool names on a loopback model request from a pinned Pi release."""

import argparse
import json
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import queue
import select
import subprocess
from tempfile import TemporaryDirectory
import threading


def observe(binary, origin, requests, flags):
    with TemporaryDirectory(prefix="pi-session-tools-") as directory:
        root = Path(directory)
        agent = root / "agent"
        agent.mkdir()
        (agent / "models.json").write_text(json.dumps({"providers": {"probe-local": {
            "baseUrl": origin, "api": "openai-completions", "apiKey": "loopback",
            "models": [{"id": "probe-model", "name": "Loopback tool probe"}],
        }}}))
        env = {"PATH": os.defpath, "HOME": directory, "TMPDIR": directory,
               "PI_CODING_AGENT_DIR": str(agent), "NODE_ENV": "test"}
        with subprocess.Popen(
            [binary, "--mode", "rpc", "--no-session", "--no-extensions", "--no-skills",
             "--provider", "probe-local", "--model", "probe-model", *flags],
            cwd=root, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, bufsize=0,
        ) as child:
            try:
                child.stdin.write(b'{"id":"probe","type":"prompt","message":"Reply with OK."}\n')
                tools = requests.get(timeout=20)
                assert select.select([child.stdout], [], [], 5)[0], "Pi did not answer"
                assert child.stdout.readline(), "Pi closed before answering"
                return tools
            finally:
                if child.poll() is None:
                    child.terminate()
                    try:
                        child.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        child.kill()
                        child.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    requests = queue.Queue()

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            requests.put(sorted(tool["function"]["name"] for tool in body.get("tools", [])))
            self.send_response(400)
            self.send_header("Content-Length", "0")
            self.end_headers()

        def log_message(self, *_args):
            pass

    with HTTPServer(("127.0.0.1", 0), Handler) as server:
        origin = f"http://127.0.0.1:{server.server_port}/v1"
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            cases = (
                ("default", [], ["bash", "edit", "read", "write"]),
                ("allow", ["--tools", "read,mcp__"], ["read"]),
                ("deny", ["--exclude-tools", "bash,write"], ["edit", "read"]),
                ("empty", ["--tools", ""], []),
                ("nonliteral", ["--tools", "r*"], ["read"]),
            )
            for name, flags, expected in cases:
                actual = observe(args.binary, origin, requests, flags)
                print(f"{name}: {actual}", flush=True)
                assert actual == expected, (name, expected, actual)
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    main()
