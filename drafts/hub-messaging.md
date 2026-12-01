# Hub messaging protocol

Status: proposed draft for review; not implemented
Protocol: OXAP 0.2, Hub messaging
Authority: [Decision 0070](../decisions/0070-one-server-with-agent-provider-and-hub-services.md)

## Purpose and scope

Hub carries messages between existing sessions and integrations: direct
messages to one address, and topic publications to the addresses subscribed to
that topic, such as the comments on one pull request. Starting, resuming and
controlling sessions stays with the Agent Service. Hub does not interpret
message content or bind an address to an Agent Control session; the recipient
decides whether to notify a user or schedule work.

Messages are hints. A recipient verifies authoritative state before acting on
an integration event, and does not execute instructions merely because they
arrived through Hub.

Delivery is at least once. Every accepted message is stored durably in the
recipient's mailbox until the recipient acknowledges it or its retention
expires. The store is a cache, not an archive: acknowledged entries are
deleted, there is no history or replay of acknowledged messages, no wildcard
subscription and no exactly-once guarantee. A network deployment requires a
separately specified binding; it cannot expose this local binding on the
public internet.

## Connection

The first binding is a Unix-domain stream socket in an owner-only directory.
The Hub and clients verify that the directory and socket belong to their
effective operating-system user and that other users have no access. The
directory must be owned by that user with mode `0700`, and the Hub sets the
socket mode to `0600` after binding and before announcing readiness; a client
that connects earlier fails closed and may retry. Neither side follows a
symlink, and a wrong owner or mode is an error, not something to repair. Each
side also checks the connected peer credentials and requires the peer user ID
to equal its own effective user ID, failing closed if credentials are
unavailable or differ. These checks are required on macOS and Linux; another
platform, including Windows, needs a separately specified secure binding.

The Hub holds an exclusive operating-system lock, released by the kernel on
process exit, in the protected directory for its entire lifetime. Only the lock
holder may open the store, remove a stale socket, bind, or remove the socket on
shutdown; it removes its socket before releasing the lock. A second server
fails without disturbing the first. A socket path too long for the platform
fails with a diagnostic; there is no fallback to a less protected directory.

The server's `hub.socket` configuration selects the socket path. If absent,
`OXAP_HUB_SOCKET` selects it for the server and clients. Otherwise Linux uses
`$XDG_RUNTIME_DIR/oxap/hub.sock` and macOS uses `$HOME/.oxap/run/hub.sock`.
Linux without `XDG_RUNTIME_DIR`, or macOS without `HOME`, requires an explicit
path.

## Addresses and credentials

Peer credentials only prove the same operating-system user, which includes
every agent's tool code. Hub authorization is therefore per principal.

This refines Decision 0070's registration: the routable instance identity it
names is the principal's address. Agent kind and self-declared names are not
part of registration or routing; a client that wants to describe itself does
so in message content.

A principal has a stable address, a verifier for its credential, and grants:
whether it may send direct messages, list addresses or administer principals,
the topics it may publish to, and the topics it may subscribe to. An address is
a nonempty, case-sensitive string, such as a session ID. A topic grant names a
topic exactly or a topic prefix, such as the prefix `pr/` covering
`pr/42/comments`; subscriptions and publication matching stay exact. The Hub
loads principals from its configuration at startup and on reload. A principal
with the administer grant, such as the Agent Service, creates, replaces and
removes the others at runtime; those changes are logged like any write.
Configured principals change only through the configuration.

Replacing a principal with a new verifier rotates its credential: the Hub
closes any connection registered with the old one, which no longer
authenticates, and keeps the address's mailbox. Replacing grants removes, in
the same log record, every subscription the new grants no longer cover.

Removing a principal is durable: the Hub closes its connection, logs the
removal, and settles every pending receipt for a message in its mailbox as
`expired`. It keeps a tombstone of the address's next and acked sequence and
of the deleted range's distinct topics and direct-message flag. If
the address is created again, its mailbox resumes after the tombstone, and
its first registration receives `hub.gap` for the deleted range.

A credential is a secret of at least 256 random bits. The configuration stores
only its SHA-256 verifier, and the Hub compares in constant time. The process
that starts a client, such as the Agent Service or an integration's service
manager, generates the secret, adds the principal's verifier through the
configuration or, if it holds the administer grant, `hub.principal.put`, and
passes the secret on an inherited anonymous pipe. The
client, whatever its language, reads the secret once at startup, closes the
descriptor and keeps the secret only in memory. It never comes from a file, an
environment variable or a command-line argument, and no descriptor carrying it
is inherited by a child.

