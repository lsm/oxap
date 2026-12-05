# Pi coding agent v1.6.0 mapping ledger

This pin extends the [v1.5.2 ledger](pi-v1.5.2-mapping.md). Tag `v1.6.0` in https://github.com/earendil-works/pi resolves to commit `faac585884ae2c013a6b1400f3e9e77f10b34bac`, tree `7b395e942aa81ffe0dba09ae2939184c200e4d3b`.

GitHub release metadata gives SHA-256 `ef77dbe4379b3bdeb425a1e1b862fa3c915c255000dfe4965c98eee96a5765d1` for `pi-linux-x64.tar.gz` and `6429287b7ae98d726ec577815d14fd680e7c587e89ecc5153b4a145dc4adba33` for `pi-darwin-arm64.tar.gz`. These artifacts were not downloaded or run.

The RPC types, JSON event conversion, agent types and RPC entry sources are unchanged. RPC mode now subscribes before binding extensions so startup events can reach the client, and session replacement uses the runtime's rebind callback. Diagnostics after rebind go to stderr. The adapter starts Pi with extensions disabled. Source comparison does not prove all runtime ordering unchanged. Agent session changes include restoring deferred tools and extension bindings, and session manager changes stream cleanup and cancellation while listing sessions. CLI argument changes are help text for provider environment variables.

The corpus carries v1.5.2 cases with their original provenance and updated OAP revisions. Its manifest records the current reviewed source blobs. No v1.6.0 process, credentials or model call was used for this comparison.

| Source | Git blob |
| --- | --- |
| `packages/coding-agent/src/modes/rpc/rpc-types.ts` | `7fc71516aebb8b68ea019f1df4eef966eeaa17c7` |
| `packages/coding-agent/src/modes/rpc/rpc-mode.ts` | `adcd6adefb85a665a80859d3ebfbaeadeb56f0aa` |
| `packages/coding-agent/src/core/agent-session.ts` | `6a89c5b4133628bf1b39483b7af35d7fb6c26833` |
| `packages/coding-agent/src/core/session-manager.ts` | `2420f8a72d80478888e0cb8bad2370be11f9cc3d` |
| `packages/agent/src/types.ts` | `24bdd7531caf7035653255acab9c04e0ef5f485f` |
| `packages/coding-agent/src/rpc-entry.ts` | `11059a8d47f6d4f22469802f8dca0a6af6c8db88` |
| `packages/coding-agent/src/cli/args.ts` | `bf38841d2f052acbcb252f7c612cad3be39755e3` |

## Session-start tool selection

The [tool selection probe](pi-session-tools-probe.py) checked the pinned
darwin-arm64 archive against the catalog digest and drove Pi RPC against an
isolated loopback model endpoint. It observed the tools in the outgoing model
request. Defaults were `bash,edit,read,write`. `--tools read,mcp__` sent only
`read`, `--exclude-tools bash,write` sent `edit,read`, and `--tools ""` sent
no tools. `--tools r*` selected `read`, confirming that passing a pattern as
an exact OXAP tool name changes its meaning.

The pinned `AgentSession` filters the MCP registry with a plain allowlist only
when it is empty or contains an entry starting with `mcp__`. The bare
`mcp__` entry activates that filtering and cannot name a built-in tool or a
namespaced MCP tool. The SDK applies `excludeTools` after its default tool
selection. The CLI trims and splits entries on commas, and leading plus or
minus entries are modifiers in a `--tools` list. The RPC command table has no
tool-selection command.

The adapter refuses pattern and modifier syntax in portable tool names and
refuses a portable choice if configured Pi arguments already select tools.
For adapters with native reopen, the private binding saves the exact choice
and passes it to the next launch. Legacy bindings without a choice still
load normally.

With a local two-tool server and Pi's built-in MCP extension explicitly
enabled for the probe, naming `mcp__fixture__first` exposed that tool alone.
Including the redundant bare marker produced the same single tool.
`--tools read,mcp__` exposed only `read`. With the adapters' normal
`--no-extensions` posture, Pi exposed no MCP tools from that configuration.

## Session-open skill selection

The [session skills probe](session-skills-probe.py) drove `get_commands` over
RPC with two skills and the adapters' `--no-extensions` posture. Both skill
commands appeared by default. `--no-skills` removed both. Adding `--skill` with
one file path restored just that skill. Supplying its name in place of a path
restored neither.

The `skills` array in the agent settings excluded one skill when passed its
exact file path, while an exclusion by its declared name left both present.
These [resource settings](https://github.com/earendil-works/pi/blob/v1.6.0/packages/coding-agent/docs/settings.md#resources)
edit shared discovery configuration. A command-line allowlist of paths would
require discovering and reloading the remaining skills. The pinned CLI and RPC
command table provide no session-open exclusion by skill name, so leave
`session.skill_selection` unadvertised.

The probe verified the darwin-arm64 release archive digest and CLI version.
All six launches returned one RPC reply and exited 0 without credentials.
