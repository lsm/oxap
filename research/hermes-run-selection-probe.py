import argparse
import hashlib
import json
import os
from pathlib import Path
from queue import Queue
import subprocess
import sys
import tempfile
from threading import Thread
import time


PIN = {
    "tui_gateway/entry.py": "93fbdcdfd0e71dd7a338b4b1cb011748cddfb369",
    "tui_gateway/contracts/prompt_voice.py": "2f86d68dd346683daf2be261d7fa7a3d43ec3112",
    "tui_gateway/methods_prompt.py": "fa2aff54e5d8731681726284b52666cb1cadd76d",
    "tui_gateway/methods_tools.py": "c3f95d21fa281be3849568f2393dbc88d91f16a5",
}


def observe(source, python, root):
    for name, expected in PIN.items():
        data = (source / name).read_bytes()
        digest = hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest()
        assert digest == expected, (name, digest)
    print(f"Pinned source blobs verified={len(PIN)}")
    home = root / "home"
    profile = home / ".hermes"
    for name in ("enabled-fixture", "disabled-fixture"):
        skill = profile / "skills" / "verification" / name / "SKILL.md"
        skill.parent.mkdir(parents=True)
        skill.write_text(f"---\nname: {name}\ndescription: Synthetic fixture\n---\nFixture.\n")
    (profile / "config.yaml").write_text("skills:\n  disabled: [disabled-fixture]\n")

    command = [python, "-B", "-m", "tui_gateway.entry"]
    if sys.platform == "darwin":
        sandbox = root / "isolation.sb"
        sandbox.write_text(
            '(version 1) (allow default) (deny network*)\n'
            '(deny mach-lookup (global-name-regex #".*[Ss]ecurity.*"))\n'
            f'(deny file-read* (subpath {json.dumps(str(Path.home()))}))\n'
        )
        command = ["/usr/bin/sandbox-exec", "-f", sandbox, *command]
    env = {"PATH": os.defpath, "HOME": str(home), "HERMES_HOME": str(profile),
           "TMPDIR": str(root), "NODE_ENV": "test"}
    with (root / "stderr.log").open("w+") as log:
        gateway = subprocess.Popen(command, cwd=source, env=env, stdin=subprocess.PIPE,
                                   stdout=subprocess.PIPE, stderr=log, text=True)
        lines = Queue()

        def read():
            for line in gateway.stdout:
                lines.put(line)
            lines.put(None)

        reader = Thread(target=read, daemon=True)
        reader.start()
        request_id = 0

        def receive(deadline):
            line = lines.get(timeout=max(0, deadline - time.monotonic()))
            assert line is not None, "gateway closed its output"
            return json.loads(line)

        def call(method, **params):
            nonlocal request_id
            request_id += 1
            message = {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
            gateway.stdin.write(json.dumps(message) + "\n")
            gateway.stdin.flush()
            deadline = time.monotonic() + 20
            while True:
                reply = receive(deadline)
                if reply.get("id") == request_id:
                    return reply

        try:
            ready = receive(time.monotonic() + 20)
            assert ready["params"]["type"] == "gateway.ready", ready
            opened = call("session.create")["result"]
            session = opened["session_id"]
            assert opened["info"]["lazy"], opened
            print("gateway.ready and lazy session.create observed")

            tools = call("tools.show", session_id=session)["result"]
            names = {tool["name"] for group in tools["sections"] for tool in group["tools"]}
            assert "read_file" in names and tools["total"] > 0, names
            print(f"tools.show entries={tools['total']}, including read_file")
            skills = call("skills.manage", action="list")["result"]["skills"]
            assert skills["verification"] == ["enabled-fixture"], skills
            print("skills.manage returned enabled fixture name and omitted disabled fixture")

            for field, value in (
                ("tool_choice", {"allowed": []}),
                ("skill_choice", {"disallowed": ["enabled-fixture"]}),
                ("enabled_toolsets", []),
                ("disabled_toolsets", ["file"]),
                ("disabled_skills", ["enabled-fixture"]),
            ):
                error = call("prompt.submit", session_id=session, text="probe", **{field: value})["error"]
                assert error["code"] == 4000 and field in error["message"], error
                print(f"prompt.submit rejected {field}, code={error['code']}")

            profile_change = call("tools.configure", action="disable", names=["file"])["result"]
            assert profile_change["changed"] == ["file"] and not profile_change["reset"], profile_change
            rows = call("tools.list")["result"]["toolsets"]
            files = next(row for row in rows if row["name"] == "file")
            assert not files["enabled"], files
            print("tools.configure disabled the profile's file toolset on a later tools.list read")
            closed = call("session.close", session_id=session)["result"]
            assert closed["closed"] and not closed["messages"], closed
        except Exception:
            log.seek(0)
            print(log.read(), file=sys.stderr)
            raise
        finally:
            gateway.stdin.close()
            try:
                exit_code = gateway.wait(timeout=10)
            except subprocess.TimeoutExpired:
                gateway.kill()
                gateway.wait(timeout=5)
                raise
            finally:
                reader.join(timeout=5)
                gateway.stdout.close()
        assert exit_code == 0, exit_code
        print(f"Gateway exit={exit_code}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("source", type=Path)
    parser.add_argument("python", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="hermes-run-selection-") as workdir:
        observe(args.source.resolve(), args.python.absolute(), Path(workdir).resolve())
