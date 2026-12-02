# Rust Shell tool, foreground

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test shell --test tool
```

`tests/shell.rs` ports the foreground cases of `zig/src/tools/shell.zig`
through `oxap_tools::shell::run` and through a `Shell` call to
`oxap_tools::tool::execute`, with real `/bin/sh` commands in a temporary
workspace. A call answers `stdout:\n...\nstderr:\n...`; a timeout or more than
16 MiB of output answers `shell command failed: NAME` as text, not as an error.
A relative or missing workspace root and a `run_in_background` call are
errors, and the background command never runs. The reported directory is the
shell's logical `pwd` after the command (`cd alias` stays `alias`), and the
start directory, unobserved, when the command exits early or is killed. The
command sees no positional parameters, an `EXIT` trap's output reaches the
answer, and `IFS` left set does not change the exit status. The marker test
re-runs its own binary with `TMPDIR` pointing at a fresh directory: the
command sees one `drwx------` `oap-cwd-*` directory there, and nothing is left
after the run.

The tests start only short-lived `sh`, `sleep`, `head`, `tr` and `ls`
processes. Run the shared baseline in `SKILL.md` as well.
