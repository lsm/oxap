import argparse
from contextlib import ExitStack
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import runpy
import secrets
import subprocess
import tempfile
import threading

FIXTURE = runpy.run_path(str(Path(__file__).with_name("codex-tool-source-reopen.py")))
HUB = FIXTURE["HUB"]
SELECTION = "run.tool_selection"
BUILT_INS = ["codex.command", "codex.file_change", "codex.subagent.activity", *[
    f"codex.collab.{name}" for name in ("spawnAgent", "sendInput", "resumeAgent", "wait",
        "closeAgent", "sendMessage", "followupTask", "interruptAgent", "listAgents")
]]


class Responses(FIXTURE["Responses"]):
    def do_POST(self):
        if self.path == "/model/responses":
            assert self.server.ready.wait(timeout=10), "the event subscription was never established"
        super().do_POST()


def verify(binary, codex, root, server, stack, kind, private=False):
    home, codex_home, grants = (root / name for name in ("home", "codex", "grants"))
    home.mkdir()
    grants.mkdir(mode=0o700)
    FIXTURE["CREATE"]["native_config"](codex_home, server.server_port)
    config = codex_home / "config.toml"
    config.write_text('model = "fixture"\n' + config.read_text())
    header = "Bearer " + secrets.token_urlsafe(32)
    server.routes = {"fixture": header}
    endpoint = f"http://127.0.0.1:{server.server_port}/fixture"
    source = {"id": "private_tools", "kind": "remote"}
    def attachment(session_id):
        reference = secrets.token_urlsafe(32)
        grant = grants / reference
        grant.touch(mode=0o600)
        grant.write_text(json.dumps({
            "session_id": session_id, "headers": {"Authorization": header},
            "source": {**source, "protocol": "mcp", "endpoint": endpoint},
        }))
        return {"tool_sources": [{**source, "credential_ref": reference}]}

    opening = {sid: attachment(sid) if private else {} for sid in ("plain", "bound")}
    if not private:
        with config.open("a") as cfg:
            cfg.write(f'\n[mcp_servers.private_tools]\nurl = "{endpoint}"\n'
                      f'http_headers = {{ Authorization = "{header}" }}\n')
    codex_config = config
    bindings = root / "bindings.jsonl"
    config = root / "hub.json"
    registry = {"adapters": {"codex": {
        "type": "codex", "executable": str(codex), "model": "fixture", "working_directory": str(root),
        "approval_policy": "never", "sandbox": "read-only",
        "environment": [f"HOME={home}", f"CODEX_HOME={codex_home}", "PATH=/usr/bin:/bin", "NODE_ENV=test"],
    }}}
    if kind == "zig":
        config.write_text(json.dumps({"agent": {**registry, "stdio": "multi_session", "save_sessions": False,
                                               "session_history": str(bindings), "session_tool_sources": str(grants)}}))
        command = [str(binary), "serve", f"--config={config}"]
    else:
        config.write_text(json.dumps(registry))
        command = [str(binary), "serve", "--stdio", f"--config={config}"]
    hub = HUB["Hub"](command, root, "hub")
    stack.callback(hub.cleanup)

    def message(label, choice=None):
        body = {"delivery": "auto", "messages": [{"role": "user", "content": label}]}
        if choice is not None:
            body.update(tool_choice=choice, allow_degraded_features=[SELECTION])
        return body

    def open_session(sid, **payload):
        return hub.call("open", adapter="codex", request=HUB["envelope"](
            "session.open.request", {"session_id": sid, **payload}))

    def submit(sid, label, choice=None):
        return hub.call("submit", session_id=sid, request=HUB["envelope"](
            "session.message.submit.request", {"session_id": sid, **message(label, choice)}))

    tool = "mcp.private_tools.fixture_tool"
    denied = open_session("plain", **opening["plain"])
    assert denied["ok"], denied
    early = submit("plain", "early choice", {"disallowed": [tool]})
    assert not early["ok"] and "open message" in json.dumps(early) and not server.model_requests, early
    invalid = submit("plain", "invalid choice", {"disallowed": ["codex.command"]})
    assert not invalid["ok"] and invalid["error"]["details"]["tool"] == "codex.command", invalid
    opened = open_session("bound", message=message("initial restriction", {"allowed": BUILT_INS}),
                          **opening["bound"])
    assert opened["ok"], f"open with the built-ins-only allowlist refused: {opened}"
    assert hub.call("events", session_id="bound")["ok"]
    server.ready.set()
    hub.completed("bound")
    listed = hub.call("tools", session_id="bound", allow_degraded_features=["action.tools.list"])
    assert listed["ok"] and [item["name"] for item in listed["result"]["payload"]["tools"]] == [tool], listed
    restored = submit("bound", "restore default")
    assert restored["ok"], restored
    hub.completed("bound")
    excluded = submit("bound", "exclude one", {"disallowed": [tool]})
    assert excluded["ok"], excluded
    hub.completed("bound")
    offerings = ['"fixture_tool"' in json.dumps(request["tools"]) for request in server.model_requests]
    assert offerings == [False, True, False], offerings
    assert ("fixture", "tools/list") in server.mcp_methods
    assert ("fixture", "tools/call") not in server.mcp_methods
    hub.stop()
    assert len(list(codex_home.rglob("rollout-*.jsonl"))) == 1
    for path in [bindings, *codex_home.rglob("*")]:
        if path.is_file() and (private or path != codex_config):
            assert header.encode() not in path.read_bytes()
    assert header not in json.dumps(hub.seen)
    print(f"{kind} hub exit=0; model requests=3; tool offers=0/1/0; preflight rollouts=0; bound rollouts=1")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("codex", type=Path)
    parser.add_argument("--kind", choices=("zig", "go", "rust"), default="zig")
    parser.add_argument("--private", action="store_true")
    args = parser.parse_args()
    codex = args.codex.resolve()
    version = subprocess.check_output([codex, "--version"], text=True, timeout=10,
                                      env={"PATH": "/usr/bin:/bin", "NODE_ENV": "test"}).strip()
    assert version == "codex-cli 0.171.0", version
    with ExitStack() as stack:
        root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="codex-tool-selection-"))).resolve()
        server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Responses))
        server.ready = threading.Event()
        server.model_requests = []
        server.mcp_methods = set()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        stack.callback(server.shutdown)
        verify(args.binary.resolve(), codex, root, server, stack, args.kind, args.private)
