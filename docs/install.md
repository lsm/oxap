# Installing OXAP and moving from the OAP names

OXAP is the new name of the project once called Open Agent Protocol (OAP).
`v0.1.0-alpha.33` is the first release under the new names; through the 0.1
alphas it spoke the same v0.1 envelopes as the releases before it. `v0.2.0`
moves the wire to `oxap` 0.2 and refuses a 0.1 peer. [Decision 0067](../decisions/0067-the-project-is-named-oxap.md)
records the names and the compatibility rules.

## Install

| What | How |
| --- | --- |
| The `oxap` binary (CLI, terminal UI and endpoint) | Download the `oxap-<version>-<os>-<arch>` archive from the [releases page](https://github.com/lsm/oxap/releases) and check it against `SHA256SUMS.txt`. |
| The binary through npm | `npm install -g @oxap/cli`, or `npx @oxap/cli --version`. |
| The binary from source | Zig 0.17.0, then `make install` in a checkout. |
| TypeScript SDK | `npm install @oxap/sdk` |
| Go library and Go SDK | `go get github.com/lsm/oxap@v0.2.0` |
| TypeScript hub client | `npm install @oxap/client` |
| Python SDK | `pip install oxap-sdk==0.2.0` (or `oxap`, which installs it), then `import oxap_sdk` |
| Rust SDK | `cargo add oxap-sdk@0.2.0` (or `oxap`, which re-exports it) |

0.2.0 is the first stable release, so npm, pip and Cargo install it by default.
Later pre-releases go to npm's `next` dist-tag, and Cargo and pip pick one only
when you name its version. To pin exactly, name the version, for example
`npm install @oxap/sdk@0.2.0`.

The registry packages appear with the `v0.1.0-alpha.33` release; until then,
each SDK's README says how to use it from a checkout. Of the Rust crates only
`oxap-sdk` and `oxap` are published; `oxap` re-exports `oxap-sdk` and is on
crates.io from `0.1.0-alpha.34`, whose crate was published by hand. The others
(`oxap-protocol`, `oxap-validation`, `oxap-adapter` and the rest) carry their
OXAP names but stay `publish = false`, so depend on them from this
repository.

Release archives cover macOS, Linux and Windows on arm64 and x64. The npm
package `@oxap/cli` picks the matching `@oxap/cli-<os>-<arch>` package through
optional dependencies, so an install fetches only one binary. `@oxap/sdk` lists
`@oxap/cli` of the same version as an optional dependency, so the TypeScript
SDK finds a runtime without a separate download.

## Renamed packages

| Before | Now |
| --- | --- |
| Repository `lsm/open-agent-protocol` | `lsm/oxap` |
| Command `oapx` | `oxap` (from 0.2 `oapx` is gone, see below) |
| Release archives `oapx-<version>-<os>-<arch>` | `oxap-<version>-<os>-<arch>` |
| Go module `github.com/lsm/open-agent-protocol` | `github.com/lsm/oxap` |
| npm `oap-sdk` | `@oxap/sdk` |
| npm `@oap-sdk/cli-<os>-<arch>` | `@oxap/cli`, over `@oxap/cli-<os>-<arch>` |
| `oap-client` (checkout only) | `@oxap/client` on npm |
| Python `oap-sdk` / `oap_sdk` (checkout only) | `oxap-sdk` / `oxap_sdk` on PyPI |
| Rust crates `oap-*` (path only) | `oxap-*`, with `oxap-sdk` on crates.io |

None of the old npm, PyPI or crates.io names was ever published by this
project, so there is no old registry package to replace. The `oap-sdk` already
on PyPI belongs to a different project and has nothing to do with this one.

## Moving existing code

**The command.** Use `oxap`. Through 0.1, `oapx` was the same program under its
old name and printed a deprecation note on stderr. From 0.2 the release
archives, a build from source and the npm package carry only `oxap`; a script
that still runs `oapx` fails to find it, so change the name.

**Go.** Change the module path in `go.mod` and in every import, for example
`github.com/lsm/open-agent-protocol/go/sdk` becomes `github.com/lsm/oxap/go/sdk`.
A program pinned to an older tag keeps building, because GitHub redirects the
old repository URL and old tags are never rewritten. Each new version needs the
new path. From 0.2 the Go SDK caches a downloaded binary under `oxap/bin` in the
user cache directory instead of `oapx/bin`, and its errors begin `oxap sdk:`.
Run the checkout-only Go command with `go run ./go/cmd/goxap` in place of
`go run ./go/cmd/goap`. Its help and log prefix now say `goxap`. Repository
verification scripts that took a `--goap` argument now take `--goxap`.

**Adapter replays.** Checkout tooling now reads `expected-oxap.json` and
`prefix-oxap.json`. Case metadata uses `expected_oxap` and `prefix_oxap`.
Synthetic control frames use the `oxap-control` action and `oxap_control` type.
Mapping entries and annotated native frames use the `oxap` projection key.
Update scripts that load or generate those files and frames.

**TypeScript.** Import from `@oxap/sdk` instead of `oap-sdk`, and from
`@oxap/client` instead of `oap-client`. In 0.2 every `Makai*` and `Oap*`
export becomes `Oxap*`, and the `OAP_*` constants become `OXAP_*`. Both
`createMakaiClient` and `createOapClient` become `createOxapClient`, and
`resolveMakaiBinary` becomes `resolveOxapBinary`. A downloaded binary is
cached under `~/.cache/oxap/bin` instead of `~/.cache/makai/bin`. In
`@oxap/client`, `OapClient`, `OapSession` and `OapError` become `OxapClient`,
`OxapSession` and `OxapError`; `AgentServiceClient` is unchanged.

**Python.** Install `oxap-sdk` and change `import oap_sdk` to
`import oxap_sdk`. There is no `oap_sdk` compatibility module, because that
name would collide with the unrelated PyPI package. From 0.2 the `Makai*`
classes are `Oxap*` (`MakaiClient` is `OxapClient`, `SyncMakaiClient` is
`SyncOxapClient`, and the errors likewise), `resolve_makai_binary` is
`resolve_oxap_binary`, and downloaded binaries are cached under
`~/.cache/oxap/bin` instead of `~/.cache/makai/bin`.

**Rust.** Rename the dependency, for example `oap-sdk` to `oxap-sdk` in
`Cargo.toml`, and the crate paths in code with it (`oap_sdk::` to
`oxap_sdk::`). From 0.2 the test fake is the `oxap-protocol-fake` binary and
downloaded binaries are cached under `~/.cache/oxap/bin` instead of
`~/.cache/makai/bin`. Build and run the checkout-only Rust hub as
`oxap-rust-hub` in place of `oap-rust-hub`. Its usage and log prefix also use
`oxap-rust-hub`.

## Environment variables

From 0.2 the runtime reads only `OXAP_*` names, for example `OXAP_BASE_URL`,
`OXAP_PROVIDER_SERVICE_URL`, `OXAP_PROVIDER_SERVICE_SECURITY`,
`OXAP_PROVIDER_SERVICE_TOKEN` and `OXAP_KEYCHAIN_SERVICE`; an old `OAPX_*`
variable is ignored, so rename any you still set. `OXAP_OAP_MODEL` is now `OXAP_MODEL`,
`OAP_ATTEMPT_AUDIT_ID` is `OXAP_ATTEMPT_AUDIT_ID` and `OAP_LOOP_TRACE_OUT` is
`OXAP_LOOP_TRACE_OUT`. An empty
`OXAP_PROVIDER_SERVICE_TOKEN` is refused. `OXAP_PROVIDER_API_KEY` is not a
setting: `oxap` sets it in the environment of a Codex child it starts. The SDKs
read only `OXAP_SDK_BINARY_PATH`, `OXAP_SDK_BINARY_URL` and
`OXAP_SDK_BINARY_SHA256`; the old `OAP_SDK_BINARY_*` names are ignored.

For local macOS builds, use `make build OXAP_CODESIGN_IDENTITY=<sha1>` with
the SHA-1 hash of your signing certificate. The Makefile ignores the retired
`OAPX_CODESIGN_IDENTITY` setting.

Go harness checks and developer tools now use the `OXAP_` prefix for their
opt-in variables. For example, change `OAP_PI_SMOKE` and `OAP_PI_BIN` to
`OXAP_PI_SMOKE` and `OXAP_PI_BIN`. For Go parity checks, change
`OAP_OAPX_BIN` to `OXAP_ZIG_BIN` and `OAP_RUST_HUB_BIN` to
`OXAP_RUST_HUB_BIN`.

When an SDK looks for the binary on its own, it looks only for the name `oxap`.
The TypeScript SDK also finds it in the installed `@oxap/cli-<os>-<arch>`
package.

Go conformance reports use `OXAP` in the trace check and malformed-envelope
diagnostic. The Go feature-matrix report uses `oxap_sha` instead of `oap_sha`,
and the Claude overhead report uses `oxap_p50_p95_us` instead of
`oap_p50_p95_us`.

## Where state lives

State lives in `~/.oxap`, and a workspace's state in `.oxap/` in that
workspace. From 0.2, when only the old `~/.oapx` (or a workspace's `.oapx/`)
exists, `oxap` exits before it reads or writes anything, naming the old and the
new path. Nothing is moved or deleted for you. Move the directory yourself
while no `oxap` process is running:

```sh
mv ~/.oapx ~/.oxap
```

On macOS, credentials stay in the Keychain under the service
`ai.hyperneo.oap`, so moving the directory does not touch them and no new
sign-in is needed.

## What keeps its old spelling

These are identifiers that other programs already depend on, not branding, so
v0.1 keeps them as they are:

- the envelope `protocol` value `open-agent-protocol` and every profile string;
- capability revisions, including harness pins containing `-oap-`;
- the Keychain service `ai.hyperneo.oap`.

For 0.2, update integrations that spell these names explicitly:

- Send Provider HTTP requests to `POST /oxap/v0.1/provider` instead of
  `POST /oap/v0.1/provider`. Use `oxap.v1` in WebSocket subprotocol negotiation.
- Treat generated envelope IDs as opaque. They now use `oxap-request-N`,
  `oxap-response-N` and `oxap-error-N`. Refresh the capability descriptor before
  sending a cached revision such as `oapx-agent-v21` or a harness revision
  containing `-oap-v`.
- Codex receives `oxap` as the client name and `oxap-*` provider IDs.
  Claude SDK tools use `mcp__oxap__*` and the selection hook is
  `oxap_tool_selection`. The longer prefix leaves 53 characters for a provided
  tool name within Claude's 64-character limit.
- Use `oxap-artifact://` for artifact references and
  `https://example.invalid/oxap-test-fixture-login` for fixture login.

In 0.2 the built-in adapter is named `oxap` everywhere: its registry type,
`--backend oxap`, the endpoint id `oxap.agent`, session settings under
`metadata.oxap` and run-event `extensions.oxap`, and the Pi and OpenCode
`model_endpoint` prefix `oxap/`. The old `oapx` spellings are not read.
