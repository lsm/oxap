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
