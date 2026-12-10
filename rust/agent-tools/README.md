# oxap-tools

The Rust port of the built-in agent tools in `zig/src/tools/`. Go has no
built-in tools, so Zig is the reference this crate is held to.

`workspace` is the guard every file tool goes through. A path is resolved
lexically against an absolute workspace root: an absolute path must lie under
the root, a relative one may not hold a `..` component, and no existing
component of the result may be a symbolic link. The kernel holds that last
rule, not a check before the open: every component is opened with `openat` and
`O_NOFOLLOW` beneath the root's own descriptor, as Zig opens beneath its root
handle, so a link swapped in after resolution is refused too. A refused path is
`Error::PathEscapesWorkspace`, and a written file is created `0600`. The module
is Unix-only for now; Windows paths are not ported.

`read` is the core of the Read tool, held to `zig/src/tools/file.zig`. A PNG,
JPEG, GIF or WebP file up to 5 MB comes back whole as an image. Anything else
comes back as `line_no:hash|content` lines: a byte range widens to whole lines,
lines are numbered from the start of the file, a whole file opening with a
UTF-16 byte-order mark is decoded first, and a NUL byte in the first 4096 bytes
refuses the file as binary. Output over 16 MiB is refused rather than cut.

`write` is the core of the Write tool, held to the same file. It replaces the
whole file through the workspace guard and reports `wrote N bytes to PATH`, or
`ok N PATH` when compact output is asked for, with the path as the caller gave
it. A missing parent directory is an error, not created.

`text` holds the helpers the file and edit tools share. `line_hash` is the
16-digit lowercase hex Wyhash (seed 0) of one line, the same digest Zig's
`std.hash.Wyhash` gives, so a hash a model read from either runtime anchors an
edit in the other.

`edit` is the core of the Edit tool, held to `zig/src/tools/edit.zig`. It
replaces every non-overlapping match of a find string or a range of whole
lines, and the hash operations first refuse with `StaleHash` a line whose
hash no longer matches what the model read, before anything is written.

`tool` wires `read`, `edit`, `write` and `shell` into the agent loop's types. `tools()`
gives the `Read`, `Edit`, `Write` and `Shell` definitions with Zig's names, descriptions and argument
schemas, and `execute` runs one `ToolCall` into the `ToolResult` the loop
resolves it with. A failure is an error result reading `Tool execution failed:
NAME`, NAME being the error Zig names for the same failure, and a call to any
other tool is `None`, left to the caller. A Shell or text Read answer over
20 KiB is written to `.oxap/tool-artifacts/<tool>_<call id>.txt` under the
process directory. The call returns a line-aligned head and tail around a
marker naming the absolute path, plus an artifact reference with a relative
URI. Read details describe the byte range and output counts for text, or the
media type and byte count for an image.

`shell` is the foreground half of the Shell tool, held to
`zig/src/tools/shell.zig`. `run` checks the workspace root is an absolute
directory, then runs the command through `process::run` with `/bin/sh -c`,
inside Zig's wrapper script: the command is `eval`ed with no positional
parameters, and the shell's logical `pwd` is written afterwards to a marker
file in a fresh `0700` `oxap-cwd-*` directory under `TMPDIR` (or `/tmp`), which
is removed once read. That directory is the reported working directory when
the shell exited normally and wrote it; otherwise the start directory is
reported, unobserved. A Shell call times out after `timeout_ms`, 30 seconds by
default, and answers `stdout:` and `stderr:` sections; a timeout, overflow or
spawn failure answers `shell command failed: NAME` as text. Outside a session
`execute` refuses `run_in_background` with `BackgroundJobsUnavailable`, as Zig
does.

