## Queued prompt after a hub restart journey

After changing how a reopen handles queued prompts (Decision 0050 rule 1),
kill a real `goxap serve --stdio --session-history <path>` with a prompt queued and
reopen the session on a fresh one:

```sh
python3 .claude/skills/verify/scripts/run-redelivery-restart.py --output-dir /tmp/oxap-run-redelivery-<unique-name>
```

The script builds `goxap` and serves a fake OpenCode server from its own process,
so the native session, and the queued prompt in its inbox, outlive both hubs.
The first hub starts a run that never ends, queues a second prompt and is
killed with SIGKILL. `<path>.runs` must then hold three records. The second hub
reopens the session. Its response must list the cut-off run in
`recovery.interrupted_runs`, list no `recovery.redelivered_runs` and no active
run, and the OpenCode server must have received each prompt exactly once: its
own inbox still holds the queued prompt, so sending it again would run it
twice. The run file must leave no run open after the reopen (Go rewrites it
empty; Zig appends the settlement), and the hub must exit 0 when stdin closes. The script keeps the reopen state, both run-file snapshots
and both hubs' stdio lines, and prints `PASS`.

Before that reopen, the script reopens twice with
`withdraw_held`: once naming an id no run ever had, and once naming the queued
prompt, which the hub cannot withdraw because the OpenCode inbox holds it. Both
must be refused `invalid_request` naming the id, with no request reaching the
OpenCode server and the run file unchanged,
so the reopen after them still sees the session closed. Withdrawal itself is
pinned by `TestAReopenWithdrawsAHeldPromptByItsCurrentOrRootIDAndSendsTheRest`
for the same reason as re-delivery; in Zig by `a reopen withdraws a held
prompt by its current or root id and sends the rest`.

No Go adapter both keeps its queue in the hub and reopens across a restart, so
re-delivery itself is pinned by
`TestAReopenRedeliversAPromptARestartLeftQueuedUnderANewRunID` over the memory
adapter, not by a real process.

`--hub zig/zig-out/bin/oxap` drives a built `oxap` (`oxap serve --config`)
instead of building `goxap`, with every check above unchanged. The Zig memory
adapter refuses a reopen after a restart too, so Zig's re-delivery is likewise
pinned by `a reopen redelivers a prompt a restart left queued under a new run
id` in `zig/src/hub/hub.zig`.
