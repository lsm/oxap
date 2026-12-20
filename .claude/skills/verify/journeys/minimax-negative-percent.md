# Reject negative MiniMax usage

Run the [provider decoder replay](provider-usage-decoders.md). At 120 seconds
the probe replaces the five-hour value of 8% with -1% in the recorded success.
Expect exit 0 and two final MiniMax lines showing `error` with stale readings
of 8% and 19%. Neither window should show a fresh reading.
