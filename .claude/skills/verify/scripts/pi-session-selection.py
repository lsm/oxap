import argparse
import json
import os
import select
from pathlib import Path
import subprocess
import tempfile


def main(kind, binary):
    with tempfile.TemporaryDirectory(prefix="pi-session-selection-") as directory:
        work = Path(directory)
        argv_log = work / "argv.json"
        native_file = work / "session.jsonl"
        native_file.write_text('{"type":"session","id":"native"}\n')
        child = work / "pi-fixture"
        child.write_text(f"""#!{Path(os.sys.executable).resolve()}
import json
from pathlib import Path
import sys

with Path({str(argv_log)!r}).open("a") as log:
    log.write(json.dumps(sys.argv[1:]) + "\\n")
for line in sys.stdin:
    request = json.loads(line)
    command = request["type"]
    if command == "switch_session":
        assert request["sessionPath"] == {str(native_file)!r}, request
        data = {{"cancelled": False}}
    else:
        assert command == "get_state", request
        data = {{"sessionId": "native", "sessionFile": {str(native_file)!r}, "isStreaming": False,
                "isCompacting": False, "autoCompactionEnabled": True,
                "thinkingLevel": "off", "steeringMode": "all", "followUpMode": "all"}}
    print(json.dumps({{"type": "response", "id": request["id"], "command": command,
                      "success": True, "data": data}}), flush=True)
""")
        child.chmod(0o700)
        config = work / "serve.json"
        settings = {"adapters": {"pi": {"type": "pi", "executable": str(child), "working_directory": str(work)}}}
        if kind == "zig":
            settings = {"agent": {"stdio": "multi_session", **settings}}
        config.write_text(json.dumps(settings))
        args = [str(binary.resolve()), "serve", "--config", str(config)]
        if kind != "zig":
            args.append("--stdio")
        if kind == "go":
            args.extend(["--session-history", str(work / "history.jsonl")])
        cases = [
            ("allow", {"allowed": ["read"]}, ["--tools", "read,mcp__"]),
            ("deny", {"disallowed": ["bash", "write"]}, ["--exclude-tools", "bash,write"]),
            ("empty", {"allowed": []}, ["--tools", ""]),
        ]
        def open_session(identifier, session_id, **payload):
            return {"op": "open", "adapter": "pi", "request": {
                "protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
                "type": "session.open.request", "id": identifier, "session_id": session_id,
                "payload": {"session_id": session_id, **payload}}}

        operations = [{"op": "capabilities", "adapter": "pi"}]
        for identifier, choice, _ in cases:
            operations.extend([
                open_session(identifier, identifier, tool_choice=choice),
                {"op": "state", "session_id": identifier},
                {"op": "close", "session_id": identifier},
            ])
        operations.append(open_session("pattern", "pattern", tool_choice={"allowed": ["r*"]}))
        if kind != "rust":
            operations.extend([
                open_session("change", "allow", reopen=True, tool_choice={"allowed": ["write"]}),
                open_session("reopen", "allow", reopen=True),
                {"op": "state", "session_id": "allow"},
                {"op": "close", "session_id": "allow"},
                open_session("malformed", "allow", reopen=True, tool_choice={}),
            ])
        mcp_opened = len(operations)
        mcp_choice = {"allowed": ["mcp__fixture__first"]}
        operations.extend([
            open_session("mcp", "mcp", tool_choice=mcp_choice),
            {"op": "state", "session_id": "mcp"},
            {"op": "close", "session_id": "mcp"},
        ])
        with subprocess.Popen(
            args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            cwd=work, bufsize=0,
            env={"PATH": os.defpath, "HOME": directory, "TMPDIR": directory, "NODE_ENV": "test"},
        ) as process:
            try:
                answers = {}
                for index, operation in enumerate(operations):
                    process.stdin.write((json.dumps({"id": index, **operation}) + "\n").encode())
                    assert select.select([process.stdout], [], [], 10)[0], operation
                    answer = json.loads(process.stdout.readline())
                    assert answer["id"] == index, answer
                    answers[index] = answer
                process.stdin.close()
                exit_code = process.wait(timeout=10)
                assert exit_code == 0, process.stderr.read().decode()
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=5)
        features = answers[0]["result"]["payload"]["features"]
        support = features.get("session.tool_selection")
        assert support == {
            "level": "native", "scope": "session", "modes": ["session_open"],
            "reason": "Pi applies tool names at process start",
        }, support
        assert "run.tool_selection" not in features and "session.skill_selection" not in features, features
        launched = list(map(json.loads, argv_log.read_text().splitlines()))
        assert len(launched) == len(cases) + int(kind != "rust") + 1, (launched, answers.get(12))
        for at, (identifier, choice, flags) in enumerate(cases):
            opened = 3 * at + 1
            for index in (opened, opened + 1):
                answer = answers[index]
                assert answer["ok"] and answer["result"]["payload"]["tool_choice"] == choice, answer
            assert answers[opened + 2]["ok"], answers[opened + 2]
            argv = launched[at]
            assert argv[argv.index(flags[0]) + 1] == flags[1], argv
        refused = answers[10]["error"]
        assert refused["code"] == "unsupported_feature" and refused["details"]["tool"] == "r*", refused
        reopened = 0
        if kind != "rust":
            refused = answers[11]["error"]
            assert refused["code"] == "unsupported_feature" and refused["details"] == {
                "feature": "session.tool_selection", "reason": "unsatisfiable",
            }, refused
            for index in (12, 13):
                assert answers[index]["ok"] and answers[index]["result"]["payload"]["tool_choice"] == {
                    "allowed": ["read"],
                }, answers[index]
            assert answers[14]["ok"], answers[14]
            malformed = answers[15]["error"]
            assert malformed["code"] == "unsupported_feature" and malformed["details"] == {
                "feature": "session.tool_selection", "reason": "unsatisfiable",
            }, malformed
            assert malformed["message"].endswith("tool_choice carries neither allowed nor disallowed"), malformed
            assert launched[len(cases)] == launched[0], launched
            reopened = 1
        for index in (mcp_opened, mcp_opened + 1):
            answer = answers[index]
            assert answer["ok"] and answer["result"]["payload"]["tool_choice"] == mcp_choice, answer
        assert answers[mcp_opened + 2]["ok"], answers[mcp_opened + 2]
        argv = launched[-1]
        assert argv[argv.index("--tools") + 1] == "mcp__fixture__first", argv
        print(f"{kind}: four retained launch choices, one pattern refusal, {reopened} reopened, hub exit={exit_code}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("kind", choices=("go", "rust", "zig"))
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    main(args.kind, args.binary)
