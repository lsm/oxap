# Rust memory selection constraints

From the repository root, hold the shared verification lock and run:

```sh
rust_hub=$(
  cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bins --message-format=json |
    python3 -c 'import json, sys
[binary] = [m["executable"] for m in map(json.loads, sys.stdin) if m.get("executable") and m["target"]["kind"] == ["bin"]]
print(binary)'
)
python3 .claude/skills/verify/scripts/go-memory-unexcludable.py "$rust_hub" serve agent
python3 .claude/skills/verify/scripts/rust-skills-fixtures.py unexcludable-
```

Require exit zero. The raw endpoint must disclose `scripted_tool` in its
descriptor, refuse three policies with the offending name, and start a run
whose allowlist names the scripted tool. The validator must match the
manifest's exact diagnostics and exit status for all eight shared fixtures.