A session that no such process started, for example one opened by a desktop
app, an IDE or the user's own terminal, enrolls instead. Its client generates a
one-time code of at least 40 random bits, shows it to the user, and sends
`hub.enroll.request` with the code and the address it asks for. The user
approves the code with a local `oxap hub approve` command, which holds the
administer grant, shows the requested address and sets the grants. Only then
does the Hub answer the request, with a fresh credential and the same
`acked_sequence` and `limits` a registration returns, and the connection is
registered as that address; refusal, expiry or a configured
address answers `unauthorized`. A client that restarts enrolls again with the same address, and
approval rotates the credential while keeping the mailbox. The administrator
credential that command uses is the one exception to the no-file rule: the Hub
generates it into a mode `0600` file in its owner-only state directory, which
is inside the same boundary as the Hub configuration.

Same-user code that is not sandboxed can still rewrite the Hub configuration or
read another process's memory, so it is inside this boundary. Containing an
agent's tool code requires running it in a sandbox, or as another user, that
denies it the Hub configuration, its state directory and debugging access to its
ancestors; on Linux, Yama `ptrace_scope` of at least 1 provides the last.
Grants then bound what each principal may do. A principal can still ask
another to act, and recipients decide for themselves what a message justifies.

Each connection registers exactly once, presenting a credential, or enrolls,
before any other operation. A wrong or unknown credential receives `unauthorized` and the
connection closes. There is no anonymous access. At most one connection holds
an address; a second registration for a held address receives
`address_in_use`. Reconnecting resumes the same address, mailbox and
subscriptions. The Hub sets the sender of every delivery from the registered
address; a client-supplied sender is never accepted, so every `sender` is
verified.

## Mailboxes and storage

Each address has one mailbox, an ordered list of entries numbered by a
contiguous `sequence` that starts at 1 and never repeats, even across restarts.
An entry is a message, a drop marker or a receipt. The Hub delivers entries to
the connected holder in sequence order, keeping at most the advertised number
of unacknowledged entries in flight. Acknowledgment is cumulative: acking a
sequence acknowledges every entry up to it, and acked entries are deleted. On
registration the Hub returns the mailbox's acked sequence and delivers from the
next one, so entries delivered but unacked before a disconnect or crash are
delivered again. A send to an address with no connection is stored for later;
`recipient_not_found` means no principal has that address.

The Hub appends every accepted entry, ack, subscription change and receipt
request to a write-ahead log, and syncs an entry before the response that
reports it accepted. Each request's effects, including every mailbox entry,
drop marker and receipt reservation of a publication or send, form one
checksummed log record, so recovery applies a request whole or not at all and
discards a torn record at the tail. Success therefore means stored: a crash or
restart loses nothing accepted. Writes may be group-committed. An ack need not
be synced before its response; losing one only causes a redelivery. If a sync
fails, the request fails with `storage_failed` and the Hub refuses further
writes until it restarts. Its outcome is unknown: the record may still be
replayed. A client retries it after the restart unchanged; a send or publish
keeps its `message_id`, so the Hub returns the original result if the record
survived, and every other operation is idempotent.

The log is segmented. A segment is deleted once every entry in it is acked,
expired or deleted with a removed principal's mailbox, in this order: the
acks, expiries and removals covering it are synced, the
current principals created at runtime (addresses, verifiers and grants) and
each mailbox's current metadata (next and acked sequence, subscriptions,
marker and receipt reservations, unacked gaps with their topics and
direct-message flag, recent message IDs and tombstones) are written
to a segment newer than every segment being deleted, rolling a new one first if
needed, and synced; then the segments are unlinked and the directory is
synced. The segment holding the latest checkpoint is never deleted. On start, the Hub replays the log before
accepting connections. The store lives in an owner-only directory with the
same ownership checks as the socket directory, its files are mode `0600`, and
diagnostics never include message content or credentials.

## Retention and gaps

An unacknowledged entry is kept for the configured retention period, for
example seven days, and then deleted. Expiry is never silent: in place of the
expired range, the Hub emits `hub.gap` naming its first and last sequence, the
distinct topics of the expired publications and drop markers, and whether any
direct message expired, so the recipient knows which sources to reconcile. A
recipient treats each gap topic as it treats a drop marker: it records the
reconciliation durably before acking the gap and clears it only after
reconciling. A range whose
topics do not fit one frame is reported as several gaps. A
gap is acked like the entries it replaces, and until an ack covers its last
sequence the notice is repeated after every registration. If the expired
entry was a direct message whose sender asked for a receipt, that sender
receives an `expired` receipt.

## Messages and deduplication

A message is a JSON object with required `content_type` and `content` members.
`content_type` is a nonempty string; `content` may be any JSON value. Its
meaning and further validation belong to the clients, and the Hub never
rewrites it.

