# Read rate limits for a Go inference grant

Run the [header replay](go-header-usage.md) with its isolated home and transport.
The grant case must print `PASS: 5 grant reads, 1 inference, 0 endpoint reads`
and exit 0. The inference sends the first grant and records two header meters.
The second grant sees no meters. An unknown reference, a different provider
and the exact expiry boundary each return `credential_missing`. Any lookup of
a configured credential fails the replay.
