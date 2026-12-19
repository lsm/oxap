# The OXAP Go SDK

`go/sdk` is a package in the main module, not a module of its own. It uses the
combined OXAP 0.2 stdio endpoint by default:

```text
oxap serve --config <generated-server.json>
```

One child process carries profiled `agent-control-core` and `model-provider-core` envelopes. The package is named `sdk`.

## Install and connect

```bash
go get github.com/lsm/oxap@v0.2.2
```

```go
import "github.com/lsm/oxap/go/sdk"

client, err := sdk.New(ctx, nil)
if err != nil { return err }
defer client.Close()
```

The binary resolver checks `OXAP_SDK_BINARY_PATH`, then an explicitly configured path, then `OXAP_SDK_BINARY_URL` or `Options.BinaryURL` with a checksum from `OXAP_SDK_BINARY_SHA256` or `Options.ChecksumSHA256`, then local `zig-out/bin/oxap` and `zig/zig-out/bin/oxap`, then `oxap` on `PATH`. To select a binary directly, pass `&sdk.Options{BinaryPath: "/path/to/oxap"}`. A context cancellation stops the current call without closing the client; `Close` owns and reaps the child process.

## Direct model-provider inference

`client.Models` uses the provider profile's model catalog. Model refs are returned by the runtime and must be treated as opaque.

```go
model, err := client.Models.Resolve(ctx, sdk.ResolveModelRequest{
    ProviderID: "anthropic", ModelID: "claude-sonnet-4-5",
})
if err != nil { return err }

response, err := client.Provider.Complete(ctx, sdk.CompletionRequest{
    ModelRef: model.ModelRef,
    Messages: []sdk.Message{sdk.UserMessage("Write a haiku about streams.")},
    Options: &sdk.RunOptions{MaxTokens: sdk.MaxTokens(128)},
})
if err != nil { return err }
fmt.Println(response.Message.Text)
```

`client.Provider.Stream` returns a `ProviderStream` with `Next`, `Event`, `Err`, and `Close`. Provider tool definitions map to OXAP `input_schema`; a direct provider tool call is returned to the caller, not executed by the SDK.

## Agent sessions and live model switching

`client.Agent` uses the agent profile. A session can select its default model between runs, and a per-submit `ModelRef` overrides it for that run. `ListSessionModels` reads the session's effective catalog, which is distinct from direct provider discovery.

```go
sessionID, err := client.Agent.OpenSession(ctx, "my-session")
if err != nil { return err }
models, _, err := client.Agent.ListSessionModels(ctx, sessionID)
if err != nil { return err }
_, err = client.Agent.SwitchModel(ctx, sessionID, models[0].ID)
if err != nil { return err }

response, err := client.Agent.Run(ctx, sdk.AgentRequest{
    Messages: []sdk.Message{sdk.UserMessage("Hello")},
    Options: &sdk.RunOptions{SessionID: sessionID},
})
```

The client opens a session once. A later run on the same `SessionID` submits into it without reopening, so it continues the conversation, and uses the session's tools when the run names none. Tools, `ReasoningEffort`, `MaxTokens` and asking through `Permit` are fixed at open: a run that changes one fails with `unsupported_feature`. A session runs one run at a time on a client: starting another before the first stream ends or is closed fails with `agent_busy`.

`SwitchModel` changes future runs, not a run already in progress. Session IDs are opaque nonempty strings. `AttachProvider` sends the optional `session.provider.attach` extension. An endpoint that does not offer attachment refuses it with a typed `unsupported_feature` error; it does not attach implicitly. Remote provider services are a follow-up.

`AgentRequest.Tools` are provided to the session at open (`action.tools.provide`), owned by the SDK's participant `sdk`. When the model calls one, the endpoint publishes `action.call.requested`, the SDK runs the tool's `Execute` and answers with `action.call.resolve.request`: its returned string as the `result`, or its error as the `error`. A tool without `Execute` is answered with an error. The run's stream yields `ToolExecutionStart` and `ToolExecutionEnd` for every call, the endpoint's own tools included. Against an endpoint that does not advertise `action.tools.provide`, a request with tools fails with `unsupported_feature` before the open, rather than having its tools ignored. `ReasoningEffort` becomes the session's `reasoning_level` and `MaxTokens` (1 to 4294967295, else `invalid_request`) the `oxap` output limit, both at open, the output limit only on the endpoint `oxap.agent` that reads it (elsewhere `unsupported_feature`); `Temperature` and `ReasoningMinimal` fail with `unsupported_feature`, because the agent loop takes no temperature and runs minimal as low. The open also turns off the loop's `request_user_input` tool, which the SDK cannot answer. `RunOptions.Metadata` maps to submit metadata. `RunOptions.Headers` go only on a direct provider call (an agent run fails with `unsupported_feature`); the endpoint decides which headers it forwards to the provider and refuses the rest with `unsupported_feature`.

