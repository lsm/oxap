# Stored provider OAuth renewal on Linux

Run from the repository root on Linux. Use the repository's verification lock
and a Docker runtime. The Rust build enables reqwest's optional native root
support for this journey so both binaries can use the disposable fixture CA.
The container has loopback only and mounts the checkout read-only.

```sh
cargo build --manifest-path rust/Cargo.toml -p oxap-serve -p oxap-auth \
  --features reqwest/rustls-tls-native-roots --bin oxap-rust-hub
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe

(
  set -eu
  certs=$(mktemp -d)
  trap 'rm -r -- "$certs"' EXIT
  umask 077
  openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=OAuth-fixture-CA \
    -keyout "$certs/ca.key" -out "$certs/ca.pem"
  openssl req -newkey rsa:2048 -nodes -subj /CN=api.anthropic.com \
    -keyout "$certs/server.key" -out "$certs/server.csr"
  printf 'subjectAltName=DNS:api.anthropic.com,DNS:console.anthropic.com\nextendedKeyUsage=serverAuth\n' \
    > "$certs/extensions"
  openssl x509 -req -in "$certs/server.csr" -CA "$certs/ca.pem" -CAkey "$certs/ca.key" \
    -CAcreateserial -days 1 -extfile "$certs/extensions" -out "$certs/server.pem"
  docker run --rm --network none --user "$(id -u):$(id -g)" \
    -v "$PWD:/proof:ro" -v "$certs:/certs:ro" \
    -v "$certs/ca.pem:/etc/ssl/certs/ca-certificates.crt:ro" \
    -w /proof python:3.12 python3 .claude/skills/verify/scripts/rust-hub-oauth-refresh.py \
    --ca /certs/ca.pem --cert /certs/server.pem --key /certs/server.key \
    rust/target/debug/oxap-rust-hub --zig zig/zig-out/bin/oxap
)
```

Require `passed=3/3` and exit 0. Each endpoint discovers Anthropic with a
synthetic login in a temporary home. The journey expires that login on disk and
submits two real inference requests over stdio. It requires one exchange,
two completed inferences carrying the renewed authorization at the loopback
peer, and the rotated access and refresh values in the same temporary store.
The Rust refusal case also requires `credential_expired`, zero inference
posts, and an unchanged store when the mock exchange rejects the grant.
