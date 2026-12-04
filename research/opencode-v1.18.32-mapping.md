# OpenCode v1.18.32 mapping ledger

Status: pin move from v1.18.29. This ledger records only what differs from
[`opencode-v1.18.29-mapping.md`](opencode-v1.18.29-mapping.md), which remains
the full mapping and is still normative for everything not restated here.

## Provenance

- Repository: `https://github.com/anomalyco/opencode`
- Release: `v1.18.32`
- Commit: `545f51d26cc39a907d2867492d498d9607ea5fa4`
- Commit tree: `b443aa2f11f402603d7911040fc9067ad65cf475`

```sh
git clone https://github.com/anomalyco/opencode.git
git -C opencode checkout 545f51d26cc39a907d2867492d498d9607ea5fa4
git -C opencode rev-parse HEAD 'HEAD^{tree}'  # 545f51d..., b443aa2...
git -C opencode describe --tags               # v1.18.32
```

Release artifacts, fetched with `gh release download v1.18.32 -R
anomalyco/opencode`; the archive digests match the release's own asset
digests:

| Platform | Kind | Name | SHA-256 | Bytes |
| --- | --- | --- | --- | --- |
| linux-x64 | archive | `opencode-linux-x64.tar.gz` | `3046e0404fdc60fb80307e7a47824ba07477364178a4d09baa8548496dd6d43b` | 60608353 |
| linux-x64 | binary | `opencode` | `513f500a1a5ea1dc7d865547ac87b32a8936334e8d5abd5b3ff585c45a170080` | 185165952 |
| darwin-arm64 | archive | `opencode-darwin-arm64.zip` | `fa643f93401c13508d8d513780e54ce9cc01203d501114be9b88d62408b8101f` | 46299070 |
| darwin-arm64 | binary | `opencode` | `a3c45d4e1d6620b436851f1ef6b25c71befcf06a382e279a1eb1c2196424395e` | 144602594 |

## Wire difference against v1.18.29: none

Source. `git diff --stat v1.18.29 v1.18.32` touches 160 files under
`packages/`. Of the inspected sources the v1.18.29 ledger names, only
`packages/server/package.json` changed, and only its version string.
`git ls-tree -r` over `packages/schema/src`, `packages/protocol/src`,
`packages/server/src`, `packages/core/src/session` and
`packages/cli/src/commands/handlers/serve.ts` lists the same 140 blobs at both
tags. The six blobs each corpus case cites are byte-identical:

| Member | Path | Blob |
| --- | --- | --- |
| `session_event_blob` | `packages/schema/src/session-event.ts` | `3a559c3e38a401218ac36e3f79051172df4dbe3d` |
| `session_input_blob` | `packages/schema/src/session-input.ts` | `40babac105f66671baeb59679e275f6536a5ae26` |
| `session_delivery_blob` | `packages/schema/src/session-delivery.ts` | `9b678dabf9f910b173f2b2cfddebacbd11922264` |
| `session_group_blob` | `packages/protocol/src/groups/session.ts` | `8ce85ef79686dd5f448c9b31a9416c22608e7665` |
| `server_handler_blob` | `packages/server/src/handlers/session.ts` | `5b7d354b04fc32567e41582e6a8e74537be6e57d` |
| `core_session_blob` | `packages/core/src/session.ts` | `2dabfb2d6fba2eeff6306abcae0f5fb8c99b6f13` |

The HTTP API groups are generated from `packages/protocol`, so the route set,
the SSE event inventory and the OpenAPI surface are unchanged with them.

Changes outside that boundary, none of which the adapter reads:

- `packages/opencode/src/server/routes/instance/httpapi/middleware/error.ts`
  maps `ConfigErrorV1.RemoteAuthError` to a 400 JSON body. This is the legacy
  instance API, not the `/api/session` routes, and only on a remote-config
  auth failure.
- `packages/opencode/src/session/message-v2.ts` narrows which Bedrock models
  receive image attachments; provider-side, not wire.
