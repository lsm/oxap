import argparse
from contextlib import ExitStack
from http.server import ThreadingHTTPServer
import io
import json
from pathlib import Path
import runpy
import secrets
import subprocess
import tempfile
import threading
import time


FIXTURE = runpy.run_path(str(Path(__file__).with_name("codex-tool-source-reopen.py")))
APPROVAL = runpy.run_path(str(Path(__file__).with_name("codex-trusted-tool-approval.py")))


class Responses(FIXTURE["Responses"]):
    def do_POST(self):
        payload = self.rfile.read(int(self.headers["Content-Length"]))
        body = json.loads(payload)
        label = self.path.removeprefix("/")
        if body.get("method") == "tools/call" and self.headers.get("Authorization") == self.server.routes.get(label):
            self.server.mcp_methods.add((label, "tools/call"))
            return self.reply(200, {"jsonrpc": "2.0", "id": body["id"],
                                    "result": {"content": [{"type": "text", "text": f"{label} tool ran"}]}})
        if self.path == "/model/responses":
            tools = body.get("tools", [])
            phase = next(phase for phase in self.server.routes if APPROVAL["named"](tools, f"{phase}_tool"))
            if (phase, "tools/call") not in self.server.mcp_methods:
                name = APPROVAL["named"](tools, f"{phase}_tool")[0]["name"]
                namespace = APPROVAL["namespaced"](tools, f"{phase}_tool")
                key = f"fixture_{phase}"
                item = {"type": "function_call", "id": key, "call_id": key,
                        "name": name, "arguments": "{}", "status": "completed"}
                if namespace:
                    item["namespace"] = namespace
                response = {"id": f"response_{phase}", "status": "completed", "output": [item],
                            "usage": {"input_tokens": 10, "output_tokens": 2, "total_tokens": 12}}
                events = [{"type": "response.created", "response": {"id": response["id"]}},
                          {"type": "response.output_item.done", "output_index": 0, "item": item},
                          {"type": "response.completed", "response": response}]
                data = "".join(f"data: {json.dumps(event)}\n\n" for event in events).encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
        self.rfile = io.BytesIO(payload)
        return super().do_POST()



def verify(driver, codex, server, root, stack):
    home = root / "home"
    home.mkdir()
    codex_home = root / "codex-home"
    FIXTURE["CREATE"]["native_config"](codex_home, server.server_port)
    config = codex_home / "config.toml"
    config.write_text('model = "fixture"\n' + config.read_text())
    routes = {phase: "Bearer " + secrets.token_urlsafe(24) for phase in ("original", "rotated")}
    server.routes = routes
    server.model_requests = []
    server.mcp_methods = set()
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.shutdown)
    url = f"http://127.0.0.1:{server.server_port}"
    env = {"PATH": "/usr/bin:/bin", "NODE_ENV": "test", "HOME": str(home), "CODEX_HOME": str(codex_home),
           **{f"MCP_FIXTURE_{phase}": header for phase, header in routes.items()}}
    result = subprocess.run([driver, codex, url], cwd=root, env=env, timeout=90, capture_output=True,
                            text=True)
    canaries = [header.split()[1] for header in routes.values()]
    assert all(secret not in result.stdout + result.stderr for secret in canaries), "header in output"
    assert result.returncode == 0, (result.stderr, result.stdout, sorted(server.mcp_methods))
    *lines, counts = result.stdout.splitlines()
    assert len(lines) == 10, lines
    frames = [json.loads(line) for line in lines]
    assert counts == "completed turns=2; native threads=1", counts
    for offset, phase in enumerate(routes):
        state, *observations = frames[offset * 5 : offset * 5 + 5]
        catalog = observations.pop(0 if offset else -1)
        assert catalog["sources"] == state["sources"]
        tool, = catalog["tools"]
        assert catalog["session_id"] == "fixture" and tool["name"] == f"mcp.tools.{phase}_tool", catalog
        assert tool["source"] == "tools" and tool["input_schema"] == {"type": "object"}, tool
        assert tool["description"] == "Fixture tool", tool
        assert [event["type"] for event in observations] == [f"action.call.{kind}" for kind in ("requested", "started", "completed")], observations
        assert all(event["payload"]["source"] == "tools" and event["payload"]["name"] == tool["name"]
                   for event in observations), observations
        assert state["sources"] == [{"id": "tools", "kind": "remote", "protocol": "mcp",
                                     "endpoint": f"{url}/{phase}"}], phase
        assert (phase, "tools/list") in server.mcp_methods, phase
        assert (phase, "tools/call") in server.mcp_methods, phase
    assert len(server.model_requests) == 2, len(server.model_requests)
    for request, phase in zip(server.model_requests, routes):
        assert "tools" in request, (driver.name, phase, sorted(request), request.get("model"))
        mcp = [entry for entry in request["tools"] if entry.get("name") == "mcp__tools"]
        assert len(mcp) == 1 and [tool["name"] for tool in mcp[0]["tools"]] == [f"{phase}_tool"], phase
    rollouts = list(codex_home.rglob("rollout-*.jsonl"))
    assert len(rollouts) == 1, len(rollouts)
    for path in codex_home.rglob("*"):
        if path.is_file():
            data = path.read_bytes()
            assert all(secret.encode() not in data for secret in canaries), "header in Codex home"
    print(f"{driver.name} exit=0; {counts}; model catalogs=2; authenticated MCP catalogs=2; attributed action events=6; canary hits=0")


