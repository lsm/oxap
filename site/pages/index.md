---
layout: home
---

## The record decides what OXAP is

It is written down as [%decisions% decisions](./decisions.md), [%drafts% drafts](./drafts.md), a [JSON Schema bundle](./reference.md) and %fixtures% conformance fixtures. Three trees implement it, in Zig, Go and Rust, and none of them is the oracle. When they disagree, the record decides, and the wrong side is fixed or the difference is written down.

Where the documentation and the code still disagree, the [%conflicts% open conflicts](./conflicts.md) are published with both claims.

## Start with one binary

```sh
npm install -g @oxap/cli
oxap auth providers
oxap auth login --provider <id>
oxap
oxap run --backend claude "write a haiku about rivers"
```

`oxap` alone opens the terminal UI. `oxap run` takes one prompt to its end and prints the reply. Builds for macOS, Linux and Windows are on the [releases page](https://github.com/lsm/oxap/releases).

- [The start page](./start.md)
- [Install and upgrade](./source/docs/install.md)
- [SDKs for Go, Python, Rust and TypeScript](./sdks.md)
- [Protocol reference](./reference.md)
