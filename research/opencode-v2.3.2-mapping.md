# OpenCode v2.3.2 mapping

The `v2.3.2` tag of https://github.com/anomalyco/opencode resolves to commit
`c0ad18b402eb2827fc1ee71c171b1177b3fc02d1`, tree
`65afb3b625ddcfa549b9fa274be37529731ba880`. The adapter targets the HTTP and
session event surface described by the previous ledgers, not the entire server.

The release archives and extracted binaries were hashed independently:

- Linux x64 archive: 122641607 bytes, SHA-256 `563b5d663637226b6e3bb4bb6803281bc39b0d2cd88db06d674b6420aab009b0`; binary: 252848304 bytes, SHA-256 `e6543f6e5c39c40971ba38afd1819ac852c29ac735b5a89065d3d148d47f27ad`.
- macOS arm64 archive: 109126744 bytes, SHA-256 `31ab5a06a29edc7e49b895f35c2b64ebfe7c7f0437b0f2581b006efcd79fee1a`; binary: 225750880 bytes, SHA-256 `635c523002b6eaf897597facba703729794cb07bdb59044d5e173b07b77ff934`.

## Compared surface

The pinned source blobs for `session-event.ts`, `session-inbox.ts`,
`session/execution.ts`, `groups/session.ts`, `handlers/session.ts`, and
`core/src/session.ts` are respectively `ee3a2393f757623e53e82a6a3be51d13b547e319`,
`16e900189369130b6ed690b82866fc09f1006c81`,
`5e99b7ee54c8e1ee39bfd720fe810c18dacfb592`,
`1ac6b5bb460ac443f6f4c214129c0f212764581a`,
`6092f5f19e602c21c181409407ea484ce1d57829`, and
`e0be028543e783bd3ec0d90cc7c1570de74e905e`.

Against v2.2.7, the inbox schema and session HTTP handler are unchanged. The
session API group adds a description of child sessions but no field to its
create request. The event inventory adds durable `session.step.first-token`
with the session and assistant message IDs; the adapters admit it and record
no OXAP projection for first-token timing. The step failure decoder also
reads the optional `data.error.retryAfterMs` found on rate-limit frames. A
non-null `data.retryAfterMs` takes precedence, including zero. The adapters
project the chosen delay as `retry_after_ms` on the terminal `run.failed` when
that step supplies the failure. The assistant message schema adds an
optional `time.firstToken`; Go's history and recovery readers tolerate that
additional field and do not project it.

Execution now binds a job generation before publishing the started event,
commits a subagent report alongside terminal settlement, and delivers that
report to the parent through a synthetic inbox item after the commit. Parent
wakeup is conditional, and interrupt and deletion coordination changed. These
are meaningful scheduling changes, not proof that all execution traces are
unchanged. Existing Go and Zig reducers classify non-user inbox items separately
from prompted runs. Child output is not projected as a separate OXAP run by this
adapter. The exact timing and cancellation behavior of a live subagent run has
not been exercised at this release.

## Submission refusals

A submit request requires a session ID and exactly one user text message.
Go and Rust distinguish unsupported roles and structured content from an
invalid request shape. Zig currently reports invalid submission for both.

Rust's lifecycle reducer projects an unsolicited native inbox cancellation as
`run.failed`. An OXAP `run.cancelled` event requires an accepted cancel
exchange under Decision 0002. The Go and Zig reducers currently project a
matching inbox cancellation directly as `run.cancelled`.

## Corpus and process evidence

The v2.2.7 corpus is retained as a floor with its original native frames and
source provenance; its expected OXAP revision is updated to the descriptor
served by the current adapter. The v2.3.2 corpus is a synthetic adaptation of
those cases, with provenance referencing the compared v2.3.2 source blobs. It
adds a constructed first-token observation; it is not a recorded v2.3.2 prompt
or subagent trace. The catalog's `corpus_from` records the older origin of the
inherited examples.

A credential-free Linux x64 process probe of the candidate merged with main
initialized OXAP and opened a session against the v2.3.2 binary. The endpoint
exited 0; the server exited 143 after deliberate termination. The probe did not
submit a prompt, so model execution, tool output and subagent behavior remain
unverified against a live process.

