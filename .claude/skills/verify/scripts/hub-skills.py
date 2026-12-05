import argparse
import http.client
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile


def envelope(kind, session_id, **payload):
    return {
        "protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
        "type": kind, "id": f"{kind}-{session_id}", "session_id": session_id,
        "payload": {"session_id": session_id, **payload},
    }


def check(call, expected_revision):
    caps = call("capabilities", "/adapters/memory/capabilities", adapter="memory")
    assert caps["id"].startswith("oxap-response-"), caps
    assert caps["in_reply_to"].startswith("oxap-request-"), caps
    revision = caps["capability_revision"]
    assert revision == expected_revision, caps
    features = caps["payload"]["features"]
    assert features["skills.list"]["level"] == "emulated", features
    assert features["run.skill_selection"]["scope"] == "run", features
    message = {
        "messages": [{"role": "user", "content": "Show the scripted catalog."}],
        "delivery": "auto", "skill_choice": {"disallowed": ["scripted_skill"]},
    }

    def catalog(session_id, enabled):
        response = call("skills", f"/sessions/{session_id}/skills", session_id=session_id)
        assert response["type"] == "skills.list.response", response
        assert response["session_id"] == session_id, response
        assert response["capability_revision"] == revision, response
        payload = response["payload"]
        assert payload["session_id"] == session_id, payload
        assert payload["skills"] == [
            {"name": "scripted_skill", "description": "A scripted skill enabled by default.", "enabled": enabled},
            {"name": "inactive_skill", "description": "A scripted skill disabled by default.", "enabled": False},
        ], payload
        return payload

    for session_id, opening in (("submit", {}), ("opening", {"message": message})):
        opened = call("open", "/adapters/memory/sessions", adapter="memory",
                      request=envelope("session.open.request", session_id, **opening))
        assert opened["type"] == "session.open.response", opened
        if not opening:
            catalog(session_id, True)
            admitted = call("submit", "/sessions/submit/submit", session_id=session_id,
                            request=envelope("session.message.submit.request", session_id, **message))
            assert admitted["type"] == "session.message.submit.response", admitted
            run_id = admitted["payload"]["run_id"]
        else:
            run_id = opened["payload"]["active_run_id"]
        disabled = catalog(session_id, False)
        steering = {**message, "delivery": "steer"}
        problem = call("submit", f"/sessions/{session_id}/submit", session_id=session_id,
                       request=envelope("session.message.submit.request", session_id, **steering),
                       refusal="unsupported_feature")
        assert problem["details"]["feature"] == "run.skill_selection", problem
        assert problem["details"]["reason"] == "unsatisfiable", problem
        cancel = envelope("run.cancel.request", session_id, run_id=run_id)
        cancel["run_id"] = run_id
        cancelled = call("cancel", f"/sessions/{session_id}/cancel", session_id=session_id, request=cancel)
        assert cancelled["type"] == "run.cancel.response", cancelled
        catalog(session_id, True)
    call("skills", "/sessions/missing/skills", session_id="missing", refusal="unknown_session")
    return revision, disabled


