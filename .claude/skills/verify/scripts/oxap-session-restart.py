#!/usr/bin/env python3
"""Observe served oapx history across process restarts without real credentials."""
import argparse
import http.server
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import uuid

ROOT = Path(__file__).resolve().parents[4]
PROMPT = "synthetic first turn 1170"
REPLY = "synthetic saved reply 1170"
FOLLOWUP = "synthetic second turn 1170"
PARTIAL_PROMPT = "synthetic partial storage turn"
COMPACT_FOCUS = "synthetic compaction offset proof"
PARK_PROMPT = "synthetic turn after automatic parking"
TRY_EXCLUDED_READ = "try the excluded Read tool"
READ_MARKER = "unread synthetic fixture"


class Provider(http.server.BaseHTTPRequestHandler):
    requests = []

    def log_message(self, *args):
        pass

    def do_GET(self):
        body = json.dumps({"data": [{"id": "synthetic-model"}]}).encode()
        self.send_response(200)
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.requests.append(body)
        last = body["messages"][-1]
        current = json.dumps(last)
        if COMPACT_FOCUS in current:
            reply = f"<summary>{PROMPT} {REPLY}</summary>"
        elif PARTIAL_PROMPT in current:
            reply = REPLY * 6000
        else:
            reply = REPLY
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        delta, stop = {"role": "assistant", "content": reply}, "stop"
        if last["role"] == "user" and TRY_EXCLUDED_READ in current:
            delta = {"role": "assistant", "tool_calls": [{
                "index": 0, "id": "excluded-read", "type": "function",
                "function": {"name": "Read", "arguments": last["content"].split(": ", 1)[1]},
            }]}
            stop = "tool_calls"
        for delta, finish in [(delta, None), ({}, stop)]:
            data = {"id": "synthetic-completion", "object": "chat.completion.chunk",
                    "model": "synthetic-model", "choices": [{"index": 0, "delta": delta,
                                                              "finish_reason": finish}]}
            self.wfile.write(("data: " + json.dumps(data) + "\n\n").encode())
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()


class Hub:
    def __init__(self, command, environment, root, output, label, settings=None, file_limit=None):
        if file_limit:
            setup = ("import os, resource, signal, sys\n"
                     "limit = int(sys.argv[1])\n"
                     "resource.setrlimit(resource.RLIMIT_FSIZE, (limit, limit))\n"
                     "signal.signal(signal.SIGXFSZ, signal.SIG_IGN)\n"
                     "os.execv(sys.argv[2], sys.argv[2:])\n")
            command = [sys.executable, "-I", "-c", setup, str(file_limit), *command]
        self.log = (output / (label + ".jsonl")).open("w")
        self.errors = (output / (label + "-stderr.txt")).open("w")
        registry = json.loads((root / "hub.json").read_text())
        config = root / (label + ".json")
        config.write_text(json.dumps({"agent": {"stdio": "multi_session", **(settings or {}), **registry}}))
        arguments = ["serve", "--config", str(config)]
        self.process = subprocess.Popen(command + arguments,
                                        cwd=root, env=environment, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=self.errors, text=True)
        self.lines = queue.Queue()
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()
        self.number = 0

    def read(self):
        for line in self.process.stdout:
            self.log.write(line)
            self.log.flush()
            self.lines.put(json.loads(line))
        self.lines.put(None)

    def call(self, op, **fields):
        self.number += 1
        request = {"id": self.number, "op": op, **fields}
        self.log.write(json.dumps({"sent": request}) + "\n")
        self.log.flush()
        self.process.stdin.write(json.dumps(request) + "\n")
        self.process.stdin.flush()
        while True:
            response = self.lines.get(timeout=30)
            assert response is not None, "hub exited; inspect stderr"
            if response.get("id") == self.number:
                assert "error" not in response, response
                return response["result"]

    def stop(self):
        try:
            self.process.stdin.close()
            self.process.wait(timeout=15)
        finally:
            if self.process.poll() is None:
                self.process.kill()
                self.process.wait(timeout=10)
            self.reader.join(timeout=5)
            self.process.stdout.close()
            self.errors.close()
            self.log.close()
        assert self.process.returncode == 0, self.process.returncode


