# Rust CLI MCP credential status

On Linux, use Zig ReleaseSafe and Rust hub binaries built from the tree under
verification. From the repository root:

```sh
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-auth-mcp-status.py \
  zig/zig-out/bin/oxap rust/target/debug/oxap-rust-hub
```

A Rust login against the loopback OAuth fixture creates the credentials under
a throwaway home. Both CLIs must report exactly the same status output and
exit code for current, non-refreshable, expired, empty, missing and invalid
credentials. The status calls must leave the file unchanged and make no
requests to the fixture. Errors must omit the credentials and endpoint.
The invalid-argument diagnostic and command synopsis must match, with each
binary showing its own usage.

Expect ten result lines and exit 0. This journey uses a synthetic credential
file and does not exercise macOS Keychain.
