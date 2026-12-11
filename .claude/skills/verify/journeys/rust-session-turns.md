## Rust oxap adapter reads the turns of a Zig-saved session journey

Build `oxap` ReleaseSafe with the shared setup in `SKILL.md`, then run:

```sh
python3 .claude/skills/verify/scripts/rust-session-turns.py --output-dir /tmp/oxap-rust-session-turns-<unique-name> [--binary <path to oxap>]
```

The script has the Zig `oxap serve --config` save a session the way
`rust-session-reopen.md` does: a prompt, a compaction on request, then a second
prompt. Before stopping the hub it asks the hub for `work.read` on that session
and writes the turns Zig returned to `zig-turns.json`.

It then runs the Rust test
`a_compacted_session_reads_back_the_turns_before_its_compaction_and_not_the_summary`
with `OXAP_ZIG_SAVED_SESSIONS` naming the saved copy. Through
`Adapter::with_session_store`, the adapter's native read must return both
prompts and both replies, in order, and no compaction summary. Require exit 0
and `PASS`, and read `cargo-test.txt` when it fails.

The script also requires the divergence it reports: Zig's `work.read` starts
from the compaction, so its first turn is the summary as a user turn, and only
its last two turns are the second prompt and its reply. The Rust adapter reads
every saved message instead. This proves the adapter against a file Zig
wrote, not a served Rust `work.read`; `rust-served-session-save.md` covers a
session the Rust server saves and reopens.
