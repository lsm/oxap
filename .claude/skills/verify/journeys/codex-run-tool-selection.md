# Codex run tool selection

Hold the shared Verify lock and build the Go, Rust and Zig hubs. Set
`RUST_HUB` to the Rust executable built by the
[backend parity job](../../../../.github/workflows/ci-zig.yml).

```sh
go build -o "$EVIDENCE/go-hub" ./go/cmd/goxap
cargo build --manifest-path rust/Cargo.toml -p oxap-serve
make build
script=.claude/skills/verify/scripts/codex-run-tool-selection.py
python3 "$script" "$EVIDENCE/go-hub" "$(command -v codex)" --kind go
python3 "$script" "$RUST_HUB" "$(command -v codex)" --kind rust
python3 "$script" zig/zig-out/bin/oxap "$(command -v codex)" --private
```

Expect exit 0 and three model requests on one durable thread per backend.
The compound open allows only the advertised built-ins. The first request
offers no MCP tool, an ordinary second submission restores it, and a third
submission excluding its published name removes it again. Require zero tool
calls, zero preflight rollouts and zero fixture credentials in durable state.
A changing choice after plain open fails before the first native turn. A
denylist naming a built-in is refused with that name.

Use the shared recovery corpus against each compiled hub. Linux backend
parity CI runs the same replay.

```sh
replay=.claude/skills/verify/scripts/codex-tool-selection-replay.py
python3 "$replay" "$EVIDENCE/go-hub" --kind go
python3 "$replay" "$RUST_HUB" --kind rust
python3 "$replay" zig/zig-out/bin/oxap --kind zig
```

Require an exact native sequence for the compound open, a close before the
unsubscribe reply, a late close with recovery, both loaded-list outcomes
after `notSubscribed`, and a failed resume followed by a successful reattach.
The native config must use the raw MCP name and preserve the host denylist.
After a plain open, a choice that excludes a known tool fails before reading
the native config or unsubscribing. A denylist containing only an unknown
name still starts the first run with the default tool set.
