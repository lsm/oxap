# oxap-adapter-opencode

The Open Agent Protocol adapter over the OpenCode server, ported from
`go/adapter/opencode` and judged against `fixtures/adapters/opencode-*`.

`sse` is the event-stream frame decoder the transport reads with: CRLF or LF
line endings, a bare CR refused, one `event` and one `id` per frame, a frame
without data refused, and a byte limit per frame. Unlike Go's decoder it
refuses a frame that is not UTF-8 instead of passing the bytes on, since the
JSON decode that follows would refuse it anyway.

`native` holds the HTTP API's types with Go's member sets: every response
type refuses an unknown member, as Go's `DisallowUnknownFields` does at every
depth. Two of Go's rules belong to the client that reads and writes these
types, and land with it: a response with a repeated key is refused through
`oxap_adapter::gojson::reject_duplicate_keys`, and a request body is written
through `oxap_adapter::gojson::go_marshal`, so `<`, `>` and `&` are escaped as
Go writes them.

`native::decode_event` reads one event-stream frame as Go's `DecodeEvent`
does. It refuses a repeated key, reads an unpaired surrogate escape as U+FFFD,
and admits a session event only with its session id, a pinned type and the
durable position that type declares, or without one if the type is ephemeral.

`client` is the HTTP client over the server's `/api` routes, written on
`std::net` with no TLS, so it accepts only an `http` endpoint where Go's also
takes `https`. It sends one request per connection, reads a `Content-Length`,
chunked or close-delimited answer up to the frame limit, and refuses an
oversized, unknown-member or repeated-key answer as Go's client does.

The HTTP client also opens the global `/api/event` stream. It returns one
SSE frame at a time as bytes arrive, including on chunked responses. The
caller supplies the socket read timeout and owns the stream.

A session-scoped subscription waits for `server.connected`, keeps only
events belonging to that session, and refuses a durable sequence that
repeats or goes backwards. Frames received for the session before readiness
are delivered in order after readiness. The caller can use a close handle
from another thread to interrupt a blocked subscription read.

The public adapter creates a native session, waits for the scoped event stream
and projects the recorded model into idle session state. A reader drains
the event stream while the session is idle. Closing stops the reader,
releases the subscription and leaves the native session on the server.

The adapter bounds socket connect, write and response reads by the request
deadline. Hostname resolution uses the operating system resolver.
