## Rust server saves and reopens a served oxap session

With the shared setup in `SKILL.md`, run:

```sh
python3 .claude/skills/verify/scripts/rust-served-session-save.py --output-dir /tmp/oxap-rust-served-save-<unique-name> [--binary <path to oxap-rust-hub>]
```

Without `--binary` it builds `oxap-rust-hub` with cargo. It starts
`oxap-rust-hub serve --config` with a type `oxap` entry and no
`save_sessions` member in a temporary HOME, against a loopback synthetic
provider, under the same macOS sandbox as `oxap-session-restart.md`. It
submits a prompt to `session-1`, then ends the server's input without closing
the session, as a restart would. The session must be in
`~/.oxap/sessions/session-1.jsonl` (copied to `session-1.jsonl`) with its
`.meta.json`. A fresh server reopens it (`reopened.json` reports it
recovered) and takes a second prompt. Require exit 0 and `PASS`:
`provider-request.json`, the second run's request to the model, must carry
the first prompt and its reply before the new prompt.

Also run
`(cd rust && cargo test -p oxap-serve --test service_config save)`
and `(cd rust && cargo test -p oxap-adapter-oxap --test session saved)`,
`(cd rust && cargo test -p oxap-serve --test service_config never_ran)` and
`(cd rust && cargo test -p oxap-adapter-oxap --test session never_ran)`. The
last two open a session, change its reasoning level and close it without a
turn; after a restart a reopen naming no settings must report the changed
level and the opening compaction policy, and the reopened session must save
its first turn.
The first saves, closes, restarts and reopens over the real binary, and checks
that a server with no `HOME` reports on stderr that it saves nothing, or exits
1 when `save_sessions` is true, and that a server with `save_sessions: true`
exits 1 when `~/.oxap/sessions` cannot be written. The second refuses an open
whose session id is not a plain file name, and includes a run that ends while
another writer holds the session file's lock, its records landing once that
writer lets go: saving happens off the run's thread.
