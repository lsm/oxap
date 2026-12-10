## Hub run records journey

After changing what a hub writes to its run store (Decision 0050's restart
records), drive a real `goxap serve --stdio --session-history <path>` over the
built-in memory adapter:

```sh
python3 .claude/skills/verify/scripts/run-records.py --output-dir /tmp/oxap-run-records-<unique-name>
```

The script opens a session, starts a run that waits on a permission, queues a
second prompt, then reads `<path>.runs` and checks its CRC framing. It must hold
`admitted` and `started` for the running run and `admitted` with the submit
request for the queued one, in that order. After both runs are cancelled the
file must hold no record, because the store keeps only open runs. The hub must
exit 0 when stdin closes. It retains both snapshots as JSON in the output
directory and prints `PASS`.
