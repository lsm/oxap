# Journey: OXAP state directories and environment names

Decision 0070 ends the 0.1 compatibility window. State lives only in `~/.oxap`
and a workspace's `.oxap/`, and only `OXAP_<name>` variables are read. When a
home or workspace holds only the old `.oapx` directory, a command that
initializes runtime state exits nonzero,
names the old and the expected path, and asks for a manual migration before it
creates or writes anything. When both exist, `.oxap` is used and `.oapx` is
left alone. The Keychain service stays `ai.hyperneo.oap`.

Run on the designated test host, from the repository root, after
`zig build --build-file zig/build.zig -Doptimize=ReleaseSafe`:

```sh
python3 .claude/skills/verify/scripts/oxap-state-env.py zig/zig-out/bin/oxap; echo "exit=$?"
python3 .claude/skills/verify/scripts/shell-job-wake.py zig/zig-out/bin/oxap; echo "exit=$?"
```

The first script runs one turn through `oxap serve --config` against a local
scripted model, with `HOME` and the keychain service pointed at throwaway
values and no provider key. Each line names the case, how the run settled,
which state directory's provider config the request came through, what the
home holds afterwards, and which payload dump was written:

- `new home`: config only under `.oxap`; the request goes through it and no
  `.oapx` appears.
- `old home` and `old workspace`: only `.oapx` exists in the home or the
  working directory; the process exits nonzero naming both paths, creates no
  `.oxap`, writes no session history and leaves `.oapx` untouched.
- `stateless command over old state`: home and workspace hold only `.oapx`,
  and `oxap validate` still checks a trace and exits 0, because a command that
  initializes no runtime state is not refused.
- `both`: `.oxap` and `.oapx` point at different models; only the `.oxap` one
  is asked.
- `both env names`: `OXAP_DEBUG_PROVIDER_PAYLOAD` and
  `OAPX_DEBUG_PROVIDER_PAYLOAD` name different files; only the OXAP one is
  written.
- `old env name`: only `OAPX_DEBUG_PROVIDER_PAYLOAD` is set, and nothing is
  written.
- `empty new env name`: `OXAP_DEBUG_PROVIDER_PAYLOAD` is empty and the `OAPX_`
  one is set; nothing is written.
- `empty new token`: an empty `OXAP_PROVIDER_SERVICE_TOKEN` is refused as
  invalid, whatever `OAPX_PROVIDER_SERVICE_TOKEN` holds.
- `disagreeing metadata`: the open carries `oxap` and `oapx` settings that
  differ, and the hub's open fails with `InvalidSubmission` before any model
  request.

It ends with `ok` and exits 0. The second script runs from a home
in a fresh workspace, so a background job's `output_path` must be under the
workspace's `.oxap/jobs/`; it fails if the job log lands anywhere else.

CI runs the first script against the built binary.
