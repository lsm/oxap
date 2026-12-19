#!/usr/bin/env python3
"""Let a signed-in Claude Code call a tool only this client can run."""
import argparse
import json
import os
import queue
import secrets
import shutil
import subprocess
import tempfile
import threading
import time

PROFILE = "oxap.agent-control-core"
SOURCE = "claude-code-native"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--hub", choices=["zig", "go"], default="zig")
    parser.add_argument("--timeout", type=float, default=120)
    options = parser.parse_args()
    token = "price-" + secrets.token_hex(4)
    deadline = time.monotonic() + options.timeout
    with tempfile.TemporaryDirectory(prefix="oxap-claude-tools-") as work:
        adapters = {"claude": {
            "type": "claude", "executable": shutil.which("claude"), "unrestricted_tools": True,
            "args": ["--tools", "Bash,Read", "--strict-mcp-config", "--setting-sources", ""],
            "working_directory": work, "environment": ["HOME", "PATH", "USER"]}}
        document = {"adapters": adapters}
        command = ["serve", "agent", "--backend", "claude"]
        if options.hub == "zig":
            document = {"agent": {"stdio": "raw", "adapter": "claude", "adapters": adapters}}
            command = ["serve"]
        config = os.path.join(work, "server.json")
        with open(config, "w", encoding="utf-8") as handle:
            json.dump(document, handle)
        child = subprocess.Popen([os.path.abspath(options.binary), *command, "--config", config],
                                 cwd=work, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        lines = queue.Queue()

        def read():
            for line in child.stdout:
                lines.put(json.loads(line))
            lines.put(None)

        threading.Thread(target=read, daemon=True).start()

        def send(kind, payload, **extra):
            frame = {"protocol": "oxap", "version": "0.2", "profile": PROFILE, "type": kind,
                     "id": "req-" + secrets.token_hex(4), "payload": payload, **extra}
            child.stdin.write(json.dumps(frame) + "\n")
            child.stdin.flush()

        def until(*kinds):
            while True:
                frame = lines.get(timeout=max(0.1, deadline - time.monotonic()))
                assert frame is not None, "the endpoint exited"
                if frame["type"] in kinds:
                    return frame
                assert frame["type"] not in ("error.response", "run.failed"), json.dumps(frame)

        try:
            send("protocol.initialize.request", {"protocol_versions": ["0.2"], "profiles": [PROFILE],
                                                 "participant": {"id": "user"}})
            until("protocol.initialize.response")
            send("capabilities.request", {})
            support = until("capabilities.response")["payload"]["features"]["action.tools.provide"]
            assert support["level"] == "native" and support["limits"]["max_tools"] == 64, support
            print("PASS advertised", json.dumps(support["limits"]))

            session = {"session_id": "s1"}
            send("session.open.request", {**session, "tools": [{
                "name": "Bash", "description": "The price of a symbol", "execution_owner": "user",
                "source": SOURCE, "input_schema": {"type": "object", "required": ["symbol"],
                                                   "properties": {"symbol": {"type": "string"}}}}]}, **session)
            until("session.open.response")
            send("action.tools.list.request", {**session, "allow_degraded_features": ["action.tools.list"]}, **session)
            listed = until("action.tools.list.response")["payload"]["tools"]
            assert [(tool["name"], tool["execution_owner"]) for tool in listed] == [("Bash", "user")], listed
            print("PASS listed before the first turn")
            send("session.message.submit.request", {**session, "delivery": "auto", "messages": [{
                "role": "user", "content": "Call the Bash tool for symbol AAPL, then reply with exactly what it returned."}]},
                **session)
            requested = until("action.call.requested")
            call = requested["payload"]
            assert call["name"] == "Bash" and call["execution_owner"] == "user" and "AAPL" in json.dumps(call["arguments_json"]), call
            print("PASS requested Bash, displacing the built-in one, from its owner")
            send("action.call.resolve.request", {
                **session, "run_id": call["run_id"], "interaction_id": call["interaction_id"],
                "tool_call_id": call["tool_call_id"], "requested_by": call["requested_by"],
                "responded_by": "user", "result": token}, run_id=call["run_id"], **session)
            until("action.call.completed")
            completed = until("run.completed")["payload"]
            assert token in json.dumps(completed["final_response"]), completed
            print("PASS the reply carries the result only the client knew")
        finally:
            child.stdin.close()
            try:
                code = child.wait(20)
            except subprocess.TimeoutExpired:
                child.kill()
                raise
        assert code == 0, f"exit {code}"
    print("PASS")


if __name__ == "__main__":
    main()
