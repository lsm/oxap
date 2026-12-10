# Rust Codex byte corpus

Use the shared verification mutex and isolated setup from SKILL.md. Run from
the repository root.

```sh
cargo test --locked --manifest-path rust/Cargo.toml \
  -p oxap-adapter-codex-appserver --test corpus -- --nocapture
```

Require exit 0 and one passing replay for every case in the current catalog
manifest. The run prints each case ID and the total. It opens and submits
through the Rust Codex adapter, feeds it the recorded native frames, checks
its reverse replies, and validates and compares the OXAP events with the
shared expectation. The byte comparison uses compact Go JSON and preserves
member order, IDs, timestamps and the capability revision. The scripted
transport supplies the recorded disconnect reason, as the Go replay does.

For outbound cancellation replies, run the Go recording test, the Zig adapter
group and the Rust approval and user-input replays:

```sh
go test ./go/adapter/codex/appserver -run '^TestCodexProcessWritesTheRecordedConversation$' -count=1
zig build --build-file zig/build.zig test-unit-adapter
cargo test --locked --manifest-path rust/Cargo.toml -p oxap-adapter-codex-appserver \
  --test adapter --test approvals --test inputs
```

Require exit 0 from each command. An unresolved Codex request must receive
error `-32800` with the message `OXAP run terminated before interaction
resolution` and its original request ID.

To check the assertion itself in a disposable checkout, change the
`completed-text` expectation's `fixture-ok` text and require the replay to
fail that case. Restore the file and require the replay to pass again.

Run the served Codex comparison from the same checkout:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
OXAP_RUST_HUB_BIN="$PWD/rust/target/debug/oxap-rust-hub" \
  go test ./go/cmd/goxap -run '^TestBackendsMatchRustHub$/^codex$' -count=1 -v
```

Require `TestBackendsMatchRustHub/codex` to pass. This compares the OXAP
stdio endpoints and the messages both hubs write to the scripted Codex
process.
