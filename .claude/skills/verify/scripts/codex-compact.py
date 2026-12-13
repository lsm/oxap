import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import runpy
import shlex
import threading

fixture = runpy.run_path(str(Path(__file__).with_name("codex-turn-steer.py")))


class Responses(fixture["Responses"]):
    def do_POST(self):
        if self.server.requests:
            assert self.server.finish.wait(40)
        super().do_POST()


HUB = fixture["HUB"]


def verify(binary, codex, root, server, backend):
    home = root / "home"
    (home / ".codex").mkdir(parents=True)
    (home / ".codex/config.toml").write_text(f"""
model = "gpt-5.4"
model_provider = "local_fixture"
[model_providers.local_fixture]
name = "Local fixture"
base_url = "http://127.0.0.1:{server.server_port}/v1"
wire_api = "responses"
""")
    wire = root / "native-requests.jsonl"
    native_events = root / "native-output.jsonl"
    launcher = root / "codex"
    launcher.write_text(f"""#!/bin/sh
tee -a {shlex.quote(str(wire))} | {shlex.quote(str(codex))} "$@" | tee -a {shlex.quote(str(native_events))}
""")
    launcher.chmod(0o700)
    config = root / "hub.json"
    agent = {
        "stdio": "multi_session", "save_sessions": False, "session_history": str(root / "sessions.jsonl"),
        "adapters": {"codex": {
        "type": "codex", "executable": str(launcher), "working_directory": str(root),
        "sandbox": "read-only", "approval_policy": "never", "environment": ["HOME", "PATH"],
    }}}
    go = backend == "go"
    config.write_text(json.dumps({"adapters": agent["adapters"]} if go else {"agent": agent}))
    command = ["hub", "--stdio"] if go else ["serve"]
    hub = HUB["Hub"]([str(binary), *command, "--config", str(config)], root, "hub")

    def compact(**fields):
        return hub.call("submit", session_id="s1", request=HUB["envelope"](
            "session.compact.request", {"session_id": "s1", **fields}))

    try:
        features = hub.call("capabilities", adapter="codex")["result"]["payload"]["features"]
        assert hub.call("open", adapter="codex", request=HUB["envelope"](
            "session.open.request", {"session_id": "s1"}))["ok"]
        assert hub.call("events", session_id="s1")["ok"]
        assert hub.call("submit", session_id="s1", request=HUB["envelope"](
            "session.message.submit.request", {"session_id": "s1", "delivery": "auto",
            "messages": [{"role": "user", "content": "Reply with ORIGINAL."}]}))["ok"]
        assert server.sampling.wait(30)
        busy = compact()
        busy_continue = compact(**{"continue": True})
        server.release.set()
        hub.completed("s1")
        for fields, code in [({"focus": "history"}, "capability_degraded"), ({"continue": True}, "unsupported_feature")]:
            refused = compact(**fields)
            assert refused["error"]["code"] == code, refused
        reply = compact()
        assert reply["ok"], reply
        assert busy["error"]["code"] == "run_active", busy
        assert busy_continue["error"]["code"] == "run_active", busy_continue
        assert features["session.compact"]["level"] == "degraded"
        assert features["run.compaction"]["level"] == "native"
        payload = reply["result"]["payload"]
        assert not {"model_id", "message_ids", "target_sequence"}.intersection(payload), payload
        run = payload["run_id"]
        state = hub.call("state", session_id="s1")["result"]["payload"]
        assert state["status"] == "running" and state.get("active_run_id") == run, state
        steer = hub.call("submit", session_id="s1", request=HUB["envelope"](
            "session.message.submit.request", {"session_id": "s1", "delivery": "steer",
            "target_run_id": run, "messages": [{"role": "user", "content": "guidance"}]}))
        server.finish.set()
        assert not steer["ok"], steer
        if backend == "zig":
            assert steer["error"]["code"] == "invalid_steer_target", steer
            assert steer["error"]["details"]["reason"] == "no_model_turn", steer
        else:
            assert steer["error"]["code"] == "unsupported_feature", steer
        terminal = hub.completed("s1")
        events = [line["envelope"] for line in hub.seen if line.get("envelope", {}).get("run_id") == run]
        events.append(terminal)
        kinds = [event["type"] for event in events]
        assert kinds == ["run.started", "run.compaction.started", "run.compaction.ended", "run.completed"], kinds
        start, end = [event["payload"] for event in events[1:3]]
        assert start["compaction_id"] == end["compaction_id"] and start["reason"] == "requested"
        assert end["outcome"] == "completed" and terminal["payload"]["stop_reason"] == "compacted"
        assert terminal["run_id"] == run
        hub.stop()
        methods = [json.loads(line).get("method") for line in wire.read_text().splitlines()]
        assert "turn/steer" not in methods, methods
        assert methods.count("turn/start") == methods.count("thread/compact/start") == 1, methods
        native = [json.loads(line) for line in native_events.read_text().splitlines()]
        items = [event for event in native if event.get("params", {}).get("item", {}).get("type") == "contextCompaction"]
        assert [event["method"] for event in items] == ["item/started", "item/completed"]
        assert items[0]["params"]["item"]["id"] == items[1]["params"]["item"]["id"]
        assert len(server.requests) == 2
        print("busy_continue=run_active turn/start=1 thread/compact/start=1 model=2 turn/steer=0", *kinds, "stop=compacted hub=0")
    finally:
        server.release.set()
        server.finish.set()
        hub.cleanup()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("codex", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--hub", choices=["zig", "rust", "go"], default="zig")
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir()
    with ThreadingHTTPServer(("127.0.0.1", 0), Responses) as server:
        server.finish = threading.Event()
        server.requests = []
        server.sampling = threading.Event()
        server.release = threading.Event()
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            verify(args.binary.resolve(), args.codex.resolve(), root, server, args.hub)
        finally:
            server.shutdown()
            thread.join()