The sender supplies a `message_id`, a nonempty string unique among its own
messages, and retries promptly after an unknown outcome, keeping the ID. The
Hub keeps each sender's recent message IDs, with the result it returned, for
an advertised dedupe window much shorter than retention, and evicts the oldest
once a sender holds the advertised `message_ids` count. A send or publish
repeating a held ID returns that original result and stores and reserves
nothing, so a retry never creates a second entry or receipt while its ID is
held. An ID is held only until the window ends or the count evicts it, which
can be sooner; after that, a repeat is a new message to the Hub.

Redelivery after a reconnect repeats the same entry, so the pair of `sender`
and `message_id` is also the recipient's idempotency key. Recipients dedupe on
that pair and keep seen keys for at least the retention period.

## Receipts

A direct send may request a receipt. The Hub then appends a receipt entry to
the sender's mailbox when the recipient acks the message (`acked`), or when it
expires or is deleted with its mailbox (`expired`). A sender can therefore tell
stored (the send succeeded), received and expired apart. A receipt has a
schema-bounded size. Admission reserves one entry and that many bytes in the
sender's mailbox, durably with the send: if they are not free, the send fails
with `mailbox_full` and nothing is stored. The reservation becomes the receipt
entry on either outcome, and is released if the sender is removed. Publications do not carry
receipts; their response reports admission per subscriber.

## Subscriptions and publication

A topic is a nonempty, case-sensitive UTF-8 string compared exactly; `*` has no
special meaning. Subscriptions belong to the address, are stored durably before
the response, and survive reconnects and restarts. An address has at most one
subscription per topic: subscribing again succeeds without a duplicate, and
unsubscribing an absent topic succeeds. A publication reaches the sender's own
mailbox if it subscribes to the topic.

A successful subscribe response is a barrier: publications admitted afterwards
see the subscription. A successful unsubscribe response is a barrier too:
publications admitted afterwards cannot select it, though entries already
stored remain in the mailbox. A publication takes a snapshot of matching
subscriptions and appends one entry to each subscriber's mailbox.

## Quotas

Each mailbox has a byte limit and an entry limit. A direct send to a full
mailbox fails synchronously with `mailbox_full` and stores nothing. A
publication skips a full subscriber and records a drop marker in its mailbox
instead. Each topic of an address has at most one unacked marker, and the Hub
reserves room for it outside the limits when the topic is subscribed. The
reservation outlives an unsubscribe until its marker is acked, a later
subscription to the same topic reuses it and its marker, and outstanding
reservations count toward the subscription limit, so markers stay bounded by
that limit under any interleaving of topics and subscription changes. A drop while the topic has an unacked marker
increments its count if the marker is undelivered, and is otherwise covered by
it: a marker means that at least `count` publications to its topic were
dropped from its sequence until the subscriber acks it. Before any ack that
covers a marker, the subscriber durably records that the topic needs
reconciliation; after the ack it reconciles the topic's authoritative source,
which covers every drop the marker stands for, and only then clears the
record, including after its own restart. A drop after the ack records a new
marker. The
publish response
reports `admitted_count` and `dropped_count`; their sum is the number of
subscribers in the snapshot, and a publication with no subscribers succeeds
with both zero.

## Wire

Each UTF-8 line contains exactly one JSON object followed by a newline. Blank
lines, carriage returns before the newline, duplicate JSON members, invalid
UTF-8 and lines over the limit close the connection. Protocol output carries no
logs or banners. The binding does not accept ancillary file descriptors. Every
envelope has `protocol: "oxap"`, `version: "0.2"`, and
`profile: "oxap.hub-messaging"`. A request has `id`, `type`, and `payload`; a
response has its own `id`, `type`, `in_reply_to`, and `payload`; an event has
`id`, `type`, and `payload`, and no `in_reply_to`. A duplicate outstanding
request ID closes the connection. The server checks protocol and version before
profile routing; a correlatable unsupported version receives `error.response`
with `unsupported_version`. Unknown members and operations are refused.

The server reserves a response slot before accepting each request and returns
exactly one response unless the connection fails. Responses use a bounded queue
separate from deliveries, and the Hub stops reading requests on a connection
while no response slot is free, continuing to watch for hang-up; it never
blocks work on other connections. Clients read concurrently with writes.
Requests on one connection are processed in wire order; responses and events
interleave, and clients correlate responses by `in_reply_to`. A connection
that has neither registered nor enrolled by a fixed, schema-defined
registration deadline is closed. An enrollment waits for approval for at most a fixed
schema-bounded period.

