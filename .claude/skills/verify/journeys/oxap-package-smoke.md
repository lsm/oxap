# Journey: the packaged oxap passes the 0.2 journeys

The release archive is what users run, so the 0.2 cutover is checked on the
`oxap` unpacked from it rather than on a build's install. Run on Linux, where
`oxap-state-env.py` never reaches a real Keychain:

```sh
zig build --build-file zig/build.zig install --prefix /tmp/oxap-package-<unique-name> -Doptimize=ReleaseSafe
tar -C /tmp/oxap-package-<unique-name>/bin -czf /tmp/oxap-package-<unique-name>.tar.gz oxap
python3 .claude/skills/verify/scripts/oxap-package-smoke.py /tmp/oxap-package-<unique-name>.tar.gz
echo "exit=$?"
```

The script requires the archive to hold `oxap` alone, unpacks it into a fresh
directory and runs four journeys against that copy: `service-config.py` (two
adapters in one Agent Service), `serve-config.py` (raw Agent and Provider
requests interleaved on one stdio), `retired-hub-forms.py` (old commands
refused) and `oxap-state-env.py` (only `OXAP_*` settings, and the old-state
diagnosis before any write). Each journey isolates its own `HOME` and passes
no provider key. Require a `PASS` line per check, `0 failure(s)` and `exit=0`.

CI packs the `hub-parity` build this way in `ci-zig.yml`. A release run's
`bundle-smoke` job runs the script on the bundle's Linux archive itself.
