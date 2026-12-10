# oxap-adapter-pi

The Rust port of `go/adapter/pi`: an OXAP adapter over Pi's RPC mode on stdio,
pinned by `harnesses/pi.json` and judged by the corpus in
`fixtures/adapters/pi-v1.6.0`.

So far it holds the native commands, responses, session state, events and
extension UI requests and responses.
`decode_strict` follows Go's `DecodeStrict`: a repeated key is refused, an
unknown member is refused, a null member reads as its zero value, and an
unpaired surrogate escape reads as U+FFFD. Two of Go's `encoding/json` rules
differ:

- Go falls back to a case-insensitive key match, so `{"sessionid":"s"}` sets
  `SessionID`; these types match keys exactly. The pinned corpus spells every
  key in its exact case, so nothing observes the difference.
- Go's `json.Marshal` escapes `<`, `>`, `&`, U+2028 and U+2029, and serializing
  a command here does not. The rpc client, which lands separately, writes every
  frame through `oxap_adapter::gojson::go_marshal`.

`rpc_client::RpcClient` is Go's `rpc.Client`: one reader routes responses,
events and extension requests in wire order, and a response waits behind a
barrier until every earlier inbound message is drained. A close leaves
pending calls to the reader while it routes a frame. A frame stuck in a write
that no closer can unblock does not hold its caller. `Client::read_done` is Go's `ReadDone`:
it fires when the reader exits, which can be after `done`, so a launcher waits
on it before it reaps the process. A client with no reader of its own, such as a
scripted test client, defaults it to `done`. The `Client` trait's
`call` takes no context, so Go's per-call cancellation and the tests that
cancel a call have no Rust twin. A call ends with its response or with the
client's close.

`process::Process` is Go's launcher: it runs `<executable> --mode rpc`, takes
the session state from the first `get_state` response, refuses a state that
fails validation and any observation that arrives before it, and reaps the
child only after its reader exits. The state decodes leniently, as Go's
client does: a member the pin does not name is ignored, a key matches its member
case-insensitively, and a repeated key keeps its last value. It closes by releasing stdin, then kills the
child at the shutdown timeout. A start given a deadline aborts and reaps the
child when no state arrives by then, as Go's does when the caller's context
ends.

`adapter::Adapter` advertises fresh session open, state and idle prompt
submission, starts Pi with
`--no-extensions`, checks its idle state over RPC, and closes the child when
the session ends. A fresh open requires a participant and an executable.
Reopen and settings are unavailable. Go's
`Config.Factory` and `ProcessFactory` test seams have no Rust twin yet.

`reopen::read_binding` is Go's `readBinding`: the binding's two members match
case-insensitively and nothing else may appear; the bound file must be a
regular file whose first line, at most 64 KiB with or without a terminator, is
the `session` header carrying the bound id. Header members match
case-insensitively, the last of a key wins, and unknown members are ignored.
Each invalid UTF-8 byte in the header reads as U+FFFD, as in Go. Every refusal
is an unsatisfiable `session.open.reopen`.

The run lifecycle reducer passes observations through after `agent_start`,
keeps a non-retrying `agent_end` as the settlement candidate, and releases it
at `agent_settled`. It can be driven directly with the decoded RPC events.
The run event projector gives those observations sequenced OXAP start,
completion and failure envelopes. It maps final text and reasoning. The
session admits one automatic prompt at a time and waits for both the native
response and start before admitting it. It streams native text and reasoning
deltas under the final message ID. Tool actions use one public call ID and
reply links per native execution, including final tool content. Open tool
actions settle before the run.
