# Codex run tool selection

Build the Zig hub in ReleaseSafe and use the shared verification mutex.
Run the hub with the pinned Codex executable and loopback fixtures:

```sh
python3 .claude/skills/verify/scripts/codex-run-tool-selection.py zig/zig-out/bin/oxap "$(command -v codex)"
```

Expect a clean hub exit and three model requests on one durable thread.
The compound open allows only the advertised built-ins. The first model
request offers no attached tool, an ordinary second submission restores it,
and a third submission excluding its published name removes it again.
There must be no preflight rollout and no credential in the durable state.
