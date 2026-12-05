# oxap-adapter-deepseek

The Rust port of `go/adapter/deepseek`: an OXAP adapter over the DeepSeek
harness SDK runtime's JSON-RPC on stdio, pinned by
`harnesses/deepseek-harness.json` and judged by the corpus in
`fixtures/adapters/deepseek-harness-dsh-v0.2.2-rc.5`.

So far it holds the native handshake, prompt, notification and event payload
types, including Go's `MessageSource` rules for closed source kinds and its
assistant stream records with the chunk shapes they carry, Go's
`Event.Validate` for every pinned event type, `DecodeNotification` and the
handshake and prompt validators, and Go's
`DecodeStrict`: a repeated key is refused, an unknown member is refused, a
null reads as the zero value, a null array element reads as its zero value,
each invalid UTF-8 byte and each unpaired surrogate escape reads as U+FFFD,
and a non-object refused as a struct names the Go type. The handshake and
prompt results decode leniently, as Go's client does. Three of Go's
`encoding/json` rules differ:

- Go falls back to a case-insensitive key match, so `{"sessionid":"s"}` sets
  `SessionID`; these types match keys exactly. The pinned corpus spells every
  key in its exact case, so nothing observes the difference.
- Go's `json.Marshal` escapes `<`, `>`, `&`, U+2028 and U+2029, and serializing
  a type here does not; the rpc layer writes every frame through
  `oxap_adapter::gojson::go_marshal`.
- A malformed document or a mistyped member is refused with the duplicate-key
  walker's `invalid JSON` or with serde_json's wording rather than Go's. A
  trailing value carries Go's `trailing JSON value`.

`process::Process` is Go's launcher: it validates the `initialize` params,
speaks the shared JSON-RPC client in its strict `deepseek` dialect with every
notification checked by `decode_notification`, and takes the server info from
the first `initialize` response, refusing any observation before it. A `null`
result decodes as an empty one, as Go's does. It closes by asking for
`shutdown`, releasing stdin only once the server acknowledges it, and kills the
child at the shutdown timeout.

`adapter::Adapter` holds what Go's `adapter.go` decides before a session
exists. `Adapter::new` refuses a missing executable, a relative working
directory and initialize params Go's validator refuses, and builds the
`initialize` params from the working directory, provider, model and token
cap. `describe` returns Go's descriptor for the catalog revision: the same
features, levels, reasons and modes, a 256-entry session journal by default,
no interactive gates and no cancellation. `launch` turns an open request into
the process configuration that session would start: the reasoning level
becomes `reasoningEffort` when the DeepSeek route takes it, and a compaction
policy becomes the `--patch` layer `compaction_patch` writes. Go also accepts a
caller-supplied client factory, which refuses either setting; the Rust adapter
always starts its own process, so it has no such branch.

`Adapter::open` is Go's `Open`. It refuses a reopen naming no native session,
attached tool sources and tools, and unadvertised settings before starting
anything, then starts the
runtime through `launch`, writing a compaction patch to an owner-only temporary
file under a fresh name that is removed once the runtime has started or failed
to. A runtime that does not finish the handshake within `start_timeout` (30
seconds by default) is killed and the open fails, and a timeout too long for
the clock to represent fails the open before anything starts. The `session::Session` it returns is
idle under the request's session id, or one minted from `runtime::Runtime`. A
fresh open runs under a native session id of its own, 32 random hex characters
(`Config::native_session_id` overrides the minting); a reopen sends
`session/resume` with the bound native id right after `initialize`, reports the
session recovered, and is refused as unsatisfiable when the harness cannot
resume it. It refuses resolve and cancel, resumes
only a run its journal has ended, reporting a `ReplayGap` for a cursor older
than the journal holds, and closes by shutting the runtime down once.
A session dropped without a close shuts its runtime down the same way, even
while a run is active and close itself would be refused.
From open onward a reader thread takes the runtime's inbound messages, as Go's
`dispatch` does. It acknowledges barriers and ignores a `session.status` for
this session while it is usable; a reverse request, which it leaves unanswered
as Go does, any other notification while no run is reserved, and the runtime
exiting before close all leave the session unusable, so `state` reports it
closed.

`Session::submit` is Go's `Submit` up to `run.started`. It refuses
another session's id, a closed or unusable session and a busy one, reserves the
run's stream, and sends `session/prompt`. A notification that arrives while the
prompt is pending belongs to that run rather than retiring the session, unless
it names another session or a foreign or recursive subagent, which fails the
submit as Go's pre-start abort does. A
refused prompt fails the submit, a response without a `messageId` also retires
the session, and a reverse request or the runtime exiting fails it as Go's
pre-start abort does. Close is refused with `RunActive` while a run is
pending, as Go's is. Like Go's prompt lock, a second submit waits until the
first prompt's receipt has been handled, and a prompt's failure only ever ends
its own run. Every notification for the pending run is buffered, and a native
event whose `seq` does not rise fails it. Once the receipt is in, each event
reruns `admission::Candidate::evaluate` over the buffer: a refusal fails the
submit, and an admission mints the run id, marks the session running, and
journals `run.started` at sequence 1 with the pinned capability revision
before submit returns. After that, the same foreign-session, sequence and
subagent checks, a reverse request, or the runtime exiting end the started run
with `run.failed` and Go's error code (`deepseek_session_mismatch`,
`deepseek_invalid_sequence`, `deepseek_external_activity`, or
`deepseek_process_exit` settled as `inferred`), which leaves the session idle
again.

