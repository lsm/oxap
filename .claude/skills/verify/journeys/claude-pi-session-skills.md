# Claude Code and Pi session skill selection

Follow the isolation and mutex in `SKILL.md`. Use the Claude Code binary and Pi
release archive from the current entries in `harnesses/claude-code.json` and
`harnesses/pi.json`. Set `CLAUDE_PINNED_BIN`, `PI_ARCHIVE` and `PI_BINARY` to the
artifacts for the host platform. Check the Pi archive SHA-256 against the pin
before extracting `PI_BINARY` from it.

```sh
shasum -a 256 "$PI_ARCHIVE"
python3 research/session-skills-probe.py claude "$CLAUDE_PINNED_BIN"
python3 research/session-skills-probe.py pi "$PI_BINARY"
```

Compare the printed Claude Code binary digest to its pin. Require both probes
to exit 0. Claude Code should return two control replies per launch, hide the
targeted project skill, and block its slash invocation. The plugin target must
remain listed and reach authentication on slash invocation. Pi should return
one RPC reply and exit 0 in each of six launches. Its command list should show
global disablement, explicit path loading and an exact settings path exclusion.
The skill names alone should leave both of the path controls ineffective.
