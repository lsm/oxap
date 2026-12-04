# Images and tool results through provider stdio

On Linux, build both endpoints using the [provider hub journey](rust-inference-serve-hub.md).
Set `rust_hub` and `zig_bin` to their executable paths and run from the repository root.

```sh
python3 .claude/skills/verify/scripts/rust-copilot-stored-models.py "$rust_hub" \
  --zig "$zig_bin" --output-dir "$EVIDENCE/copilot-content"
```

Require exit 0, `passed=8/8` and `content_passed=10/10`. The loopback chat peer
must receive the inline image and Copilot vision header. The object, null and
string tool results must retain their call IDs and values. The string result
must arrive as text without another layer of JSON quoting. A URL-only image and
a replayed tool call with a carry must both receive `unsupported_feature` with
no upstream chat request. A carry on a tool result must also be refused before
contacting the peer. The Linux backend parity job runs this journey using both
binaries built from the checkout.
