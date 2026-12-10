# Rust Anthropic stream settlement

Build the Rust hub and run its provider stdio endpoint against a loopback
Anthropic Messages peer. The probe grants a fixture credential over a Unix
socket and starts the hub without `HOME` or provider keys in its environment.
It uses a temporary working directory and makes no live provider calls.

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
python3 .claude/skills/verify/scripts/rust-anthropic-stream.py \
  "${CARGO_TARGET_DIR:-rust/target}/debug/oxap-rust-hub"
```

Require `passed=4/4` and exit 0. An unterminated API error follows the full
text progress and emits the API's message once. Truncating the HTTP body
after that same progress emits `read error` once. A body with only a raw
JSON error surfaces its message. A clean EOF completes once after the text.

The provider crate's `anthropic_read_loop` tests also pin the framed API error,
the error-only EOF flush, read failure precedence, cancellation and keepalives.
Its `anthropic_stream` tests cover the reducer's public methods.