`jobs` is a session's background jobs, held to Zig's `Jobs` in the same file.
`tool::execute_in` runs one call with a session's `Jobs`: a Shell call with
`run_in_background` starts `/bin/sh -c` in the workspace through
`process::run_with_budget` with a zero budget, and answers with its task id
`job-N-HEX` and output path `.oxap/jobs/<id>.log`, relative to the workspace.
One thread copies the command's stdout and stderr to that file; another waits
for the command, then ends its process group, so what it left running ends
with it. A `ShellJob` call answers Zig's report as JSON: `status` is
`running`, `exited`, `signalled` or `killed`, with the exit code or signal and
the bytes in the output file, and `kill: true` ends the job's group. Dropping
`Jobs` ends every job still running. A job ends at its time limit, its
`timeout_ms` held to the session's limit of one hour (`Jobs::with_limit` sets
another); ShellJob then reports it `killed` with `reason: "time_limit"`, and a
job the model killed first keeps no reason. A job that ends on its own or at
its limit owes one notice, Zig's `[SYSTEM NOTIFICATION - NOT USER INPUT]` text
naming how it ended and the last 2 KiB of its output in whole characters:
`notice_waiting` asks, `take_notice` joins every owed notice into one and marks
them paid, and the callback given to `set_ready` runs each time a job ends, after its end
is visible and with no lock held, so it may call back into `Jobs`. A
job the model or the session killed owes none.

ShellJob's `wake_on` sets a one-shot rule on a running job: `Jobs::set_rule`
compiles `.*(?:pattern).*` with `oxap_validation::re2`, the RE2 subset Zig's
`re2` module accepts, and refuses one it does not with `InvalidWakePattern`,
as it does `wake_on` beside `kill: true`. The copier scans each line written
past the offset the model has seen; a line longer than 64 KiB is skipped, an
unended last line is matched when the output ends, and, as Zig's `re2`
reads them, a line with a byte over 0x7F is matched with each such byte read
as `?` unless the pattern names one of the Unicode-17 scripts it handles. The first match owes a wake,
Zig's text with the line and up to three lines either side, which
`take_notice` delivers beside any end notice; the rule then ends, the seen
offset moves past the lines shown, and the ready callback runs on a thread of
its own, so it may end the job whose output woke it. A job that
has ended takes no rule (`wake_rule_set: false`), and a killed job's wake is
never delivered.

`Jobs::tasks` and `tasks_for_call` snapshot each job as Zig's `Task`: its id,
the tool call that started it, a status of running, completed (exit 0),
failed (another exit, a signal, or its time limit) or cancelled, the cause of
its end (finished, expired, cancelled by the host or the model, or the
session closing), and the order it ended in, from 1. `cancel_task` is the
host's cancel: it ends a running job and waits for it, answering whether this
call cancelled it.

A session's foreground `Shell` (`execute_in`) runs to the job limit rather
than 30 seconds, and one still running past the foreground budget (5 seconds,
`with_foreground_budget`) moves into a job through `Jobs::adopt`: the call
answers at once with the job's id, its output path and the last 4 KiB it has
written, and the job's end is reported as a notice. A `timeout_ms` within the
budget keeps the command in the foreground. `begin_run` marks a new run, and
`end_moved` is that run's cancel: it ends every command the run moved into a
job, and one that moves after the cancel, with no notice. Explicit background
jobs and jobs other runs moved keep running. Not ported yet: the details JSON
of a background start.

`permission` is the permission engine, held to
`zig/src/tools/permission.zig`. `Engine::evaluate` answers `Allow`, `Deny` or
`Prompt` for one call. The operation is the declared one or, when unknown,
inferred from whole alphanumeric tokens of the tool name. A read inside the
workspace is allowed and a write there prompts; either is denied outside it,
and so is one naming a `workspace_root` outside the session's root. A
destructive shell command (`rm -rf /`, `mkfs`, a fork bomb) is denied, a bare
`echo` with no shell control characters is allowed, and anything else prompts,
as does arguments JSON that will not parse or repeats a key. Paths are
normalized lexically with Zig's limits of 128 segments and the platform's path
length.

`Engine::approve` turns a `Prompt` into an answer from the approver given to
`with_approver`, and rejects when there is none. An `ApproveAlways` or
`RejectAlways` for a read or write with a path, or a shell call with a command,
is remembered and saved to the file `Engine::open` loaded, in Zig's
`{"decisions":[...]}` shape, so both runtimes share one
`~/.oxap/permissions.json` (`home_permissions_path`). A remembered answer is
consulted after the destructive and `workspace_root` checks and before the
default policy. An always answer with no scope, or one that cannot be saved,
answers once. A save holds a lock on `permissions.json.lock`, reads the file
again and changes only the rule being answered, so sessions sharing the file
keep each other's answers and an answer removed from it stays removed. The
saving session then answers from what it read. Zig does not do this yet: it
writes back the list it loaded at start, and keeps an answer it could not save
until the session ends.

