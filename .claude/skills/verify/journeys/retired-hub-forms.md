# Retired hub launch forms

`oxap hub` and a bare or flag-only `oxap serve` (`--stdio`, `--addr`,
`--session-history`, `--park-after`, a registry `--config` beside a hub flag)
started the multi-session Agent Service before 0.2. They are gone: each exits
non-zero with nothing on stdout and a stderr line naming `oxap serve --config`,
and a service document passed to `serve --config` still serves. Use the
isolation in `SKILL.md`; build on a build host when the laptop has no Zig.

```sh
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/retired-hub-forms.py zig/zig-out/bin/oxap
echo "exit=$?"
```

Require `exit=0`, `0 failure(s)` and a `PASS` line per form. Against a build
from before the removal every retired form reads `FAIL`, because it still
starts a hub.