def envelope(kind, payload):
    return {"protocol": "oxap", "version": "0.2",
            "profile": "oxap.agent-control-core", "type": kind,
            "id": str(uuid.uuid4()), "payload": payload}


def open_session(hub, session_id, reopen=False):
    result = hub.call("open", adapter="loop", request=envelope("session.open.request", {
        "session_id": session_id, "reopen": reopen}))
    assert "error" not in result.get("payload", {}), result
    return result


def submit(hub, session_id, text):
    request = envelope("session.message.submit.request", {"session_id": session_id,
        "delivery": "auto", "messages": [{"role": "user", "content": text}]})
    request["session_id"] = session_id
    result = hub.call("submit", session_id=session_id, request=request)
    assert "error" not in result.get("payload", {}), result
    wait_idle(hub, session_id)


def wait_idle(hub, session_id):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        state = hub.call("state", session_id=session_id)
        if state["payload"].get("status") == "idle":
            return
        time.sleep(0.05)
    raise AssertionError("run did not return to idle")


def verify_idle_settings(command, environment, root, output):
    session = "idle-settings-proof"
    hub = Hub(command, environment, root, output, "idle-before")
    try:
        opened = hub.call("open", adapter="loop", request=envelope("session.open.request", {
            "session_id": session, "reasoning_level": "high",
            "compaction_policy": {"kind": "tokens", "tokens": 4096}}))
        assert opened["type"] == "session.open.response", opened
        request = envelope("session.settings.update.request", {"session_id": session,
                                                                "reasoning_level": "xhigh"})
        request["session_id"] = session
        updated = hub.call("settings", session_id=session, request=request)
        assert updated["type"] == "session.settings.update.response", updated
    finally:
        hub.stop()
    sessions = root / "home" / ".oxap" / "sessions"
    assert (sessions / (session + ".jsonl")).stat().st_size == 0, "no empty transcript marks the idle session"
    assert (sessions / (session + ".meta.json")).is_file(), "the idle session has no index"
    hub = Hub(command, environment, root, output, "idle-after")
    try:
        reopened = hub.call("open", adapter="loop", request=envelope("session.open.request", {
            "session_id": session, "reopen": True}))
        (output / "idle-reopened.json").write_text(json.dumps(reopened, indent=2))
        assert reopened["type"] == "session.open.response", reopened
        state = hub.call("state", session_id=session)["payload"]
        (output / "idle-state.json").write_text(json.dumps(state, indent=2))
        assert state.get("reasoning_level") == "xhigh", state
        assert state.get("compaction_policy") == {"kind": "tokens", "tokens": 4096}, state
    finally:
        hub.stop()
    print("PASS: an idle session reopened after restart under its updated reasoning level and its opening compaction policy")


