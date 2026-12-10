# Rust agent run

`oxap_agent::Run` runs the native Rust agent loop, ported from
`go/internal/agent/run.go`: it announces the prompts, streams replies from a
`Streamer`, asks the caller to answer each tool call through `resolve_tool`,
and ends with exactly one `agent_end` or `run_failed`. A `Cancel`
plays the part of Go's context: each run takes a child of the caller's handle,
so cancelling the caller cancels the run, and a finished run leaves the
caller's handle usable for the next one.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-agent --test run)
(cd rust && cargo clippy -p oxap-agent --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `run` test must pass and show, against a scripted streamer, that a text
run emits `message_start message_end agent_start turn_start text_delta
reply_end turn_end agent_end`; that a provider refusal ends with `agent_end` and an
`error` stop reason rather than `run_failed`; that a stream closing without a
terminal fails the run; that a cancel mid-turn or before the first turn
settles `cancelled` without asking the model; and that a cancelled run whose
event buffer is full and unread still finishes, because the last slot is kept
for the terminal.

To see that last check bite, change `EVENT_BUFFER - 1` to `EVENT_BUFFER` in
`rust/agent/src/run.rs`: `a_cancelled_run_settles_onto_a_full_buffer_nobody_is_reading`
must fail. Restore the file afterwards. After a build on another host, touch
the source before rerunning, or Cargo may reuse the mutated build.

The same test shows the tool loop: an answered call becomes a tool result
message carrying the loop's own call id and name, and the run asks the model
again; every call in a reply is asked for in order; an answer nobody waits on
is refused by its id; a cut-off, nameless or id-less call is answered with an
error result for the model and never reaches the caller; a cancel while a call
waits announces that call `tool_call_cancelled`, asks for no later call, and
still leaves an error result for every call; and `max_iterations` ends a run
that keeps calling tools with `max_turns`, while zero means no limit.

To see the tool checks bite, make the cut-off branch `if false` in
`run_tool_calls`, and separately change `turns < self.config.max_iterations`
to `<=`: `a_cut_off_call_is_answered_for_the_model_and_never_asked_for` and
`a_turn_limit_stops_a_run_that_keeps_calling_tools` must fail in turn.

The same test shows retries and stream timeouts: a transient refusal before any
visible output is asked again from the same history, at most twice more; a
refusal after a delta, or a fatal one, is not retried; a cancel during the
retry wait asks nothing more and settles `cancelled`; a provider silent past
`first_byte_timeout` (a start event or keepalive does not count as a byte) is
retried and finally ends with the first-byte failure; one silent past
`idle_timeout` after a delta ends with the idle failure and is not retried;
a refusal the watchdog provokes keeps its own reason unless it only says
`request cancelled`.

To see these bite, change `attempt < MAX_TURN_RETRIES` to `attempt < 0`, and
separately drop `| StreamEvent::Keepalive` from the start match in
`stream_once`: `a_turn_is_retried_at_most_twice` and
`a_stream_whose_only_events_are_its_start_and_keepalives_still_times_out`
must fail in turn.

The same test shows compaction between turns, ported from the Zig loop's
`compact_between_turns_fn`: before every turn but the first, a `Compactor`
that says it is due is run between `compaction_start` and `compaction_end`; a
completed one replaces the history and the loop adds the carry-on request
`COMPACTED_REQUEST` before the next turn; a failed one keeps the history; one
not due emits nothing; and a cancel during it asks the model nothing more and
settles `cancelled`.

To see these bite, change `if turns > 0` to `if turns >= 0` in `run_loop`, and
separately drop `history.push(request.clone())` from `compact_between_turns`:
`compaction_is_not_tried_before_the_first_turn` and
`a_due_compaction_replaces_the_history_between_turns_and_asks_the_model_to_carry_on`
must fail in turn.

`Summarizer` is the real `Compactor`, ported from the Zig agent's
summarizer. Check it with:

```sh
(cd rust && cargo test -p oxap-agent --test summarizer)
```

It must show, against a scripted streamer, that a summary request carries the
history then the compaction instructions with the output capped at 20,000
tokens or the model's own limit; that only the `<summary>` body is kept and the
history becomes that summary plus its acknowledgement; that a refusal, a
cut-off, a filtered reply, an empty summary or a provider stalled past its
first-byte or idle timeout fails the compaction with its reason; that a cancel
settles it `cancelled`; that it is due once the inflated byte estimate of the
history reaches `compact_at`, and never on an already compacted history; and
that a run using it carries on from the summary.

To see these bite, change `estimate + estimate / 3` to `estimate` in
`prompt_tokens`, and separately change `watch.finish(refusal)` to `refusal` in
`request_summary`:
`compaction_is_due_once_the_estimated_history_reaches_the_threshold` and
`a_summary_the_provider_stalls_fails_with_the_stall_instead_of_waiting` must
fail in turn.

The same test shows the window budget and overflow retry, ported from Zig's
`historyBudget`, `firstIncluded` and `shrunkBudget`: with a
`Model::context_window`, a history too long for 90% of it less the
instructions and the output cap is summarized from the latest user turn that
fits, and the installed summary says the earliest messages did not fit; a
window too small for the latest turn fails without asking; a refusal that
names a context overflow is asked again with three quarters of what was sent,
at most three requests in all, while any other refusal is not retried; and
every path in `transcripts` is listed after the summary.

To see these bite, change `0 => None` to `_ => None` in `compact`, and
separately change `MAX_ATTEMPTS` to 4:
`a_history_too_long_for_the_window_is_summarized_from_the_latest_user_turn_that_fits`
and `overflow_refusals_stop_after_three_attempts_and_other_refusals_after_one`
must fail in turn.

The same test shows transcripts and a manual focus, ported from Zig's
session-store `saveTranscript` and `requestCompaction`: with a
`transcript_dir`, each compaction first writes the history it replaces to
`compaction-<n>.jsonl` there, one JSON line per message (role, joined text,
thinking, tool calls, an error flag and an image count), reports that path in
`Compaction::Completed::transcript` and lists it with every earlier one; a
failed compaction is not listed and its number is reused; `request_compaction`
makes the next compaction due without a threshold, appends a non-blank focus
to the instructions once, and is dropped if the history is already compacted.

To see these bite, delete `transcripts.pop();` in `compact`, and separately
delete `*focus = None;` in `due`:
`each_compaction_saves_the_history_it_replaces_and_lists_every_saved_transcript`
and `a_request_on_an_already_compacted_history_is_dropped` must fail in turn.

The same `run` test shows the approval gate, ported from the Zig loop's
permission check before a tool runs: with a `Gate` in `Config.gate`, every
call that would be asked for is first shown to the gate, in order; a call it
rejects is answered for the model with `REJECTED` ("Tool execution rejected by
user") as an error result and never reaches the caller, the other calls in
the reply are still asked for, and the run asks the model again; a cut-off
call is refused before the gate sees it; and a run cancelled after the reply
ends but before its calls are handled never shows a call to the gate.

To see these bite, change `!self.approves(call)` to `false` in
`run_tool_calls`:
`a_call_the_gate_rejects_is_answered_for_the_model_and_never_asked_for` and
`only_the_calls_the_gate_rejects_are_kept_from_the_caller` must fail.

On Unix, `oxap_agent::Permission` wraps an `oxap_tools::permission::Engine`
as a `Gate`, ported from the Zig loop's `permission_engine` check: the same `run` test drives real runs
through it and shows that a call the policy denies is rejected without asking
the approver, one it allows runs without asking, one it prompts for runs only
when the approver approves and is rejected when there is no approver, and an
`ApproveAlways` or `RejectAlways` answer is saved to the permissions file so
an engine reopened on it answers the next run without asking. Unlike Zig, a
prompted call with no approver is refused rather than run, because the Rust
loop has no separate per-tool approval to fall back on.

To see this bite, change `Approval::Approve | Approval::ApproveAlways` to
`Approval::Approve` in `rust/agent/src/gate.rs`:
`an_always_answer_is_remembered_by_the_next_engine_opened_on_the_store` must
fail.

Like Zig's `AgentTool.operation`, the gate judges a call by the operation its
tool declares, not by its name: `Permission::declare` names one, the shipped
`Read`, `Edit`, `Write` and `Shell` tools declare theirs through
`oxap_tools::tool::operation`, and only an undeclared tool falls back to the
name. The `run` test shows a tool declared `Read` runs without asking whatever
its name, one declared `Destructive` is rejected without asking, and one named
`read_receipt` but declared `Write` asks the approver; `cargo test -p
oxap-tools --test tool` shows each shipped tool's declaration.

To see this bite, pass `Operation::Unknown` instead of `operation` to
`approve_tool` in `rust/agent/src/gate.rs`: the three `a_tool_declared_*`
tests must fail.

The same `run` test shows steering and follow-ups, ported from the Zig loop's
`get_steering_messages_fn`, `get_follow_up_messages_fn` and
`prompts_are_steering`: `Config.steering_messages` is polled before every
turn, after every call the caller answers, and after an answer, and what it
returns joins the history with `message_end` marked `steering`; one returned
after an answer asks the model again, ahead of any follow-up; one returned
after a call skips the rest of that reply's calls with
`SKIPPED_FOR_STEERING` as an error result; `Config.follow_up_messages` is
polled only after an answer with no steering waiting and asks the model again
with ordinary messages; and `prompts_are_steering` marks the run's own
prompts as steering.

To see these bite, delete the `SKIPPED_FOR_STEERING` branch in
`run_tool_calls`, and separately make `queued` ignore `follow_up_messages`:
`a_message_steered_in_after_a_tool_call_skips_the_rest_of_the_reply` and
`a_follow_up_after_an_answer_asks_the_model_again_as_an_ordinary_message`
must fail in turn.

The same `run` test shows notices and request rewrites, ported from the Zig
loop's `get_notice_fn`, `transform_context_fn` and `convert_to_llm_fn`:
`Config.notice` is polled before every turn, after any steering, and again
after an answer, between steering and follow-ups; a notice it returns joins the
history as an ordinary message, and one returned after an answer asks the
model again. `Config.transform_context` and then `Config.convert_to_llm`
rewrite only the messages sent to the model, never the history.

To see these bite, delete the `append_notice` call before `TurnStart` in
`run_loop`, and separately swap the two rewrites in `request`:
`a_notice_before_a_turn_reaches_the_model_in_that_turn_as_an_ordinary_message`
and `the_request_is_transformed_then_converted_without_changing_the_history`
must fail in turn.

The same `run` test shows the next-model hook, ported from the Zig loop's
`next_model_fn`: before every turn but the first, `Config.next_model` may
return a model, which answers that turn and every later one until another is
returned, and which names the run's final message; a requested
`max_tokens` above the new model's nonzero limit is lowered to that limit.

To see these bite, drop `self.config.model = model;` from `switch_model`, and
separately drop the line that lowers `max_tokens` there:
`a_next_model_answers_every_turn_after_the_first_until_another_is_chosen` and
`a_switched_model_caps_the_requested_output_at_its_own_limit` must fail in
turn.

The same `run` test shows the tool output middleware, ported from the Zig
loop's `tool_output_middleware_fn`: `Config.tool_output_middleware` sees every
tool result before the model or a `tool_call_resolved` or
`tool_call_cancelled` event does, including the error results the loop writes
for refused calls, and may rewrite it; a call skipped for steering is answered
without it, as Zig's `skipToolCall` is.

To see these bite, drop `let result = self.shaped(call, result);` from
`await_tool_result`, and separately change `if skipped` to `if false` in
`run_tool_calls`:
`an_answered_result_reaches_the_caller_and_the_model_as_the_middleware_shaped_it`
and `a_call_skipped_for_steering_is_answered_without_the_middleware` must fail
in turn.

The same `run` test shows the tool argument rewrite, ported from the Zig
loop's `rewrite_tool_args_fn`: for each call the loop would run,
`Config.rewrite_tool_args` gets the tool name and the model's arguments and
may return replacements, which the gate judges and the caller is asked to run,
while the reply in the history keeps what the model sent and the result keeps
the call's id; returning nothing keeps the model's arguments; a call refused
before it could run, such as a cut-off one, is never rewritten. Unlike Zig,
which rewrites only a call naming a tool it holds, the Rust loop offers every
runnable call, whether or not `Config.tools` names it.

To see this bite, drop `call.arguments = arguments;` from `rewritten`:
`rewritten_arguments_reach_the_gate_and_the_caller_while_the_history_keeps_the_models`
must fail.

The same `run` test shows raising the output limit on a cut-off reply, ported
from the Zig loop's `raise_max_tokens_on_cut_off`: with
`Config.raise_max_tokens_on_cut_off`, a reply cut off at a requested
`max_tokens` below the model's own limit raises the request to that limit for
every later turn; a cut-off answer is then asked to continue with
`CONTINUE_REQUEST` instead of ending the run, while a cut-off tool call only
raises the limit. Without the setting, with no requested limit, or with one
already at the model's limit, a cut-off answer ends the run.

To see these bite, add `&& false` to `if outcome == Outcome::Answered && raised`
in `run_loop`, and separately drop the line that raises `max_tokens` in
`raise_output`:
`a_cut_off_answer_is_asked_to_continue_with_the_models_full_output_limit` and
`a_cut_off_tool_call_raises_the_limit_for_the_next_turn_without_a_continue_request`
must fail in turn.

The `run` and `retry_delay` tests show the retry wait, ported from the Zig
loop's `max_retry_delay_ms` and `extractRetryDelayFromBody`: a retried turn
waits at least as long as its refusal asks, read from `reset after <h/m/s>`,
`please retry in <n>s|ms` or a JSON `retryDelay`, plus a second; both that and
the doubling backoff are capped at `Config.max_retry_delay`, 60 seconds when
zero. Check the parser with:

```sh
(cd rust && cargo test -p oxap-agent --test retry_delay)
```

To see these bite, drop `.max(asked.unwrap_or_default().min(limit))` from
`stream_turn`, and separately drop its `.min(limit)`:
`a_retry_waits_as_long_as_the_provider_asks` and
`the_wait_before_a_retry_never_exceeds_the_retry_delay_limit` must fail in
turn.

The `compact_tool_output` tests show the loop's tool list and compact output,
ported from the Zig loop's `tools` and `compact_tool_output`: `Config.tools`
reaches the model on every turn, and with `Config.compact_tool_output` on, a
call to a tool whose schema has a root `compact_output` property runs with
`"compact_output":true` appended to its arguments, unless the model already
chose one. The gate judges the arguments without it; the caller and the output
middleware see them with it. The summarizer's request carries no tools, where
Zig's sends the agent's list: its instructions forbid tool calls, and the
`Summarizer` holds no tool list. Run them with:

```sh
(cd rust && cargo test -p oxap-agent --test run compact_tool_output)
```

To see these bite, drop `let call = self.compacted(call);` from
`run_tool_calls`: every test that expects `"compact_output":true` must fail.

The same `run` test shows the request settings, ported from the Zig loop's
`api_key`, `get_api_key_fn`, `session_id`, `thinking_budgets` and
`max_retry_delay_ms`: every `TurnRequest` carries `Config.session_id`,
`Config.thinking_budgets` and the retry-delay limit (60 seconds when
`Config.max_retry_delay` is zero), and an API key. `Config.get_api_key` is asked
for each turn's key with that turn's model provider, so a model chosen by
`next_model` is asked for by its own provider, and `Config.api_key` is sent when
it returns nothing. Zig declares `get_api_key_fn` but its loop never calls it;
the Rust loop does.

To see these bite, change `.or_else(|| self.config.api_key.clone())` to
`.or(None)` in `api_key`, and separately send `self.config.max_retry_delay`
instead of its default in `stream_once`:
`a_key_source_answers_for_each_turns_provider_before_the_fixed_key` and
`an_unset_retry_limit_is_sent_as_sixty_seconds` must fail in turn.
