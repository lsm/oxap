# Unreadable remembered permissions

Build the ReleaseSafe binary using the shared setup in `SKILL.md`, then run:

```sh
python3 .claude/skills/verify/scripts/zig-unreadable-permissions.py zig/zig-out/bin/oxap
```

It serves the oxap loop in ask mode against a scripted local model, under its
own `HOME`, and answers one shell call with `approve_always`. It does this three
times, starting from a `permissions.json` that has a typo, one that holds a
decision this version does not know, and a readable one.

Require PASS and serve exit 0 each time. In every case the approved command runs
and the same command is not asked about again in that session. The two files that
cannot be read must be left byte for byte as they were; the readable one must
hold both its earlier decision and the new one.
