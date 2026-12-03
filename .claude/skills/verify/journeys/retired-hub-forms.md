# Retired hub launch forms

`oxap hub` and a bare or flag-only `oxap serve` (`--stdio`, `--addr`,
`--session-history`, `--park-after`, a registry `--config` beside a hub flag)
started the multi-session Agent Service before 0.2, and the superseded flags
`--oap` and `--oap-provider` served one raw profile. They are gone: each exits
non-zero with nothing on stdout and a stderr line naming `oxap serve --config`,
`-p` exits the same way naming `oxap run`, and a service document passed to
`serve --config` still serves. Positional `serve agent`, `serve provider` and
combined roles exit 2 and point to `oxap serve --config`. Use the
isolation in `SKILL.md`; build on a build host when the laptop has no Zig.

```sh
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/retired-hub-forms.py zig/zig-out/bin/oxap
echo "exit=$?"
```

Require `exit=0`, `0 failure(s)` and a `PASS` line per form. Against a build
from before a removal each form it removed reads `FAIL`, because it still
starts.
