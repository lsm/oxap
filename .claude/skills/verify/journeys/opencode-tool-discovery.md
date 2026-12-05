# Pinned OpenCode tool discovery

Follow shared isolation and mutex setup in `SKILL.md`. Run from the
repository root with Python 3.11 or newer. Set `OPENCODE_PINNED_BIN` to
the OpenCode v2.3.2 binary for the host platform.

```sh
python3 research/opencode-skills-probe.py "$OPENCODE_PINNED_BIN" --tools
```

Compare the printed SHA-256 with the matching binary in
`harnesses/opencode.json`. Require probe exit 0, four HTTP 404 tool-route
reads and HTTP 200 MCP, agent and session responses. The session permission
update must return HTTP 204, with the deny rule retained on both following
reads. Expect OpenCode exit 143 after the probe terminates it.
