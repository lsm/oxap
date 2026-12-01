## Tagged run ids across hub starts

After changing how a Zig hub adapter mints session or run ids, start a built
`oxap serve --stdio` over the memory adapter three times and submit one prompt
each:

```sh
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/tagged-run-ids.py --hub zig/zig-out/bin/oxap
```

The first two starts keep a session history, so each run id must read
`run-<8 hex>-<n>` and the two tags must differ. The third passes an empty
`--session-history=`, so its run id must stay `run-<n>`. The script uses a
temporary HOME and no credentials, prints the three ids and `PASS`.

The memory adapter is the only one this drives end to end; the harness
adapters share the same wiring and are covered by the restart journey
(DeepSeek) and the Zig unit tests.