| Request | Payload | Successful response payload |
| --- | --- | --- |
| `hub.register.request` | `credential` | `address`, `acked_sequence`, `limits` |
| `hub.enroll.request` | `address`, `code` | `address`, `credential`, `acked_sequence`, `limits`, answered on approval |
| `hub.enroll.approve.request` | `code`, `grants` | `address` |
| `hub.principal.put.request` | `address`, `verifier`, `grants` | `address` |
| `hub.principal.remove.request` | `address` | `address` |
| `hub.addresses.list.request` | empty object | `addresses`: `address`, `online` entries |
| `hub.subscribe.request` | `topic` | `topic` |
| `hub.unsubscribe.request` | `topic` | `topic` |
| `hub.send.request` | `recipient`, `message_id`, `message`, optional `receipt: true` | `message_id` |
| `hub.publish.request` | `topic`, `message_id`, `message` | `message_id`, `admitted_count`, `dropped_count` |
| `hub.ack.request` | `sequence` | `sequence` |

| Event | Payload |
| --- | --- |
| `hub.message` | `sequence`, `message_id`, `sender`, exactly one of `recipient` or `topic`, `message` |
| `hub.deliveries.dropped` | `sequence`, `topic`, `count` |
| `hub.receipt` | `sequence`, `message_id`, `recipient`, `status` (`acked` or `expired`) |
| `hub.gap` | `first_sequence`, `last_sequence`, `topics`, `direct` |

Acking a sequence beyond the last one delivered or reported in a gap is
`invalid_request`. A failed operation returns `error.response` with
`in_reply_to` and an `error` object with `code` and a human-readable
`message`, which never contains message content, credentials or internal
paths. A rejected operation stores nothing, except that the outcome of
`storage_failed` is unknown. The codes are `invalid_request`,
`not_registered`, `already_registered`, `unauthorized`, `forbidden` (the
principal lacks the grant), `address_in_use`, `recipient_not_found`,
`mailbox_full`, `storage_failed`, `resource_exhausted` (a subscribe beyond the
subscription limit, or a registration or enrollment beyond the connection
limit), `unsupported_version`
and `internal_error`. A request without a usable ID closes the connection.

## Limits

The protocol schema will fix upper bounds for frames, messages, IDs,
addresses, topics, connections and subscriptions. The frame limit covers the
complete encoded line, and the Hub reserves enough overhead for the largest
delivery it accepts. The Hub advertises its actual limits, including mailbox
bytes and entries, entries in flight, message IDs, the dedupe window and
retention, at registration. The exact
values are fixed in the schema and conformance suite, not by this draft.

## Example

```json
{"protocol":"oxap","version":"0.2","profile":"oxap.hub-messaging","id":"r1","type":"hub.register.request","payload":{"credential":"<secret read once from the inherited pipe>"}}
{"protocol":"oxap","version":"0.2","profile":"oxap.hub-messaging","id":"s1","type":"hub.register.response","in_reply_to":"r1","payload":{"address":"session-7f3a","acked_sequence":41,"limits":{"frame_bytes":1048576,"message_bytes":65536,"mailbox_bytes":67108864,"mailbox_entries":4096,"inflight_entries":256,"message_ids":65536,"dedupe_seconds":3600,"retention_seconds":604800}}}
{"protocol":"oxap","version":"0.2","profile":"oxap.hub-messaging","id":"e1","type":"hub.message","payload":{"sequence":42,"message_id":"gh-evt-5501","sender":"github","topic":"pr/42/comments","message":{"content_type":"application/json","content":{"pr":42,"event":"commented"}}}}
{"protocol":"oxap","version":"0.2","profile":"oxap.hub-messaging","id":"r2","type":"hub.ack.request","payload":{"sequence":42}}
{"protocol":"oxap","version":"0.2","profile":"oxap.hub-messaging","id":"s2","type":"hub.ack.response","in_reply_to":"r2","payload":{"sequence":42}}
```

The values in `limits` are examples, not protocol defaults.

## Release gate

Before an implementation claims this profile, its wire schema, limits and
conformance cases must be specified and checked against this draft. Tests must
cover restart with pending entries, a crash during a publication or segment
deletion, resume from an acked sequence, principal removal and restore, expiry gap
notices and expired receipts, duplicate delivery after reconnect, a retried send or publish inside and after the dedupe window, enrollment
approval, refusal and re-enrollment, credential rotation, prefix grants, grants narrowed under a subscription, quota
refusals, drop markers under interleaved topics, unauthorized publish, subscribe and send, a held
address, direct routing, exact topic matching, self-publication, zero
subscribers, subscription barriers, backpressure, malformed frames, peer
credentials, socket locking and path ownership. No Hub configuration is
accepted before the service is implemented. Agent and Provider ship
independently under Decision 0070.