class AmbientResponses(Responses):
    def do_POST(self):
        if self.path == "/ambient":
            self.headers["Authorization"] = "fixture"
        return super().do_POST()


def verify_parked_catalog(binary, codex, server, root, stack):
    home = root / "home"
    home.mkdir()
    codex_home = root / "codex-home"
    FIXTURE["CREATE"]["native_config"](codex_home, server.server_port)
    config = codex_home / "config.toml"
    config.write_text('model = "fixture"\n' + config.read_text() + f"""
[mcp_servers.ambient]
url = "http://127.0.0.1:{server.server_port}/ambient"
default_tools_approval_mode = "approve"
""")
    server.routes = {"ambient": "fixture"}
    server.model_requests = []
    server.mcp_methods = set()
    threading.Thread(target=server.serve_forever, daemon=True).start()
    stack.callback(server.shutdown)
    config = root / "config.json"
    config.write_text(json.dumps({"agent": {
        "stdio": "multi_session", "save_sessions": False, "park_after": 2,
        "session_history": str(root / "bindings.jsonl"),
        "adapters": {"codex": {
            "type": "codex", "executable": str(codex), "model": "fixture", "working_directory": str(root),
            "approval_policy": "on-request", "sandbox": "read-only",
            "environment": [f"HOME={home}", f"CODEX_HOME={codex_home}", "PATH=/usr/bin:/bin", "NODE_ENV=test"],
        }},
    }}))
    fixture = FIXTURE["HUB"]
    hub = fixture["Hub"]([str(binary), "serve", f"--config={config}"], root, "hub")
    stack.callback(hub.cleanup)
    opened = hub.call("open", adapter="codex", request=fixture["envelope"](
        "session.open.request", {"session_id": "ambient"}))
    assert opened["ok"], opened
    assert not opened["result"]["payload"].get("sources"), opened
    assert hub.call("events", session_id="ambient")["ok"]

    def run_with_source(prompt, source):
        server.mcp_methods.discard(("ambient", "tools/call"))
        reply = hub.call("submit", session_id="ambient", request=fixture["envelope"](
            "session.message.submit.request", {"session_id": "ambient", "delivery": "auto",
                "messages": [{"role": "user", "content": prompt}]}))
        assert reply["ok"], reply
        run = reply["result"]["payload"]["run_id"]
        deadline = time.monotonic() + 20
        while True:
            events = [frame["envelope"] for frame in hub.seen if frame.get("envelope", {}).get("run_id") == run]
            if any(event["type"] in {"run.completed", "run.failed", "run.cancelled"}
                   for event in events):
                assert events[-1]["type"] == "run.completed", events
                break
            frame = hub.lines.get(timeout=max(0.1, deadline - time.monotonic()))
            assert frame is not None, "hub exited before the run settled"
            hub.seen.append(frame)
        actions = [event["payload"] for event in events if event["type"].startswith("action.call.")]
        assert len(actions) == 3 and ("ambient", "tools/call") in server.mcp_methods, actions
        assert all(action.get("source") == source and action["name"] == "mcp.ambient.ambient_tool"
                   for action in actions), actions
        return run

    run = run_with_source("Call the ambient MCP tool before discovery.", None)
    listed = hub.call("tools", session_id="ambient", allow_degraded_features=["action.tools.list"])
    assert listed["ok"], listed
    catalog = listed["result"]["payload"]
    assert catalog["sources"] == [{"id": "ambient", "kind": "remote", "protocol": "mcp"}], catalog
    assert [tool["name"] for tool in catalog["tools"]] == ["mcp.ambient.ambient_tool"], catalog
    time.sleep(3)
    assert hub.call("events", session_id="ambient", run_id=run, after=0)["ok"]
    gap = hub.lines.get(timeout=5)
    assert gap.get("event") == "oxap-replay-gap", gap
    hub.seen.append(gap)
    run_with_source("Call the ambient MCP tool after waking.", "ambient")
    hub.stop()
    print("Zig hub exit=0; unbound MCP actions=3 before discovery; attributed MCP actions=3 after confirmed park")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("codex", type=Path)
    parser.add_argument("drivers", nargs="*", type=Path)
    parser.add_argument("--zig", type=Path)
    args = parser.parse_args()
    if not args.drivers and args.zig is None:
        parser.error("provide a driver or --zig")
    codex = args.codex.resolve()
    version = subprocess.check_output([codex, "--version"], text=True, timeout=10,
                                      env={"PATH": "/usr/bin:/bin", "NODE_ENV": "test"}).strip()
    assert version == "codex-cli 0.171.0", version
    print(version)
    for driver in args.drivers:
        with ExitStack() as stack:
            root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="codex-source-wiring-"))).resolve()
            server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), Responses))
            verify(driver.resolve(), codex, server, root, stack)
    if args.zig is not None:
        with ExitStack() as stack:
            root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="codex-parked-catalog-"))).resolve()
            server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), AmbientResponses))
            verify_parked_catalog(args.zig.resolve(), codex, server, root, stack)
