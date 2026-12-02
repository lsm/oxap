# Rust Google Generative AI stream reducer

`GoogleStream` in `oxap-provider` turns streamed Gemini frames into provider
events and a final message, ported from the event loop and end of `runThread`
in `zig/src/providers/google_generative_api.zig`.

Two differences from Zig are deliberate. A call keeps the `thoughtSignature`
its part carried, which Gemini 3 needs back on the next turn; Zig drops it.
A text part's signature is not kept, because the Rust `TextPart` has no field
for it.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test google_stream --test google_event)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `google_stream` test must pass and show that:

- thinking, text and call parts become blocks in arrival order, a change of
  kind closing the open block, with each event naming its block's index;
- a thinking block keeps its text and the signatures of its parts, joined;
- a call keeps its own id, and only calls without one get
  `<name>_<now>_<n>`, numbered from 1;
- usage keeps the last nonzero count of each kind, totals input and output
  when the provider gave no total, and prices it from the model's cost;
- `MAX_TOKENS` ends as a length stop and an unknown reason as an error, with
  no tool-use stop even after a call;
- a stream with no readable parts ends in `done` with one empty text block.

No provider is contacted.
