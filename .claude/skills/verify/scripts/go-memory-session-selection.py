import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


def opening(identifier, **controls):
    return {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
            "type": "session.open.request", "id": identifier, "session_id": "demo",
            "payload": {"session_id": "demo", **controls}}


def main(binary):
    tool = {"disallowed": ["another_tool"]}
    skill = {"disallowed": ["scripted_skill"]}
    operations = [
        ("capabilities", {"adapter": "memory"}),
        ("open", {"adapter": "memory", "request": opening("open", tool_choice=tool, skill_choice=skill)}),
        ("state", {"session_id": "demo"}),
        ("skills", {"session_id": "demo"}),
        ("close", {"session_id": "demo"}),
        ("open", {"adapter": "memory", "request": opening("reopen", reopen=True)}),
        ("skills", {"session_id": "demo"}),
    ]
    with TemporaryDirectory(prefix="oxap-session-selection-") as work:
        env = {"PATH": os.environ["PATH"], "HOME": work, "TMPDIR": work,
               "NODE_ENV": "test", "OXAP_KEYCHAIN_SERVICE": work}
        requests = [{"id": index, "op": op, **fields}
                    for index, (op, fields) in enumerate(operations, 1)]
        result = subprocess.run([Path(binary).resolve(), "serve", "--stdio"],
                                input="".join(json.dumps(request) + "\n" for request in requests),
                                cwd=work, env=env, text=True, capture_output=True,
                                timeout=30, check=True)
    messages = [json.loads(line) for line in result.stdout.splitlines()]
    replies = {item["id"]: item for item in messages if "ok" in item}
    descriptor = replies[1]["result"]["payload"]["features"]
    for key in ("session.tool_selection", "session.skill_selection"):
        support = descriptor.get(key)
        assert support and support["scope"] == "session" and "session_open" in support["modes"], support
    for index in (2, 3, 6):
        assert replies[index]["ok"], replies[index]
        snapshot = replies[index]["result"]["payload"]
        assert snapshot["tool_choice"] == tool and snapshot["skill_choice"] == skill, snapshot
    for index in (4, 7):
        entries = replies[index]["result"]["payload"]["skills"]
        assert {"name": "scripted_skill", "description": "A scripted skill enabled by default.",
                "enabled": False} in entries, entries
    print("PASS: two capabilities, three retained state snapshots, two skill catalogs, hub exit=0")


if __name__ == "__main__":
    main(sys.argv[1])
