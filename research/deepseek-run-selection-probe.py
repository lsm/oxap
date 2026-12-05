import argparse
import json
import os
from pathlib import Path
from queue import Queue
import subprocess
import sys
import tempfile
from threading import Thread
import time


VERSION = "0.2.2-rc.5"
PROMPT = [{"type": "text", "text": "Synthetic run selection probe"}]


def verify(node, entry, root):
    metadata = json.loads((entry.parent.parent / "package.json").read_text())
    assert metadata["name"] == "@deepseek-ai/dsh" and metadata["version"] == VERSION
    home = root / "home"
    home.mkdir()
    env = {"PATH": f"{node.parent}{os.pathsep}{os.defpath}", "HOME": str(home),
           "DSH_HOME": str(home / ".dsh"), "NODE_ENV": "test",
           "DSH_TELEMETRY_DISABLED": "1", "TMPDIR": str(root)}
    command = [node, entry, "sdk"]
    if sys.platform == "darwin":
        sandbox = root / "isolation.sb"
        sandbox.write_text(
            '(version 1) (allow default) (deny network*)\n'
            '(deny mach-lookup (global-name-regex #".*[Ss]ecurity.*"))\n'
            f'(deny file-read* (subpath {json.dumps(str(Path.home()))}))\n'
        )
        command = ["/usr/bin/sandbox-exec", "-f", sandbox, *command]
    with (root / "stderr.log").open("w+") as log:
        runtime = subprocess.Popen(command, env=env, cwd=root, text=True, stderr=log,
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        lines = Queue()
        events = []
        request_id = 0

        def read():
            for line in runtime.stdout:
                lines.put(line)
            lines.put(None)

        reader = Thread(target=read, daemon=True)
        reader.start()

        def call(method, **params):
            nonlocal request_id
            request_id += 1
            request = {"jsonrpc": "2.0", "method": method, "id": request_id, "params": params}
            runtime.stdin.write(json.dumps(request) + "\n")
            runtime.stdin.flush()
            deadline = time.monotonic() + 20
            while True:
                line = lines.get(timeout=max(0, deadline - time.monotonic()))
                assert line is not None, "runtime closed its output"
                frame = json.loads(line)
                if frame.get("id") == request_id:
                    return frame
                if frame.get("method") == "session.event":
                    events.append(frame["params"])

        def observe_turn(session, **extra):
            receipt = call("session/prompt", sessionId=session, contentBlocks=PROMPT, **extra)
            assert receipt["result"]["messageId"]
            assert call("session/wait", sessionId=session)["result"] == {}
            turn = [frame["event"] for frame in events if frame["sessionId"] == session]
            headers = [event["data"]["header"] for event in turn if event["type"] == "request/header"]
            assert len(headers) == 1, len(headers)
            names = {tool["name"] for tool in headers[0]["tools"]}
            skill_texts = [block["text"] for event in turn if event["type"] == "user/message"
                           for block in event["data"]["content"] if block["type"] == "text"
                           and "<available_skills>" in block["text"]]
            assert len(skill_texts) == 1, len(skill_texts)
            reason = next(event["data"]["reason"] for event in turn if event["type"] == "turn/end")
            assert reason["kind"] == "error" and reason["error"]["code"] == "MISSING_CREDENTIAL", reason
            return names, skill_texts[0]

        try:
            result = call("initialize", cwd=str(root), provider="deepseek-official",
                          model="deepseek-v4-flash")["result"]
            assert result["serverInfo"] == {
                "name": "deepseek-harness-sdk-runtime", "version": "0.0.1"}
            print(f"dsh {VERSION} initialized SDK runtime 0.0.1")
            session = "a" * 32
            for method in ("tools/list", "skills/list", "session/tools/list", "session/skills/list"):
                error = call(method, sessionId=session)["error"]
                assert error["code"] == -32603 and "unknown" in error["message"], error
                print(f"{method} unknown, code={error['code']}")

            controls = {"toolChoice": {"allowed": []}, "skillChoice": {"disallowed": ["office"]}}
            query = call("session/query", sessionId=session, contentBlocks=PROMPT, **controls)
            assert query["error"]["code"] == -32603 and "requires only" in query["error"]["message"]
            print("session/query refused extra selection fields")

            baseline_tools, baseline_skills = observe_turn(session)
            chosen_tools, chosen_skills = observe_turn("b" * 32, **controls)
            assert baseline_tools and chosen_tools == baseline_tools
            assert "- `office`:" in baseline_skills and chosen_skills == baseline_skills
            print(f"Two session/prompt receipts and request headers, tools={len(chosen_tools)} each")
            print("Both skill reminders still included office")
            print("Both turns ended MISSING_CREDENTIAL before a provider call")

            assert call("shutdown")["result"] == {}
        except Exception:
            log.seek(0)
            print(log.read(), file=sys.stderr)
            raise
        finally:
            runtime.stdin.close()
            try:
                exit_code = runtime.wait(timeout=10)
            except subprocess.TimeoutExpired:
                runtime.kill()
                runtime.wait(timeout=5)
                raise
            finally:
                reader.join(timeout=5)
                runtime.stdout.close()
        assert exit_code == 0, exit_code
        print(f"SDK runtime exit={exit_code}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("node", type=Path)
    parser.add_argument("dsh_entry", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="dsh-run-selection-") as directory:
        verify(args.node.absolute(), args.dsh_entry.resolve(), Path(directory).resolve())
