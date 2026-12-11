## Rust oxap adapter loads the transcript of a Zig-saved session journey

Build `oxap` ReleaseSafe with the shared setup in `SKILL.md`, then run:

```sh
python3 .claude/skills/verify/scripts/rust-session-transcript.py --output-dir /tmp/oxap-rust-session-transcript-<unique-name> [--binary <path to oxap>]
```

The script has the Zig `oxap serve --config` save a session the way
`rust-session-reopen.md` does: a prompt, a compaction on request, then a second
prompt. Before stopping the hub it asks the hub for `transcript` on that
session, requires one complete page of a message, a message, a compaction, a
message and a message, and writes those entries, scrubbed like the saved copy
and without `entry_id`, to `zig-transcript.json`.

It then runs the Rust test
`a_session_zig_saved_loads_its_compaction_between_the_messages_in_file_order`
with `OXAP_ZIG_SAVED_SESSIONS` naming the saved copy and `OXAP_ZIG_TRANSCRIPT`
naming that file. Through `Adapter::with_session_store`, the adapter's
transcript loader must return the same entries Zig served. Require exit 0 and
`PASS`, and read `cargo-test.txt` when it fails.

`entry_id` is left out because the saved copy is scrubbed: the compaction
summary names the temporary directory, so replacing it moves every later
line's byte offset. The Rust server does not save sessions yet and the adapter
does not advertise `transcript.load`, so this proves the adapter against a file
Zig wrote, not a served Rust `transcript` request.
