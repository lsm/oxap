import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import runpy
import sys
import tempfile
import time

SCRIPT = Path(__file__).resolve()
ROOT = SCRIPT.parents[4]
CORPUS = ROOT / "fixtures/adapters/codex-appserver-0.171.0-oxap-writes/tool-selection.json"
HUB = runpy.run_path(str(SCRIPT.with_name("deepseek-native-resume.py")))
NATIVE_ID = "bound-thread"
TOOL = "mcp.fixture.raw_tool"
FEATURE = "run.tool_selection"
SKILL_CORPUS = CORPUS.with_name("skill-selection.json")
CATALOG = {"data": [{"name": "fixture", "tools": {
    "raw_tool": {"name": "raw_tool", "inputSchema": {"type": "object"}},
}}]}


def native(root):
    scenario = json.loads((root / "scenario.json").read_text())
    current = -1
    turns = 0
    tool_offered = True
    ephemeral = False
    blocked_skill = False
    pending_turn = None
    start_pending = False
    skill = scenario.get("skill")

    def send(frame):
        print(json.dumps(frame), flush=True)

    def close(thread):
        send({"method": "thread/closed", "params": {"threadId": thread}})

    def turn_event(turn, event, status):
        send({"method": "turn/" + event, "params": {
            "threadId": NATIVE_ID, "turn": {"id": turn, "status": status}
        }})

    with (root / "native.jsonl").open("a", buffering=1) as frames:
        for line in sys.stdin:
            frame = json.loads(line)
            if "id" not in frame:
                continue
            method, params = frame["method"], frame.get("params", {})
            frames.write(json.dumps([method, params]) + "\n")
            result = {}
            late = False
            if method == "initialize":
                result = {"userAgent": "fixture", "codexHome": "/fixture",
                          "platformFamily": "unix", "platformOs": "linux"}
            elif method == "model/list":
                result = {"data": []}
            elif method == "config/read":
                result = {"config": {"mcp_servers": {"fixture": {"disabled_tools": ["host_disabled"]}}}}
                if skill is not None:
                    result["config"]["skills"] = {"config": [{"name": scenario["host_disabled"], "enabled": False}]}
            elif method == "skills/list":
                assert skill is not None and params["cwds"] == [str(root)], params
                result = {"data": [{"skills": [
                    {"name": skill, "description": "Fixture skill", "enabled": True,
                     "path": str(root / "SKILL.md"), "scope": "repo"},
                    {"name": scenario["host_disabled"], "description": "Host disabled", "enabled": False},
                ], "errors": []}]}
            elif method == "thread/start":
                ephemeral = params.get("ephemeral", False)
                settings = params.get("config", {}).get("mcp_servers", {}).get("fixture", {})
                tool_offered = "raw_tool" not in settings.get("disabled_tools", [])
                result = {"thread": {"id": "preflight" if ephemeral else NATIVE_ID}, "model": "fixture"}
            elif method == "mcpServerStatus/list":
                if skill is not None:
                    time.sleep(1)
                result = CATALOG if tool_offered else {"data": [{"name": "fixture", "tools": {}}]}
            elif method == "thread/unsubscribe":
                current += 1
                change = scenario["changes"][current]
                assert params["threadId"] == NATIVE_ID
                if change.get("close") == "before-reply":
                    close(NATIVE_ID)
                result = {"status": change["unsubscribe"]}
            elif method == "thread/loaded/list":
                change = scenario["changes"][current]
                result = {"data": [NATIVE_ID] if change["loaded"] else []}
                late = change.get("close") == "late"
            elif method == "thread/resume":
                change = scenario["changes"][current]
                assert params["threadId"] == NATIVE_ID
                if not change["resume"]:
                    send({"id": frame["id"], "error": {"code": -32602, "message": "resume refused"}})
                    continue
                if skill is None:
                    mcp = params["config"]["mcp_servers"]["fixture"]
                    assert set(mcp["disabled_tools"]) == {"raw_tool", "host_disabled"}, mcp
                    tool_offered = False
                else:
                    blocked_skill = change["excluded"]
                    skills_config = params.get("config", {}).get("skills")
                    if blocked_skill:
                        assert skills_config == {"config": [
                            {"name": scenario["host_disabled"], "enabled": False},
                            {"name": skill, "enabled": False},
                        ]}, skills_config
                    else:
                        assert skills_config is None, skills_config
                result = {"thread": {"id": NATIVE_ID}, "model": "fixture", "cwd": str(root),
                          "approvalPolicy": "never", "sandbox": {"type": "readOnly"}}
            elif method == "turn/start":
                assert not ephemeral and params["threadId"] == NATIVE_ID
                turns += 1
                prompt = params["input"][0]["text"]
                if skill is None:
                    assert tool_offered == (prompt == "baseline"), (prompt, tool_offered)
                else:
                    assert blocked_skill == (prompt == "selected"), (prompt, blocked_skill)
                result = {"turn": {"id": f"turn-{turns}", "status": "inProgress"}}
            else:
                raise AssertionError(method)
            send({"id": frame["id"], "result": result})
            if late:
                close(NATIVE_ID)
            if method == "turn/start":
                if scenario["id"] == "open-message":
                    (root / "events-ready").read_bytes()
                turn = f"turn-{turns}"
                start_pending = blocked_skill
                if not start_pending:
                    turn_event(turn, "started", "inProgress")
                if skill is None:
                    turn_event(turn, "completed", "completed")
                else:
                    pending_turn = turn
            if method == "skills/list" and pending_turn is not None:
                (root / "events-ready").read_bytes()
                if start_pending:
                    turn_event(pending_turn, "started", "inProgress")
                    start_pending = False
                else:
                    turn_event(pending_turn, "completed", "completed")
                    pending_turn = None


