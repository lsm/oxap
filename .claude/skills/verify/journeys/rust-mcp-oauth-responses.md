# Malformed MCP OAuth responses

On Linux, use a Zig CLI and a Rust hub binary built from the tree under
verification:

```sh
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-mcp-oauth-responses.py \
  zig/zig-out/bin/oxap rust/target/debug/oap-rust-hub
```

Expect nine matching results and journey exit 0. The CLIs distinguish
invalid JSON, incomplete JSON, duplicate keys, invalid object shapes and
failing HTTP status, and reject bodies over 256 KiB. Each rejection exits 1
and prints a redacted diagnostic. Compare the first Zig stderr line because
Debug builds append an error trace. Rust stderr must contain exactly the
diagnostic.
The loopback server counts requests through the failing exchange. Each login
has a throwaway home, and no failure may save an auth file.
