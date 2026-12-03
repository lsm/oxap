"""Require oxap to refuse the retired hub launch forms and superseded flags, and keep serve --config."""
import json
import subprocess
import sys
import tempfile
from pathlib import Path

SERVE_CONFIG = "oxap serve --config"
RETIRED = [
    (["hub"], SERVE_CONFIG),
    (["hub", "--stdio"], SERVE_CONFIG),
    (["hub", "--addr", "127.0.0.1:0"], SERVE_CONFIG),
    (["hub", "--stdio", "--config", "registry.json"], SERVE_CONFIG),
    (["serve"], SERVE_CONFIG),
    (["serve", "--stdio"], SERVE_CONFIG),
    (["serve", "--addr=127.0.0.1:0"], SERVE_CONFIG),
    (["serve", "--stdio", "--config", "registry.json"], SERVE_CONFIG),
    (["serve", "--config", "registry.json", "--session-history", "history.jsonl"], SERVE_CONFIG),
    (["--oap"], SERVE_CONFIG),
    (["--oap", "--backend", "memory"], SERVE_CONFIG),
    (["--oap-provider"], SERVE_CONFIG),
    (["--oap-provider", "--specimens"], SERVE_CONFIG),
    (["-p", "say hello"], "oxap run"),
]


POSITIONAL = [
    ["serve", "agent"],
    ["serve", "agent", "--backend", "memory", "--config", "registry.json"],
    ["serve", "provider", "--stdio"],
    ["serve", "provider", "--http", "127.0.0.1:6271"],
    ["serve", "agent,provider", "--stdio"],
    ["serve", "provider,agent", "--stdio"],
]


def main():
    binary = str(Path(sys.argv[1]).resolve())
    failures = 0
    with tempfile.TemporaryDirectory(prefix="oxap-retired-hub-") as temporary:
        root = Path(temporary)
        (root / "home").mkdir()
        (root / "registry.json").write_text(json.dumps({"adapters": {"memory": {"type": "memory"}}}))
        (root / "server.json").write_text(json.dumps({"agent": {"stdio": "multi_session", "adapters": {"memory": {"type": "memory"}}}}))
        environment = {"PATH": "/usr/bin:/bin", "HOME": str(root / "home"), "NODE_ENV": "test"}
        for arguments, hint in RETIRED + [(args, SERVE_CONFIG) for args in POSITIONAL]:
            try:
                done = subprocess.run([binary, *arguments], cwd=root, env=environment, stdin=subprocess.DEVNULL,
                                      capture_output=True, text=True, timeout=5)
            except subprocess.TimeoutExpired:
                done = subprocess.CompletedProcess(arguments, "timeout", "", "still serving after 5s")
            expected_exit = done.returncode == 2 if arguments in POSITIONAL else done.returncode != 0
            refused = expected_exit and done.stdout == "" and hint in done.stderr
            failures += not refused
            print(f"{'PASS' if refused else 'FAIL'}: oxap {' '.join(arguments)} exit={done.returncode} stderr={done.stderr.strip()[:160]!r}")
        request = json.dumps({"id": 1, "op": "adapters"}) + "\n"
        done = subprocess.run([binary, "serve", "--config", "server.json"], cwd=root, env=environment, input=request,
                              capture_output=True, text=True, timeout=10)
        reply = json.loads(done.stdout.splitlines()[0]) if done.stdout else {}
        served = done.returncode == 0 and reply.get("ok") is True
        failures += not served
        print(f"{'PASS' if served else 'FAIL'}: oxap serve --config answers the adapters op exit={done.returncode} reply={done.stdout.strip()[:160]!r}")
    print(f"{failures} failure(s)")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
