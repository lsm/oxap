## Rust oxap adapter saved session journey

Build `oxap` ReleaseSafe with the shared setup in `SKILL.md`, then run:

```sh
python3 .claude/skills/verify/scripts/rust-session-save.py --output-dir /tmp/oxap-rust-session-save-<unique-name> [--binary <path to oxap>]
```

It runs the Rust test
`a_saved_session_appends_each_message_once_in_the_record_shape_zig_reads`,
which saves a two-run session (a tool call, its result and two replies) with
`Adapter::with_session_store` and leaves the store under cargo's
`CARGO_TARGET_TMPDIR` (`build_directory` from `cargo metadata`, else the target
directory, then `tmp/saved-sessions`). The script starts the Zig `oxap serve --config` with an oxap adapter in a
temporary HOME, opens and closes `session-1` so the hub keeps its own record of
it, then puts the Rust-saved `session-1.jsonl` and `session-1.meta.json` in
`.oxap/sessions` and starts a fresh hub. It reopens the session, reads it
through `work.read`, and submits a prompt to a loopback synthetic provider.

It also requires the byte marker Zig's session list greps for a title,
`"type":"message_end","role":"user"`, in the saved file. Require exit 0 and `PASS`. Inspect `rust-session-1.jsonl`, `work-read.json`
and `provider-request.json`: the read turns must be the two prompts and two
replies in order (`work.read` lists no tool results), and the provider's request must carry all of them before the new
prompt. The provider, HOME and Keychain service are synthetic, and on macOS
the hub runs under the same sandbox as `oxap-session-restart.md`. The Rust
server does not save sessions yet, so this proves the file format,
not a served Rust session or two writers appending at once.

The recorder holds a user message until the run shows it was kept, as Zig's
`Recorder.record` does. Run
`(cd rust && cargo test -p oxap-adapter-oxap --test session saved::an_input_the_model_never_fit)`:
an input whose reply ends with the loop's `(the new input did not fit the
model's context window and was not kept)` is left out of the saved file, while
a reply that only quotes that sentence, or any other failure, keeps it.