`process` runs one command for the shell tool, held to
`zig/src/tools/process_runner.zig`. `run` starts it in its own process group
with stdin closed, in the given directory, filling in `HOME`, `USER` and
`LOGNAME` from the user database when the environment lacks them and leaving
out every variable ending `_PROVIDER_SERVICE_TOKEN`, so no token, whatever
its prefix, reaches it, as `drafts/provider-http.md` requires. It returns
the exit status with stdout and stderr once the leader has exited and the
pipes have closed, or gone quiet for one 100 ms poll, so a background writer
holding a pipe does not hold the run. A timeout, a cancel, or more than 16 MiB
on either stream is an error. However the run ends, the whole group gets
`SIGTERM`, and `SIGKILL` 50 ms later if any of it is still there.

`run_with_budget` is that run with a foreground budget, as Zig's
`runWithBudget` does. Once the budget passes it checks the leader once more:
a leader that has exited is `Outcome::Finished` with whatever its pipes yield
in one more 100 ms drain, and one still running is `Outcome::Moved`, carrying
the leader, both pipes and the output read so far, with its group left
running. The caller owns it from there; `Moved::end_group` sends the group
the same `SIGTERM` and `SIGKILL`. A budget of zero hands over without that
last check. `run` is `run_with_budget` with no budget.

`registry` is the tool registry, held to `zig/src/tools/registry.zig`. An
`AgentTool` carries a tool's definition, label, short description, declared
permission `Operation` and the function that runs its arguments.
`Registry::register` refuses a name already held with `DuplicateTool`,
`replace_or_register` swaps a held tool in place, `resolve` finds one by name
and `list` keeps registration order. `default_tools` gives Zig's `Shell`,
`Read`, `Edit` and `Write`, declared `Shell`, `Read`, `Write` and `Write`.
`to_tool` is the definition the model sees: the short description when there
is one, as Zig's `toTool` sends it, and `run` answers a call as `execute` does.

`mcp` is the stdio transport of the MCP bridge, held to
`zig/src/tools/mcp_bridge.zig`. A `Session` launches its server on the first
request or notification, with only the environment its `ServerConfig` lists
and stderr discarded, and speaks newline-delimited JSON-RPC over its stdin and
stdout. `request` numbers requests from 1 and returns the first response that
carries its id, after answering every complete line read with it: a `ping`
gets an empty result, any other request from the server gets `-32601 Method
not found`, and a partial line waits for the next request. A line that is not
a JSON object is `InvalidResponse`, a closed stdout `Closed`, and a timeout,
when one is given, `Timeout`. A request already cancelled starts nothing; one
cancelled in flight sends `notifications/cancelled` naming its id. Dropping
the session closes stdin and gives the server 100 ms to exit, then `SIGTERM`,
then after another 100 ms `SIGKILL`.

`mcp::bridge` is the discovery half of the same Zig bridge. `Bridge` takes a
config that is an array of servers or an object holding one under
`mcp_servers` (an object without it adds nothing); each server needs a string
`name` and `command`, and its optional `args` and `env` must hold strings. One
malformed server refuses the whole config with `InvalidConfig`. `discover`
sends each server Zig's `initialize` (protocol `2024-11-05`, client `oxap`),
then `notifications/initialized`, then `tools/list` until no `nextCursor`
comes back, giving each call 5 seconds. Like Zig, it stops after 100 pages, so
a server that never stops paging cannot hold discovery forever. An `error`
answer is `ServerError`; a missing `result`, a tool that is not an object or
has no string `name`, a cursor that is not a string, or a 101st page is
`InvalidResponse`. Each tool becomes an
`McpTool` named `mcp_<server>_<tool>`, every byte that is not an ASCII letter
or digit turned into `_`, with `_2`, `_3`… appended when the name is taken. It
is `Destructive` only when the server sets `destructiveHint: true`, in
`annotations` or at the top level, and `External` otherwise. A missing
description is `MCP tool` and a missing `inputSchema` is `{"type":"object"}`.
An HTTP server supplies `endpoint` in place of `command` and negotiates
protocol `2025-03-26`.

`Bridge::from_attachments` prepares a fresh bridge and source descriptors from
resolved OXAP `session.open` attachments. Hosts apply their transport admission
policy before calling it. A process starts with explicit `NAME=value` entries
and values looked up from the host's allowlist for bare `NAME` entries. An
attachment that names an environment variable twice is refused. A
remote must match the operator configuration by id and HTTP endpoint and uses
the configured headers. The bridge reports the attachment id for each
discovered tool through `source_for_tool`. The host can admit its remaining
session inputs before calling `discover` to start the servers.

