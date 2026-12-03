# Rust OAuth login against a loopback stub

From the repository root, build the example consumer and run its journey:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-auth --example loopback_login
python3 .claude/skills/verify/scripts/rust-loopback-login.py rust/target/debug/examples/loopback_login
```

Use the corresponding binary path if Cargo has a custom target directory.
The example uses the same transport injection seam as the Zig login callbacks.
Its adapter routes requests to the stub's loopback port and delegates HTTP to
`HttpTransport`. The adapter is shared with the Rust HTTP integration test.

Expect three `signed in` lines with exit status zero and seven grant requests.
Anthropic exchanges a pasted code, Codex requests and polls for a device code
before exchanging it, and Copilot trades its GitHub device grant for a Copilot
token. The script checks these requests and the example checks the returned
synthetic credentials. The stub rejects outbound proxy requests and the
consumer uses an isolated environment with no provider keys or credential store.
