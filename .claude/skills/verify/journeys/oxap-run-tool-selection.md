# oxap loop run tool selection

Build the ReleaseSafe binary using the shared setup in `SKILL.md`, then run:

```sh
python3 .claude/skills/verify/scripts/oxap-session-restart.py --tool-selection --output-dir /tmp/oxap-run-tool-selection-<unique-name>
```

This drives the served oxap loop against an isolated synthetic HTTP provider.
The native run capability must be advertised. Inspect `provider-requests.json`
for seven requests. The opening message sends no tools and the next run sends
all tools. A run allowing only a name outside the list is admitted and sends no
tools. A queued run omits Read in both turns and settles the provider's
attempt to call it as `refused_by_policy` without returning the fixture contents.
The next run sends only Read. An unrestricted run restores all tools.
A choice that is not a policy and a steer carrying a tool choice are refused. The
session catalog still lists all tools. Require PASS and Hub exit 0. No account credentials or live provider are used.
