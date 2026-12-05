# Zig memory session selection

Follow the shared isolation and mutex setup in `SKILL.md`. Build and drive the
multi-session Zig hub over stdio:

```sh
zig build --build-file zig/build.zig install --prefix "$EVIDENCE/zig" -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/go-memory-session-selection.py "$EVIDENCE/zig/bin/oxap" --zig
python3 .claude/skills/verify/scripts/zig-skills-fixtures.py "$EVIDENCE/zig/bin/oxap" session-selection-
```

Require exit 0 from both consumers. Open, state and reopen report the retained
choices. The excluded skill stays disabled and a run allowlist cannot restore
a tool the session excluded. Changing a retained choice returns
a typed refusal and leaves the session available for another reopen. A harness
advertising neither session feature refuses the skill choice first. A tool
with the wrong execution owner is refused with its detail intact. The
validator reports the shared session selection fixture outcomes.
