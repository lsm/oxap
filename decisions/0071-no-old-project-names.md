# Decision 0071: No Old Project Names

Status: accepted 2026-12-03
Date: 2026-12-03
Protocol: `oxap` version `0.2`
Profile: all existing profiles
Amends: Decision 0067 (local names and the bulk-rename limit) and Decision 0070
(public SDK type names)

## Context

Decision 0067 renamed the project to OXAP but kept old spellings wherever a
rename was not yet proven, and said internal test gates need no bulk rename.
Decision 0070 kept every public SDK type name except the multi-session client.
The result is a 0.2 tree that still carries the old names in public types,
environment variables, paths, files, tools and docs. Readers cannot tell which
spelling is current, and each new change copies whichever one it sees.

## Decision

The tree uses only the OXAP spellings: `oxap`, `OXAP` and `Oxap`. These old
spellings are retired everywhere, in any case and in any position:

- `oapx`, the old command and the adapter, directory and metadata name;
- `makai`, the old runtime name, in types, functions, files and build steps;
- `OAP` as a name or prefix: `OAP_*` variables, `Oap*` types, `oap_*`, `oap-*`
  and `oap` identifiers, paths and capability revision suffixes;
- `open-agent-protocol` and Open Agent Protocol as a name;
- `goap`, the Go repository tool, which becomes `goxap`.

This covers public SDK types and functions in every language, environment
variables (test gates included), file and directory names, build steps, tool
names, adapter tool names sent to harnesses, capability revisions, examples,
docs, skills and scripts. A pinned capability revision moves by adding a
version with a new corpus, as the catalog rules require; a corpus is never
edited in place.

Only these keep an old spelling, because the old spelling is what they act on:

- the retired-wire check, which must recognize `open-agent-protocol` to refuse
  it, and the fixtures that prove the refusal;
- legacy-state detection, which names `~/.oapx` and `.oapx/` to report that
  migration is needed (Decision 0070), with its tests and migration doc;
- the OS credential-store id `ai.hyperneo.oap`, because changing it would move
  stored credentials;
- the migration guide in `docs/install.md`, which tells users what each old
  name becomes;
- history: the text of earlier decisions and the released sections of
  `CHANGELOG.md`;
- the checker below, which has to spell what it looks for.

No old spelling is read as a fallback or accepted as an alias.

## Enforcement

`scripts/check-old-names.mjs` counts old spellings in every tracked file's
path and contents, except `decisions/`, `CHANGELOG.md` and `docs/install.md`.
The release writes `CHANGELOG.md` from pull request titles, so it may name what
a pull request retires. Adapter corpora under `fixtures/adapters/` and ledgers
under `research/` are checked against the base revision per file so retained
upstream vocabulary and pinned wire evidence do not add to the baseline.
New corpus paths may reuse byte-identical evidence from the base corpus
when the new path uses current names.
`scripts/old-names-baseline.json` records the count per file for other paths.
CI fails when a file has more than its allowance or when a pull request raises
the baseline. Each rename shrinks the baseline with `--write`. The work is done
when the baseline holds only the exceptions above.

## Release

0.2.0 is not tagged while a public surface carries an old spelling: SDK
types and functions, packages, commands, environment variables, paths,
configuration, error text and user docs. Repository-internal names follow
under the same gate.
