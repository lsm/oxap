# oxap-adapter-oxap

The OXAP adapter over the native Rust agent loop in `oxap-agent`, the Rust
counterpart of `zig/src/adapter/oxap`. No endpoint serves it yet.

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
call and signals the tool, and ends with `run.cancelled` once the loop stops; a
tool that ignores the signal holds that back, and its result is dropped. The
next run still sees the conversation so far.

`resume` repeats a run's events after a cursor and follows the run if it is
still live. A session keeps its last 65536 events; a cursor older than those is
refused with `ReplayGap`.

The model is told its default workspace root: the `workspace_root` in the
`oxap` metadata of the open, or else the one given to
`Adapter::with_workspace_root`. It follows any `Config::system_prompt`. Zig
carries a `cd` in a command over to later calls and says so in that prompt; this
adapter does not, so its prompt says every call starts in the directory it names.

Each session checks its tool calls against a permission policy of its own, for
its own workspace root. In `bypass` mode, the default, every call runs. In `ask`
mode the policy decides: it refuses what it denies and, until permission
requests are connected, also what it would ask about. The mode is the
`permission_mode` in the `oxap` metadata of the open, or else the one given to
`Adapter::with_permission_mode`. `Adapter::with_permission_store` names a file of
remembered decisions, read at each open; one it cannot read counts as empty. A
`Config::gate` still has to agree in either mode. The policy needs Unix, and so
does this crate.

Not connected yet, and not advertised: permission and input requests, attached
tool sources, provided tools, the tool and model lists, steering, compaction on
request, model and tool selection, live settings, background tasks and reopening
a saved session.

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
- the end of the loop becomes one `run.completed`, `run.failed` or
  `run.cancelled` with the run's total tokens.

The loop announces a call, with the arguments the model wrote, before its gate
checks it. A session always has a gate, so a call the gate rejects is reported
as a failed one, as in Zig, and an MCP call run through `McpSession` is reported
from its start. A call the loop refuses before the gate, such as one cut off by
the output limit, is answered for the model but has no events here; Zig reports
it as a failed call. Compaction has no events yet. Zig also measures each tool
result's size, which the Rust loop does not.
