# Rust CLI MCP login

On Linux, use Zig ReleaseSafe and Rust hub binaries built from the tree under
verification. From the repository root:

```sh
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-auth-mcp-login.py \
  zig/zig-out/bin/oxap rust/target/debug/oxap-rust-hub
```

Expect exit 0 and three lines for challenge scope, metadata scope and absent
scope. For each peer the authorization URL must arrive before the callback,
then stdout must end with exactly `authenticated` and stderr must be empty.
The URLs must agree after accounting for the per-run callback port, state and
PKCE challenge. The loopback fixture completes the code exchange. A fresh
Zig process must report `authenticated (refreshable)` for either login.

The script clears the subprocess environment and uses a separate temporary
home and working directory per login. It uses synthetic tokens, never opens
a browser and removes the temporary credential file. macOS Keychain
persistence is covered by the separate Rust MCP OAuth credentials journey.
