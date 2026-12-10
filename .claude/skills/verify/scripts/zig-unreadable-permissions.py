#!/usr/bin/env python3
"""Answers `approve_always` through a real `oxap serve --config` in ask mode and
checks what is left in permissions.json. Usage: zig-unreadable-permissions.py <oxap binary>."""
import http.server
import importlib.util
import json
import pathlib
import shutil
import sys
import tempfile
import threading
import uuid

spec = importlib.util.spec_from_file_location("wake", pathlib.Path(__file__).with_name("shell-job-wake.py"))
wake = importlib.util.module_from_spec(spec)
spec.loader.exec_module(wake)

EARLIER = {"tool_name": "Shell", "operation": "shell", "command": "touch earlier", "decision": "deny"}
READABLE = json.dumps({"decisions": [EARLIER]})
NEWER = json.dumps({"decisions": [EARLIER, {"tool_name": "Shell", "operation": "shell", "command": "x", "decision": "allow_until"}]})
TYPO = READABLE[:-1]


def ask(hub, session):
    wake.submit(hub, session, [{"command": "touch made"}])
    kinds = ("action.permission.requested", "run.completed", "run.failed")
    _, event = hub.until(wake.is_type(*kinds), 30)
    return event


def scenario(binary, name, text):
    root = pathlib.Path(tempfile.mkdtemp(prefix="oxap-permissions-")).resolve()
    home, work = root / "home", root / "work"
    (home / ".oxap").mkdir(parents=True)
    work.mkdir()
    wake.Model.workspace = str(work)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), wake.Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    (home / ".oxap" / "providers.json").write_text(json.dumps({"providers": [{"id": "probe", "api": "openai-completions",
        "base_url": f"http://127.0.0.1:{server.server_address[1]}/v1", "auth": "none", "models": ["probe-model"]}]}))
    (home / ".oxap" / "config.json").write_text(json.dumps({"model": "probe-model", "provider": "probe", "api": "openai-completions", "workspace": str(work)}))
    (root / "hub.json").write_text(json.dumps({"agent": {"stdio": "multi_session", "adapters": {"loop": {"type": "oxap"}}}}))
    store = home / ".oxap" / "permissions.json"
    store.write_text(text)
    environment = {"PATH": "/usr/bin:/bin", "HOME": str(home), "TMPDIR": str(root), "OXAP_KEYCHAIN_SERVICE": "oxap-probe-" + uuid.uuid4().hex}
    hub = wake.Hub(binary, root, environment, work)
    try:
        metadata = {"oxap": {"permission_mode": "ask", "workspace_root": str(work)}}
        hub.call("open", adapter="loop", request=wake.envelope("session.open.request", {"session_id": "probe", "metadata": metadata}))
        hub.call("events", session_id="probe")
        asked = ask(hub, "probe")
        assert asked["type"] == "action.permission.requested", asked
        given = asked["payload"]
        answer = {key: given[key] for key in ("interaction_id", "requested_by", "responded_by", "session_id", "run_id")}
        answer.update(granted=True, choice_id="approve_always")
        hub.call("resolve", session_id="probe", request=wake.envelope("action.permission.resolve.request", answer,
                                                                     session_id="probe", run_id=given["run_id"]))
        hub.until(wake.is_type("run.completed"), 30)
        assert (work / "made").exists(), "the approved command did not run"
        again = ask(hub, "probe")
        assert again["type"] == "run.completed", "the always answer did not last the session"
        return store.read_text()
    finally:
        wake.plan.clear()
        hub.process.terminate()
        code = hub.process.wait(timeout=10)
        server.shutdown()
        server.server_close()
        shutil.rmtree(root, ignore_errors=True)
        print(f"{name}: serve exit {code}")


def main():
    binary = pathlib.Path(sys.argv[1]).resolve()
    failed = 0
    for name, text in (("typo", TYPO), ("newer format", NEWER)):
        left = scenario(binary, name, text)
        kept = left == text
        failed += not kept
        print(f"{name}: {'left untouched' if kept else 'OVERWRITTEN with ' + left}")
    decisions = json.loads(scenario(binary, "readable", READABLE))["decisions"]
    kept = len(decisions) == 2 and decisions[0] == EARLIER and decisions[1]["command"] == "touch made" and decisions[1]["decision"] == "allow"
    failed += not kept
    print(f"readable: {'earlier and new decisions both saved' if kept else 'WRONG ' + json.dumps(decisions)}")
    print("PASS" if not failed else f"FAIL: {failed}")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