A started run's own events then run through Go's `applyOwnedEvent` grammar:
a step must open after the current one and close as itself, assistant events
must fall in the open step of the open turn, and a second turn or turn end
breaks it, each failing the run with `deepseek_invalid_grammar`. An assistant
message streams its text and reasoning as `content.delta` under the run's
minted message id. Once the turn has ended and the runtime reports this
session idle, the run settles as Go's `trySettle` does: a turn that ended
other than `completed` fails with `deepseek_<kind>`, a completed one without
an assistant message fails, and otherwise `run.completed` carries the final
message and usage. Events the admission buffered are replayed through the same
grammar once the run starts, skipping the proof's own turn start, user
message and earlier steps, and a buffered idle status counts only when it
arrived after the turn ended, so a turn that ended before the receipt was
handled still settles. A tool call in the open step becomes
`action.call.requested` with its arguments and `action.call.started` in reply
to it, and its result `action.call.completed` with the result content, or
`action.call.failed` with the tool error's code and reason, in reply to the
start; the final message cites the call by its minted id. A second call with
the same native id or a result for no open call fails the run with
`deepseek_tool_lifecycle`, and a run that settles or fails with a call still
open fails that call as `incomplete_tool` first, as Go's `settleOpenTools`
does. Subagents are tracked for the whole session, as Go's `children` are: a
started run will not settle while one of its children is still running, a
child that finished with an error or on max tokens fails it with
`deepseek_child_failed`, and a second start for a child id or a finish for no
running child fails it with `deepseek_child_lifecycle`, including children
the admission buffered.

`Session` implements the `oxap_adapter::Session` contract, where cancelling
means dropping the future. Dropping a `submit` while its `session/prompt` still
awaits the receipt closes the JSON-RPC connection: the run is aborted before
admission, with no `run.started` or `run.failed`, and the session is closed. A
result already returned wins over the drop, as in Go. Once the receipt is in,
dropping the wait for admission leaves the run with the session, which still
admits and settles it. `Adapter` implements `oxap_adapter::Adapter`: dropping
an `open` before the runtime answers `initialize` kills and reaps the runtime,
as Go's `Open` stops when its context is cancelled.

`admission::Candidate::evaluate` is Go's `evaluateAdmission`: given the
runtime's receipt for a submitted prompt and every native event buffered since
the submit, it decides whether the runtime has proved that a turn is that
prompt. It admits once the receipt was spliced into the inbox exactly once as a
direct user message and entered a step of an open turn as one, keeping that
turn's events for replay, all of them when the turn has already ended. A second
splice refuses the run, and so does a turn ending before both proofs are in;
anything else waits. Go's `observeCandidate` has
no counterpart: the rescan overwrites everything of it that is ever read, as the
ledger traces field by field.

`prompt::native_prompt` is Go's `nativePrompt`: it turns an OXAP submit into the
native text blocks `session/prompt` carries. It refuses any unadvertised
control, including a `queue`, `steer` or `btw` delivery, then refuses as an
invalid submission an unscoped or empty request, an unknown delivery, a
message that is not from the user, and any content that is neither a string
nor a list of text parts. A null content is an empty string, as Go decodes it,
and a missing one is refused, as in Go.
A message without an id gets one minted from the session's id source.

`content` holds the session's pure content mapping. `stream_parts` expands
assistant stream records into OXAP deltas: text and reasoning chunk lists, and a
`chunk` record whose strictly decoded delta is text or reasoning, a null
member decoding as its zero value as in Go; every other
record carries no delta. `final_content` turns a completed turn's blocks into
the final response, a lone text block as a string and anything else as parts,
resolving each tool-call block through the run's tools and refusing other
block kinds with Go's wording. It also refuses non-empty tool-call arguments
that are not JSON, and omits empty ones, as Go does. Native decoding already
refuses both in both trees, so the refusal matters only when the mapping is
called on its own: there Go's `blocksContent` yields `null` content instead,
which the ledger records.

`tests/corpus.rs` replays the pinned corpus: each case's recorded native frames
are played by a fixture runtime over a real process, and the trace must equal
the case's `expected-oxap.json` byte for byte, ids and timestamps included. Go
records an empty trace as `null`, and its in-process transport reports a
case's own exit reason where a real process reports `EOF`; the replay accepts
both. The two lifecycle cases also compare the bytes the adapter writes to the runtime,
and each framing violation must close the session.
