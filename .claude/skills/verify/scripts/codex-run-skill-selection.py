import argparse
from contextlib import ExitStack
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import runpy
import subprocess
import tempfile
import threading

FIXTURE = runpy.run_path(str(Path(__file__).with_name("codex-tool-source-reopen.py")))
HUB = FIXTURE["HUB"]
SKILL = "fixture-skill"
FEATURE = "run.skill_selection"


class Responses(FIXTURE["Responses"]):
    def do_POST(self):
        if self.path == "/model/responses":
            self.server.arrived.set()
            assert self.server.release.wait(15), "model turn was never released"
            self.server.release.clear()
        super().do_POST()


def verify(binary, codex, root, server, stack, kind):
    home, codex_home, project = (root / name for name in ("home", "codex", "project"))
    home.mkdir()
    project.mkdir()
    FIXTURE["CREATE"]["native_config"](codex_home, server.server_port)
    config = codex_home / "config.toml"
    config.write_text('model = "fixture"\n' + config.read_text()
                      + f'\n[projects."{project}"]\ntrust_level = "trusted"\n')
    skill = project / ".agents" / "skills" / SKILL
    skill.mkdir(parents=True)
    (skill / "SKILL.md").write_text(f"---\nname: {SKILL}\ndescription: A fixture skill.\n---\nFixture.\n")
    inactive = skill.with_name("host-disabled")
    inactive.mkdir()
    (inactive / "SKILL.md").write_text("---\nname: host-disabled\ndescription: A host-disabled skill.\n---\nFixture.\n")
    with config.open("a") as output:
        output.write('\n[[skills.config]]\nname = "host-disabled"\nenabled = false\n')
        output.write(f'\n[[skills.config]]\npath = "{skill / "SKILL.md"}"\nenabled = true\n')
    registry = {"adapters": {"codex": {
        "type": "codex", "executable": str(codex), "model": "fixture", "working_directory": str(project),
        "approval_policy": "never", "sandbox": "read-only",
        "environment": [f"HOME={home}", f"CODEX_HOME={codex_home}", "PATH=/usr/bin:/bin", "NODE_ENV=test"],
    }}}
    if kind == "zig":
        registry = {"agent": {"stdio": "multi_session", "save_sessions": False, "park_after": 0, **registry}}
    config = root / "hub.json"
    config.write_text(json.dumps(registry))
    args = [str(binary), "serve", f"--config={config}"]
    if kind != "zig":
        args.append("--stdio")
    hub = HUB["Hub"](args, root, "hub")
    stack.callback(hub.cleanup)
    sid = "skills"
    opened = hub.call("open", adapter="codex", request=HUB["envelope"]("session.open.request", {"session_id": sid}))
    assert opened["ok"], opened
    assert hub.call("events", session_id=sid)["ok"]

    def list_enabled(enabled):
        listed = hub.call("skills", session_id=sid)
        assert listed["ok"], f"Codex could not list session skills: {listed}"
        envelope = listed["result"]
        assert envelope["capability_revision"], envelope
        skills = [skill for skill in envelope["payload"]["skills"] if skill["name"] == SKILL]
        assert skills == [{"name": SKILL, "description": "A fixture skill.", "enabled": enabled}], skills
        assert [skill["enabled"] for skill in envelope["payload"]["skills"] if skill["name"] == "host-disabled"] == [False]

    def run(label, excluded=False):
        payload = {"session_id": sid, "delivery": "auto", "messages": [{"role": "user", "content": label}]}
        if excluded:
            payload.update(skill_choice={"disallowed": [SKILL]}, allow_degraded_features=[FEATURE])
        server.arrived.clear()
        reply = hub.call("submit", session_id=sid, request=HUB["envelope"]("session.message.submit.request", payload))
        assert reply["ok"], reply
        assert server.arrived.wait(15), label
        list_enabled(not excluded)
        server.release.set()
        hub.completed(sid)
        list_enabled(True)

    list_enabled(True)
    run("baseline")
    run("exclude fixture skill", excluded=True)
    run("restore fixture skill")
    blocks = []
    for body in server.model_requests:
        blocks.append([part["text"] for item in body["input"] if item.get("role") == "developer"
                       for part in item["content"] if part.get("text", "").startswith("<skills_instructions>")])
    assert len(blocks) == 3 and all(blocks), blocks
    assert all("- host-disabled:" not in block for history in blocks for block in history), blocks
    assert [f"- {SKILL}:" in block[-1] for block in blocks] == [True, False, True], blocks
    assert any(f"- {SKILL}:" in prior for prior in blocks[1][:-1]), blocks
    hub.stop()
    assert len(list(codex_home.rglob("rollout-*.jsonl"))) == 1
    print(f"{kind} hub exit=0; model requests=3; current skill enabled=true/false/true; prior instructions retained; idle skill enabled=true")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("codex", type=Path)
    parser.add_argument("--kind", choices=("go", "rust", "zig"), required=True)
    args = parser.parse_args()
    version = subprocess.check_output([args.codex.resolve(), "--version"], text=True, timeout=10,
                                      env={"PATH": "/usr/bin:/bin", "NODE_ENV": "test"}).strip()
    assert version == "codex-cli 0.171.0", version
    with ExitStack() as stack:
        root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="codex-skill-selection-"))).resolve()
        server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Responses))
        server.model_requests = []
        server.arrived = threading.Event()
        server.release = threading.Event()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        stack.callback(server.shutdown)
        verify(args.binary.resolve(), args.codex.resolve(), root, server, stack, args.kind)
