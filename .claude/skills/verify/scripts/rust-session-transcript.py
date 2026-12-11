#!/usr/bin/env python3
"""Load the transcript of a session the Zig oxap serve saved, through Zig's hub and the Rust adapter."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
TEST = "a_session_zig_saved_loads_its_compaction_between_the_messages_in_file_order"

spec = importlib.util.spec_from_file_location("reopen", HERE / "rust-session-reopen.py")
reopen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(reopen)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--binary", default=str(ROOT / "zig/zig-out/bin/oxap"))
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    loaded = {}

    def transcript(hub):
        root = Path(hub.process.args[-1]).parent
        page = hub.call("transcript", session_id="session-1", limit=500)
        loaded["page"] = json.loads(json.dumps(page).replace(str(root), reopen.SCRUBBED))

    saved = reopen.save_with_zig(args.binary, output, after=transcript)
    page = loaded["page"]
    assert page["complete"] and "gap" not in page, page
    entries = [{key: value for key, value in entry.items() if key != "entry_id"} for entry in page["entries"]]
    kinds = [entry["kind"] for entry in entries]
    assert kinds == ["message", "message", "compaction", "message", "message"], kinds
    served = output / "zig-transcript.json"
    served.write_text(json.dumps(entries, indent=2))
    test = ["cargo", "test", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p", "oxap-adapter-oxap",
            "--test", "session", TEST]
    environment = dict(os.environ, OXAP_ZIG_SAVED_SESSIONS=str(saved), OXAP_ZIG_TRANSCRIPT=str(served))
    ran = subprocess.run(test, cwd=ROOT, env=environment, capture_output=True, text=True, timeout=600)
    (output / "cargo-test.txt").write_text(ran.stdout + ran.stderr)
    assert ran.returncode == 0 and "1 passed" in ran.stdout, "the Rust test did not pass; see cargo-test.txt"
    print(f"PASS: the Rust adapter loaded the {len(entries)} entries Zig's transcript served for the saved "
          "session, compaction included, equal apart from entry_id")


if __name__ == "__main__":
    main()
