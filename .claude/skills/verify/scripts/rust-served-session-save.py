#!/usr/bin/env python3
"""Save a session on the real Rust server, restart it on end of input, reopen the session and prompt it again."""
import argparse
import shutil
import http.server
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import uuid

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]

spec = importlib.util.spec_from_file_location("restart", HERE / "oxap-session-restart.py")
restart = importlib.util.module_from_spec(spec)
spec.loader.exec_module(restart)
spec = importlib.util.spec_from_file_location("workspace", HERE / "rust_workspace.py")
workspace = importlib.util.module_from_spec(spec)
spec.loader.exec_module(workspace)


def build():
    built = subprocess.run(["cargo", "build", "--manifest-path", str(ROOT / "rust/Cargo.toml"),
                            "-p", "oxap-serve", "--bin", "oxap-rust-hub"], cwd=ROOT, timeout=900)
    assert built.returncode == 0, "cargo build failed"
    return workspace.target_directory() / "debug" / "oxap-rust-hub"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--binary")
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    binary = Path(args.binary).resolve() if args.binary else build()
    with tempfile.TemporaryDirectory(prefix="oxap-rust-saves-") as temporary:
        root = Path(temporary).resolve()
        home = root / "home"
        data = home / ".oxap"
        data.mkdir(parents=True)
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), restart.Provider)
        server.daemon_threads = True
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        base = f"http://127.0.0.1:{server.server_port}/v1"
        (data / "providers.json").write_text(json.dumps({"providers": [{"id": "synthetic",
            "api": "openai-completions", "base_url": base, "auth": "none", "models": ["synthetic-model"]}]}))
        (data / "config.json").write_text(json.dumps({"model": "synthetic-model", "provider": "synthetic",
            "api": "openai-completions"}))
        (root / "hub.json").write_text(json.dumps({"adapters": {"loop": {"type": "oxap"}}}))
        environment = {"PATH": "/usr/bin:/bin", "HOME": str(home), "TMPDIR": str(root),
                       "OXAP_KEYCHAIN_SERVICE": "oxap-verify-" + str(uuid.uuid4())}
        binary = Path(shutil.copy2(binary, root / binary.name))
        command = [str(binary)]
        if sys.platform == "darwin":
            profile = root / "isolation.sb"
            profile.write_text('(version 1) (allow default)\n(deny network*)\n'
                '(allow network-outbound (remote ip "localhost:*"))\n'
                '(deny mach-lookup (global-name-regex #".*[Ss]ecurity.*"))\n'
                f'(deny file-read* (subpath {json.dumps(str(Path.home()))}))\n')
            command = ["/usr/bin/sandbox-exec", "-f", str(profile), str(binary)]
        try:
            first = restart.Hub(command, environment, root, output, "first-server")
            restart.open_session(first, "session-1")
            restart.submit(first, "session-1", restart.PROMPT)
            first.stop()
            saved = (data / "sessions" / "session-1.jsonl").read_text()
            (output / "session-1.jsonl").write_text(saved)
            assert restart.PROMPT in saved and restart.REPLY in saved, saved
            assert (data / "sessions" / "session-1.meta.json").exists()
            second = restart.Hub(command, environment, root, output, "restarted-server")
            reopened = restart.open_session(second, "session-1", reopen=True)
            (output / "reopened.json").write_text(json.dumps(reopened, indent=2))
            restart.submit(second, "session-1", restart.FOLLOWUP)
            second.stop()
        finally:
            server.shutdown()
            server.server_close()
            thread.join(timeout=5)
        assert not list(home.rglob("auth.json")), "credential file was written"
    asked = restart.Provider.requests[-1]
    (output / "provider-request.json").write_text(json.dumps(asked, indent=2))
    told = json.dumps(asked["messages"])
    said = [told.find(text) for text in (restart.PROMPT, restart.REPLY, restart.FOLLOWUP)]
    assert -1 not in said and said == sorted(said), told
    print("PASS: the restarted Rust server reopened the session it saved and sent its first turn "
          "and reply before the new prompt")


if __name__ == "__main__":
    main()
