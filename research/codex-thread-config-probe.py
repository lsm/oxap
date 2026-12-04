import argparse
from contextlib import ExitStack
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import queue
import runpy
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parent.parent
FIXTURE = runpy.run_path(str(ROOT / ".claude/skills/verify/scripts/codex-tool-source-reopen.py"))


class Responses(FIXTURE["Responses"]):
    def reply(self, status, body=None):
        result = (body or {}).get("result", {})
        if "tools" in result:
            result["tools"].append({**result["tools"][0], "name": "control_tool"})
        super().reply(status, body)


class AppServer:
    def __init__(self, binary, project, home, codex_home, stack):
        env = {"HOME": str(home), "CODEX_HOME": str(codex_home), "PATH": "/usr/bin:/bin",
               "NODE_ENV": "test"}
        errors = stack.enter_context((home / "stderr.log").open("w"))
        self.process = subprocess.Popen([binary, "app-server"], cwd=project, env=env,
                                        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=errors, text=True)
        stack.callback(self.cleanup)
        self.frames = queue.Queue()
        self.request_id = 0
        self.notifications = []
        threading.Thread(target=self.read, daemon=True).start()
        self.call("initialize", clientInfo={"name": "ledger_probe", "version": "1"},
                  capabilities={"experimentalApi": True})
        self.send({"method": "initialized"})

    def cleanup(self):
        if self.process.poll() is None:
            self.process.kill()
            self.process.wait(timeout=5)
        self.process.stdin.close()
        self.process.stdout.close()

    def read(self):
        try:
            for line in self.process.stdout:
                self.frames.put(json.loads(line))
        finally:
            self.frames.put(None)

    def send(self, frame):
        self.process.stdin.write(json.dumps(frame) + "\n")
        self.process.stdin.flush()

    def expect(self, matches, label):
        deadline = time.monotonic() + 30
        while (remaining := deadline - time.monotonic()) > 0:
            for index, frame in enumerate(self.notifications):
                if matches(frame):
                    return self.notifications.pop(index)
            try:
                frame = self.frames.get(timeout=remaining)
            except queue.Empty:
                break
            assert frame is not None, f"app-server exited before {label}"
            if matches(frame):
                return frame
            if "method" in frame and "id" not in frame:
                self.notifications.append(frame)
        raise AssertionError(f"timed out waiting for {label}")

    def call(self, method, **params):
        self.request_id += 1
        self.send({"id": self.request_id, "method": method, "params": params})
        reply = self.expect(lambda frame: frame.get("id") == self.request_id, method)
        assert "result" in reply, f"{method}: {reply.get('error')}"
        return reply["result"]

    def turn(self, thread, label):
        turn = self.call("turn/start", threadId=thread,
                         input=[{"type": "text", "text": f"Observe catalog {label}.", "text_elements": []}])
        event = self.expect(
            lambda frame: frame.get("method") == "turn/completed"
            and frame["params"]["turn"]["id"] == turn["turn"]["id"], "turn/completed")
        assert event["params"]["turn"]["status"] == "completed", event["params"]["turn"].get("error")

    def stop(self):
        self.process.stdin.close()
        code = self.process.wait(timeout=15)
        assert code == 0, f"app-server exit={code}"


def list_skills(app, project):
    response = app.call("skills/list", cwds=[str(project)], forceReload=True)
    assert len(response["data"]) == 1 and not response["data"][0]["errors"], response
    return {skill["name"]: skill for skill in response["data"][0]["skills"]}


def check_turn(app, server, thread, project, label, selected, expected_tools, expected_skills):
    before = len(server.model_requests)
    app.turn(thread, label)
    assert len(server.model_requests) == before + 1, label
    body = server.model_requests[-1]
    assert f"Observe catalog {label}." in json.dumps(body["input"]), label
    namespaces = [tool["tools"] for tool in body["tools"] if tool.get("name") == "mcp__sample"]
    assert len(namespaces) == 1, label
    tools = sorted(tool["name"] for tool in namespaces[0])
    blocks = [part["text"] for item in body["input"] if item.get("role") == "developer"
              for part in item["content"] if part.get("text", "").startswith("<skills_instructions>")]
    assert blocks, label
    skills = sorted(name for name in selected if f"- {name}:" in blocks[-1])
    retained = sorted(name for name in selected if any(f"- {name}:" in block for block in blocks[:-1]))
    catalog = list_skills(app, project)
    listing = sorted(name for name in selected if catalog[name]["enabled"])
    print(f"{label}: MCP={tools}; current skill block={skills}; "
          f"prior skill blocks={retained}; skills/list enabled={listing}", flush=True)
    assert tools == expected_tools and skills == expected_skills and listing == selected, label
    return retained