- ACP service changes (`packages/opencode/src/acp`); the ACP adapter is a
  different boundary with its own pin.
- Provider SDK dependency bumps, console, web, stats, TUI and desktop.

Live probe (2026-09-24, darwin-arm64 binaries of both tags, `opencode serve`
on loopback with an empty `HOME`, no credentials). Both tags answered
identically:

- `GET /api/health` → `{"healthy":true}`
- `POST /api/session` with `{}` → `{"data":{…}}` session record
- `GET /api/session/<id>/event` on a silent session → no status line within 3s,
  the deferred-header behaviour the v1.18.29 live-gate finding records
- `POST /api/session/<id>/wait` → 503
  `{"_tag":"ServiceUnavailableError","message":"Session wait is not available
  yet","service":"session.wait"}`
- `POST /api/session/<id>/interrupt` on an idle session → 204
- `GET /api/session/active` → `{"data":{}}`

`GET /openapi.json` and `GET /api/openapi.json` on the served process return
the web app's HTML at both tags, not the spec, so the OpenAPI comparison rests
on the source tree above.

The gated server test passes against the pinned darwin-arm64 binary:
`OAP_OPENCODE_INTEGRATION=1 OAP_OPENCODE_BIN=<abs> OAP_OPENCODE_SHA256=a3c45d4e…
OAP_OPENCODE_TAG=v1.18.32 go test -run TestOpenCodeServerIntegration
./go/adapter/opencode/`.

## Corpus

`fixtures/adapters/opencode-v1.18.32/` carries every one of the fifteen cases
forward from `opencode-v1.18.29/`. No case was re-recorded:

- Each `native.jsonl` and `mapping.json` and `omissions.json` is byte-identical
  to v1.18.29. The wire did not change for any case, by the blob identity
  above, and none of these files names a version.
- `manifest.json` and each `case.json` name the new tag, commit and commit tree.
  The cited blobs are unchanged because the files are.
- Each `expected-oxap.json` differs only in `endpoint.version` and
  `capability_revision`, which the adapter derives from the catalog.

The v1.18.29 native lines were not live recordings either; they are the
normalized frames that ledger's corpus plan describes, and they stay so.
A provider-backed live recording still needs a model credential, which no gate
passes to a child.

## Capability revision

The advertised surface is unchanged. The revision moves only because the
endpoint version does (Decision 0033): `opencode-v1.18.32-oap-v2`. The `-v2`
suffix is kept to say the descriptor content is the same as
`opencode-v1.18.29-oap-v2`. Since the endpoint journals every served session,
`oapx serve agent --backend opencode` serves this same descriptor under this
same revision, so the version carries no `oapx_capability_revision`.

## Adapter changes

None in either tree. Both read the tag, commit, tree and revisions from
`harnesses/opencode.json`. The Go goldens in
`go/adapter/opencode/testdata/port-{goldens,scenarios}.json` were re-recorded
with `OAP_UPDATE_OPENCODE_PORT_GOLDENS=1`; they differ only in the version and
revision strings.

v1.18.29 is retired: its corpus directory is removed and this ledger's
predecessor remains.

## Model-provider settings at this pin

OpenCode names a model provider in its config file (`opencode.json`, or
`.jsonc`) under `provider.<id>`, and `model` names the model as
`<provider>/<model>`. An `apiKey` or `baseURL` may be written as `{env:NAME}` or
`{file:path}` so the file carries a reference rather than a secret.

| Key | What it sets |
| --- | --- |
| `provider.<id>.options.baseURL` | the provider's base URL, for a proxy or a custom endpoint |
| `provider.<id>.options.apiKey` | the provider's key, the generic option every provider takes |
| `provider.<id>.npm` | the AI SDK package the provider loads through |
| `provider.<id>.api` | the wire the provider's models speak |
| `provider.<id>.env` | the environment variables the provider reads its credential from |
| `provider.<id>.models` | the provider's model list, replacing the catalog's |
| `provider.<id>.whitelist`, `.blacklist` | which model ids the picker shows |

