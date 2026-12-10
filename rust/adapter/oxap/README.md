# oxap-adapter-oxap

The OXAP adapter over the native Rust agent loop in `oxap-agent`, the Rust
counterpart of `zig/src/adapter/oxap`. No endpoint serves it yet.

`Adapter::new` takes the loop's `Config` and a function that runs a tool call.
`Config::tools` names the tools the model sees. Each session holds its own
conversation, which carries over from run to run, including the work of a run
that failed.

A session runs one submit at a time. Until that run ends, another submit and a
close are refused with `RunActive`. Dropping the session stops an active run,
which then ends with `run.failed`. So does a loop that panics; a tool that
panics is a failed call and the run goes on. Only the text of user messages
reaches the model.

Not connected yet, and not advertised: queueing, replay, cancellation,
permission and input requests, attached tool sources, provided tools, the tool
and model lists, steering, compaction on request, model and tool selection,
live settings, background tasks and reopening a saved session.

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

A tool call the loop refuses by itself, such as a rejected one or one cut off
by the output limit, is answered for the model but the loop does not report it,
so it has no events here; Zig reports it as a failed call. The loop reports
only how an MCP call run through `McpSession` ended, never its start, and
`RunEvents` leaves out the end of a call it never saw start, so an MCP call has
no events until the loop reports its start. Compaction has no events yet. Zig
also measures each tool result's size, which the Rust loop does not.