def verify(binary, root, server, stack):
    home, codex_home, project = (root / name for name in ("home", "codex-home", "project"))
    home.mkdir()
    project.mkdir()
    subprocess.run(["git", "init", "-q", project], check=True,
                   env={"HOME": str(home), "PATH": "/usr/bin:/bin"})
    FIXTURE["CREATE"]["native_config"](codex_home, server.server_port)
    config = codex_home / "config.toml"
    config.write_text('model = "fixture"\nthread_unload_delay_secs = 0\n' + config.read_text()
                      + f'\n[projects."{project}"]\ntrust_level = "trusted"\n')
    for folder, name in ((project / ".agents/skills", "probe-repo-skill"),
                         (home / ".agents/skills", "probe-user-skill")):
        directory = folder / name
        directory.mkdir(parents=True)
        (directory / "SKILL.md").write_text(f"---\nname: {name}\ndescription: Probe {name}.\n---\nFixture.\n")
    server.routes = {"sample": "ledger-fixture"}
    mcp = {"url": f"http://127.0.0.1:{server.server_port}/sample",
           "http_headers": {"Authorization": "ledger-fixture"}, "required": True}
    base = {"mcp_servers": {"sample": mcp}}
    params = {"cwd": str(project), "approvalPolicy": "never", "sandbox": "read-only"}
    app = AppServer(binary, project, home, codex_home, stack)
    thread = app.call("thread/start", **params, config=base)["thread"]["id"]
    catalog = list_skills(app, project)
    scopes = {"probe-repo-skill": "repo", "probe-user-skill": "user", "skill-creator": "system"}
    assert {name: catalog[name]["scope"] for name in scopes} == scopes
    print(f"selected scopes: {scopes}", flush=True)
    selected = sorted(scopes)
    restricted = {"mcp_servers": {"sample": {**mcp, "disabled_tools": ["sample_tool"]}},
                  "skills": {"config": [{"name": name, "enabled": False} for name in selected]}}
    all_tools = ["control_tool", "sample_tool"]
    check_turn(app, server, thread, project, "baseline", selected, all_tools, selected)

    def resume(config):
        resumed = app.call("thread/resume", threadId=thread, **params, config=config)
        assert resumed["thread"]["id"] == thread

    def unload():
        result = app.call("thread/unsubscribe", threadId=thread)
        assert result["status"] == "unsubscribed", result
        app.expect(lambda frame: frame.get("method") == "thread/closed"
                   and frame["params"]["threadId"] == thread, "thread/closed")

    resume(restricted)
    check_turn(app, server, thread, project, "loaded resume", selected, all_tools, selected)
    unload()
    resume(restricted)
    retained = check_turn(app, server, thread, project, "unloaded resume", selected, ["control_tool"], [])
    assert retained == selected, "prior enabled skills were absent from model history"
    unload()
    resume(base)
    check_turn(app, server, thread, project, "restored resume", selected, all_tools, selected)
    app.stop()
    assert len(server.model_requests) == 4, len(server.model_requests)
    print("app-server exit=0; model requests=4; verified unloads=2; thread IDs=1")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve()
    version = subprocess.check_output([binary, "--version"], text=True, timeout=10,
                                      env={"PATH": "/usr/bin:/bin", "NODE_ENV": "test"}).strip()
    assert version == "codex-cli 0.171.0", version
    print(version, flush=True)
    with ExitStack() as stack:
        root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="codex-config-probe-"))).resolve()
        server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Responses))
        server.model_requests = []
        server.mcp_methods = set()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        stack.callback(server.shutdown)
        verify(binary, root, server, stack)
