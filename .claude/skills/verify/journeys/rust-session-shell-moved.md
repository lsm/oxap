# Rust session, a foreground Shell call that moves into a job

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-adapter-oxap --test session -- jobs:: shell::
```

These drive a native Rust `oxap` session through scripted model turns and real
`/bin/sh` commands, with the session's own 5 second foreground budget, so the
two moving cases each take about 5 seconds. A foreground
`sleep 30 & ...; wait` answers Zig's `The command is still running in the
background as job ...` text, the run completes, the command is still running,
and closing the session ends it. With the run held on a later model turn,
cancelling it settles `run.cancelled` and ends the moved command. A Shell call
whose output passes 20 KiB is answered with the artifact summary, and the store
given to `Adapter::with_artifact_store` holds one artifact of the whole output.
A permission-gated `Shell` call runs `true` for real, since the host's executor
no longer sees `Shell`.

Each test removes its temporary workspace and ends what it started. Run the
shared baseline in `SKILL.md` as well.