def run(binary, kind, scenario):
    with ExitStack() as stack:
        root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="codex-selection-replay-"))).resolve()
        (root / "home").mkdir()
        (root / "scenario.json").write_text(json.dumps(scenario))
        if scenario["id"] in {"open-message", "skill-catalog"}:
            os.mkfifo(root / "events-ready", 0o600)
        app = root / "codex"
        app.write_text(f"#!/bin/sh\nexec '{sys.executable}' '{SCRIPT}' --fixture '{root}'\n")
        app.chmod(0o700)
        registry = {"adapters": {"codex": {"type": "codex", "executable": str(app), "model": "fixture",
                     "working_directory": str(root), "approval_policy": "never", "sandbox": "read-only",
                     "environment": [f"HOME={root / 'home'}", "PATH=/usr/bin:/bin", "NODE_ENV=test"]}}}
        if kind == "zig":
            registry = {"agent": {"stdio": "multi_session", "save_sessions": False, "park_after": 0, **registry}}
        config = root / "hub.json"
        config.write_text(json.dumps(registry))
        command = [binary, "serve", f"--config={config}"]
        if kind != "zig":
            command.append("--stdio")
        hub = HUB["Hub"](command, root, "hub")
        stack.callback(hub.cleanup)

        def open_session(message=None):
            payload = {"session_id": "selection"}
            if message is not None:
                payload["message"] = message
            opened = hub.call("open", adapter="codex", request=HUB["envelope"]("session.open.request", payload))
            assert opened["ok"], opened
            assert hub.call("events", session_id="selection")["ok"]

        def message(prompt, choice=None):
            payload = {"delivery": "auto", "messages": [{"role": "user", "content": prompt}]}
            if choice:
                payload.update(tool_choice=choice, allow_degraded_features=[FEATURE])
            return payload

        def submit(prompt, choice=None):
            payload = {"session_id": "selection", **message(prompt, choice)}
            return hub.call("submit", session_id="selection",
                            request=HUB["envelope"]("session.message.submit.request", payload))

        if "skill" in scenario:
            verify_skills(hub, open_session, root, scenario, kind)
            print(f"{kind} {scenario['id']}: exit=0, native enabled and effective run selection verified", flush=True)
            return

        change = {"disallowed": [TOOL]}
        initial = scenario["id"] == "open-message"
        open_session(message("selected", change) if initial else None)
        if initial:
            (root / "events-ready").write_bytes(b"ready")
            hub.completed("selection")
        else:
            early = submit("too early", change)
            assert not early["ok"] and "open message" in json.dumps(early), early
            before_turn = [json.loads(line)[0] for line in (root / "native.jsonl").read_text().splitlines()]
            assert "config/read" not in before_turn and "thread/unsubscribe" not in before_turn, before_turn
            assert submit("baseline", {"disallowed": ["mcp.fixture.unknown"]})["ok"]
            hub.completed("selection")
            for attempt in scenario["changes"]:
                result = submit("selected", change)
                assert result["ok"] == attempt["starts"], (scenario["id"], attempt, result)
                if attempt["starts"]:
                    hub.completed("selection")

        hub.stop()
        frames = [json.loads(line) for line in (root / "native.jsonl").read_text().splitlines()]
        methods = [method for method, _ in frames if method not in {"model/list", "initialize", "config/read", "mcpServerStatus/list"}]
        if initial:
            assert methods == ["thread/start", "thread/start", "turn/start"], methods
            assert sum(method == "config/read" for method, _ in frames) == 1, frames
            starts = [params for method, params in frames if method == "thread/start"]
            assert starts[0]["ephemeral"] and not starts[1].get("ephemeral")
            assert set(starts[1]["config"]["mcp_servers"]["fixture"]["disabled_tools"]) == {"raw_tool", "host_disabled"}
        else:
            expected = ["thread/start", "turn/start"]
            for attempt in scenario["changes"]:
                expected += ["thread/unsubscribe", "thread/loaded/list"]
                if not attempt["loaded"]:
                    expected.append("thread/resume")
                if attempt["starts"]:
                    expected.append("turn/start")
            assert methods == expected, (scenario["id"], methods)
        print(f"{kind} {scenario['id']}: exit=0, native sequence matches exactly", flush=True)


