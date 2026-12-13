import argparse
import json
from pathlib import Path
import runpy
import subprocess
import sys
import time

HUB = runpy.run_path(str(Path(__file__).with_name("deepseek-native-resume.py")))
SCOPE = {"threadId": "fixture-thread", "turnId": "fixture-turn"}
SCHEMA = {"type": "object", "required": ["verdict"], "properties": {"verdict": {"type": "string"}}}


def native():
    def emit(frame):
        print(json.dumps(frame), flush=True)

    def notify(method, **params):
        emit({"method": method, "params": {**SCOPE, **params}})

    for line in sys.stdin:
        request = json.loads(line)
        method = request.get("method")
        if method == "initialize":
            result = {"userAgent": "fixture", "codexHome": "/fixture",
                      "platformFamily": "unix", "platformOs": "macos"}
        elif method == "model/list":
            result = {"data": [], "nextCursor": None}
        elif method == "thread/start":
            result = {"thread": {"id": SCOPE["threadId"]}}
        elif method == "turn/start":
            assert request["params"]["outputSchema"] == SCHEMA, request
            result = {"turn": {"id": SCOPE["turnId"], "status": "inProgress"}}
        elif method == "initialized" or request.get("id") == "pending-input":
            continue
        else:
            raise AssertionError(request)
        emit({"id": request["id"], "result": result})
        if method != "turn/start":
            continue
        notify("turn/started", turn=result["turn"])
        for name in ("command-z", "command-a"):
            notify("item/started", item={"id": name, "type": "commandExecution", "command": name})
        emit({"id": "pending-input", "method": "item/tool/requestUserInput",
              "params": {**SCOPE, "itemId": "input", "isBlocking": True,
                         "questions": [{"id": "note", "header": "Note", "question": "Add note"}]}})
        notify("item/agentMessage/delta", itemId="message", delta="{}")
        notify("item/completed", item={"id": "message", "type": "agentMessage", "text": "{}"})
        notify("thread/tokenUsage/updated", tokenUsage={"total": {
            "inputTokens": 7, "outputTokens": 2, "totalTokens": 9}})
        notify("item/started", item={"id": "replace", "type": "contextCompaction"})
        notify("turn/completed", turn={"id": SCOPE["turnId"], "status": "completed"})


def verify(binary, output):
    output.mkdir()
    (output / "home").mkdir()
    registry = output / "registry.json"
    registry.write_text(json.dumps({"adapters": {"codex": {
        "type": "codex", "executable": str(Path(sys.executable).resolve()),
        "args": [str(Path(__file__).resolve()), "--fixture"], "working_directory": str(output),
        "model": "fixture-model", "environment": [],
    }}}))
    command = [str(binary), "serve", "agent", "--backend", "codex", "--config", str(registry)]
    endpoint = HUB["Hub"](command, output, "endpoint")
    revision = None

    def read_until(predicate):
        deadline = time.monotonic() + 15
        while True:
            frame = endpoint.lines.get(timeout=max(0, deadline - time.monotonic()))
            assert frame is not None, "endpoint exited before the expected frame"
            endpoint.seen.append(frame)
            if predicate(frame):
                return frame

    def call(kind, payload):
        frame = HUB["envelope"](kind, {"session_id": "s1", **payload})
        if kind in ("protocol.initialize.request", "capabilities.request"):
            del frame["session_id"]
            del frame["payload"]["session_id"]
        if revision is not None:
            frame["capability_revision"] = revision
        endpoint.seen.append(frame)
        endpoint.process.stdin.write(json.dumps(frame) + "\n")
        endpoint.process.stdin.flush()
        response = read_until(lambda item: item.get("in_reply_to") == frame["id"])
        assert response["type"] == kind.removesuffix(".request") + ".response", response
        return response

    trace = output / "trace.json"
    try:
        call("protocol.initialize.request", {"protocol_versions": ["0.2"],
                                             "profiles": ["oxap.agent-control-core"],
                                             "participant": {"id": "user"}})
        revision = call("capabilities.request", {})["capability_revision"]
        call("session.open.request", {})
        reply = call("session.message.submit.request", {
            "delivery": "auto", "messages": [{"role": "user", "content": "Give a verdict."}],
            "output_schema": SCHEMA,
        })
        run_id = reply["payload"]["run_id"]
        terminals = {"run.completed", "run.cancelled", "run.failed"}
        if not any(frame["type"] in terminals for frame in endpoint.seen):
            read_until(lambda frame: frame["type"] in terminals)
        endpoint.stop()
        while (frame := endpoint.lines.get(timeout=15)) is not None:
            endpoint.seen.append(frame)
    finally:
        endpoint.cleanup()
        trace.write_text(json.dumps(endpoint.seen, indent=2) + "\n")

    events = [frame for frame in endpoint.seen if frame.get("sequence") is not None]
    kinds = [frame["type"] for frame in events]
    assert kinds == [
        "run.started", "action.call.requested", "action.call.started",
        "action.call.requested", "action.call.started", "user.input.requested",
        "run.status.updated", "content.delta", "run.compaction.started", "user.input.resolved",
        "action.call.failed", "action.call.failed", "run.compaction.ended", "run.failed",
    ], kinds
    assert all(frame["run_id"] == run_id for frame in events)
    assert [frame["sequence"] for frame in events] == list(range(1, len(events) + 1))
    assert events[9]["payload"]["status"] == "cancelled", events[9]
    assert events[9]["payload"]["interaction_id"] == events[5]["payload"]["interaction_id"]
    for started, failed in zip(events[2:5:2], events[10:12]):
        assert failed["tool_call_id"] == started["tool_call_id"], failed
        assert failed["payload"]["error"]["code"] == "native_action_incomplete", failed
    assert events[-2]["payload"]["outcome"] == "failed", events[-2]
    failure = events[-1]["payload"]
    assert failure["error"] == {
        "code": "structured_output_failed",
        "message": "the final assistant message does not conform to the output_schema",
    }, failure
    assert failure["usage"] == {"input_tokens": 7, "output_tokens": 2, "total_tokens": 9}, failure

    result = subprocess.run([str(binary), "validate", str(trace)], capture_output=True,
                            text=True, timeout=15)
    (output / "validation.log").write_text(result.stdout + result.stderr)
    result.check_returncode()
    print(f"PASS: {len(events)} events; input cancelled, two actions failed in start order, "
          "automatic compaction failed, one structured_output_failed with usage; endpoint exit=0; validator exit=0")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--fixture"]:
        native()
    else:
        parser = argparse.ArgumentParser()
        parser.add_argument("binary", type=Path)
        parser.add_argument("output", type=Path)
        args = parser.parse_args()
        verify(args.binary.resolve(), args.output.resolve())
