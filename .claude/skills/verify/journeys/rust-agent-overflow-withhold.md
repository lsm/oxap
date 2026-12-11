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

The test must pass five cases: the larger of two results is withheld and the
smaller kept; a result whose id a context transform renames is still withheld;
withholding continues until the request fits; it stops after four; and an
overflow with no result over the threshold ends the run with the refusal.

The script builds `oxap-rust-hub`, serves a native session over stdio against
a loopback OpenAI-compatible provider that refuses with `prompt is too long`
while its tool results exceed 6000 bytes, and has the model `Read` a
20000-byte file. It must print `run.completed`, three requests whose
`withheld` counts are `0, 0, 1`, and `answered_recovered: true`, and keeps
`events.jsonl` and `requests.json` in the output directory.

To see it bite, make `withhold_largest` in `rust/agent/src/run.rs` return
`false` at once: the run ends `run.failed` with `prompt is too long`, and
four of the five tests fail.

Unlike Zig, a run that still overflows ends with the provider's refusal as it
is: Zig's `failureNote` appends `input_dropped_note` to it and sets
`turn_end.input_dropped`, which only its TUI session store reads, to leave the
unfitting input out of a saved session. The Rust tree has no session store yet,
so the note and the flag belong with saved sessions (row 16 of #2256).
