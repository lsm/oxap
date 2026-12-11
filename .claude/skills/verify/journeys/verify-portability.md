# Verify scripts follow cargo and the workspace lock

For a change to the verify scripts, check that no script assumes `rust/target`,
that a consumer crate builds under cargo's own target directory with the
workspace's locked dependency versions, and that the runner refuses an old
Python before its first check:

```sh
python3 .claude/skills/verify/scripts/verify-portability.py --output-dir "$EVIDENCE/verify-portability"
python3 .claude/skills/verify/scripts/check-invocations.py
```

Expect `PASS: consumer built under cargo's target directory with the workspace's
jsonschema <version>` and a final `PASS: no Python 3.11 or newer on PATH stops
the runner before its first check`. Running the first with a `CARGO_TARGET_DIR`
outside `rust/` shows the directory is followed rather than assumed.
