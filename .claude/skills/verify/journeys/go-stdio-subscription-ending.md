# Go stdio recovery after an oversized session event

With the shared verification setup, run the public Go hub and stdio consumer:

```sh
python3 .claude/skills/verify/scripts/stdio-overflow.py --frame-limit \
  --output-dir "$EVIDENCE/go-stdio-frame-limit"
```

The consumer uses a memory session, a temporary home and an 800-byte frame
limit. It replays the run's terminal at sequence 12, then receives a session
event with its own sequence inside the envelope. An oversized session event
must end the subscription exactly once with `oxap-frame-limit`, the delivered
run cursor at 12 and a message telling the host to read state. Resuming with
that cursor must receive the next live session event without replaying the
terminal. Require exit 0 and `PASS`. Keep `wire.jsonl` and `result.json`.

For subscription pump changes, also run the public consumer from the
[overflow journey](stdio-overflow.md) and the Go entries in the
[shutdown frame limit journey](stdio-shutdown-frame-limit.md).
