## Rust oxap adapter loads the transcript of a Zig-saved session journey

Build `oxap` ReleaseSafe with the shared setup in `SKILL.md`, then run:

```sh
python3 .claude/skills/verify/scripts/rust-session-transcript.py --output-dir /tmp/oxap-rust-session-transcript-<unique-name> [--binary <path to oxap>]
```

The script has the Zig `oxap serve --config` save a session the way
`rust-session-reopen.md` does: a prompt, a compaction on request, then a second
prompt. Before stopping the hub it asks the hub for `transcript` and `state` on
that session, requires one complete page of a message, a message, a compaction,
a message and a message and a `transcript_cursor` in the state, writes the
entries to `zig-transcript.json`, and copies the saved session byte for byte to
`zig-raw/`. The copy is not scrubbed, because the compaction summary names the
temporary directory and replacing it would move every later line's byte
offset, which is what `entry_id` and the cursor encode; keep the output
directory local.

It then runs the Rust test
`a_session_zig_saved_loads_its_compaction_between_the_messages_in_file_order`
with `OXAP_ZIG_SAVED_SESSIONS` naming `zig-raw/`, `OXAP_ZIG_TRANSCRIPT` naming
the entries and `OXAP_ZIG_CURSOR` holding Zig's cursor. Through
`Adapter::with_session_store`, the adapter's transcript loader must return the
same entries Zig served, `entry_id` included, and a session it reopens must
report Zig's `transcript_cursor` exactly, from which a load returns nothing.
Require exit 0 and `PASS`, and read `cargo-test.txt` when it fails.

The Rust server does not save sessions yet, so this proves the adapter against
a file Zig wrote, not a served Rust `transcript` request.
