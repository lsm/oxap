## Go shutdown announcement journey

After changing how the Go hub or `goap serve agent` announces a shutdown
(Decision 0050 rule 3), build `goap` with `go build -o <dir>/goap ./go/cmd/goap`,
then run:

```sh
python3 .claude/skills/verify/scripts/go-shutdown-announcement.py --goap <dir>/goap --output-dir /tmp/oap-go-shutdown-<unique-name>
```

First one `goap hub --stdio` process opens two memory sessions, `busy` and
`watch`, and subscribes to both. `busy` holds a run waiting on a permission and
one queued prompt. The script then sends graceful twice and force once. Each
subscription must receive exactly two `endpoint.shutdown.started` envelopes, in
order: `graceful` with the queued run under `lost`, then `force`. Neither may
carry a `sequence`, `session_id` or `run_id`, and the hub must exit 0.

Then one `goap serve agent --backend memory` process gets the same three
requests with a run active. Its output must carry the same two announcements,
once each, and it must exit 0.

Prints `PASS`, and writes every line each process sent to `hub-lines.json` and
`agent-lines.json`. A `goap` built before the announcement fails the first
assertion, because the subscriptions hear nothing.
