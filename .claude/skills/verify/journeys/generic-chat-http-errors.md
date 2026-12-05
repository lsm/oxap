# Generic chat HTTP errors

On Linux, build the Rust hub and Zig endpoint using the
[provider hub journey](rust-inference-serve-hub.md), and set `rust_hub` and
`zig_bin` to the resulting executables. Run from the repository root:

```sh
python3 .claude/skills/verify/scripts/rust-copilot-stored-models.py "$rust_hub" \
  --zig "$zig_bin" --output-dir "$EVIDENCE/chat-http-errors"
```

Use the loopback Copilot peer to exercise the generic OpenAI Chat Completions
sender in both binaries. Require exit 0 and `chat_http_passed=6/6`. HTTP 201 with
valid SSE must fail with the HTTP status. An 8 KiB JSON error body contributes
its detail, and adding one byte to the same body leaves only the HTTP status.
Each request reaches the peer once. Linux backend parity runs this journey.
