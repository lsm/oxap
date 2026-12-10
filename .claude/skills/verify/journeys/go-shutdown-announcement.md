## Go shutdown announcement journey

After changing how the Go hub or `goxap serve agent` announces a shutdown
(Decision 0050 rule 3), build `goxap` with `go build -o <dir>/goxap ./go/cmd/goxap`,
then run:

```sh
python3 .claude/skills/verify/scripts/go-shutdown-announcement.py --goxap <dir>/goxap --output-dir /tmp/oxap-go-shutdown-<unique-name>
```

First one `goxap hub --stdio` process opens two memory sessions, `busy` and
`watch`, and subscribes to both. `busy` holds a run waiting on a permission and
one queued prompt. The script then sends graceful twice and force once. Each
subscription must receive exactly two `endpoint.shutdown.started` envelopes, in
order: `graceful` with the queued run under `lost`, then `force`. Both envelope
IDs must start with `oxap-shutdown-`. Neither may carry a `sequence`,
`session_id` or `run_id`, and the hub must exit 0.

Then one `goxap serve agent --backend memory` process gets the same three
requests with a run active. Its output must carry the same two announcements,
once each, and it must exit 0.

Last, one `goxap hub --addr 127.0.0.1:0` process repeats the hub journey over
HTTP: both sessions' `GET /sessions/{id}/events` streams must carry the same two
announcements as SSE frames with no `id` or `event` line, and the hub must exit 0.

Prints `PASS`, and writes what each process sent to `hub-lines.json`,
`agent-lines.json` and `http-frames.json`. A `goxap` built before the
announcement fails the first assertion, because the subscriptions hear nothing;
one built before the HTTP announcement fails the last, because the event
streams hear nothing.
