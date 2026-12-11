#!/usr/bin/env python3
"""Have the Zig oxap serve read and reopen a session the Rust oxap adapter saved."""
import argparse
import http.server
import importlib.util
import json
from pathlib import Path
import shutil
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

TURNS = [("user", "read it"), ("assistant", "done"), ("user", "once more"), ("assistant", "again")]
SENT = ["read it", "Read ran", "done", "once more", "again"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--binary", default=str(ROOT / "zig/zig-out/bin/oxap"))
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    test = ["cargo", "test", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p", "oxap-adapter-oxap",
            "--test", "session", "a_saved_session_appends_each_message_once"]
    ran = subprocess.run(test, cwd=ROOT, capture_output=True, text=True, timeout=600)
    (output / "cargo-test.txt").write_text(ran.stdout + ran.stderr)
    assert ran.returncode == 0 and "1 passed" in ran.stdout, "the Rust test did not pass; see cargo-test.txt"
    metadata = subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline",
                               "--manifest-path", str(ROOT / "rust/Cargo.toml")],
                              cwd=ROOT, capture_output=True, text=True, check=True, timeout=120)
    built = json.loads(metadata.stdout)
    saved = Path(built.get("build_directory") or built["target_directory"]) / "tmp" / "saved-sessions"
    for name in ("session-1.jsonl", "session-1.meta.json"):
        shutil.copy2(saved / name, output / ("rust-" + name))
    lines = (saved / "session-1.jsonl").read_text()
    assert '"type":"message_end","role":"user"' in lines, "Zig's session list would find no title"
    run(args, output, saved)


def run(args, output, saved):
    with tempfile.TemporaryDirectory(prefix="oxap-rust-saved-") as temporary:
        root = Path(temporary).resolve()
        home = root / "home"
        data = home / ".oxap"
        data.mkdir(parents=True)
        binary = root / "oxap"
        shutil.copy2(args.binary, binary)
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
        hub = None
        try:
            hub = restart.Hub(command, environment, root, output, "zig-opens", settings={})
            restart.open_session(hub, "session-1")
            hub.stop()
            sessions = data / "sessions"
            sessions.mkdir(exist_ok=True)
            for name in ("session-1.jsonl", "session-1.meta.json"):
                shutil.copy2(saved / name, sessions / name)
            hub = restart.Hub(command, environment, root, output, "zig-reads-rust", settings={})
            restart.open_session(hub, "session-1", reopen=True)
            state = hub.call("state", session_id="session-1")
            assert state["payload"]["recovery"]["recovered"] is True, state
            read = hub.call("work.read", session_id="session-1")
            (output / "work-read.json").write_text(json.dumps(read, indent=2))
            assert [(turn["role"], turn["text"]) for turn in read["turns"]] == TURNS, read
            restart.submit(hub, "session-1", restart.FOLLOWUP)
            sent = json.dumps(restart.Provider.requests[-1].get("messages", []))
            (output / "provider-request.json").write_text(json.dumps(restart.Provider.requests[-1], indent=2))
            assert all(text in sent for text in SENT + [restart.FOLLOWUP]), sent
            hub.stop()
            hub = None
            assert not list(home.rglob("auth.json")), "credential file was written"
            print("PASS: Zig oxap serve read the Rust-saved turns, reopened the session, and sent its whole history with the next prompt")
        finally:
            if hub is not None:
                hub.stop()
            server.shutdown()
            server.server_close()
            thread.join(timeout=5)


if __name__ == "__main__":
    main()