`AgentRequest.Permit` answers the endpoint's own tools. `oxap` runs its built-in `Shell`, `Read`, `Apply` and `Write` without asking by default; a request carrying `Permit` opens the session with `permission_mode: "ask"`, so every call that needs approval publishes `action.permission.requested`, and the SDK calls `Permit` with the tool's name, the request's title and its arguments, then answers with the first offered one-shot grant (`approve`, `accept`, `once`, `allow_once`, `allow`) when it returns true and the first offered refusal (`deny`, `decline`, `reject`, `reject_once`) when it returns false, which covers `oxap`, Codex and OpenCode. A permission request that reaches a run without `Permit` (an endpoint that asks on its own) is denied rather than failing the run; one offering none of those choices fails the run with `malformed_response`, since the SDK cannot tell which of its choices refuses. A host running a model over untrusted input, such as a code reviewer, should pass a `Permit` that allows only what it means to.

## Authentication

`client.Auth.ListProviders(ctx)` and `client.Auth.Login(ctx, providerID, handlers)` use agent-profile `+auth` on the same local stdio connection. URL and progress events reach the handlers. The runtime owns credentials; no login code or prompt answer travels in an OXAP envelope. A manual-code flow without host-owned input fails with `auth_input_unavailable`. `openai-codex` offers two ways at once: its URL is the ChatGPT sign-in, which returns to a `localhost:1455` callback the runtime listens on, and its instructions also give `https://auth.openai.com/codex/device` and a one-time code for signing in from any other device, which needs device code login turned on in ChatGPT's security settings (or by a workspace admin). Whichever finishes first completes the login. `anthropic` signs in through a browser on the same computer: its URL returns to a `localhost` callback the runtime listens on (macOS and Linux). Where no browser can reach that computer, give the runtime a Claude subscription token, such as one from `claude setup-token`, as `ANTHROPIC_AUTH_TOKEN` in its environment.

```go
err := client.Auth.Login(ctx, "anthropic", sdk.LoginHandlers{
    OnEvent: func(event sdk.AuthEvent) {
        if event.Type == sdk.AuthEventURL { fmt.Println(event.URL) }
    },
})
```

Go uses manual retry: a typed `*AuthRequiredError` from provider or agent calls can be followed by `Login` and one new call. Only typed `auth_required` and `credential_*` failures are classified this way; arbitrary provider errors are not.

## Configuration and compatibility

`Options` can set `Args`, `Dir`, `Env`, timeouts, logger, and binary resolver settings. The default launcher owns a temporary config through the handshake. An explicit `Args` slice is passed through as supplied.

`RequestTimeout` (30 s by default) bounds the reply to each request, including the response that accepts a run or an inference. It does not bound the events of a running agent run or provider inference: a tool or a reasoning model can be silent for minutes, so a run has no idle limit by default. Set `IdleTimeout` to give up after that long without an event; `Run` then cancels the run, as closing a stream does. Cancel the context to stop a run yourself. This matches the TypeScript SDK's `responseTimeoutMs` and `idleTimeoutMs`.

Typed failures include `*StreamError`, `*AuthRequiredError`, `*ProtocolError`, and `*AuthError`. Unsupported OXAP features carry code `unsupported_feature`.

Run `go test ./go/sdk/...` and `go vet ./...` from the repository root. Fake-host tests need no API keys; a built `zig/zig-out/bin/oxap` enables the live OXAP smoke test.


## Usage counts

Decision 0063 keeps all measurements optional. `Usage.Input`, `Output`,
`CacheRead`, `CacheWrite`, `Reasoning` and `Total` are `*uint64`: nil means
unknown, a pointer to zero means measured zero, and `uint64` maximum remains
exact. The SDK retains a reported total and never derives one from partial
counts. Serialized unknown fields are omitted.

This changes `Input` and `Output` from `int64` to `*uint64`, and the other
count pointers from `*int64` to `*uint64`. Check nil before dereferencing, and
use unsigned values when constructing a measurement. Provider and agent
unary and streaming APIs reject present null, negative, malformed and
out-of-range usage with `*ProtocolError` and code `malformed_response`.
