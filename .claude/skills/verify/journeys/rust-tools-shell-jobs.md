# Rust Shell tool, background jobs

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test jobs --test shell --test tool
```

`tests/jobs.rs` ports the background-job cases of `zig/src/tools/shell.zig`
through `oxap_tools::tool::execute_in` with a session's `Jobs`, running real
`/bin/sh` commands in a temporary workspace. A `run_in_background` Shell call
answers Zig's `started background job ...` text at once, and the job's output
reaches `.oxap/jobs/<id>.log` while it runs. `ShellJob` answers Zig's report as
JSON: `running` with a growing byte count, `exited` with code 3 and 5 bytes for
`echo done; exit 3`, `killed` after `kill: true`, and `UnknownJob` for a path no
job wrote. A job started with `timeout_ms: 300` ends at that limit and reports
`killed` with `reason: "time_limit"`; with `Jobs::with_limit` at 300 ms, a
larger `timeout_ms` and no `timeout_ms` both end there too, and a job the model
killed before its limit keeps no reason. A job's file stops growing once the job is killed or `Jobs` is
dropped, and a process the command left running stops writing its own side
file once the command exits. A foreground Shell call through `execute_in`
still answers in the foreground and creates no `.oxap`.

Run the session tool consumer on a clean workspace to check the structured
answers while it starts, inspects and kills a real job:

```sh
probe=$(mktemp -d)
(
  trap 'rm -rf "$probe"' EXIT
  mkdir "$probe/workspace"
  env -i HOME="$HOME" PATH="$PATH" TMPDIR="$probe" NODE_ENV=test \
    cargo run --locked --manifest-path rust/Cargo.toml -p oxap-tools \
    --example background_shell_result -- "$(cd "$probe/workspace" && pwd -P)"
  code=$?
  printf 'background_shell_result exit=%s\n' "$code"
  exit "$code"
)
```

The consumer prints three Shell detail fields and two ShellJob reports whose
details match their text. It checks that the running report confirms a
`wake_on` rule was set and that the second report shows the job was killed.

Each test starts only short-lived `sh` and `sleep` processes and ends them
before it returns. Run the shared baseline in `SKILL.md` as well.
