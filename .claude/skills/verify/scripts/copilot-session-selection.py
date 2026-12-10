"""Check session-open tool choices through a public hub and a Copilot stdio peer."""
import argparse
import json
import os
import select
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[4]


def verify(binary):
    with tempfile.TemporaryDirectory(prefix="copilot-session-selection-") as directory:
        work = Path(directory)
        log = work / "native.jsonl"
        config = work / "serve.json"
        pin = next(entry for entry in json.loads((ROOT / "harnesses/copilot-cli.json").read_text())["versions"]
                   if entry["status"] == "current")
        env = {"HOME": directory, "PATH": os.defpath, "TMPDIR": directory, "NODE_ENV": "test",
               "OXAP_SYNTHETIC_LOG": str(log), "OXAP_SYNTHETIC_VERSION": pin["endpoint_version"]}
        config.write_text(json.dumps({"adapters": {"copilot": {
            "type": "copilot", "executable": sys.executable, "working_directory": directory,
            "args": [str(Path(__file__).with_name("copilot-synthetic-server.py"))],
            "environment": list(env),
        }}}))
        operations = [{"op": "capabilities", "adapter": "copilot"}]
        cases = [
            (None, None),
            ({"allowed": ["view"]}, {"availableTools": ["view"]}),
            ({"disallowed": ["bash"]}, {"excludedTools": ["bash"]}),
            ({"allowed": []}, {"availableTools": []}),
            ({"disallowed": []}, {"excludedTools": []}),
        ]

        def request(op, session, kind, **payload):
            target = {"adapter": "copilot"} if op == "open" else {"session_id": session}
            return {"op": op, **target, "request": {
                "protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
                "type": kind, "id": f"{op}-{session}", "session_id": session,
                "payload": {"session_id": session, **payload},
            }}

        for index, (choice, _) in enumerate(cases):
            session = f"session-{index}"
            payload = {"tool_choice": choice} if choice is not None else {}
            operations.extend([
                request("open", session, "session.open.request", **payload),
                {"op": "state", "session_id": session},
                request("submit", session, "session.message.submit.request", delivery="auto",
                        messages=[{"role": "user", "content": "hello"}], tool_choice={"allowed": []}),
                {"op": "close", "session_id": session},
            ])
        operations.extend([
            request("open", "malformed", "session.open.request", tool_choice={}),
            request("open", "pattern", "session.open.request", tool_choice={"allowed": ["v*"]}),
        ])
        with (work / "hub-stderr.txt").open("w+") as stderr, subprocess.Popen(
            [str(binary.resolve()), "serve", "--stdio", "--config", str(config)],
            cwd=work, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=stderr, bufsize=0,
        ) as hub:
            try:
                replies = {}
                for index, operation in enumerate(operations):
                    hub.stdin.write((json.dumps(dict(id=index, **operation)) + "\n").encode())
                    assert select.select([hub.stdout], [], [], 10)[0], operation
                    answer = json.loads(hub.stdout.readline())
                    assert answer["id"] == index, answer
                    replies[index] = answer
                hub.stdin.close()
                exit_code = hub.wait(timeout=10)
                stderr.seek(0)
                assert exit_code == 0, stderr.read()
            finally:
                if hub.poll() is None:
                    hub.kill()
                    hub.wait(timeout=5)
        features = replies[0]["result"]["payload"]["features"]
        support = features.get("session.tool_selection")
        assert support and (support["level"], support["scope"], support["modes"]) == (
            "native", "session", ["session_open"],
        ), support
        assert "run.tool_selection" not in features and "session.skill_selection" not in features, features
        for index, (choice, _) in enumerate(cases):
            opened, state, refused, closed = (replies[1 + index * 4 + offset] for offset in range(4))
            for response in (opened, state):
                assert response["ok"] and response["result"]["payload"].get("tool_choice") == choice, response
            details = refused["error"]["details"]
            assert details["feature"] == "run.tool_selection" and details["reason"] == "unadvertised", refused
            assert closed["ok"], closed
        for identifier in (len(operations) - 2, len(operations) - 1):
            error = replies[identifier]["error"]
            assert error["code"] == "unsupported_feature" and error["details"]["reason"] == "unsatisfiable", error
        native = [json.loads(line) for line in log.read_text().splitlines()]
        assert sum(event.get("started", False) for event in native) == len(cases), native
        creates = [event["params"].get("tools") for event in native if event.get("method") == "session.create"]
        assert creates == [tools for _, tools in cases], creates
        assert not any(event.get("method") == "session.send" for event in native), native
        print(f"PASS {binary.name}: {len(creates)} session creates, two opening refusals, "
              f"{len(cases)} run-scoped refusals, hub exit={hub.returncode}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    verify(parser.parse_args().binary)
