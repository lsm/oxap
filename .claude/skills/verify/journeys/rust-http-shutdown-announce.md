## Rust hub HTTP shutdown announcement journey

After changing what a Rust hub's HTTP event stream writes during a shutdown
(Decision 0050 rule 3), build `oap-rust-hub` with `cargo build -p oxap-serve
--bin oap-rust-hub` in `rust/`, then run:

```sh
python3 .claude/skills/verify/scripts/rust-http-shutdown-announce.py --hub rust/target/debug/oap-rust-hub --output-dir /tmp/oap-rust-http-shutdown-<unique-name>
```

One `oap-rust-hub serve --addr` process holds a memory run waiting on a
permission and one queued prompt, with `GET /sessions/{id}/events` open. A
graceful `POST /shutdown` must answer `draining` with the queued run under
`lost`. The stream must carry exactly one `endpoint.shutdown.started` frame
with no SSE `id` or `event` line, mode `graceful`, the same `lost`, and no
`session_id`, `run_id` or `sequence`, before the running run's terminal. The
running run's frames must stay contiguous from sequence 1, each with id
`<run_id>:<sequence>`. Once that run is cancelled the hub must exit 0. The raw
stream is kept in `sse.txt`. Prints `PASS`.
