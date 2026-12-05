# Pi session tool selection

Follow the shared setup in `SKILL.md` and run from the repository root. Verify an
extracted Pi archive against the current `harnesses/pi.json` pin before running it.

```sh
python3 research/pi-session-tools-probe.py "$PI_BINARY"
python3 .claude/skills/verify/scripts/pi-session-selection.py go "$GO_HUB"
python3 .claude/skills/verify/scripts/pi-session-selection.py rust "$RUST_HUB"
python3 .claude/skills/verify/scripts/pi-session-selection.py zig "$ZIG_HUB"
```

The native probe must show the default, allow, deny, empty and pattern tool sets
in loopback model requests and expose just the explicitly named tool from a
two-tool MCP fixture. Each hub must launch its fixture with the requested
start flags, report the retained choice at open and state, and refuse a pattern
before spawning Pi. Go and Zig must reject changes to an existing choice,
report the policy defect on a malformed reopen, and reapply the original
start flags on a valid reopen. Each hub must exit 0.
