import json
import os
from pathlib import Path
import select
import subprocess
import sys
from tempfile import TemporaryDirectory


def opening(identifier, **controls):
    return {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
            "type": "session.open.request", "id": identifier, "session_id": "demo",
            "payload": {"session_id": "demo", **controls}}


def main(binary, zig=False):
    tool = {"disallowed": ["another_tool"]}
    skill = {"disallowed": ["scripted_skill"]}
    operations = [
        ("capabilities", {"adapter": "memory"}),
        ("open", {"adapter": "memory", "request": opening("open", tool_choice=tool, skill_choice=skill)}),
        ("state", {"session_id": "demo"}),
        ("skills", {"session_id": "demo"}),
        ("close", {"session_id": "demo"}),
        ("open", {"adapter": "memory", "request": opening("change", reopen=True,
                                                          skill_choice={"disallowed": []})}),
        ("open", {"adapter": "memory", "request": opening("change-tool", reopen=True,
                                                          tool_choice={"disallowed": []})}),
        ("open", {"adapter": "memory", "request": opening("change-both", reopen=True,
                                                          tool_choice={"disallowed": []},
                                                          skill_choice={"disallowed": []})}),
        ("open", {"adapter": "memory", "request": opening("reopen", reopen=True)}),
        ("skills", {"session_id": "demo"}),
        ("open", {"adapter": "codex", "request": opening("unadvertised", tool_choice=tool,
                                                         skill_choice=skill)}),
    ]
    with TemporaryDirectory(prefix="oxap-session-selection-") as work:
        env = {"PATH": os.environ["PATH"], "HOME": work, "TMPDIR": work,
               "NODE_ENV": "test", "OXAP_KEYCHAIN_SERVICE": work}
        config = Path(work) / "hub.json"
        adapters = {
            "memory": {"type": "memory"},
            "codex": {"type": "codex", "executable": str(Path(work) / "absent-codex")},
        }
        settings = {"adapters": adapters}
        args = [Path(binary).resolve(), "serve"]
        if zig:
            settings = {"agent": {**settings, "stdio": "multi_session", "save_sessions": False}}
        else:
            args.append("--stdio")
        config.write_text(json.dumps(settings))
        with subprocess.Popen([*args, "--config", config], cwd=work, env=env,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0) as process:
            try:
                replies = {}
                for index, (op, fields) in enumerate(operations, 1):
                    request = {"id": index, "op": op, **fields}
                    process.stdin.write((json.dumps(request) + "\n").encode())
                    assert select.select([process.stdout], [], [], 10)[0], request
                    reply = json.loads(process.stdout.readline())
                    assert reply["id"] == index, reply
                    replies[index] = reply
                process.stdin.close()
                assert process.wait(timeout=10) == 0
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=5)
    descriptor = replies[1]["result"]["payload"]["features"]
    for key in ("session.tool_selection", "session.skill_selection"):
        support = descriptor.get(key)
        assert support and support["scope"] == "session" and "session_open" in support["modes"], support
    for index, key in ((6, "skill"), (7, "tool"), (8, "skill")):
        assert not replies[index]["ok"], replies[index]
        error = replies[index]["error"]
        feature = f"session.{key}_selection"
        assert error["code"] == "unsupported_feature", error
        assert error["details"] == {"feature": feature, "reason": "unsatisfiable"}, error
        assert error["message"] == (
            f"adapter: unsupported input: {feature} (unsatisfiable): a reopen retains its original {key} choice"
        ), error
    for index in (2, 3, 9):
        assert replies[index]["ok"], replies[index]
        snapshot = replies[index]["result"]["payload"]
        assert snapshot["tool_choice"] == tool and snapshot["skill_choice"] == skill, snapshot
    for index in (4, 10):
        entries = replies[index]["result"]["payload"]["skills"]
        assert {"name": "scripted_skill", "description": "A scripted skill enabled by default.",
                "enabled": False} in entries, entries
    assert not replies[11]["ok"], replies[11]
    error = replies[11]["error"]
    assert error["code"] == "unsupported_feature" and error["details"] == {
        "feature": "session.skill_selection", "reason": "unadvertised", "field": "skill_choice",
    }, error
    print("PASS: two session selection features, three retained state snapshots, two skill catalogs, four typed refusals, hub exit=0")


if __name__ == "__main__":
    main(sys.argv[1], zig=sys.argv[2:] == ["--zig"])
