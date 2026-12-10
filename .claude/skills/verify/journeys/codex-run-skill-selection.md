# Codex run skill selection

Build the Go, Rust and Zig hubs from the working tree and hold the shared
Verify lock. Use the pinned Codex executable and these commands with the Go
and Rust hub build paths.

```sh
script=.claude/skills/verify/scripts/codex-run-skill-selection.py
python3 "$script" "$GO_HUB" "$(command -v codex)" --kind go
python3 "$script" "$RUST_HUB" "$(command -v codex)" --kind rust
python3 "$script" zig/zig-out/bin/oxap "$(command -v codex)" --kind zig
```

Require exit 0 for each hub. The catalog shows the fixture skill before the
first run and after each run. A run that excludes the skill shows it disabled
in the catalog and omits it from the current model instructions. The previous
instructions still mention the skill. A plain subsequent run restores it.

The [shared native replay](../../../../fixtures/adapters/codex-appserver-0.171.0-oxap-writes/skill-selection.json)
runs in backend parity CI with the tool-selection corpus. It checks the
degraded capability disclosure, native enabled value during the exclusion,
effective catalog, resume config and restoration. It also checks that an
unrelated host-disabled skill stays disabled and native paths stay private.
For Go and Rust it also requests skills while a native tools reply is pending
and requires both catalogs to succeed.
All three hubs must show the exclusion after Codex accepts the turn, even
while its `turn/started` notification is held back.
