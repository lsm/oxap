# Journey: oxap run reaches its endpoint through serve --config

`oxap run` writes a server file for one raw-stdio `agent` into a private
directory under `TMPDIR`, spawns `oxap serve --config` on it, and removes it
when the run ends. The built-in loop is a type `oapx` entry carrying `--model`
(or `OXAP_OAP_MODEL`). A bare `--backend` gets the entry `serve agent` gave it;
with `--config`, the registry's entry of that name and its `tool_sources` are
copied into the `agent` section.

Run on the designated test host, from the repository root, after
`zig build --build-file zig/build.zig -Doptimize=ReleaseSafe`:

```sh
python3 .claude/skills/verify/scripts/oxap-run-config.py zig/zig-out/bin/oxap; echo "exit=$?"
```

It uses a throwaway `HOME`, `TMPDIR` and keychain service and no provider key.
Each line names the case, the exit code, stdout, the tail of stderr, and what
`TMPDIR` holds afterwards, which must be empty:

- `memory backend` and `registry entry`: the memory script streams its text
  and stops on a question, so both exit 1 with the same stdout and stderr.
  The registry also lists a `copilot` entry, a type only the Go tree has;
  only the named entry is copied, so it does not stop the run.
- `missing entry`: exit 1, naming the adapter the registry lacks.
- `broken registry` and `registry member typo`: exit 1, `is not a registry`,
  for a file that is not one object and for one with a member other than
  `adapters` and `tool_sources`.
- `malformed model` and `malformed OXAP_OAP_MODEL`: exit 1 at startup,
  `model takes a model ref`.
- `remote provider security`: exit 1 with `InvalidProviderServiceSecurity`,
  so the configured endpoint still reads the remote-provider settings.
- `remote provider ignored by a harness`: the same settings beside
  `--backend memory` change nothing, because only the built-in loop reads
  them, as under `serve agent`.
- `interrupted run`: a registry entry whose harness never answers keeps the
  run going. While it runs, `TMPDIR` is empty once the endpoint has started,
  and it stays empty after SIGINT to the process group, as Ctrl-C sends it.
  Before the fix the file was still there in both checks.
- `interrupted startup`: the built-in loop points at a remote provider that
  accepts and never answers, so the endpoint is held before its first frame
  with the server file present. SIGINT to the group ends `oxap run` by SIGINT
  and leaves `TMPDIR` empty.
- `serve --config token without URL`: `oxap serve --config` with one raw agent
  and only `OXAP_PROVIDER_SERVICE_TOKEN` set exits 1 with
  `ProviderServiceUrlRequired`. This one runs `serve` directly, because a
  child never inherits the token.

It ends with `ok` and exits 0. CI runs it against the built binary.
