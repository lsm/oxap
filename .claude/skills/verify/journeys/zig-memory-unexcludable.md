# Zig memory selection constraints

From the repository root, hold the shared verification lock and use the
isolated environment from the Verify skill.

```sh
zig build --build-file zig/build.zig install --prefix "$EVIDENCE/zig" -Doptimize=ReleaseSafe
cat > "$EVIDENCE/memory-server.json" <<'JSON'
{"agent":{"adapters":{"memory":{"type":"memory"}},"stdio":"raw","adapter":"memory"}}
JSON
python3 .claude/skills/verify/scripts/go-memory-unexcludable.py \
  "$EVIDENCE/zig/bin/oxap" serve --config "$EVIDENCE/memory-server.json"
python3 .claude/skills/verify/scripts/zig-skills-fixtures.py "$EVIDENCE/zig/bin/oxap" unexcludable-
```

Require exit 0 from each command. The raw descriptor discloses
`scripted_tool` at `reference-memory-v19`. The endpoint must name the
offending tool on each of the three refusals and admit an allowlist
containing the scripted tool. The validator CLI must match the exact
diagnostic codes and exit status of all eight shared fixtures.
