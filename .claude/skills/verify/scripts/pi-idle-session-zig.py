#!/usr/bin/env python3
"""Drive Zig's Pi session lifecycle against the Rust open tests' RPC peer."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[4]
SCENARIO = ROOT / "go/cmd/goxap/testdata/parity/pi/scenario.jsonl"
PEER = ROOT / "rust/adapter/pi/tests/fixtures/session-open.sh"


def run(binary, mode):
    requests = SCENARIO.read_text().splitlines()[:4 if mode != "streaming" else 3]
    with tempfile.TemporaryDirectory(prefix="pi-open-zig.") as directory:
        work = Path(directory)
        child = work / "pi"
        shutil.copyfile(PEER, child)
        child.chmod(0o700)
        config = work / "serve.json"
        config.write_text(json.dumps({"agent": {
            "stdio": "raw", "adapter": "pi", "adapters": {"pi": {
                "type": "pi", "executable": str(child), "working_directory": str(work),
                "environment": ["PI_RPC_LOG", "PI_RPC_MODE", "PI_RPC_CHANGED_AFTER"],
            }},
        }}))
        home = work / "home"
        home.mkdir()
        log = work / "rpc"
        exited = subprocess.run(
            [str(binary), "serve", "--config", str(config)],
            input="\n".join(requests) + "\n", capture_output=True, text=True, timeout=20,
            env={"PATH": "/usr/bin:/bin", "HOME": str(home), "NODE_ENV": "test",
                 "PI_RPC_LOG": str(log), "PI_RPC_MODE": mode, "PI_RPC_CHANGED_AFTER": "3"},
        )
        assert exited.returncode == 0, exited.stderr
        assert log.exists(), (exited.stdout, exited.stderr)
        replies = {frame["in_reply_to"]: frame for frame in
                   map(json.loads, exited.stdout.splitlines()) if "in_reply_to" in frame}
        commands = [line if line == "eof" else json.loads(line)["type"]
                    for line in log.read_text().splitlines()]
        if mode == "idle":
            assert replies["o1"]["type"] == "session.open.response", replies
            state = replies["st1"]["payload"]
            assert (state["session_id"], state["status"], state["current_model_id"]) == (
                "s1", "idle", "fixture/fixture-model"), state
            assert commands == ["get_state", "get_state", "get_state", "eof"], commands
        elif mode == "streaming":
            assert replies["o1"]["type"] == "error.response", replies
            assert commands == ["get_state", "eof"], commands
        else:
            assert replies["o1"]["type"] == "session.open.response", replies
            assert replies["st1"]["type"] == "error.response", replies
            assert commands == ["get_state", "get_state", "get_state", "eof"], commands
        print(f"{mode}: exit={exited.returncode} "
              f"replies={[frame['type'] for frame in replies.values()]} rpc={commands}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    for mode in ("idle", "streaming", "changed"):
        run(binary, mode)


if __name__ == "__main__":
    main()