def run(binary, root, transport, go_client=None, rust=False):
    config = root / "service.json"
    config.write_text(json.dumps({"agent": {
        **transport, "adapters": {"memory": {"type": "memory"}},
        "session_history": "", "save_sessions": False, "park_after": 0,
    }}))
    env = {"PATH": os.environ["PATH"], "HOME": str(root), "TMPDIR": str(root), "NODE_ENV": "test"}
    if go_client or rust:
        args = [binary, "serve", "--stdio" if "stdio" in transport else "--addr=127.0.0.1:0"]
    else:
        args = [binary, "serve", "--config", config]
    with subprocess.Popen(args, cwd=root, env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          bufsize=0) as process:
        def read():
            assert select.select([process.stdout], [], [], 10)[0], "hub did not answer"
            line = process.stdout.readline()
            assert line, "hub closed its output"
            return line

        serial = 0
        if "http" in transport:
            address = read().decode().strip()
            assert address.startswith("listening on http://127.0.0.1:"), address
            connection = http.client.HTTPConnection("127.0.0.1", int(address.rsplit(":", 1)[1]), timeout=10)

        def call(op, path, refusal=None, **params):
            nonlocal serial
            if "http" in transport:
                request = params.get("request")
                connection.request("POST" if request else "GET", path,
                                   json.dumps(request) if request else None,
                                   {"Content-Type": "application/json"} if request else {})
                response = connection.getresponse()
                wire = json.loads(response.read())
                status = {"unknown_session": 404, "unsupported_feature": 400}.get(refusal, 200)
                assert response.status == status, (response.status, wire)
                if refusal:
                    assert wire["type"] == "error.response", wire
                    assert wire["id"].startswith("oxap-error-"), wire
                    error = wire["payload"]["error"]
                    assert error["code"] == refusal, wire
                    return error
                return wire
            serial += 1
            process.stdin.write((json.dumps({"id": serial, "op": op, **params}) + "\n").encode())
            wire = json.loads(read())
            assert wire["id"] == serial, wire
            if refusal:
                assert wire["error"]["code"] == refusal, wire
                return wire["error"]
            assert wire["ok"], wire
            return wire["result"]

        try:
            observed = check(call, "reference-memory-v21" if go_client or rust else "reference-memory-v20")
            if "http" in transport:
                if go_client:
                    checked = subprocess.run([go_client, address.split()[-1]], cwd=root, env=env, timeout=15)
                    assert checked.returncode == 0, checked.returncode
                    print(f"Go client exit={checked.returncode}", flush=True)
                if rust:
                    script = Path(__file__).with_name("ts-client-skills.mjs")
                    checked = subprocess.run(["node", script, address.split()[-1]], cwd=root, env=env, timeout=15)
                    assert checked.returncode == 0, checked.returncode
                    print(f"TypeScript client exit={checked.returncode}", flush=True)
                process.terminate()
            else:
                process.stdin.close()
            assert process.wait(timeout=10) == 0, process.returncode
            print(f"{next(iter(transport))}: 5 catalogs, 3 refusals, OXAP correlation IDs, hub exit={process.returncode}", flush=True)
            return observed
        finally:
            if "http" in transport:
                connection.close()
            if process.poll() is None:
                process.kill()


def check_raw_revision(binary, root, hub_revision, go):
    config = root / "raw.json"
    config.write_text(json.dumps({"agent": {
        "stdio": "raw", "adapter": "memory", "adapters": {"memory": {"type": "memory"}},
    }}))
    raw_revision = "reference-memory-v19"
    request = envelope("capabilities.request", "raw")
    request["payload"] = {}
    stale = {**envelope("session.open.request", "raw"), "capability_revision": hub_revision}
    current = {**envelope("session.open.request", "raw"), "capability_revision": raw_revision,
               "id": "open-current"}
    env = {"PATH": os.environ["PATH"], "HOME": str(root), "TMPDIR": str(root), "NODE_ENV": "test"}
    args = [binary, "serve", "agent"] if go else [binary, "serve", "--config", config]
    result = subprocess.run(args, cwd=root, env=env, text=True,
                            input="".join(json.dumps(frame) + "\n" for frame in (request, stale, current)),
                            capture_output=True, timeout=15)
    assert result.returncode == 0, result.stderr
    answers = {frame["in_reply_to"]: frame for line in result.stdout.splitlines()
               if (frame := json.loads(line)).get("in_reply_to")}
    caps = answers[request["id"]]
    assert caps["capability_revision"] == raw_revision, caps
    features = caps["payload"]["features"]
    assert "skills.list" not in features and "run.skill_selection" not in features, features
    denied = answers[stale["id"]]
    assert denied["type"] == "error.response", denied
    error = denied["payload"]["error"]
    assert error["code"] == "stale_capabilities", denied
    assert error["details"]["current_revision"] == raw_revision, denied
    opened = answers[current["id"]]
    assert opened["type"] == "session.open.response", opened
    assert opened["capability_revision"] == raw_revision, opened
    print(f"raw: accepted {raw_revision}, refused {hub_revision}, endpoint exit={result.returncode}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=lambda path: Path(path).resolve())
    parser.add_argument("--go-client", type=lambda path: Path(path).resolve())
    parser.add_argument("--rust", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="hub-skills-") as folder:
        root = Path(folder)
        stdio = run(args.binary, root, {"stdio": "multi_session"}, args.go_client, args.rust)
        http = run(args.binary, root, {"http": "127.0.0.1:0"}, args.go_client, args.rust)
        assert stdio == http, (stdio, http)
        check_raw_revision(args.binary, root, stdio[0], args.go_client is not None or args.rust)
