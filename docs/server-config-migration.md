# Migrate to a server configuration

Run `oxap serve --config server.json`. The document can be JSON or the
supported YAML subset. Each top-level service section selects its binding.

| Previous command | Service config |
| --- | --- |
| `oapx serve agent --stdio` | Set `agent.stdio: raw` and select a type `oxap` entry from `agent.adapters` with `agent.adapter`. |
| `oapx serve agent --backend NAME --config registry.json` | Set `agent.stdio: raw` and `agent.adapter: NAME`. Copy `adapters` and `tool_sources` from the registry into `agent`. |
| `oapx serve provider --stdio` | Set `provider.stdio: raw`. |
| `oapx serve provider --http 127.0.0.1:6271` | Set `provider.http: "127.0.0.1:6271"`. |
| `oapx serve agent,provider --stdio` | Configure both services with raw stdio below. |
| `oxap hub --stdio --config registry.json` | Set `agent.stdio: multi_session` and move the registry entries into `agent`. |
| `oxap hub --addr 127.0.0.1:6270 --config registry.json` | Set `agent.http: "127.0.0.1:6270"` and move the registry entries into `agent`. See the [Agent Service example](../examples/agent-service.json). |
| `--session-history PATH`, `--park-after N`, `--no-save-oapx-sessions`, `--session-tool-sources DIR` | Set `agent.session_history`, `agent.park_after`, `agent.save_sessions: false` and `agent.session_tool_sources` on a multi-session binding. |
| `--model REF` | Set `model: REF` on the type `oxap` adapter entry. |
| `--specimens` | Set `provider.specimens: true` on raw Provider stdio. |
| `type: oapx`, `metadata.oapx`, Pi or OpenCode `model: oapx/<id>` | Write `oxap` in each place. The `oapx` spellings are refused or ignored. |

The SDKs generate this config for their default child and remove it after
startup. Use an `oxap` build that supports `serve --config`. The SDKs pass custom argument lists through as supplied.

```json
{
  "agent": {
    "stdio": "raw",
    "adapter": "builtin",
    "adapters": { "builtin": { "type": "oxap" } }
  },
  "provider": { "stdio": "raw" }
}
```

The raw bindings use the OXAP 0.2 wire. The `agent` and `provider` profiles route on one pipe
when both bindings are raw. The [Agent Service](../drafts/agent-service.md)
uses a separate multi-session binding and owns its stdio pipe exclusively.

The multi-session client type is available as `AgentServiceClient` in
`go/client` and `@oxap/client`. Existing client names remain valid.
