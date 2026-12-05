# oxap loop run tool selection

Build the ReleaseSafe binary using the shared setup in `SKILL.md`, then run:

```sh
python3 .claude/skills/verify/scripts/oxap-session-restart.py --tool-selection --output-dir /tmp/oxap-run-tool-selection-<unique-name>
```

This drives the served oxap loop against an isolated synthetic HTTP provider.
The native run capability must be advertised. Inspect `provider-requests.json`
for five requests. The opening message sends no tools, the next sends all
tools, a queued run omits one tool, the next run sends only that tool, and an
unrestricted run restores all tools. Require the script to report PASS and Hub
exit 0. No account credentials or live provider are used.
