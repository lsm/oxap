#!/usr/bin/env python3
"""Have the Rust oxap adapter reopen a session the Zig oxap serve saved, compaction included."""
import argparse
import http.server
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import uuid

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
TEST = "a_session_zig_saved_reopens_from_its_compaction_with_the_turns_after_it"
SCRUBBED = "/tmp/oxap-verify"

spec = importlib.util.spec_from_file_location("restart", HERE / "oxap-session-restart.py")
restart = importlib.util.module_from_spec(spec)
spec.loader.exec_module(restart)


def save_with_zig(binary_path, output, after=None):
    with tempfile.TemporaryDirectory(prefix="oxap-zig-saves-") as temporary:
        root = Path(temporary).resolve()
        home = root / "home"
        data = home / ".oxap"
        data.mkdir(parents=True)
        binary = root / "oxap"
        shutil.copy2(binary_path, binary)
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), restart.Provider)
        server.daemon_threads = True
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        base = f"http://127.0.0.1:{server.server_port}/v1"
        (data / "providers.json").write_text(json.dumps({"providers": [{"id": "synthetic",
            "api": "openai-completions", "base_url": base, "auth": "none", "models": ["synthetic-model"]}]}))
        (data / "config.json").write_text(json.dumps({"model": "synthetic-model", "provider": "synthetic",
            "api": "openai-completions", "workspace": str(root)}))
        (root / "hub.json").write_text(json.dumps({"adapters": {"loop": {"type": "oxap"}}}))
        environment = {"PATH": "/usr/bin:/bin", "HOME": str(home), "TMPDIR": str(root),
                       "OXAP_KEYCHAIN_SERVICE": "oxap-verify-" + str(uuid.uuid4())}
        command = [str(binary)]
        if sys.platform == "darwin":
            profile = root / "isolation.sb"
            profile.write_text('(version 1) (allow default)\n(deny network*)\n'
                '(allow network-outbound (remote ip "localhost:*"))\n'
                '(deny mach-lookup (global-name-regex #".*[Ss]ecurity.*"))\n'
                f'(deny file-read* (subpath {json.dumps(str(Path.home()))}))\n')
            command = ["/usr/bin/sandbox-exec", "-f", str(profile), str(binary)]
        hub = restart.Hub(command, environment, root, output, "zig-saves", settings={})
        try:
            restart.open_session(hub, "session-1")
            restart.submit(hub, "session-1", restart.PROMPT)
            request = restart.envelope("session.compact.request", {"session_id": "session-1",
                                                                  "focus": restart.COMPACT_FOCUS})
            request["session_id"] = "session-1"
            result = hub.call("submit", session_id="session-1", request=request)
            assert "error" not in result.get("payload", {}), result
            restart.wait_idle(hub, "session-1")
            restart.submit(hub, "session-1", restart.FOLLOWUP)
            if after:
                after(hub)
        finally:
            hub.stop()
            server.shutdown()
            server.server_close()
            thread.join(timeout=5)
        assert not list(home.rglob("auth.json")), "credential file was written"
        saved = output / "zig-saved"
        saved.mkdir()
        for name in ("session-1.jsonl", "session-1.meta.json"):
            text = (data / "sessions" / name).read_text().replace(str(root), SCRUBBED)
            (saved / name).write_text(text)
        return saved


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--binary", default=str(ROOT / "zig/zig-out/bin/oxap"))
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    saved = save_with_zig(args.binary, output)
    records = [json.loads(line) for line in (saved / "session-1.jsonl").read_text().splitlines()]
    kinds = [record.get("event", {}).get("type") for record in records]
    assert "compaction_end" in kinds, kinds
    test = ["cargo", "test", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p", "oxap-adapter-oxap",
            "--test", "session", TEST]
    environment = dict(os.environ, OXAP_ZIG_SAVED_SESSIONS=str(saved))
    ran = subprocess.run(test, cwd=ROOT, env=environment, capture_output=True, text=True, timeout=600)
    (output / "cargo-test.txt").write_text(ran.stdout + ran.stderr)
    assert ran.returncode == 0 and "1 passed" in ran.stdout, "the Rust test did not pass; see cargo-test.txt"
    print("PASS: the Rust adapter reopened the Zig-saved session from its compaction summary "
          "and sent the turns after it with the next prompt")


if __name__ == "__main__":
    main()
