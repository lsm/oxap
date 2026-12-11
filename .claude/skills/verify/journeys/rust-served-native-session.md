# Native Rust agent session served from a service document

`oxap-rust-hub serve --config F` serves a service document's type `oxap` entry
with the native Rust agent loop. The journey starts the real binary on
multi-session stdio with a temporary `HOME` and a throwaway
`OXAP_KEYCHAIN_SERVICE`. A loopback HTTP peer plays both the OpenAI-compatible
model and a remote MCP server, and a Python stdio peer plays a process MCP
server. It needs `python3`, no credential and no network beyond loopback.

```sh
(cd rust && cargo test -p oxap-serve --test service_config a_served_native_session)
```

Require every matching test to pass. The one named for the saved default must
show that an entry naming no model opens on the model `~/.oxap/config.json`
saves (`model`, `provider`, `api`, the file the Zig TUI writes), falling back
from a saved `api` the catalog no longer serves to the same id and provider,
and to the first listed model when the file is missing or names a model the
catalog lacks; an entry naming `model` opens on that one whatever is saved.
The one named for the reasoning level and output limit must show that an open
whose `reasoning_level` is `high` and whose `oxap` metadata sets `output` to
4000 answers with a state reporting `high`, and every model request of its
first run carries `max_tokens` 4000; that `settings` updating the level to
`max`, with the envelope's `oxap` extensions setting `output` to 3000, answers
with `max` and the previous `high`; and that every model request of the next run
carries `max_tokens` 3000.
The one named for a background Shell job must show that a model's
`run_in_background` Shell call answers `started background job ...`, the run
completes with the job's `sleep` still alive, and closing the session ends it.
`(cd rust && cargo test -p oxap-adapter-oxap --test session jobs)` adds that
a session offering `Shell` lists `ShellJob` beside it and that dropping a
session ends its jobs too.
The one named for reading and cancelling a background job must show that the
host's `task_output` for the job the model started answers a
`session.task.output.response` that has not ended, and that its
`session.task.cancel.request` answers `requested` and ends the job's `sleep`.
The one named for reporting a background job as a session task must show that
a `session.task.started` without `run_id`, with session sequence 1 and no outer
stdio `sequence`, names the job as a running `command` task of the run and the
`call-shell` call before the run completes; that state lists that task; and that
cancelling it publishes `session.task.ended` with sequence 2, `cancelled` and
`cancelled_by_host`, which state then shows. The background-job close test must
also see `session.task.ended` with `session_closed` before
`oxap-session-closed`, and the one named for HTTP must see the task event's SSE
frame carry no `id:` line.
`(cd rust && cargo test -p oxap-tools --test tasks task)` adds the paging:
raw offsets, whole characters, 32 KiB pages and offsets inside a character
refused.
The one named for a wake rule must show that after the model's `ShellJob`
sets `wake_on` `READY` and its run completes, the job printing `READY` starts a
second run, found through `state` and followed by `run_id`, whose `run.started`
trigger is `background_task` naming the job; that run's model request carries
`Matching line: READY`, and the job is still alive.
`(cd rust && cargo test -p oxap-adapter-oxap --test session jobs)` adds that a
job ending on an idle session starts such a run, and one ending during a run
reaches that run's next request and starts none.
Of the three named below, the second must show that an open naming the
served model by its provider wire, `openai/openai-chat-completions@fixture`,
opens on it: an opted-in `models` lists the served catalog with that model as
current and the one default, and an open naming a model the catalog lacks is
refused with `model_not_found`. The third must show that
`session.model.switch` to `openai/openai-completions@other`, which the peer's
model list adds, answers with it and the previous model; that a submit whose
`model_id` names `openai/openai-completions@fixture` sends every model request
of that run with model `fixture` and completes naming it; and that the next
submit, naming no model, runs on `other`. The first must show that one session:

- attaches the document's `process` and `remote` sources at open, and its tool
  list names `Shell` from `oxap` and `echo` from each source;
- routes the model's calls to the process and to the HTTP source, which report
  `action.call.completed` from `local` and then `remote`, and answers a call to
  a tool nobody lists with `Tool execution failed: ToolNotFound`; the next model
  request carries all three results;
- keeps the process alive and sends no `DELETE` until the close, then sends the
  HTTP source its `DELETE` and the process exits.

The one named for a provided tool must show that an open providing `look up`,
outside the disclosed name pattern, is refused `unsupported_feature` naming
that tool; that an open whose `tools` names `lookup`, executed by `user` from source `oxap`, lists it with that owner; that
the model's call to it reports `action.call.requested` owned by `user` and
waits; and that a `resolve` carrying `result` `{"meaning":"oxap"}` is accepted,
the run reports `action.call.completed` with that result, and the next model
request ends with a `tool` message whose content is `{"meaning":"oxap"}`.

The turn through every registered harness also covers this type: on Linux, run
`harness-delivery.py` with `--case oxap --runtime rust` and the other flags as
in `.github/workflows/ci.yml`. The script refuses the Zig `oxap` case on macOS,
not the Rust one, whose credential lookups use the temporary `HOME` and
Keychain service.
