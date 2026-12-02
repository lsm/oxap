# Rust Google Generative AI event parser

`oxap-provider` reads one streamed Gemini frame with `parse_google_event`,
ported from `parseGoogleEventExtended` and `mapFinishReason` in
`zig/src/providers/google_generative_api.zig`.

Function call arguments are the wire bytes of `args` with whitespace outside
strings removed. Zig instead re-serialises a parsed value, so it rewrites
string escapes and number spellings (`1.50` becomes `1.5`) and writes control
characters other than `\n`, `\r` and `\t` unescaped. Both trees keep member
order; the Rust text is always the JSON the provider sent.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test google_event)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `google_event` test must pass and show that:

- a text part is answer text, and a `thought: true` part is thinking, each
  with its `thoughtSignature`; an empty or non-string text drops the part;
- a function call keeps its id, name and signature, and its arguments are
  the `args` value with whitespace removed and members in wire order, `""`
  when `args` is absent;
- only the first candidate is read, and parts keep their order;
- output tokens add `thoughtsTokenCount` to `candidatesTokenCount`;
- `STOP` or no finish reason is a stop, `MAX_TOKENS` a length stop, and any
  other reason an error;
- a frame that is not a JSON object is no event, and `{}` an empty one.

No provider is contacted.
