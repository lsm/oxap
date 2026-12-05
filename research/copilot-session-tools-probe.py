#!/usr/bin/env python3
"""Compare Copilot tool filters against an isolated loopback model."""

import argparse
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
from queue import Queue
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread


def read_replies(stream, replies):
    while header := stream.readline():
        key, length = header.split(b":", 1)
        assert key.lower() == b"content-length", header
        assert stream.readline() == b"\r\n"
        frame = json.loads(stream.read(int(length)))
        if "id" in frame:
            replies.put(frame)


def send_headless(args, env, directory, origin, requests, tools):
    with subprocess.Popen(
        [*args, "--headless", "--stdio"], cwd=directory, env=env,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    ) as process:
        replies = Queue()
        reader = Thread(target=read_replies, args=(process.stdout, replies), daemon=True)
        reader.start()

        def call(identifier, method, **params):
            frame = json.dumps({"jsonrpc": "2.0", "id": identifier,
                                "method": method, "params": params}).encode()
            process.stdin.write(f"Content-Length: {len(frame)}\r\n\r\n".encode() + frame)
            process.stdin.flush()
            reply = replies.get(timeout=10)
            assert reply["id"] == identifier and "result" in reply, reply.get("error")
            return reply["result"]

        try:
            assert call(1, "ping")["protocolVersion"] == 4
            assert call(2, "status.get")["version"] == "1.0.114"
            opening = {
                "clientName": "open-agent-protocol", "workingDirectory": directory,
                "streaming": True, "requestPermission": False, "requestUserInput": False,
                "envValueMode": "direct", "model": "loopback/gpt-4.1",
                "github": {"capi": {"enabled": False}},
                "inference": {
                    "providers": [{"name": "loopback", "type": "openai",
                                   "baseUrl": origin, "wireApi": "completions"}],
                    "models": [{"id": "gpt-4.1", "provider": "loopback"}],
                },
            }
            if tools is not None:
                opening["tools"] = tools
            session = call(3, "session.create", **opening)["sessionId"]
            assert call(4, "session.send", sessionId=session, prompt="Reply with OK.")["messageId"]
            return requests.get(timeout=20)
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
            reader.join(timeout=5)


def observe(binary, origin, requests, *, flags=(), tools=None, prompt=False, mcp=False):
    with TemporaryDirectory(prefix="copilot-tool-selection-") as directory:
        env = {"HOME": directory, "TMPDIR": directory, "PATH": os.defpath,
               "COPILOT_HOME": str(Path(directory) / "copilot"), "NODE_ENV": "test",
               "COPILOT_OFFLINE": "true"}
        if mcp:
            home = Path(env["COPILOT_HOME"])
            home.mkdir()
            peer = Path(__file__).resolve().with_name("pi-session-tools-probe.py")
            (home / "mcp-config.json").write_text(json.dumps({"mcpServers": {"fixture": {
                "type": "local", "command": sys.executable,
                "args": [str(peer), "--mcp-peer"], "tools": ["*"],
            }}}))
        command = [binary, "--no-auto-update", "--disable-builtin-mcps", *flags]
        env.update(COPILOT_PROVIDER_BASE_URL=origin, COPILOT_PROVIDER_TYPE="openai",
                   COPILOT_MODEL="gpt-4.1")
        if not prompt:
            return send_headless(command, env, directory, origin, requests, tools)
        exited = subprocess.run(
            [*command, "--prompt", "Reply with OK."], cwd=directory, env=env,
            input=b"", capture_output=True, timeout=25,
        )
        assert exited.returncode == 1 and b"loopback probe finished" in exited.stderr, exited.returncode
        return requests.get(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda value: Path(value).resolve())
    args = parser.parse_args()
    requests = Queue()

    class Model(BaseHTTPRequestHandler):
        def do_POST(self):
            assert self.path == "/v1/chat/completions", self.path
            data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            requests.put({tool["function"]["name"] for tool in data.get("tools", [])})
            error = b'{"error":{"message":"loopback probe finished","type":"invalid_request_error"}}'
            self.send_response(400)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(error)))
            self.end_headers()
            self.wfile.write(error)

        def log_message(self, *_args):
            pass

    with HTTPServer(("127.0.0.1", 0), Model) as server:
        worker = Thread(target=server.serve_forever)
        worker.start()
        try:
            origin = f"http://127.0.0.1:{server.server_port}/v1"

            def run(name, **options):
                available = observe(args.binary, origin, requests, **options)
                print(f"{name} ({len(available)} tools): {sorted(available)}", flush=True)
                return available

            baseline = run("headless baseline")
            assert {"bash", "view"} <= baseline
            assert run("headless --available-tools view", flags=("--available-tools", "view")) == baseline
            assert run("headless --excluded-tools bash", flags=("--excluded-tools", "bash")) == baseline
            assert run("headless session.create availableTools", tools={"availableTools": ["view"]}) == {"view"}
            assert run("headless session.create excludedTools", tools={"excludedTools": ["bash"]}) == baseline - {"bash"}
            assert run("headless session.create empty allowlist", tools={"availableTools": []}) == set()
            assert run("prompt --available-tools view", flags=("--available-tools", "view"), prompt=True) == {"view"}
            prompt_denied = run("prompt --excluded-tools bash", flags=("--excluded-tools", "bash"), prompt=True)
            assert "view" in prompt_denied and "bash" not in prompt_denied
            mcp_baseline = run("headless MCP baseline", mcp=True)
            assert mcp_baseline == baseline | {"fixture-first", "fixture-second"}
            assert run("headless MCP view only", mcp=True, tools={"availableTools": ["view"]}) == {"view"}
            assert run("headless MCP first only", mcp=True, tools={"availableTools": ["fixture-first"]}) == {"fixture-first"}
            assert run("headless MCP exclude first", mcp=True, tools={"excludedTools": ["fixture-first"]}) == mcp_baseline - {"fixture-first"}
            assert run("headless MCP empty allowlist", mcp=True, tools={"availableTools": []}) == set()
            print("PASS: launch flags apply in prompt mode; session.create applies the filters in headless mode")
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    main()
