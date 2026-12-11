# Rust agent: withhold the largest tool results on context overflow

When a provider refuses a turn for context overflow before any output, the
native Rust loop replaces the largest tool result of at least 4096 bytes with a
placeholder in the request only, and asks again at once; it withholds at most
four per run, and the run's own history keeps every result whole. This is
Zig's `WithheldResults` in `zig/src/agent/agent_loop.zig`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-agent --test overflow)
python3 .claude/skills/verify/scripts/rust-overflow-withhold.py --output-dir "$EVIDENCE/rust-overflow-withhold"
```

The test must pass eight cases: the larger of two results is withheld and the
smaller kept; a result whose id a context transform renames is still withheld;
withholding continues until the request fits; it stops after four; an
overflow with no result over the threshold ends the run with the refusal;
that refusal, when the run's newest message is user input, ends with
`(the new input did not fit the model's context window and was not kept)`, as
Zig's `failureNote` does; after a tool result, or after output was shown, it
is left as it is. Zig notes an overflow that follows shown output too, though
the provider plainly read that input; the Rust loop does not.

The script builds `oxap-rust-hub`, serves a native session over stdio against
a loopback OpenAI-compatible provider that refuses with `prompt is too long`
while its tool results exceed 6000 bytes, and has the model `Read` a
20000-byte file, then submits a prompt over 6000 bytes and a short one after
it; the provider also refuses any request carrying a user message over 6000
bytes. It must print
`run.completed`, requests whose first three `withheld` counts are `0, 0, 1`,
`answered_recovered: true`, `oversized_prompt: "run.failed"` and
`said_not_kept: true` and `after_refusal: "run.completed"`, and keeps
`events.jsonl` and `requests.json` in the output directory.

To see it bite, make `withhold_largest` in `rust/agent/src/run.rs` return
`false` at once: the run ends `run.failed` with `prompt is too long`, and
four of the eight tests fail.

To see the note bite, make `dropped_input` return `false`: the oversized
prompt ends `run.failed` with `openai request failed: HTTP 400 (prompt is too
long)` and nothing after it, and the script stops at `said_not_kept: false`.

The saved-session recorder keeps that input out of the file (see
`rust-session-save.md`), and the session drops it, with the failed reply, from
its live history, as Zig's `Agent.dropNewInput` does, so the next run does not
resend it. Without that, `after_refusal` is `run.failed`.