## Skill discovery probe

The pinned `skill.list` route is `GET /api/skill`. It returns
`{location, data}` for the directory selected by `location[directory]`. The
probe retrieved a different project fixture from each of two locations.
Both fixtures returned an ID, name, description, path and content. The
manual-only fixture also returned `autoinvoke: false`, from its
`disable-model-invocation: true` frontmatter. The default fixture omitted
`autoinvoke`. Neither had an `enabled` field.

A session created in the second location retained its `skill` deny rule in
the create reply. The same location's skill list still returned the denied
skill with the same fields. The list has no session argument. It exposes
registration and optional automatic invocation metadata. The
[pinned skill service](https://github.com/anomalyco/opencode/blob/c0ad18b402eb2827fc1ee71c171b1177b3fc02d1/packages/core/src/skill.ts)
evaluates skill permissions separately from listing. The route alone
cannot supply the effective `enabled` value required by
[design step 12](../docs/design/session-tools-and-skills.md#pull-requests-in-order).

The [probe](opencode-skills-probe.py) ran against the macOS arm64 binary
with the recorded SHA-256. It exited 0 after checking the three skill reads
and session creation. OpenCode exited 143 after deliberate termination.
Linux and model execution were outside this probe.

OpenCode `skills.list` remains unadvertised. A future native-permission
probe could check whether the session and agent rules can supply effective
skill enablement.

## Tool catalog and selection probe

The pinned [OpenAPI document](https://github.com/anomalyco/opencode/blob/c0ad18b402eb2827fc1ee71c171b1177b3fc02d1/packages/protocol/openapi.json)
has no tool catalog route. Authenticated GETs to `/api/tool`,
`/api/tool/ids`, `/api/experimental/tool` and `/api/experimental/tool/ids`
all returned 404 on the pinned process. `GET /api/mcp` and `GET /api/agent`
returned 200. The schema gives MCP server status and agent permissions, but
neither response schema lists tools.

`PATCH /api/session/{sessionID}` accepted a `bash` deny rule with HTTP 204.
The rule remained in both subsequent session reads. The prompt request
schema has no tools or permissions field. This shows a persistent session
permission setting. A per-run tool switch and a listing were not established,
so OpenCode tool selection remains unadvertised under
[design step 12](../docs/design/session-tools-and-skills.md#pull-requests-in-order).

The [probe](opencode-skills-probe.py) ran with `--tools` on the pinned macOS
arm64 binary and exited 0. The server exited 143 after deliberate
termination. Linux, live MCP tool enumeration and model execution were
outside the probe.

## Rust session submit subset

The Rust session accepts idle automatic text submits and one queued prompt.
A queued prompt starts on its own native inbox delivery. If that delivery
arrives before the preceding running prompt's terminal, Rust settles the
preceding run with inferred provenance. The Rust session streams reasoning
and text and keeps the completed parts in arrival order. It projects
native tool requests, starts, progress and outcomes. Permission interactions
are pending. A prompt exchange with no matching receipt returns a queued
admission, settles the reserved run with one failure, and makes the session
unusable, as in Go and Zig.

Adding native `run.streaming` changes the Rust capability revision suffix from
`-queue` to `-stream`. Go and Zig use the bare catalog revision for their
broader descriptor, which also advertises native streaming. Rust's suffix
gives its smaller descriptor a distinct revision. Clients with a cached
`-queue` revision need to fetch the descriptor again before citing it.

Adding native `action.tools` changes Rust's revision suffix from `-stream`
to `-tools`. Go and Zig keep the catalog revision for their broader
descriptors. Rust reports the server as execution owner for these actions.

Rust omits tool progress from forced action failures and cancellations as
required by the action schema. Go and Zig can retain the last progress
value when forcing those terminals.

Rust now sums native completed-step token and cache counts, reports step
cost with the run terminal, and preserves the step failure message and retry
delay when execution settles. Go and Zig additionally summarize usage-limit
response bodies. Rust currently reports the native error message directly.
