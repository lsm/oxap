# oxap-adapter-oxap

The OXAP adapter over the native Rust agent loop in `oxap-agent`, the Rust
counterpart of `zig/src/adapter/oxap`. `oxap-rust-hub serve --config F` serves
it for a service document's type `oxap` entry; see
[Service configuration](../../../drafts/cli.md#service-configuration-for-02).

`Adapter::new` takes the loop's `Config` and a function that runs a tool call.
That function also gets the run's `Cancel`, so a long call can stop early.
`Config::tools` names the tools the model sees. Each session holds its own
conversation, which carries over from run to run, including the work of a run
that failed.

A session runs one submit at a time and queues up to eight more, which run in
the order they came; past that a submit is refused with `RunActive`, and so is a
close while any run is live. Dropping the session stops an active run, which
then ends with `run.failed`, as does each run still queued. A loop that panics
also fails its run; a tool that panics is a failed call and the run goes on.
Only the text of user messages reaches the model.

`cancel` ends one run and leaves the session open. A queued run ends at once
with `run.cancelled`. A running one reports `cancelling`, closes its open tool
call, signals the tool, cancels its open permission request, and ends with
`run.cancelled` once the loop stops; a tool that ignores the signal holds that
back, and its result is dropped. A running `Shell` command ends with
everything it started, and so does one the run moved into a job. The next run
still sees the conversation so far.

`resume` repeats a run's events after a cursor and follows the run if it is
still live. A session keeps its last 65536 events; a cursor older than those is
refused with `ReplayGap`.

The model is told its default workspace root: the `workspace_root` in the
`oxap` metadata of the open, or else the one given to
`Adapter::with_workspace_root`. It follows any `Config::system_prompt`. As in
Zig, a `cd` in a `Shell` call moves the session into a directory inside that
root, judged by real paths so a link out of the root moves nothing: the call's result ends with a `cwd:` line, and a later call naming the
default root as its `workspace_root` and no absolute path starts there instead.
The prompt says so.

Each session checks its tool calls against a permission policy of its own, for
its own workspace root. In `bypass` mode, the default, every call runs. In `ask`
mode the policy allows, refuses or asks. The mode is the `permission_mode` in
the `oxap` metadata of the open, or else the one given to
`Adapter::with_permission_mode`. `Adapter::with_permission_store` names a file
of remembered decisions, read at each open. A `Config::gate` still has to agree
in either mode, and is asked first. The policy needs Unix, and so does this
crate.

When the policy asks, the run reports `action.permission.requested`, then
`run.status.updated` to `waiting_for_input`, and waits for the participant that
opened the session; an answer is followed by `run.status.updated` back to
`running`. Zig publishes neither update. The participant answers through `resolve` with
`approve`, `approve_always`, `deny` or `reject_always`. An answer from anyone
else, for another request, or with `granted` contradicting its choice is refused
and leaves the request open; so is one that edits the arguments. An always answer
settles later calls with the same tool and the same path or command, and is saved
to the store; a call naming neither is asked about each time.

A store that cannot be read counts as empty and is never written, so an always
answer then lasts only for that session and the decisions a typo or a newer
format had made unreadable stay in the file. Zig does the same.

Each session also offers the model a `request_user_input` tool, unless the open
sets `user_input` to `false` in its `oxap` metadata or the host's own tools
already name one, which then runs as any host tool does. The tool asks text, single
or multi choice questions, each required unless it says otherwise. A call whose
questions are malformed fails without asking. Otherwise the run reports
`user.input.requested` and `waiting_for_input` the same way, and no permission
policy is consulted. An answer from the participant that opened the session is
checked against the questions; one missing a required question, choosing an
option not offered, or answering a question twice is refused and leaves the
request open. The accepted answers reach the model as a JSON list. Cancelling
the run resolves the request `cancelled`.

An open may attach MCP tool sources: a `process` the session starts, or a
`remote` HTTP endpoint. The session discovers their tools before the open
returns, offers them to the model beside `Config::tools`, and sends each call to
the source that listed the tool, under the same permission policy. It owns the
connections: a close or a drop ends each process and sends each remote server
that gave a session id an HTTP `DELETE`. A call still running then is stopped.

`Adapter::with_source_environment` gives the variables a process may name
without a value; it inherits no others. `Adapter::with_remote_sources` gives the
endpoints an open may attach, by name and URL, with the headers to send. A
source that cannot be attached, or whose tool has the name of a host tool,
refuses the open with its id; one that does not answer fails it.

An open may also provide tools the opening participant executes itself,
`action.tools.provide`. Each must name that participant as `execution_owner`
and a source in the session's catalog, and use a name no other tool has; any
other refuses the open naming the tool. As in Zig, the adapter discloses and
enforces at most 64 tools, names matching `^[a-zA-Z0-9_-]{1,64}$` and only the
2020-12 schema dialect, refusing the tool past the limit by name. The model
is offered them beside the rest, with no permission policy consulted. A call
reports `action.call.requested` with an interaction for the opener and waits
for `action.call.resolve`: `started` acknowledges it, and `result` or `error`
settles it as `action.call.completed` or `action.call.failed` and reaches the
model: a result that is a list of text and image content parts (Decision 0060),
each image carrying its `data` inline, reaches it as those parts in order, and
any other result as text, including a list with an image given only by `url`,
since the loop's image part holds bytes and this adapter fetches nothing. Zig gives the
model every result as text, images included, which Decision 0060 does not
allow. A tool counts as provided because the open provided it, not because of
its owner, so an opener that shares this endpoint's id still owns its tools.
A resolution that does not match is refused with the highest reason it
satisfies, and cancelling the run settles a pending call
`action.call.cancelled`. While a call is pending the session state lists its
interaction, and its acknowledgement once accepted, and reports the session
`waiting_for_input`, as Zig does. A call the run refuses before it reaches the
opener, such as one `tool_choice` excludes, reports no call events, as in Zig.
Zig also reports the run itself `waiting_for_input` in the state without any
`run.status.updated` saying so; this one leaves the run `running`.

The tool list and the session state name the source of every tool, `oxap` for
the host's own. Zig also gives its own tools a title; the Rust loop's `Tool` has
none, so only attached tools carry one here.

`Adapter::with_models` gives the catalog a session lists, `models.list`, which is
degraded because it never changes while the process runs, so a request must opt
in. Each model is listed by its reference, `provider/api@id`, and the session's
own is the default. `Config::model` belongs to the catalog even when
`with_models` omits it: it is listed first and an open may name it. The `model` in the `oxap` metadata of an open names the
model the session runs on, by that reference or by its provider wire as the
provider profile names it, such as `local/openai-chat-completions@m`; a model
outside the catalog refuses the open with `ModelNotFound`. Without it the session
runs on `Config::model`. Zig does the same. A fixed `Config::api_key` belongs to
the provider of `Config::model`, so a session on another provider's model does
not send it and relies on `Config::get_api_key`.

A `steer` submit adds guidance to the running run, or to the one it names, and
opens no stream of its own. The loop takes it after its current tool result or
turn, and the run reports `run.steer.applied` with that boundary; guidance still
waiting when the run ends is reported as `run.steer.dropped` before the run's
last event. A steer to no running run, a queued or finished one, or one being
cancelled is refused with the reason, and a steer can choose neither tools nor
a model. Zig does the same, except that its steer response always says
`running`. A steer to a Zig run waiting on a permission therefore names a status
the run does not hold, which the validator reports as `illegal_run_transition`,
as the fixture `steer-status-mismatch` pins;
here the response names the run's status.
A `Config::steering_messages` the host gives still reaches the loop, ahead of the
steers taken at the same boundary, and settles no steer.

A submit's `tool_choice` limits the tools offered to the model for that run
alone, attached ones included. A choice that is not the typed policy refuses the
submit. A name outside the tool list is admitted and offers nothing, because the
descriptor publishes no catalog and the validator then holds every name
satisfiable. A call to a tool the run left out fails with
`refused_by_policy` and does not run.

`session.model.switch` moves the session's model to another catalog model for
the runs after it; it is refused with `RunActive` while a run is running or
queued, and with `ModelNotFound` for an id the model list does not carry. A
submit's `model_id`, `run.model_selection`, runs that one run on the model it
names and leaves the session's model as it was; the submit, `run.started` and
`run.completed` name it. Both take only the reference the list carries, because
the validator holds a switch or a run selection to the session's model list and
the hub holds a switch response to the state's current model. A provider wire
name is refused before anything changes, where Zig accepts it and answers in a
spelling its list does not carry. The fixed key follows the model each turn is sent to.

The open's `reasoning_level`, `session.reasoning`, sets the level the loop sends
as the reasoning effort, and so does `thinking_level` in its `oxap` metadata when
the field is absent. `context_window` in the metadata replaces the model's window
for the session, up to the model's ceiling: the larger of its window and the
provider catalog's `max_context_window`. As in Zig, a window above the ceiling of
the model a run is sent to is put aside, so that run, and its compaction
threshold, use the model's own window, and a later model that takes it gets it
again. `output`, `auto`, `max` or a token count, sets each
request's output limit: `auto` is 32768 and `max` the model's limit, and the
model's limit caps both and any count. Under `auto` a reply cut off at the limit is
retried once with the model's limit, as in Zig. Each request's limit is also cut to the room
the window leaves after the estimated prompt and a reserve, and to 1024 when
none is left, as Zig's loop does; the Rust loop has no reported usage to
estimate from, so it always estimates from the text. Without them a session reasons `low`, on
the model's window, with `auto`. Malformed metadata is ignored and metadata
`minimal` runs as `low`, while a `reasoning_level` the loop does not run,
`minimal` or `ultra`, refuses the open. The state reports the level.
`session.settings.update` changes the level for the runs after it, answering with
the previous one, and is refused with `RunActive` while a run is live. As in Zig,
the request envelope's `oxap` extensions may also set `context_window`, a token
count or `null` for the model's own, and `output`. A value that is malformed, a
window above the model's ceiling, or an output above its limit refuses the whole update, the level
included. Zig also takes a live permission mode and workspace there; Rust does
not yet, and ignores them.

An open's `compaction_policy` or a `session.settings.update` sets when the loop
compacts, from the next run, as Zig does: `auto` at the window less the room
Zig keeps for the summary and the reply, `share` at a percentage of the window,
`tokens` at a count, and `off` never; it is measured on the run's model, and a
policy the session's model cannot measure is refused naming
`session.compaction.policy`. Between turns, once the history reaches the
threshold, the loop summarizes it with the run's model, key and session id and
goes on from the summary. A session opened without a policy does not compact.

`session.compact` is a run of its own, admitted under submit's rules with
`auto` or `queue` delivery: the loop summarizes the session's history with the
session's model, the focus added to its instructions, and the next run starts
from the summary. The run reports `run.compaction.started` with reason
`requested`, then `run.compaction.ended`, and settles `run.completed` with stop
reason `compacted` and the summary as its final response, or `run.failed` with a
retriable `compaction_failed` error and the history kept, as it does when
its session is dropped mid-compaction. A cancel accepted before it settles
ends it cancelled and keeps the history, even if the summary had already
arrived. A steer naming it is refused `no_model_turn`, as Decision 0044
requires; Zig refuses it `not_steerable`. The session's state lists a
compaction run but never its `session.compact.request` as an admitted submit
request, since only a submit or an open carrying a message anchors one; Zig
lists it there, which the shared validator reports as
`session_state_mismatch`.
An idle session with no history, or one already compacted, refuses it, as do
`steer` delivery and `continue`. Unlike Zig, no transcript of the compacted
history is saved, since the Rust store writes no transcript file.

A session owns its background `Shell` jobs: a `Shell` call with
`run_in_background` starts a job that outlives the call, `ShellJob` reports or
kills it, and closing or dropping the session ends every job and what it
started. A foreground `Shell` call runs in the session too, as in Zig: one still
running after 5 seconds moves into a job and its call answers with the job's
output path, so the run goes on. Cancelling the run ends the jobs it moved; a
background job and one an earlier run moved keep running. Output too large to
return goes to the store given to `Adapter::with_artifact_store`, or else to a
file under `.oxap/tool-artifacts`, so a host that also runs `Read` should give
both the same store. The host's executor no longer sees a `Shell` call. The host
reads a job's output through `session.task.output`, a page of at most 32 KiB of
whole characters from a raw byte offset, as Zig does: an offset inside a
character is refused, and a running job's split character waits for its last
byte. `session.task.cancel` ends a running job and what it started, answering
`requested`, or `already_ended` for a job that had ended.

A job that ends, or writes a line its `ShellJob` `wake_on` rule matches, tells
the model, as Zig does. During a run the notice joins the run's next model
request. On an idle session it starts a run of its own, ahead of any queued
run, whose prompt is the notice and whose `run.started` carries the trigger
`{"kind": "background_task", "task_id": ...}`. A job the model or the host
killed tells nothing. The hub learns of that run only from the session's state:
a host finds it among the settled or active runs and follows it by `run_id`.

`with_session_store(dir)` saves every session as Zig's store does, in
`<dir>/<session id>.jsonl` and `<dir>/<session id>.meta.json`, with Zig's
records in Zig's field order: each user, assistant and tool-result message, a
completed compaction (offset only; no transcript is written, so `compactions`
stays at zero) and the end of each run. Messages a run re-sends from the
session's history are not saved again. A user message is held until the run
shows the model took it (output, a tool call, a reply, a completed compaction or
the run's end; unlike Zig, a failed compaction is not enough), and dropped when the loop ends the turn with "the new
input did not fit the model's context window and was not kept", which it says
when a context overflow refuses a turn whose newest message is user input;
the session drops that input and the failed reply from its live history too, as
Zig's agent does, so the next run does not resend it. As in Zig, a record whose text exceeds
Zig's 4 MiB budget is left out. Unlike Zig, which opens it and saves nothing, a
session whose id is not a plain file name, or holds a newline or NUL, is
refused at open as an invalid request, because it could not carry the
transcript cursor its advertisement promises. Records are written on a writer thread of the store's own, through
a queue of 256 that holds a run back only when full, so a slow or locked file
never stalls the loop; a reopen, a read, and a session's close or drop wait up
to two seconds for the records queued before them, so a file another process
holds cannot keep a shutting-down server from exiting or stall a read for good; what is still
queued then lands once the file is let go, if the process lives. A reopen runs
on the model the hub's binding recorded for the session, and is refused when
the catalog no longer lists it. A reopen naming no session but a native id (an
adoption) loads and keeps saving under that native id. Zig does neither. `oxap-rust-hub serve --config` gives each `oxap` entry the
store `~/.oxap/sessions` on a multi-session binding unless `agent.save_sessions`
is false, as Zig does.

Each job is a `command` task, as Zig reports it (`session.tasks`). Once the
`Shell` call that started it returns, the session publishes
`session.task.started` with the run and call; when the job ends, by finishing,
expiring, a host's cancel or the session's close, it publishes
`session.task.ended` with its status and cause, before the run its notice
starts. Session state lists every task, running ones last, keeping at most 256
ended ones and setting `tasks_truncated` past that.

With a store, the adapter advertises `session.open.reopen` as emulated, as Zig
does: a reopen loads the saved messages into a fresh loop, starting from the
last completed compaction's summary, and the session's state reports it
recovered. No run is resumed. A fresh open writes an empty transcript and the
session's index, so a session closed before its first turn reopens with an
empty history, as in Zig, while one whose transcript was lost is still refused.
A session the store does not hold, or cannot read, is refused as unknown. A wait for queued records returns at once when
nothing is queued. Only records carrying `content_json` are read
back, which is every message either tree saves today; Zig also rebuilds older
records from their deltas and tool executions.

With a store, a session names its own id as its native session, and the
adapter reads a saved session's turns for `work.read`: each user prompt,
trimmed, and the last reply before the next one, as Zig does, oldest first and
at most `max_turns`, each stamped with its record's `at_ms`. As Decision 0051
requires, the turns are computed from the messages the transcript below
serves, older records replayed included. Unlike Zig, which reads from the last
compaction and so starts with the summary as a user turn, it reads every saved
message, so the turns before a compaction stay and no summary appears. A
session the store does not hold reads no turns.

With a store, the adapter also loads a saved session's transcript, as Zig
does: every `message_end` and completed `compaction_end` record in file order,
each entry keyed by its line's byte offset and paged by the shared pager. A
message keeps its text, reasoning, tool calls and images as parts, and a tool
result becomes a `tool` message; a compaction carries its summary. Older
records are replayed the way Zig replays them: an assistant reply from its
text deltas or its legacy fields, a top-level `message` record, and a
`tool_execution_end`, which a later `message_end` for the same call replaces
in place. A line that is not valid UTF-8 or JSON is skipped. A session the
store does not hold loads an empty page, and one it cannot read fails. The
descriptor advertises `transcript.load` as native, and every state the
session reports, including those a settings update, a model switch and a
resume return, carries a `transcript_cursor` after the newest saved entry,
which a load from it answers with nothing until a newer entry is saved; Zig
fills it only in `session.state`. As in Zig, the cursor is
kept with the saved file's size, inode and modification and change times, and
the file is read again only when one of them changes; a session whose saved
file cannot be read reports no cursor.

`RunEvents` turns one loop run into the run's OXAP events. `started` gives the
opening event and `project` the events for each loop event, numbered from one:

- text and reasoning deltas become `content.delta`, and the end of each reply a
  `content.completed` with that reply's tokens;
- a tool call becomes `action.call.requested` and `action.call.started`, then
  one `completed`, `failed` or `cancelled`. A cancelled loop may drop a call's
  end when its event buffer is full, so a call still open when the run ends is
  cancelled first. Arguments that are not one valid JSON document, or that
  repeat a key, are carried as a string of their exact text. A result holding an
  image is carried as content parts, any other as the tool's details with its
  text under the `oxap` extension;
- a compaction becomes `run.compaction.started`, reason `threshold`, and
  `run.compaction.ended` under the same id with the summary, or a retriable
  `compaction_failed` error; an end whose start the loop dropped has no event;
- the end of the loop becomes one `run.completed`, `run.failed` or
  `run.cancelled` with the run's total tokens.

The loop announces a call, with the arguments the model wrote, before its gate
checks it. A session always has a gate, so a call the gate rejects is reported
as a failed one, as in Zig, whether the tool is the host's or an attached
source's. `with_catalog` gives the tool list a call's source is read from; a
call to a tool not in it names `oxap`. A call the loop refuses before the gate,
such as one cut off by the output limit, is answered for the model but has no
events here; Zig reports it as a failed call. Zig
also measures each tool result's size, which the Rust loop does not.
