import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
from urllib.error import URLError
from urllib.parse import urlencode
from urllib.request import Request, urlopen


def probe(binary, root):
    home = root / "home"
    home.mkdir()
    left, right = (root / "left").resolve(), (root / "right").resolve()
    for location, name, flag in (
        (left, "oxap-probe-manual", "disable-model-invocation: true\n"),
        (right, "oxap-probe-default", ""),
    ):
        skill = location / ".opencode" / "skills" / name / "SKILL.md"
        skill.parent.mkdir(parents=True)
        skill.write_text(f"---\nname: {name}\ndescription: Probe {name}\n{flag}---\nFixture.\n")
    env = {
        "HOME": str(home),
        "PATH": os.defpath,
        "NODE_ENV": "test",
        "OPENCODE_DISABLE_MODELS_FETCH": "1",
        "OPENCODE_PASSWORD": "local-probe",
        **{f"XDG_{name.upper()}_HOME": str(home / name)
           for name in ("config", "data", "cache", "state")},
    }
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    auth = "Basic " + base64.b64encode(b"opencode:local-probe").decode()

    def request(path, payload=None):
        req = Request(
            f"http://127.0.0.1:{port}{path}",
            data=None if payload is None else json.dumps(payload).encode(),
            headers={"Authorization": auth, "Content-Type": "application/json"},
        )
        with urlopen(req, timeout=6) as reply:
            return reply.status, json.load(reply)

    def listing(workspace, name):
        query = urlencode({"location[directory]": workspace})
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            status, answer = request(f"/api/skill?{query}")
            assert status == 200 and Path(answer["location"]["directory"]) == workspace
            entries = {entry["name"]: entry for entry in answer["data"]
                       if entry["name"].startswith("oxap-probe-")}
            if name in entries:
                assert set(entries) == {name}, entries.keys()
                print(f"GET /api/skill: HTTP {status}, {name}, fields={sorted(entries[name])}")
                return entries[name]
            time.sleep(0.1)
        raise RuntimeError(f"OpenCode did not discover {name}")

    with (root / "server.log").open("w+") as log:
        server = subprocess.Popen(
            [binary, "serve", "--hostname", "127.0.0.1", "--port", str(port)],
            cwd=left, env=env, stdout=log, stderr=log,
        )
        try:
            deadline = time.monotonic() + 15
            while True:
                try:
                    assert request("/api/info")[0] == 200
                    break
                except URLError:
                    if server.poll() is not None or time.monotonic() >= deadline:
                        raise
                    time.sleep(0.1)

            manual = "oxap-probe-manual"
            default = "oxap-probe-default"
            for workspace, name, autoinvoke in ((left, manual, False), (right, default, None)):
                entry = listing(workspace, name)
                assert entry["description"] == f"Probe {name}"
                assert entry.get("autoinvoke") is autoinvoke and "enabled" not in entry

            rule = {"action": "skill", "resource": default, "effect": "deny"}
            status, answer = request(
                "/api/session",
                {"location": {"directory": str(right)}, "permissions": [rule]},
            )
            assert status == 200 and rule in answer["data"]["permissions"], answer
            denied = listing(right, default)
            assert "enabled" not in denied and denied.get("autoinvoke") is None
            print(f"POST /api/session: HTTP {status}, deny rule retained; skill still listed")
        except Exception:
            log.seek(0)
            print(log.read())
            raise
        finally:
            if server.poll() is None:
                server.terminate()
                try:
                    server.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait(timeout=5)
            print(f"Native server exit={server.returncode}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("opencode", type=Path)
    binary = parser.parse_args().opencode.resolve()
    with binary.open("rb") as artifact:
        print(f"Binary SHA-256: {hashlib.file_digest(artifact, 'sha256').hexdigest()}")
    with tempfile.TemporaryDirectory(prefix="oxap-opencode-skills-") as workdir:
        probe(binary, Path(workdir))
