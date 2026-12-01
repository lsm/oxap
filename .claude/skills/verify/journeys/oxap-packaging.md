# Journey: the oxap binary stands alone

Decision 0070 ends the `oapx` alias window from Decision 0067. A build installs
only `oxap`, the release archive carries only `oxap`, and no invocation name
prints a deprecation note. Run from the repository root:

```sh
zig build --build-file zig/build.zig install --prefix /tmp/oxap-packaging-<unique-name> -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/oxap-packaging.py /tmp/oxap-packaging-<unique-name>
```

The script lists the installed `bin/` and fails if `oapx` is there, packs
`oxap` into a tar.gz the way `release-binaries.yml` does, requires the archive
to hold exactly `oxap`, unpacks it into a fresh directory and runs the unpacked
copy: `--version` prints `oxap-<version>-<os>-<arch>`, a valid trace validates
with exit 0 and a schema-invalid one exits 1 naming `schema_invalid`. It then
copies the binary to the name `oapx` and requires `--version` and `--help` to
match `oxap` on stdout and exit code with no deprecation note on stderr. Each
run uses its own empty `HOME`. It prints `PASS` last; anything else, including
a traceback, is a failure.

CI runs it in the `hub-parity` job of `ci-zig.yml`. A release run's
`bundle-smoke` job checks the same archive shape on the published Linux
artifact.
