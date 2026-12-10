# OXAP Zig runtime

Use Zig 0.17.0. From the repository root, build the runtime and check the binary:

```sh
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
./zig/zig-out/bin/oxap --version
./zig/zig-out/bin/oxap validate fixtures/valid/core-completed.json
```

Run `./zig/zig-out/bin/oxap` to open the terminal UI. To serve an Agent or Provider
endpoint, pass a service document to `oxap serve --config`. The
[server configuration guide](../docs/server-config-migration.md) shows how to
select the bindings. See the [installation guide](../docs/install.md) for
release builds and npm.

The supported SDKs are [TypeScript](../sdk/typescript/README.md),
[Python](../sdk/python/README.md), [Go](../go/sdk/README.md), and
[Rust](../rust/sdk/README.md). For the previous SDK and wire, see the
[retired specification](../docs/v1-sdk-agent-provider-spec.md) and
[original SDK notes](https://github.com/lsm/oxap/blob/b09e8fc94b1c2404babed4a470aa10f4d3e5462a/zig/README.md).
