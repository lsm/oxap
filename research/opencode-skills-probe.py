import argparse
import base64
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode
from urllib.request import Request, urlopen


@contextmanager
def native_server(binary, root, workspace):
    home = root / "home"
    home.mkdir()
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

    def request(path, payload=None, *, method=None):
        req = Request(
            f"http://127.0.0.1:{port}{path}",
            method=method,
            data=None if payload is None else json.dumps(payload).encode(),
            headers={"Authorization": auth, "Content-Type": "application/json"},
        )
        try:
            with urlopen(req, timeout=6) as reply:
                data = reply.read()
                return reply.status, json.loads(data) if data else None
        except HTTPError as error:
            return error.code, None

    with (root / "server.log").open("w+") as log:
        server = subprocess.Popen(
            [binary, "serve", "--hostname", "127.0.0.1", "--port", str(port)],
            cwd=workspace, env=env, stdout=log, stderr=log,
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

            yield request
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


def probe_skills(binary, root):
    left, right = (root / "left").resolve(), (root / "right").resolve()
    for location, name, flag in (
        (left, "oxap-probe-manual", "disable-model-invocation: true\n"),
        (right, "oxap-probe-default", ""),
    ):
        skill = location / ".opencode" / "skills" / name / "SKILL.md"
        skill.parent.mkdir(parents=True)
        skill.write_text(f"---\nname: {name}\ndescription: Probe {name}\n{flag}---\nFixture.\n")
    def listing(request, workspace, name):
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

    with native_server(binary, root, left) as request:
        manual = "oxap-probe-manual"
        default = "oxap-probe-default"
        for workspace, name, autoinvoke in ((left, manual, False), (right, default, None)):
            entry = listing(request, workspace, name)
            assert entry["description"] == f"Probe {name}"
            assert entry.get("autoinvoke") is autoinvoke and "enabled" not in entry

        rule = {"action": "skill", "resource": default, "effect": "deny"}
        status, answer = request(
            "/api/session",
            {"location": {"directory": str(right)}, "permissions": [rule]},
        )
        assert status == 200 and rule in answer["data"]["permissions"], answer
        denied = listing(request, right, default)
        assert "enabled" not in denied and denied.get("autoinvoke") is None
        print(f"POST /api/session: HTTP {status}, deny rule retained; skill still listed")


def probe_tools(binary, root):
    with native_server(binary, root, root) as request:
        for path in ("/api/tool", "/api/tool/ids", "/api/experimental/tool",
                     "/api/experimental/tool/ids"):
            status, _ = request(path)
            assert status == 404, (path, status)
            print(f"GET {path}: HTTP {status}")

        for path in ("/api/mcp", "/api/agent"):
            status, answer = request(path)
            assert status == 200 and isinstance(answer["data"], list), (path, status)
            print(f"GET {path}: HTTP {status}, entries={len(answer['data'])}")

        rule = {"action": "bash", "resource": "*", "effect": "deny"}
        status, answer = request("/api/session", {})
        assert status == 200, status
        print(f"POST /api/session: HTTP {status}")
        session = "/api/session/" + answer["data"]["id"]
        status, _ = request(session, {"permissions": [rule]}, method="PATCH")
        assert status == 204, status
        print(f"PATCH session: HTTP {status}")
        for read in range(1, 3):
            status, answer = request(session)
            assert status == 200 and rule in answer["data"]["permissions"], status
            print(f"GET session: HTTP {status}, deny rule retained on read {read}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("opencode", type=Path)
    parser.add_argument("--tools", action="store_true")
    args = parser.parse_args()
    binary = args.opencode.resolve()
    with binary.open("rb") as artifact:
        print(f"Binary SHA-256: {hashlib.file_digest(artifact, 'sha256').hexdigest()}")
    with tempfile.TemporaryDirectory(prefix="oxap-opencode-probe-") as workdir:
        probe = probe_tools if args.tools else probe_skills
        probe(binary, Path(workdir))
