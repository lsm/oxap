# Rust Shell tool, foreground

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test shell --test shell_spill --test tool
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
command sees one `drwx------` `oxap-cwd-*` directory there, and nothing is left
after the run.

`tests/shell_spill.rs` ports Zig's spill of a large answer. It changes the
process directory, so it is the only test in its binary. An answer of exactly
20 KiB stays inline and writes nothing; one byte more is written to
`.oxap/tool-artifacts/Shell_<call id>.txt` (other characters in the id become
`_`) beneath the process directory. The call then answers with a line-aligned
head and tail around one marker giving the omitted and total byte and line
counts and the file's absolute path, and the file holds the full answer.

The registered Shell consumer exercises the public Rust result. Its inline
reply has Shell details and no artifact. The large reply adds compression
counts and one reference with a relative URI.
The journey reads that URI and compares every saved byte with the original.
The inline command also checks the marker directory exists during execution
and is removed afterwards. Expect two exits of 0 and 40,017 recovered bytes.

Shell spills by size. The agent's compact-output setting applies to tools
that declare the option, so it leaves Shell arguments as supplied.

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-tools --example shell_result
python3 .claude/skills/verify/scripts/rust-shell-result.py rust/target/debug/examples/shell_result
```

The tests start only short-lived `sh`, `sleep`, `head`, `tr`, `printf`, `seq` and `ls`
processes. Run the shared baseline in `SKILL.md` as well.
