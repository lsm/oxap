# Pinned DeepSeek SDK run selection

Follow shared isolation and mutex setup in `SKILL.md`. Use the official
`@deepseek-ai/dsh@0.2.2-rc.5` npm archive in an isolated dependency directory
and compare its SHA-512 integrity with the pinned mapping ledger. Set
`DSH_NODE` to the Node 26 executable and `DSH_ENTRY` to the package's
`lib/bin.js`. On macOS the sandbox blocks reads under the real home, so the
package and executable must be outside it.

```sh
python3 research/deepseek-run-selection-probe.py "$DSH_NODE" "$DSH_ENTRY"
```

Require exit 0, four unknown list methods and one query refusal. Both prompts
must reach native turn preparation with identical, nonempty tool name sets and
skill reminders that include `office`. Both turns must end
`MISSING_CREDENTIAL`. The SDK runtime must exit 0 after shutdown.
