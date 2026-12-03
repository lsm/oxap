# Stdio shutdown announcement frame limit

Use the shared verification setup and run these focused wire regressions on
the verification host:

```sh
go test ./go/serve/servestdio -run '^TestShutdownAnnouncementDropsTheLostListToFit$' -count=1 -v
cargo test --manifest-path rust/Cargo.toml -p oxap-serve --test stdio_shutdown a_shutdown_announcement_drops_the_held_list_to_fit -- --exact --nocapture
```

Each feeds newline JSON to the stdio hub with a 256-byte frame limit and a
queued run whose session id pushes the graceful announcement over that limit.
Go exercises a lost run and Rust a held run. The short-id subscriber must
receive the mode-only graceful announcement and the subsequent force
announcement. Each payload line read by the regression must fit within 256
bytes, excluding the terminating newline. Before the fix, Go sends
`oxap-stream-failed` and Rust sends `oxap-frame-limit` in place of the
graceful announcement.

Run the Go shutdown announcement journey as well to verify that a list which
fits still reaches subscribers in the CLI's normal configuration.
