import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


def main(kind, binary):
    with tempfile.TemporaryDirectory(prefix="pi-session-selection-") as directory:
        work = Path(directory)
        argv_log = work / "argv.json"
        child = work / "pi-fixture"
        child.write_text(f"""#!{Path(os.sys.executable).resolve()}
import json
from pathlib import Path
import sys

with Path({str(argv_log)!r}).open("a") as log:
    log.write(json.dumps(sys.argv[1:]) + "\\n")
for line in sys.stdin:
    request = json.loads(line)
    assert request["type"] == "get_state", request
    print(json.dumps({{"type": "response", "id": request["id"], "command": "get_state",
                      "success": True, "data": {{"sessionId": "native", "isStreaming": False,
                      "thinkingLevel": "off", "steeringMode": "all", "followUpMode": "all"}}}}),
          flush=True)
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
        cases = [
            ("allow", {"allowed": ["read"]}, ["--tools", "read,mcp__"]),
            ("deny", {"disallowed": ["bash", "write"]}, ["--exclude-tools", "bash,write"]),
            ("empty", {"allowed": []}, ["--tools", ""]),
        ]
        controls = []
        for identifier, choice, _ in cases + [("pattern", {"allowed": ["r*"]}, [])]:
            controls.extend([
                {"op": "open", "adapter": "pi", "request": {
                    "protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
                    "type": "session.open.request", "id": identifier, "session_id": identifier,
                    "payload": {"session_id": identifier, "tool_choice": choice}}},
                {"op": "state", "session_id": identifier},
                {"op": "close", "session_id": identifier},
            ])
        operations = [{"op": "capabilities", "adapter": "pi"}, *controls]
        result = subprocess.run(
            args, input="".join(json.dumps({"id": i, **op}) + "\n" for i, op in enumerate(operations)),
            capture_output=True, text=True, cwd=work, timeout=35,
            env={"PATH": os.defpath, "HOME": directory, "TMPDIR": directory, "NODE_ENV": "test"},
        )
        assert result.returncode == 0, result.stderr
        answers = {answer["id"]: answer for answer in map(json.loads, result.stdout.splitlines())}
        features = answers[0]["result"]["payload"]["features"]
        support = features.get("session.tool_selection")
        assert support and (support["level"], support["scope"], support["modes"]) == (
            "native", "session", ["session_open"]), support
        assert "run.tool_selection" not in features and "session.skill_selection" not in features, features
        launched = list(map(json.loads, argv_log.read_text().splitlines()))
        assert len(launched) == len(cases), launched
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
        print(f"{kind}: three retained launch choices, one pre-spawn refusal, hub exit={result.returncode}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("kind", choices=("go", "rust", "zig"))
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    main(args.kind, args.binary)
