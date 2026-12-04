# Retired 0.1 requests under every conformance runner

Each raw stdio Agent endpoint must refuse an `open-agent-protocol` 0.1 request
with `unsupported_version` in an `oxap` 0.2 envelope correlated to the request,
and keep serving. The Go, Rust and Zig conformance runners all send that probe,
so run each runner against each endpoint. Use the isolation in `SKILL.md`; build
Zig and Rust on a build host when the laptop has no toolchain.

```sh
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
cargo build --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
cargo build --manifest-path rust/Cargo.toml -p oxap-conformance --example endpoint_conformance
go build -o /tmp/goxap ./go/cmd/goxap
echo '{"agent":{"stdio":"raw","adapter":"memory","adapters":{"memory":{"type":"memory"}}}}' > /tmp/memory.json
for endpoint in "/tmp/goxap serve agent" "$PWD/rust/target/debug/oxap-rust-hub serve agent" "$PWD/zig/zig-out/bin/oxap serve --config /tmp/memory.json"; do
  /tmp/goxap conformance --command "$endpoint"; echo "go runner exit=$?"
  rust/target/debug/examples/endpoint_conformance $endpoint; echo "rust runner exit=$?"
  zig/zig-out/bin/oxap conformance --command $endpoint; echo "zig runner exit=$?"
done
```

Run it under `sh` or `bash`, which split the unquoted `$endpoint`; zsh needs
`${=endpoint}`. The Zig runner takes the executable after `--command` and the
endpoint's own arguments after it, so a quoted command line fails with
`conformance: FileNotFound`.

Require every exit 0 and the line
`PASS a retired 0.1 request is refused with unsupported_version in the current envelope`
from every run (the Rust example prints the same check name). To see the probe bite, build an endpoint
without its retired check and require that line to read FAIL.

The Go runner also prints `PASS the exchange validates as an OXAP trace`
for a valid endpoint. To check its malformed stdout diagnostic, substitute
`--command '/bin/echo {"id":42}' --timeout 2s` in the Go runner invocation. Require a
nonzero exit and `stdout carried a line that is not an OXAP envelope`.
