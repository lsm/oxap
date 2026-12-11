#!/usr/bin/env python3
"""Read the turns of a session the Zig oxap serve saved, through Zig's work.read and the Rust adapter."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
TEST = "a_compacted_session_reads_back_the_turns_before_its_compaction_and_not_the_summary"

spec = importlib.util.spec_from_file_location("reopen", HERE / "rust-session-reopen.py")
reopen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(reopen)
restart = reopen.restart


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--binary", default=str(ROOT / "zig/zig-out/bin/oxap"))
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    read = {}

    def turns(hub):
        read.update(hub.call("work.read", session_id="session-1"))

    saved = reopen.save_with_zig(args.binary, output, after=turns)
    zig = [(turn["role"], turn["text"]) for turn in read["turns"]]
    (output / "zig-turns.json").write_text(json.dumps(zig, indent=2))
    test = ["cargo", "test", "--manifest-path", str(ROOT / "rust/Cargo.toml"), "-p", "oxap-adapter-oxap",
            "--test", "session", TEST]
    environment = dict(os.environ, OXAP_ZIG_SAVED_SESSIONS=str(saved))
    ran = subprocess.run(test, cwd=ROOT, env=environment, capture_output=True, text=True, timeout=600)
    (output / "cargo-test.txt").write_text(ran.stdout + ran.stderr)
    assert ran.returncode == 0 and "1 passed" in ran.stdout, "the Rust test did not pass; see cargo-test.txt"
    after = [("user", restart.FOLLOWUP), ("assistant", restart.REPLY)]
    assert zig[-2:] == after, zig
    assert zig[0][0] == "user" and zig[0][1].startswith("This conversation was compacted."), zig
    print("PASS: the Rust adapter read the four turns of the Zig-saved session, across its compaction; "
          f"Zig's work.read returned {len(zig)} turns, starting from the compaction summary")


if __name__ == "__main__":
    main()