`Bridge::call` runs a discovered tool by its `mcp_…` name: it sends
`tools/call` with the server's own tool name and the arguments re-encoded as
compact JSON, and waits without a timeout, honouring the cancel check. A
JSON-RPC error carrying a message comes back as an error result holding that
message. Otherwise the result's `content` becomes one text part, items joined
by newlines, a text item contributing its `text` and anything else
`[non-text MCP content]`; when that is empty, the text is the
`structuredContent` as JSON, or failing that the whole result. `isError: true`
marks the result an error. An unknown name is `UnknownTool`, arguments that
are not JSON `InvalidArguments`, an error with no message `ServerError`, and a
result that is not an object `InvalidResponse`. Both pieces of JSON the bridge
writes, the re-encoded `tools/call` arguments and that fallback text, list
object keys in sorted order, where Zig keeps the order the model or server
sent.

`mcp_http` is the HTTP transport of the MCP bridge, held to
`zig/src/tools/mcp_http.zig`. `call` sends one POST or DELETE with `Accept:
application/json, text/event-stream`, the session's `Mcp-Session-Id`,
`MCP-Protocol-Version: 2025-03-26` once the session is initialized, the
configured headers and, given access, `Authorization: Bearer`; with either of
the last two, redirects are not followed. A 2xx reply's `Mcp-Session-Id` is
returned as the session, and its JSON body, read up to 4 MiB, must carry the
request's id. A 401 comes back `unauthorized` with its `WWW-Authenticate`
challenge when it has one or access was sent, and is otherwise `HttpFailure`
like any non-2xx. The exchange runs on its own thread over one shared client,
checked every 50 ms, and a timeout or cancel returns at once. The thread holds
the call's timeout too, so a timed-out call closes its connection by the same
deadline; a cancelled call with no timeout keeps its thread and connection until
the server answers or closes, where Zig cancels the request. The transport also handles event streams, background notifications and the
session's closing DELETE.

`mcp_oauth` is MCP OAuth metadata discovery, held to
`zig/src/tools/mcp_oauth.zig`. `discover` reads `resource_metadata` from a
`Bearer` challenge, fetches the protected resource document, requires its
`resource` to be the endpoint, then fetches the first authorization server's
`/.well-known/oauth-authorization-server` document and requires its `issuer` to
match and S256 PKCE when methods are listed. Every URL must be https, or plain
http on loopback when the endpoint itself is loopback; fetches follow no
redirect, stop at 5 seconds and refuse bodies over 256 KiB. The scope is the
challenge's, else `scopes_supported` joined by spaces.
The CLI distinguishes failed HTTP requests and statuses from malformed JSON,
duplicate fields and invalid response objects without printing response bodies.

`mcp_oauth_login::login` is the sign-in of `zig/src/tools/mcp_oauth_login.zig`.
An `initialize` POST must answer 401 with a challenge, which `discover` reads.
It registers a public client (`token_endpoint_auth_method` `none`) with the
redirect of a loopback `CallbackListener`, shows the authorization URL with an
S256 challenge, `state` and `resource`, waits for the code and exchanges it
with the verifier for a Bearer token. It returns the credentials without
storing them and without a `Debug` impl, so no token reaches a log.
Run `oxap-rust-hub auth mcp-login --endpoint <url>` and open the URL it prints.
The CLI prints `authenticated` after `CredentialStore::login` saves the login
under `mcp:<endpoint>` in the same store and entry format as Zig.
The HTTP bridge prefers configured Authorization
headers. Otherwise it refreshes an expired stored login before sending, or
refreshes and retries once if the server rejects its Bearer token. If no
credentials were sent, a 401 Bearer challenge triggers metadata discovery.
The bridge reports invalid metadata or refuses the request until sign-in.
Both renewal paths
persist the refreshed credentials before using them. macOS saves to the shared
Keychain service `ai.hyperneo.oap`. Before renewing a file-backed login on
macOS, Rust checks that the shared Keychain item is absent and saves the login
there. A read error blocks file-backed renewal on macOS. Linux uses the
shared auth file for login and renewal.
