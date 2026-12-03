# Rust Shell tool, a run's cancel

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test run_cancel --test moved
```

`tests/run_cancel.rs` ports the run-cancel cases of `zig/src/tools/shell.zig`
through `oxap_tools::tool::execute_in`, with a 50 ms foreground budget so a
real `sleep 30` moves into a job. After `begin_run`, `end_moved` settles the
moved job as cancelled by the host and leaves no notice, also when the command
moves after the cancel. A `run_in_background` job, a job an earlier run moved,
and a command of the run after the cancelled one are all still running 100 ms
after `end_moved`.

Each test starts only `sleep` processes, and dropping `Jobs` ends them. Run the
shared baseline in `SKILL.md` as well.
