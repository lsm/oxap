# Rust OpenCode session lifecycle

Follow shared setup and the verification mutex in SKILL.md. Use Linux for
the Zig reference. From the repository root:

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p oxap-adapter-opencode --test session_open
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
python3 -B .claude/skills/verify/scripts/opencode-idle-session.py zig/zig-out/bin/oxap
```

The public Rust adapter and the Zig served endpoint both create a session
over loopback and subscribe to its native event stream. Require the requested
public identity, idle state, the server's recorded model and socket EOF after
close. The Rust consumer also checks EOF before `server.connected`,
subscription cleanup on drop and the advertised lifecycle operations.
Send foreign events while the Rust session is idle. The peer must deliver
the full burst, and closing the session must still end the event stream.

An exhausted request deadline must return without connecting. A peer that
accepts the socket and stalls the request body must release the caller
within the request deadline. Use `--test session_open open_timeout` to isolate
these checks.
