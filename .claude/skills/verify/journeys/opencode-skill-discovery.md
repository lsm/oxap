# Pinned OpenCode skill discovery

Follow shared isolation and mutex setup in `SKILL.md`. Run from the
repository root with Python 3.11 or newer. Set `OPENCODE_PINNED_BIN` to
the OpenCode v2.3.2 binary for the host platform.

```sh
python3 research/opencode-skills-probe.py "$OPENCODE_PINNED_BIN"
```

Compare the printed SHA-256 with the matching binary in
`harnesses/opencode.json`. Require probe exit 0, three matching HTTP 200
skill observations and one HTTP 200 session create. The two locations
should each expose their own fixture. Only the manual fixture should have
`autoinvoke: false`, and neither should have `enabled`. Session creation
must retain the deny rule while the denied skill remains in the location's
list. Expect OpenCode exit 143 after the probe terminates it.
