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
import time

FIXTURE = runpy.run_path(str(Path(__file__).with_name("codex-tool-source-reopen.py")))
HUB = FIXTURE["HUB"]
SELECTION = "run.tool_selection"
BUILT_INS = ["codex.command", "codex.file_change", "codex.subagent.activity", *[
    f"codex.collab.{name}" for name in ("spawnAgent", "sendInput", "resumeAgent", "wait",
        "closeAgent", "sendMessage", "followupTask", "interruptAgent", "listAgents")
]]


def verify(binary, codex, root, server, stack):
    home, codex_home, grants = (root / name for name in ("home", "codex", "grants"))
    home.mkdir()
    grants.mkdir(mode=0o700)
    FIXTURE["CREATE"]["native_config"](codex_home, server.server_port)
    config = codex_home / "config.toml"
    config.write_text('model = "fixture"\n' + config.read_text())
    ref, header = secrets.token_urlsafe(32), "Bearer " + secrets.token_urlsafe(32)
    server.routes = {"fixture": header}
    endpoint = f"http://127.0.0.1:{server.server_port}/fixture"
    source = {"id": "private_tools", "kind": "remote"}
    grant = grants / ref
    grant.touch(mode=0o600)
    grant.write_text(json.dumps({"session_id": "bound", "headers": {"Authorization": header},
                                 "source": {**source, "protocol": "mcp", "endpoint": endpoint}}))
    bindings = root / "bindings.jsonl"
    config = root / "hub.json"
    config.write_text(json.dumps({"agent": {
        "stdio": "multi_session", "save_sessions": False, "session_history": str(bindings),
        "session_tool_sources": str(grants), "adapters": {"codex": {
            "type": "codex", "executable": str(codex), "model": "fixture", "working_directory": str(root),
            "approval_policy": "never", "sandbox": "read-only",
            "environment": [f"HOME={home}", f"CODEX_HOME={codex_home}", "PATH=/usr/bin:/bin", "NODE_ENV=test"],
        }},
    }}))
    hub = HUB["Hub"]([str(binary), "serve", f"--config={config}"], root, "hub")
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

    def await_turn(sid, label):
        deadline = time.monotonic() + 20
        while not any(frame.get("envelope", {}).get("type") == "run.completed"
                      and frame["envelope"].get("session_id") == sid for frame in hub.seen):
            remaining = deadline - time.monotonic()
            assert remaining > 0, f"run did not complete: {label}"
            event = hub.lines.get(timeout=remaining)
            assert event.get("envelope", {}).get("type") != "run.failed", event
            hub.seen.append(event)

    denied = open_session("plain")
    assert denied["ok"], denied
    early = submit("plain", "early choice", {"disallowed": ["codex.command"]})
    assert not early["ok"] and not server.model_requests, early
    opened = open_session("bound", tool_sources=[{**source, "credential_ref": ref}],
                          message=message("initial restriction", {"allowed": BUILT_INS}))
    assert opened["ok"], f"open with the built-ins-only allowlist refused: {opened}"
    assert hub.call("events", session_id="bound")["ok"]
    await_turn("bound", "initial restriction")
    assert len(server.model_requests) == 1
    assert '"fixture_tool"' not in json.dumps(server.model_requests[-1]["tools"])
    hub.seen.clear()
    restored = submit("bound", "without a choice")
    assert restored["ok"], restored
    await_turn("bound", "without a choice")
    assert len(server.model_requests) == 2
    assert '"fixture_tool"' in json.dumps(server.model_requests[-1]["tools"])
    hub.seen.clear()
    excluded = submit("bound", "exclude a listed tool", {"disallowed": ["mcp.private_tools.fixture_tool"]})
    assert excluded["ok"], excluded
    await_turn("bound", "exclude a listed tool")
    assert len(server.model_requests) == 3
    assert '"fixture_tool"' not in json.dumps(server.model_requests[-1]["tools"])
    assert ("fixture", "tools/list") in server.mcp_methods
    assert ("fixture", "tools/call") not in server.mcp_methods
    hub.stop()
    assert len(list(codex_home.rglob("rollout-*.jsonl"))) == 1
    for path in [bindings, *codex_home.rglob("*")]:
        if path.is_file():
            assert ref.encode() not in path.read_bytes() and header.encode() not in path.read_bytes()
    print("Zig hub exit=0; model requests=3; tool offers=0/1/0; preflight rollouts=0; bound rollouts=1")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("codex", type=Path)
    args = parser.parse_args()
    codex = args.codex.resolve()
    version = subprocess.check_output([codex, "--version"], text=True, timeout=10,
                                      env={"PATH": "/usr/bin:/bin", "NODE_ENV": "test"}).strip()
    assert version == "codex-cli 0.171.0", version
    with ExitStack() as stack:
        root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="codex-tool-selection-"))).resolve()
        server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), FIXTURE["Responses"]))
        server.model_requests = []
        server.mcp_methods = set()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        stack.callback(server.shutdown)
        verify(args.binary.resolve(), codex, root, server, stack)