def verify_skills(hub, open_session, root, scenario, kind):
    capability = hub.call("capabilities", adapter="codex")
    assert capability["ok"], capability
    features = capability["result"]["payload"]["features"]
    assert features["skills.list"]["level"] == "native", features
    selection = features["run.skill_selection"]
    assert (selection["level"], selection["scope"]) == ("degraded", "run"), selection
    assert "Earlier skill instructions stay in history" in selection["reason"], selection
    open_session()

    if kind != "zig":
        hub.number += 1
        tools_id = hub.number
        hub.process.stdin.write(json.dumps({"id": tools_id, "op": "tools", "session_id": "selection",
                                            "allow_degraded_features": ["action.tools.list"]}) + "\n")
        hub.process.stdin.flush()
        deadline = time.monotonic() + 10
        native_log = root / "native.jsonl"
        while '"mcpServerStatus/list"' not in native_log.read_text():
            assert time.monotonic() < deadline, "the tool catalog request did not reach Codex"
            time.sleep(0.01)

    def catalog(label):
        result = hub.call("skills", session_id="selection")
        assert result["ok"], result
        assert result["result"]["capability_revision"] == capability["result"]["capability_revision"]
        listing = {row["name"]: row for row in result["result"]["payload"]["skills"]}
        assert listing[scenario["skill"]] == {
            "name": scenario["skill"], "description": "Fixture skill", "enabled": scenario["catalog"][label]
        }, listing
        assert listing[scenario["host_disabled"]]["enabled"] is False, listing

    catalog("idle")
    if kind != "zig":
        tools = next((frame for frame in hub.seen if frame.get("id") == tools_id), None)
        if tools is None:
            tools = hub.lines.get(timeout=10)
        assert tools.get("id") == tools_id and tools["ok"], tools
        assert [row["name"] for row in tools["result"]["payload"]["tools"]] == [TOOL], tools
    for label in ("baseline", "selected", "restored"):
        payload = {"session_id": "selection", "delivery": "auto", "messages": [{"role": "user", "content": label}]}
        if label == "selected":
            payload.update(skill_choice={"disallowed": [scenario["skill"]]}, allow_degraded_features=["run.skill_selection"])
        admitted = hub.call("submit", session_id="selection",
                            request=HUB["envelope"]("session.message.submit.request", payload))
        assert admitted["ok"], admitted
        if label == "selected":
            catalog(label)
            (root / "events-ready").write_bytes(b"start")
        for frame in hub.seen:
            if frame.get("envelope", {}).get("type") == "run.started":
                hub.seen.remove(frame)
                break
        else:
            while True:
                frame = hub.lines.get(timeout=15)
                if frame.get("envelope", {}).get("type") == "run.started":
                    break
                hub.seen.append(frame)
        catalog(label)
        (root / "events-ready").write_bytes(b"complete")
        hub.completed("selection")
        catalog("idle")
    hub.stop()
    frames = [json.loads(line) for line in (root / "native.jsonl").read_text().splitlines()]
    assert [name for name, _ in frames if name.startswith("thread/")] == [
        "thread/start", "thread/unsubscribe", "thread/loaded/list", "thread/resume",
        "thread/unsubscribe", "thread/loaded/list", "thread/resume",
    ]


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--fixture":
        native(Path(sys.argv[2]))
        sys.exit(0)
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--kind", required=True, choices=("zig", "go", "rust"))
    args = parser.parse_args()
    scenarios = json.loads(CORPUS.read_text())["scenarios"]
    for scenario in [{"id": "open-message", "changes": []}, *scenarios, json.loads(SKILL_CORPUS.read_text())]:
        run(args.binary.resolve(), args.kind, scenario)
