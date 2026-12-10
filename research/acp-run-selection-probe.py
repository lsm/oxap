import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
from queue import Queue
import subprocess
import sys
import tempfile
from threading import Thread
import time


SCHEMA_HASH = "1c1d43cbec9a6e8e642628489529e0705773750848e98a6327cc6e8dfa5d54ca"
BINARY_HASH = {
    "Darwin": "019564e1bec026b48a8c919627a2dcb055dce7733c8f46a386f634d43473d44c",
    "Linux": "d059e16583d3871db2253d0e877fd0d508f99f4519349717215319061f6c5e0d",
}
SKILL = "selection-probe-fixture"


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_schema(source):
    schema = source / "schema/v1"
    files = sorted(path for path in schema.rglob("*") if path.is_file())
    records = "".join(f"{sha256(path)}  {path.relative_to(source).as_posix()}\n" for path in files)
    assert hashlib.sha256(records.encode()).hexdigest() == SCHEMA_HASH
    definitions = json.loads((schema / "schema.json").read_text())["$defs"]
    assert set(definitions["PromptRequest"]["properties"]) == {"_meta", "prompt", "sessionId"}
    methods = json.loads((schema / "meta.json").read_text())["agentMethods"]
    print(f"Pinned ACP schema matched, stable agent methods={len(methods)}")


class Provider(BaseHTTPRequestHandler):
    requests = []

    def log_message(self, *args):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.requests.append((self.path, bool(self.headers.get("Authorization")), body))
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for delta, finish in [
            ({"role": "assistant", "content": "Synthetic ACP reply"}, None),
            ({}, "stop"),
        ]:
            chunk = {"id": "selection", "object": "chat.completion.chunk", "model": "synthetic",
                     "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]}
            self.wfile.write(("data: " + json.dumps(chunk) + "\n\n").encode())
        self.wfile.write(b"data: [DONE]\n\n")


def exercise(binary, root, port):
    home = root / "home"
    home.mkdir()
    config = root / "agent.json"
    config.write_text(json.dumps({
        "providers": {"local": {"api_type": "openai_chatcompletions",
                                "base_url": f"http://127.0.0.1:{port}/v1"}},
        "models": {"probe": {"provider": "local", "model": "synthetic",
                             "max_tokens": 256, "context_window": 8192}},
        "agents": {"root": {"model": "probe", "instruction": "Reply with text.",
                            "toolsets": [{"type": "filesystem", "readonly": True}],
                            "skills": [{"name": SKILL, "description": "Synthetic skill",
                                        "instructions": "Synthetic instructions."}]}},
    }))
    env = {"PATH": os.defpath, "HOME": str(home), "TMPDIR": str(root), "NODE_ENV": "test",
           "XDG_CONFIG_HOME": str(home / "config"), "XDG_DATA_HOME": str(home / "data"),
           "TELEMETRY_ENABLED": "false", "DO_NOT_TRACK": "1"}
    command = [binary, "serve", "acp", config, "--session-db", root / "sessions.db",
               "--data-dir", home / "data", "--config-dir", home / "config"]
    if sys.platform == "darwin":
        sandbox = root / "isolation.sb"
        sandbox.write_text(
            '(version 1) (allow default) (deny network*)\n'
            '(allow network-outbound (remote ip "localhost:*"))\n'
            '(deny mach-lookup (global-name-regex #".*[Ss]ecurity.*"))\n'
            f'(deny file-read* (subpath {json.dumps(str(Path.home()))}))\n'
        )
        command = ["/usr/bin/sandbox-exec", "-f", sandbox, *command]

    with (root / "stderr.log").open("w+") as log:
        agent = subprocess.Popen(command, cwd=root, env=env, text=True, stderr=log,
                                 stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        lines = Queue()
        request_id = 0

        def read():
            for line in agent.stdout:
                lines.put(line)
            lines.put(None)

        reader = Thread(target=read, daemon=True)
        reader.start()

        def call(method, **params):
            nonlocal request_id
            request_id += 1
            request = {"jsonrpc": "2.0", "method": method, "id": request_id, "params": params}
            agent.stdin.write(json.dumps(request) + "\n")
            agent.stdin.flush()
            deadline = time.monotonic() + 20
            while True:
                line = lines.get(timeout=max(0, deadline - time.monotonic()))
                assert line is not None, "ACP agent closed output"
                response = json.loads(line)
                if response.get("id") == request_id and "method" not in response:
                    return response
                assert "id" not in response, response

        try:
            initialized = call("initialize", protocolVersion=1, clientCapabilities={})["result"]
            assert initialized["protocolVersion"] == 1, initialized
            print("Pinned cagent initialized ACP v1")
            session = call("session/new", cwd=str(root), mcpServers=[])["result"]["sessionId"]
            for method in ("tools/list", "skills/list", "session/tools/list", "session/skills/list"):
                error = call(method, sessionId=session)["error"]
                assert error["code"] == -32601, error
                print(f"{method} unknown, code={error['code']}")

            prompt = [{"type": "text", "text": "Synthetic selection probe"}]
            baseline = call("session/prompt", sessionId=session, prompt=prompt)
            selected_session = call("session/new", cwd=str(root), mcpServers=[])["result"]["sessionId"]
            assert selected_session != session
            choices = {"toolChoice": {"allowed": []}, "skillChoice": {"disallowed": [SKILL]}}
            selected = call("session/prompt", sessionId=selected_session, prompt=prompt,
                            _meta=choices, **choices)
            for reply in (baseline, selected):
                assert reply["result"]["stopReason"] == "end_turn", reply
            for sid in (session, selected_session):
                assert "result" in call("session/close", sessionId=sid)
        except Exception:
            log.seek(0)
            print(log.read(), file=sys.stderr)
            raise
        finally:
            agent.stdin.close()
            try:
                exit_code = agent.wait(timeout=10)
            except subprocess.TimeoutExpired:
                agent.kill()
                agent.wait(timeout=5)
                raise
            finally:
                reader.join(timeout=5)
                agent.stdout.close()
        assert exit_code == 0, exit_code
        print(f"ACP process exit={exit_code}")


def verify(source, binary, root):
    verify_schema(source)
    assert sha256(binary) == BINARY_HASH[os.uname().sysname]
    with ThreadingHTTPServer(("127.0.0.1", 0), Provider) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            exercise(binary, root, server.server_port)
        finally:
            server.shutdown()
            thread.join(timeout=5)
    assert len(Provider.requests) == 2, len(Provider.requests)
    tool_sets = []
    for path, authorized, request in Provider.requests:
        assert path == "/v1/chat/completions" and not authorized, (path, authorized)
        tool_sets.append({tool["function"]["name"] for tool in request["tools"]})
        messages = request["messages"]
        assert any(SKILL in str(message["content"]) for message in messages)
    assert len(tool_sets[0]) == 4 and tool_sets[0] == tool_sets[1], tool_sets
    print(f"Provider turns=2, tools={len(tool_sets[1])} each, skill visible in both, credentials sent=0")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("schema_source", type=Path)
    parser.add_argument("cagent", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="acp-run-selection-") as directory:
        verify(args.schema_source.resolve(), args.cagent.resolve(), Path(directory).resolve())