def verify_tool_selection(hub, root, output):
    capability = hub.call("capabilities", adapter="loop")["payload"]["features"].get("run.tool_selection")
    assert capability and capability["level"] == "native" and capability["scope"] == "run", capability
    session = "selection-proof"
    opening = envelope("session.open.request", {"session_id": session, "message": {
        "delivery": "auto", "messages": [{"role": "user", "content": "open with no tools"}],
        "tool_choice": {"allowed": []}}})
    opened = hub.call("open", adapter="loop", request=opening)
    assert opened["type"] == "session.open.response", opened
    hub.call("events", session_id=session)
    wait_idle(hub, session)

    submit(hub, session, "default tools")
    all_tools = {tool["function"]["name"] for tool in Provider.requests[-1]["tools"]}
    assert len(all_tools) > 1, all_tools
    excluded = "Read"
    assert excluded in all_tools, all_tools
    (root / "selection-fixture.txt").write_text(READ_MARKER)

    def choose(policy, delivery="auto", text="choose tools"):
        request = envelope("session.message.submit.request", {
            "session_id": session, "delivery": delivery, "tool_choice": policy,
            "messages": [{"role": "user", "content": text}]})
        request["session_id"] = session
        return hub.call("submit", session_id=session, request=request)

    missing = choose({"allowed": ["missing-tool"]})
    assert missing["payload"]["admission"] == "started", missing
    wait_idle(hub, session)

    for policy, delivery in (({"allowed": [], "disallowed": []}, "auto"), ({"allowed": []}, "steer")):
        try:
            choose(policy, delivery)
        except AssertionError as refusal:
            assert isinstance(refusal.args[0], dict), refusal
            error = refusal.args[0]["error"]
            assert error["code"] == "unsupported_feature", error
            assert error["details"]["feature"] == "run.tool_selection", error
            assert error["details"]["reason"] == "unsatisfiable", error
        else:
            raise AssertionError(f"accepted unsatisfiable {delivery} tool choice")

    arguments = json.dumps({"workspace_root": str(root), "path": "selection-fixture.txt",
                            "description": "Read the synthetic fixture"})
    queued = choose({"disallowed": [excluded]}, "queue", f"{TRY_EXCLUDED_READ}: {arguments}")
    assert queued["payload"]["admission"] == "queued", queued
    wait_idle(hub, session)
    admitted = choose({"allowed": [excluded]})
    assert admitted["payload"]["admission"] == "started", admitted
    wait_idle(hub, session)
    submit(hub, session, "restored tools")
    catalog = hub.call("tools", session_id=session)["payload"]["tools"]
    assert {tool["name"] for tool in catalog} == all_tools, catalog

    observed = [{tool["function"]["name"] for tool in req.get("tools", [])}
                for req in Provider.requests]
    without_read = all_tools - {excluded}
    expected = [set(), all_tools, set(), without_read, without_read, {excluded}, all_tools]
    (output / "provider-requests.json").write_text(json.dumps(Provider.requests, indent=2))
    assert observed == expected, observed
    events = [json.loads(line) for line in (output / "tool-selection.jsonl").read_text().splitlines()]
    failures = [event["envelope"]["payload"] for event in events
                if event.get("event") == "envelope" and event["envelope"]["type"] == "action.call.failed"]
    assert any(call["name"] == excluded and call["error"]["code"] == "refused_by_policy"
               for call in failures), failures
    assert READ_MARKER not in json.dumps(Provider.requests)
    print("PASS: the excluded Read attempt settled refused_by_policy")
    print(f"PASS: tool counts for open, default, missing name, queued deny, allow, restored = {list(map(len, observed))}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--binary", default=str(ROOT / "zig/zig-out/bin/oxap"))
    parser.add_argument("--storage-recovery", action="store_true",
                        help="temporarily obstruct the transcript, then verify later saves recover metadata")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--tool-selection", action="store_true")
    mode.add_argument("--partial-write-recovery", action="store_true",
                        help="limit child file sizes, then recover after an oversized transcript append")
    mode.add_argument("--compaction-offset", action="store_true",
                        help="compact a saved conversation and retain its index offset through another turn")
    mode.add_argument("--idle-settings", action="store_true",
                      help="reopen a session that never ran and require the settings it last held")
    parser.add_argument("--auto-park", action="store_true",
                        help="park the idle harness and verify the next input reopens its history")
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix="oap-session-restart-") as temporary:
        root = Path(temporary).resolve()
        home = root / "home"
        data = home / ".oxap"
        data.mkdir(parents=True)
        binary = root / "oapx"
        shutil.copy2(args.binary, binary)
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Provider)
        server.daemon_threads = True
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        base = f"http://127.0.0.1:{server.server_port}/v1"
        (data / "providers.json").write_text(json.dumps({"providers": [{"id": "synthetic",
            "api": "openai-completions", "base_url": base, "auth": "none",
            "models": ["synthetic-model"]}]}))
        (data / "config.json").write_text(json.dumps({"model": "synthetic-model",
            "provider": "synthetic", "api": "openai-completions", "workspace": str(root)}))
        (root / "hub.json").write_text(json.dumps({"adapters": {"loop": {"type": "oxap"}}}))
        environment = {"PATH": "/usr/bin:/bin", "HOME": str(home), "TMPDIR": str(root),
                       "OXAP_KEYCHAIN_SERVICE": "oap-verify-" + str(uuid.uuid4())}
        command = [str(binary)]
        if sys.platform == "darwin":
            profile = root / "isolation.sb"
            profile.write_text('(version 1) (allow default)\n'
                '(deny network*)\n'
                '(allow network-outbound (remote ip "localhost:*"))\n'
                '(deny mach-lookup (global-name-regex #".*[Ss]ecurity.*"))\n'
                f'(deny file-read* (subpath {json.dumps(str(Path.home()))}))\n')
            command = ["/usr/bin/sandbox-exec", "-f", str(profile), str(binary)]
        hub = None
        try:
            if args.tool_selection:
                environment["NODE_ENV"] = "test"
                hub = Hub(command, environment, root, output, "tool-selection", settings={"save_sessions": False})
                verify_tool_selection(hub, root, output)
                hub.stop()
                hub = None
                assert not list(home.rglob("auth.json")), "credential file was written"
                print("Hub exit=0")
                return
            if args.idle_settings:
                verify_idle_settings(command, environment, root, output)
                assert not list(home.rglob("auth.json")), "credential file was written"
                return
            hub = Hub(command, environment, root, output, "opt-out", settings={"save_sessions": False})
            assert "session.open.reopen" not in json.dumps(hub.call("capabilities", adapter="loop"))
            open_session(hub, "unsaved-proof")
            submit(hub, "unsaved-proof", "synthetic unsaved turn")
            hub.stop()
            hub = None
            assert not any(p.is_file() for p in (data / "sessions").rglob("*")), "opt-out saved transcript"
            hub = Hub(command, environment, root, output, "before",
                      settings={"park_after": 1} if args.auto_park else {},
                      file_limit=128 * 1024 if args.partial_write_recovery else None)
            capabilities = hub.call("capabilities", adapter="loop")
            assert "session.open.reopen" in json.dumps(capabilities), capabilities
            open_session(hub, "restart-proof")
            transcript_path = data / "sessions" / "restart-proof.jsonl"
            if args.storage_recovery:
                transcript_path.unlink()
                transcript_path.mkdir()
                submit(hub, "restart-proof", "synthetic failed storage turn")
                hub.call("work.read", session_id="restart-proof")
                transcript_path.rmdir()
            if args.partial_write_recovery:
                submit(hub, "restart-proof", PARTIAL_PROMPT)
                hub.call("work.read", session_id="restart-proof")
                (output / "partial-before.jsonl").write_bytes(transcript_path.read_bytes())
            submit(hub, "restart-proof", PROMPT)
            before = hub.call("work.read", session_id="restart-proof")
            assert PROMPT in json.dumps(before) and REPLY in json.dumps(before), before
            if args.storage_recovery:
                records = transcript_path.read_text()
                (output / "storage-recovered.jsonl").write_text(records)
                metadata = [record["metadata"] for line in records.splitlines()
                            if "metadata" in (record := json.loads(line))]
                assert any(m.get("model") == "synthetic-model" and m.get("provider") == "synthetic"
                           for m in metadata), "saving recovered without model/provider metadata"
            if args.compaction_offset:
                request = envelope("session.compact.request", {"session_id": "restart-proof",
                                                              "focus": COMPACT_FOCUS})
                request["session_id"] = "restart-proof"
                result = hub.call("submit", session_id="restart-proof", request=request)
                assert "error" not in result.get("payload", {}), result
                wait_idle(hub, "restart-proof")
                hub.call("work.read", session_id="restart-proof")
                records = [json.loads(line) for line in transcript_path.read_text().splitlines()]
                assert any(r.get("event", {}).get("type") == "compaction_end" and
                           r["event"].get("outcome") == "completed" for r in records), records
                index_path = transcript_path.with_suffix(".meta.json")
                compacted_index = json.loads(index_path.read_text())
                (output / "compaction-index.json").write_text(json.dumps(compacted_index, indent=2))
                assert compacted_index["compaction_offset"] > 0, compacted_index
                assert compacted_index["compactions"] == 1, compacted_index
                submit(hub, "restart-proof", "synthetic after compaction")
                before = hub.call("work.read", session_id="restart-proof")
                later_index = json.loads(index_path.read_text())
                (output / "later-index.json").write_text(json.dumps(later_index, indent=2))
                assert later_index["compaction_offset"] == compacted_index["compaction_offset"], later_index
                assert later_index["compactions"] == 1, later_index
            if args.auto_park:
                time.sleep(1.5)
                submit(hub, "restart-proof", PARK_PROMPT)
                resumed = hub.call("state", session_id="restart-proof")
                (output / "auto-park-state.json").write_text(json.dumps(resumed, indent=2))
                assert resumed["payload"]["recovery"]["recovered"] is True, resumed
                assert all(text in json.dumps(Provider.requests[-1].get("messages", []))
                           for text in (PROMPT, REPLY, PARK_PROMPT)), "parked harness lost its conversation"
                before = hub.call("work.read", session_id="restart-proof")
            hub.stop()
            hub = None
            saved = list((data / "sessions").rglob("*"))
            assert any(p.is_file() for p in saved), "no saved session files"
            hub = Hub(command, environment, root, output, "after", settings={})
            restored = hub.call("work.read", session_id="restart-proof")
            assert PROMPT in json.dumps(restored) and REPLY in json.dumps(restored), restored
            assert [(t["role"], t["text"]) for t in restored["turns"]] == [(t["role"], t["text"]) for t in before["turns"]], restored
            open_session(hub, "restart-proof", reopen=True)
            assert hub.call("state", session_id="restart-proof")["payload"]["recovery"]["recovered"] is True
            submit(hub, "restart-proof", FOLLOWUP)
            transcript = hub.call("work.read", session_id="restart-proof")
            assert all(text in json.dumps(transcript) for text in (PROMPT, REPLY, FOLLOWUP)), transcript
            assert any(all(text in json.dumps(r.get("messages", [])) for text in (PROMPT, REPLY, FOLLOWUP))
                       for r in Provider.requests), "reopened loop did not send prior history to provider"
            hub.stop()
            hub = None
            assert not list(home.rglob("auth.json")), "credential file was written"
            (output / "provider-requests.json").write_text(json.dumps(Provider.requests, indent=2))
            (output / "restored.json").write_text(json.dumps(transcript, indent=2))
            print("PASS: serve saved synthetic user/reply; process exited 0; fresh serve read and reopened history; next provider request contained both old turns and new prompt; no credential file")
            if args.storage_recovery:
                print("PASS: failed transcript append recovered with model/provider metadata")
            if args.partial_write_recovery:
                print("PASS: file-size-limited partial append allowed the next small turn to persist")
            if args.compaction_offset:
                print("PASS: completed compaction kept its nonzero index offset through a later turn and restart")
            if args.auto_park:
                print("PASS: the next input reopened the automatically parked harness with its prior conversation")
        finally:
            if hub is not None:
                hub.stop()
            server.shutdown()
            server.server_close()
            thread.join(timeout=5)


if __name__ == "__main__":
    main()
