# Copilot session tool selection

Follow the shared setup in `SKILL.md` and run from the repository root. Verify
the standalone Copilot archive against the checksum in the 1.0.114 mapping ledger.

```sh
python3 research/copilot-session-tools-probe.py "$COPILOT_BINARY"
python3 .claude/skills/verify/scripts/copilot-session-selection.py "$GO_HUB"
python3 .claude/skills/verify/scripts/copilot-session-selection.py "$RUST_HUB"
```

The native probe inspects tool declarations at a credential-free loopback provider.
Both hubs must advertise session-open selection, report the retained choice at
open and state, and pass the typed choices to `session.create`. Malformed or
pattern choices must be refused before launching a child. A choice at run submit
must be refused before `session.send`. Require exit 0 and the printed counts.
Zig's adapter subprocess fixture checks the same native create and state path.
