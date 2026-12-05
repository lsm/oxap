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
import sys
from tempfile import TemporaryDirectory
import threading


def mcp_peer():
    for line in sys.stdin:
        request = json.loads(line)
        if "id" not in request:
            continue
        if request["method"] == "initialize":
            result = {"protocolVersion": request["params"]["protocolVersion"],
                      "capabilities": {"tools": {}},
                      "serverInfo": {"name": "fixture", "version": "1"}}
        elif request["method"] == "tools/list":
            result = {"tools": [{"name": name, "inputSchema": {"type": "object"}}
                                for name in ("first", "second")]}
        else:
            result = {}
        print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)


def observe(binary, origin, requests, flags, mcp=False):
    with TemporaryDirectory(prefix="pi-session-tools-") as directory:
        root = Path(directory)
        agent = root / "agent"
        agent.mkdir()
        (agent / "models.json").write_text(json.dumps({"providers": {"probe-local": {
            "baseUrl": origin, "api": "openai-completions", "apiKey": "loopback",
            "models": [{"id": "probe-model", "name": "Loopback tool probe"}],
        }}}))
        if mcp:
            (agent / "mcp.json").write_text(json.dumps({"mcpServers": {"fixture": {
                "command": sys.executable, "args": [str(Path(__file__).resolve()), "--mcp-peer"],
                "exposure": "direct",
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
            assert observe(args.binary, origin, requests, [], mcp=True) == [
                "bash", "edit", "read", "write",
            ], "the adapter's no-extensions posture should suppress the configured MCP server"
            print("mcp-disabled-by-adapter-posture: no MCP tools", flush=True)
            mcp_cases = (
                ("mcp-default", [], ["bash", "edit", "mcp__fixture__first", "mcp__fixture__second", "read", "write"]),
                ("mcp-specific", ["--tools", "mcp__fixture__first"], ["mcp__fixture__first"]),
                ("mcp-redundant-marker", ["--tools", "mcp__fixture__first,mcp__"], ["mcp__fixture__first"]),
                ("mcp-excluded", ["--tools", "read,mcp__"], ["read"]),
            )
            for name, flags, expected in mcp_cases:
                actual = observe(args.binary, origin, requests, ["-e", "builtin:mcp", *flags], mcp=True)
                print(f"{name}: {actual}", flush=True)
                assert actual == expected, (name, expected, actual)
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    if sys.argv[1:] == ["--mcp-peer"]:
        mcp_peer()
    else:
        main()
