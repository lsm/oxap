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
    assert result.returncode == 0, result.stderr
    original, rotated, counts = result.stdout.splitlines()
    assert counts == "completed turns=2; native threads=1", counts
    for line, phase in zip((original, rotated), routes):
        state = json.loads(line)
        assert state["sources"] == [{"id": "tools", "kind": "remote", "protocol": "mcp",
                                     "endpoint": f"{url}/{phase}"}], phase
        assert (phase, "tools/list") in server.mcp_methods, phase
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
    print(f"{driver.name} exit=0; {counts}; model catalogs=2; authenticated MCP catalogs=2; canary hits=0")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("codex", type=Path)
    parser.add_argument("drivers", nargs="+", type=Path)
    args = parser.parse_args()
    codex = args.codex.resolve()
    version = subprocess.check_output([codex, "--version"], text=True, timeout=10,
                                      env={"PATH": "/usr/bin:/bin", "NODE_ENV": "test"}).strip()
    assert version == "codex-cli 0.171.0", version
    print(version)
    for driver in args.drivers:
        with ExitStack() as stack:
            root = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="codex-source-wiring-"))).resolve()
            server = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), FIXTURE["Responses"]))
            verify(driver.resolve(), codex, server, root, stack)
