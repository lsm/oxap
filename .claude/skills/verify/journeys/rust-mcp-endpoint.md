# Rust MCP endpoint bridge

Build the bridge consumer from the current tree and run it against the isolated
loopback server, from the repository root:

```sh
cargo build --manifest-path rust/Cargo.toml -p oxap-tools --example mcp_endpoint
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-mcp-endpoint.py rust/target/debug/examples/mcp_endpoint
```

Require exit 0, `consumer_exit=0 output=hello requests=5`,
`attachment_exit=0`, and `PASS: process and HTTP clients identify as oxap`.
The attachment run must print
`refused=unregistered,unlisted-env,duplicate-env`, `sources=local,remote`,
`local=allowed:explicit`, and `remote=hello`, with five remote requests. The
fixture checks an endpoint mismatch, an unallowlisted variable, and duplicate
environment names, then uses the process and remote tools by their discovered
names. It observes source attribution, environment forwarding, configured
headers, protocol version, session propagation, the initialized notification
and session deletion.

The structured and fallback cases must return compact JSON in the server's
field order, including nested fields, with five requests each. An unsupported
HTTP protocol version must exit 1 with `UnsupportedVersion("2024-11-05")`.
A missing version must exit 1 with `InvalidResponse`. Both stop after initialize.

The fixture uses no credentials or provider. Run the shared baseline too.
