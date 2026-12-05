# OXAP Provider Binding: Inference Envelopes over HTTP and SSE

Status: draft
Profile: `oxap.model-provider-core`
Base protocol: `oxap` version `0.2`
Decision: [0030](../decisions/0030-remote-provider-http-binding.md)

This binding is for an operator-configured model-provider service. It does not
change the provider profile's envelope schema or turn a provider into an agent.
All envelopes on this binding carry
`profile: "oxap.model-provider-core"`.

`oxap serve --config` implements the server side when the service document
sets `provider.http` to a literal loopback address such as `127.0.0.1:8080`.
For Kubernetes cross-Pod traffic, place an operator-managed authenticated
TLS/mTLS proxy in front of that loopback listener. The proxy is
responsible for authorizing clients as well as protecting transport traffic.

## Endpoint and framing

The service exposes `POST /oxap/v0.1/provider` with exactly one UTF-8 JSON OXAP
request envelope in the body. The request uses
`Content-Type: application/json`; an unsupported media type is an HTTP 415.
An endpoint declares a maximum request-body size and refuses excess input with
HTTP 413 before decoding. It never silently truncates a body. HTTP transport
headers and status codes are binding metadata, not OXAP payloads.

For a unary operation the response is HTTP 200,
`Content-Type: application/json`, and exactly one OXAP response envelope. The
envelope has `in_reply_to` equal to the request `id`. An OXAP refusal uses the
profile's `error` envelope or the operation's refused response in HTTP 200,
not an HTTP error with an invented OXAP shape. A syntactically valid but
unsupported OXAP envelope gets a correlated `error` envelope.

An `inference.create.request` that starts a streaming inference receives HTTP
200 and `Content-Type: text/event-stream`. Each SSE event has one `data:` field
whose value is one complete OXAP response or event envelope; an optional SSE
comment heartbeat carries no OXAP meaning. The first non-heartbeat SSE event is
the correlated `inference.create.response` or `error` envelope. Subsequent
events for that inference use the profile's `inference_id` and contiguous
per-inference `sequence`. The SSE stream ends only after the inference's one
terminal event has been flushed, or on transport failure. An immediately
refused create may instead return a unary rejected `inference.create.response`
or `error` envelope with HTTP 200.

`inference.cancel.request` and other controls are separate POSTs and receive
unary responses. The service must accept them while a streaming response is
open. Parallel inference streams are separate HTTP requests; no connection-
global event order is implied. An HTTP client must route on OXAP `in_reply_to`
and `inference_id`, not an SSE `id`, TCP connection, or arrival order.

## Retired 0.1 requests in OXAP 0.2

A request object declaring `protocol: "open-agent-protocol"` and
`version: "0.1"`, with a non-empty string `id`, receives `200 OK` with
`Content-Type: application/json`. This is an OXAP refusal, not an HTTP transport
failure, and it applies even when the request's `profile` is absent, unknown,
or wrong.

The body is exactly one unary Model Provider `error` envelope, never SSE. It
carries `protocol: "oxap"`, `version: "0.2"`, profile
`oxap.model-provider-core`, a fresh response id, `in_reply_to` equal to the
request id, `payload.error.code: "unsupported_version"`, and
`payload.protocol_versions: ["0.2"]`. Without a correlatable id, the existing
HTTP transport-failure rules apply; no OXAP envelope is invented for one.

## Transport failures

HTTP statuses 400, 413, 415, 429, and 5xx report failures to accept or carry
the OXAP exchange. Their bodies are diagnostics, not OXAP envelopes. A missing
response envelope, wrong profile, mismatched `in_reply_to`, malformed SSE
data, repeated or skipped inference sequence, or EOF before a terminal is a
transport/protocol failure. None is an inference success. This version has no
event replay or `Last-Event-ID` resume. A client may retry only under its own
idempotency policy; the original inference's execution outcome can be unknown.

An HTTP connection may be reused, but reuse does not create a session. There
is no global initialize or implicit provider selection. Discovery uses
`provider.describe.request` and `provider.models.list.request` on the same
POST endpoint as inference. The service's descriptor is checked before an
agent admits an attachment by operator `service_id`.

## Credentials and deployment

The remote service manages its provider-account credentials and advertises
`credential_grant: none`. A credential grant
request is a typed refusal, never an invitation to put a secret into an OXAP
envelope or HTTP request body. Connection authentication, if used, is
operator-configured transport metadata and is excluded from OXAP traces and
logs. An agent attachment carries only the provider alias, provider identity,
and optional operator service identity defined by Decision 0028.

A standalone raw Agent using the built-in `oxap` adapter accepts an optional
`OXAP_PROVIDER_SERVICE_TOKEN` alongside `OXAP_PROVIDER_SERVICE_URL` and
`OXAP_PROVIDER_SERVICE_SECURITY`. It sends `Authorization: Bearer <token>` on
every service request, including discovery, model listing, SSE inference and
cancellation. The token is configured out of band and stays in HTTP transport
metadata. Envelopes, traces, logs and error text exclude its value. A configured
token requires a service URL and an RFC 6750 b64token value. Its alphabet is
ASCII letters, digits and `-._~+/`, followed by optional trailing `=` padding.
Inherited child environments omit every variable ending
`_PROVIDER_SERVICE_TOKEN`, `OXAP_PROVIDER_SERVICE_TOKEN` and any leftover one alike. Invalid
configuration is a typed startup refusal. Authenticated requests refuse
redirects, including redirects to a different origin. POSIX startup overwrites
the token value in the original agent environment after copying it for transport.
A tool running as the same user can still read any file the agent can, so strict
isolation requires a sandboxed tool runner or a separate user.

Loopback HTTP is permitted within one trusted host or Pod. Cross-Pod or remote
traffic requires HTTPS with validated peer identity or an explicitly configured
local proxy that authenticates and encrypts its outbound leg. A cluster-private
address or NetworkPolicy alone is not proof of encryption. The default for an
unprotected non-loopback HTTP address is refusal. An implementation must not
redirect a request to a different origin while carrying transport credentials
or inference data unless the operator explicitly authorized that destination.