The schema is `ProviderConfig` at
`packages/core/src/v1/config/provider.ts` at this pin, still the v1 shape that
`packages/core/src/v1/config/migrate.ts` migrates forward; it carries `apiKey`
and `baseURL` under `options` and a free-form rest, so a provider-specific
option is not a closed set. Documented at
[providers](https://opencode.ai/docs/providers) and
[config](https://opencode.ai/docs/config), which track the current release
rather than this pin.

`env` names the same variables the shared dataset publishes per provider, and
`/connect` stores a credential in `~/.local/share/opencode/auth.json` instead.
So a row's key can be delivered either as the environment variable the provider
documents or through the stored file, and the two are the same setting read from
two places.

## Session reload at v1.18.32

Decision 0039's evidence table cites this ledger for the OpenCode row. Every
line below is read from the source at this pin's own commit
`545f51d26cc39a907d2867492d498d9607ea5fa4` — the same commit and tree as
*Provenance* above, and the blobs cited here hash to the values recorded there
(`git hash-object` on each: `handlers/session.ts` `5b7d354b04fc…`,
`groups/session.ts` `8ce85ef79686…`) — and the last paragraph says what that
does and does not establish.

**The store is one SQLite file, and a missing one is not an absence.**
`Database.path()` (`packages/core/src/database/database.ts`) is
`join(Global.Path.data, Flag.OPENCODE_DB)`, defaulting to `opencode.db` and
becoming `opencode-<channel>.db` for a non-default installation channel;
`Global.Path.data` is `xdgData/opencode` from `xdg-basedir`
(`packages/core/src/global.ts`), with the home overridable by
`OPENCODE_TEST_HOME`. Opening a store that is not there applies
`DatabaseMigration`'s migration list against a `migration` bookkeeping table
created `IF NOT EXISTS`, so an empty store appears on demand — a reattach
against a deleted database and one against a session that never existed are
the same answer.

**A reload restores the messages *and* the configuration, from two routes.**
`GET /api/session/:sessionID` returns the record and
`GET /api/session/:sessionID/context` returns the messages
(`SessionStore.context` → `SessionHistory.load`), with
`GET /api/session/:sessionID/history` alongside and
`GET /api/session/:sessionID/message/:messageID` for one message. The record
(`SessionSchema.Info`, built by `fromRow` in
`packages/core/src/session/info.ts`) carries `id`, `projectID`, `title`,
`parentID`, `agent`, `model {id, providerID, variant}`, `cost`, a token
breakdown, `location {directory, workspaceID}`, `subpath`, `revert` and
`time {created, updated, archived}`. So a reattach learns the model and its
provider, the agent, and the working directory the session actually ran under
— not the resumed process's defaults — which is what 0039's reopen reply has
to declare as `recovery.recovered`.

**The not-found is typed, so nothing has to be manufactured.** `SessionStore.get`
is a single `select … where id = ?` and answers `undefined`; the server
handler turns that into `SessionNotFoundError` (tag `Session.NotFoundError`),
and a message that is not there into `Session.MessageNotFoundError`. An
adapter can therefore carry `unknown_session` from the wire rather than infer
it. Hermes' own store is typed the same way: `_resume_locate` answers `4007
session not found` for a profile that holds neither the row nor a stranded
donor (`research/hermes-v2026.9.24-mapping.md`, "Session reload at v2026.9.24",
the store's not-found paragraph). Of the seven harnesses read at their pins,
three type their own absence — that one, this one, and DeepSeek's
(`SessionPersistenceNotFoundError`) — and four do not: pi's discovery answers
`null`, the ACP spec says nothing, Codex's reload ledger records `-32602
invalid_request` and calls that "not a not-found code", and Claude Code's answer
is unrecorded. The inference is what those four need, and two of them need a
fixture before it can be said either way.

**What a reattach would call, and what the adapter calls instead.** The session
group (`packages/protocol/src/groups/session.ts`) carries seventeen routes:
`session.list` (`GET /api/session`, cursor-paged, default limit 50),
`session.create` (`POST /api/session`), `session.active`, `session.get`,
`session.context`, `session.history`, `session.events`
(`GET /api/session/:sessionID/event`), `session.message`, `session.switchAgent`,
`session.switchModel`, `session.prompt`, `session.compact`, `session.wait`,
`session.interrupt` and the three `session.revert.*` stages — seventeen
`HttpApiEndpoint`s in the group, counted rather than estimated. The
Go adapter uses **six** of them, and the port goldens in
`go/adapter/opencode/testdata/port-goldens.json` name every request it makes:
`POST /api/session`, `POST /api/session/:id/prompt`, `POST
/api/session/:id/interrupt`, `GET /api/session/active`,
`GET /api/session/:id/history?after=&limit=`, and `GET
/api/session/:id/event` — with and without `?after=`, which is the seventh
URL in the goldens but the same route. So it already reads a live session's
history and its event stream — a reload *of a session the server still holds* —
and what it never calls is the part a reopen needs: `session.list`,
`session.get` (the record that carries the model, the agent and the directory)
and `session.context`. It writes no binding, and `Resume` in
`go/adapter/opencode/session.go` is keyed on the adapter's own
`s.runs[RunID]`, so it replays a run *this process* still holds and is not a
reattach at all. A reopen after a restart would therefore come back empty
rather than refusing, which is the gap 0039's binding record has to close.

**Two answers a reattach must be ready for, both already recorded above from
the wire.** `POST /api/session/:sessionID/wait` on an idle session answers
`503` (`session.wait not yet`), and `GET /api/session/:sessionID/event` on a
silent session produces no status line within three seconds — so "the session
exists but is not running" is a state this store expresses without a run, and
a reopen that waited for a status line would hang on it. Nothing above was
observed on a running server beyond the probes this ledger already records;
the rest is read from the source at the pin.

## Reasoning level and compaction at v1.18.32

Recorded for [Decision 0045](../decisions/0045-reasoning-level-and-compaction-policy-are-session-settings.md).
Read from the source at `545f51d26cc39a907d2867492d498d9607ea5fa4`.

**Reasoning level.** The prompt input
(`packages/opencode/src/session/prompt.ts`) takes `variant`, the name of one of
the model's variants, and the session keeps the last one used. A variant is a
model-defined reasoning preset (the model's `variants` map), so the accepted
names are per model, not a fixed enum. On the V2 route the adapter speaks,
`POST /api/session` records `model.variant` on the session it creates
(`packages/core/src/session.ts`). The runner then sends that variant on every
step (`packages/core/src/session/runner/llm.ts`), so the level is set once, at
open.

**Compaction.** `ConfigCompaction.Info` (`packages/core/src/config/compaction.ts`)
is `{auto, prune, keep: {tokens}, buffer}`. `auto` switches automatic
compaction, and `buffer` is the token reserve kept free below the window.
`OPENCODE_DISABLE_AUTOCOMPACT` forces `auto: false`, and
`OPENCODE_CONFIG_CONTENT` supplies a whole config at launch
(`packages/opencode/src/config/config.ts`). So the policy is set when the
server starts, and nothing in the session API changes it.

## Session settings in the adapter

Decision 0045's settings move the revision to `opencode-v1.18.32-oap-v3`.
`session.reasoning` is `native` with the `session_open` mode. An open's level
becomes the variant on the configured model that `POST /api/session` creates
the session with, and the V2 runner sends `session.model.variant` on every
step. A response that does not record the variant is refused, and so is a
level when no model is configured, which is always the case for the Zig port
because its config carries no model. `session.compaction.policy` is
`unavailable`: compaction is the server's own config, fixed when its operator
starts it, and the adapter attaches to a running server rather than starting
one.
