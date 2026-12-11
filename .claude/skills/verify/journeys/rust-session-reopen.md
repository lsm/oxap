## Rust oxap adapter reopens a Zig-saved session journey

Build `oxap` ReleaseSafe with the shared setup in `SKILL.md`, then run:

```sh
python3 .claude/skills/verify/scripts/rust-session-reopen.py --output-dir /tmp/oxap-rust-session-reopen-<unique-name> [--binary <path to oxap>]
```

The script starts the Zig `oxap serve --config` with an oxap adapter in a
temporary HOME, against a loopback synthetic provider, under the same macOS
sandbox as `oxap-session-restart.md`. It submits a prompt to `session-1`,
compacts it on request, submits a second prompt, and stops the hub. It copies
the session the hub saved under `.oxap/sessions` into `zig-saved/`, with the
temporary root in the compaction's transcript path rewritten to
`/tmp/oxap-verify`, and requires a `compaction_end` record in it.

It then runs the Rust test
`a_session_zig_saved_reopens_from_its_compaction_with_the_turns_after_it`
with `OXAP_ZIG_SAVED_SESSIONS` naming that directory. The test reopens the
session through `Adapter::with_session_store` and submits one more prompt. Its
request to the model must start with the compaction summary and its
acknowledgement, then carry the second prompt, the reply to it, and the new
prompt, with the saved provider and model on the reply. Require exit 0 and
`PASS`, and read `cargo-test.txt` when it fails.

Without the variable the same test reads
`rust/adapter/oxap/tests/fixtures/zig-saved`, a copy of this script's
`zig-saved/` output, so CI keeps reopening a file the Zig hub really wrote.
Replace that copy when Zig's record format changes. The Rust server does not
save or reopen sessions yet, so this proves the adapter and the file format,
not a served Rust reopen.
