#!/usr/bin/env python3
"""Replay Pi's recorded terminal and retry frames through the released Zig interface."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[4]
SCENARIO = ROOT / "go/cmd/goxap/testdata/parity/pi/scenario.jsonl"
RUN_EVENTS = {"run.started", "content.delta", "run.completed", "run.failed", "run.cancelled"}


def run(binary, native):
    with tempfile.TemporaryDirectory(prefix="pi-run-zig.") as directory:
        work = Path(directory)
        child = work / "pi"
        child.write_text(f"""#!{sys.executable}
import json, sys
for line in sys.stdin:
    command = json.loads(line)
    reply = dict(type="response", id=command["id"], command=command["type"], success=True)
    if command["type"] == "get_state":
        reply["data"] = dict(sessionId="native", thinkingLevel="off", steeringMode="all",
                             followUpMode="all", model={{"provider": "fixture", "id": "model"}})
        print(json.dumps(reply), flush=True)
    elif command["type"] == "prompt":
        print(json.dumps(reply), flush=True)
        for frame in [{{"type": "agent_start"}}] + {native!r}:
            print(json.dumps(frame), flush=True)
    else:
        raise RuntimeError(command["type"])
""")
        child.chmod(0o700)
        config = work / "serve.json"
        config.write_text(json.dumps({"agent": {
            "stdio": "raw", "adapter": "pi", "adapters": {"pi": {
                "type": "pi", "executable": str(child), "working_directory": str(work),
            }},
        }}))
        home = work / "home"
        home.mkdir()
        requests = SCENARIO.read_text().splitlines()[:5]
        exited = subprocess.run(
            [str(binary), "serve", "--config", str(config)], timeout=20,
            input="\n".join(requests) + "\n", capture_output=True, text=True,
            env={"PATH": "/usr/bin:/bin", "HOME": str(home), "NODE_ENV": "test"},
        )
        assert exited.returncode == 0, exited.stderr
        frames = [json.loads(line) for line in exited.stdout.splitlines()]
        return [frame for frame in frames if frame["type"] in RUN_EVENTS]


def replay_recording(binary, fixture):
    native = [json.loads(line)["raw"] for line in
              (fixture / "native.jsonl").read_text().splitlines()]
    expected = json.loads((fixture / "expected-oxap.json").read_text())
    observed = run(binary, native)
    assert [frame["type"] for frame in observed] == [
        frame["type"] for frame in expected if frame["type"] in RUN_EVENTS], observed
    final = next(frame["payload"]["final_response"] for frame in expected
                 if frame["type"] == "run.completed")
    assert observed[-1]["payload"]["final_response"]["content"] == final["content"], observed
    deltas = [frame for frame in observed if frame["type"] == "content.delta"]
    if deltas:
        assert [frame["sequence"] for frame in observed] == list(range(1, len(observed) + 1))
        assert [frame["payload"]["part"] for frame in deltas] == [
            frame["payload"]["part"] for frame in expected if frame["type"] == "content.delta"]
        assert all(frame["payload"]["message_id"] == observed[-1]["payload"]["final_response"]["id"]
                   for frame in deltas)
    print(f"{fixture.name}: exit=0 started=1 deltas={len(deltas)} completed=1 final={final['content']}")


def replay_refusals(binary):
    assistant = {
        "role": "assistant", "api": "fixture", "provider": "fixture", "model": "model",
        "usage": {}, "stopReason": "stop", "timestamp": 1,
        "content": [{"type": "thinking", "thinking": "plan", "redacted": "yes"}],
    }
    tool_result = {
        "role": "toolResult", "toolCallId": "t", "toolName": "read",
        "timestamp": 2, "isError": False, "content": [{"type": "image", "data": "image"}],
    }
    settled = {"type": "agent_settled"}
    start = {"type": "tool_execution_start", "toolCallId": "t", "toolName": "read", "args": {}}
    end = {"type": "tool_execution_end", "toolCallId": "t", "toolName": "read",
           "result": {}, "isError": False}
    cases = [
        ("bad-message-end", [{"type": "message_end", "message": assistant}, settled],
         "pi_invalid_message_end"),
        ("bad-final-block", [{"type": "agent_end", "messages": [tool_result], "willRetry": False},
                             settled], "pi_invalid_final_message"),
        ("tool-start-twice", [start, start, settled], "pi_invalid_tool_lifecycle"),
        ("tool-end-twice", [start, end, end, settled], "pi_invalid_tool_lifecycle"),
        ("tool-end-without-start", [end, settled], "pi_invalid_tool_lifecycle"),
        ("tool-update-with-wrong-name",
         [start, dict(start, type="tool_execution_update", toolName="write", partialResult={}),
          settled], "pi_invalid_tool_lifecycle"),
    ]
    for label, native_id, name in [("unknown-final-tool", "missing", "read"),
                                   ("mismatched-final-tool", "t", "write")]:
        final = dict(assistant, content=[
            {"type": "toolCall", "id": native_id, "name": name, "arguments": {}},
        ])
        candidate = {"type": "agent_end", "messages": [final], "willRetry": False}
        cases.append((label, [start, end, candidate, settled], "pi_invalid_final_message"))
    def update(assistant_event):
        return {"type": "message_update", "usage": {}, "assistantMessageEvent": assistant_event}

    bad_updates = [
        {"type": "text_delta", "contentIndex": -1, "delta": "x"},
        {"type": "text_delta", "contentIndex": 0, "delta": False},
        {"type": "new_delta", "contentIndex": 0, "delta": "x"},
        {"type": "toolcall_end", "contentIndex": 0, "toolCall": {"name": False}},
    ]
    for index, bad in enumerate(bad_updates, start=1):
        cases.append((f"malformed-assistant-update-{index}", [update(bad), settled],
                      "pi_invalid_message_update"))
    for label, native, code in cases:
        lifecycle = run(binary, native)
        assert [frame["type"] for frame in lifecycle] == ["run.started", "run.failed"], lifecycle
        assert lifecycle[-1]["payload"]["error"]["code"] == code, lifecycle
        print(f"{label}: exit=0 started=1 failed=1 code={code}")
    native = [
        update({"type": "text_delta", "contentIndex": 0, "delta": "from deltas"}),
        {"type": "agent_end", "messages": [dict(assistant, content=[])], "willRetry": False},
        settled,
    ]
    lifecycle = run(binary, native)
    assert [frame["type"] for frame in lifecycle] == [
        "run.started", "content.delta", "run.completed"], lifecycle
    assert lifecycle[-1]["payload"]["final_response"]["content"] == "from deltas", lifecycle
    print("empty-final-content: exit=0 deltas=1 completed=1 final=from deltas")


def replay_reasoning(binary):
    content = [{"type": "thinking", "thinking": "plan"}, {"type": "text", "text": "answer"}]
    final = {"role": "assistant", "api": "fixture", "provider": "fixture", "model": "model",
             "usage": {}, "stopReason": "stop", "timestamp": 1, "content": content}
    lifecycle = run(binary, [{"type": "agent_end", "messages": [final], "willRetry": False},
                             {"type": "agent_settled"}])
    assert [frame["type"] for frame in lifecycle] == ["run.started", "run.completed"], lifecycle
    assert [frame["sequence"] for frame in lifecycle] == [1, 2], lifecycle
    assert lifecycle[-1]["payload"]["final_response"]["content"] == [
        {"type": "reasoning", "reasoning": "plan"}, {"type": "text", "text": "answer"},
    ], lifecycle
    print("reasoning: exit=0 sequence=1,2 started=1 completed=1")


if __name__ == "__main__":
    catalog = json.loads((ROOT / "harnesses/pi.json").read_text())
    current = next(row for row in catalog["versions"] if row["status"] == "current")
    binary = Path(sys.argv[1]).resolve()
    for case in ("completed-text", "retry-compaction", "streaming-deltas"):
        replay_recording(binary, ROOT / current["corpus"] / case)
    replay_reasoning(binary)
    replay_refusals(binary)
