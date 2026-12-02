# Rust tool process runner

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test process
```

`tests/process.rs` ports the cases of `zig/src/tools/process_runner.zig` that
do not hand a command over at a budget, through `oxap_tools::process::run`
with real `/bin/sh` commands. A command that times out, exits early, or has a
child that ignores `SIGTERM` leaves no child of its group alive; each test
reads the child's pid from a file in a temporary directory and waits for it to
die. A leader that exits while a background `sleep` holds the pipe returns
within the poll, not when the writer ends. Output beyond one pipe buffer is
captured on both streams, more than 16 MiB is refused, and a signal death is
reported as such. The login-variable test re-runs its own test binary with
`HOME` and `LOGNAME` removed and `USER` empty, and the command still sees all
three. The token test re-runs it with `OXAP_PROVIDER_SERVICE_TOKEN` and another
`*_PROVIDER_SERVICE_TOKEN` set, and the command sees both unset.

The tests start only short-lived `sh`, `sleep` and `head` processes and kill
what they start. Run the shared baseline in `SKILL.md` as well.
