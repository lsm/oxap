# Pinned Claude Code skill discovery

Follow the shared isolation and mutex in `SKILL.md`. From the repository
root, set `CLAUDE_PINNED_BIN` to the Claude Code 2.1.330 release binary for
the host platform. Use Python 3.11 or newer.

```sh
python3 research/claude-code-skills-probe.py "$CLAUDE_PINNED_BIN"
```

Compare the printed SHA-256 with the matching artifact in
`harnesses/claude-code.json`. Require probe exit 0, three control replies per
launch and `unsupported_request` for `skills/list`. The default launch
should place the public fixture in both the command and first-turn skill
lists. The context report should include the model-only fixture with no
description or enabled flag. The launch with slash commands disabled
should have empty skill and command projections. Both CLI runs should
reach the first-turn init and then exit 1 on the isolated authentication
failure.
