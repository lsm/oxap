"""Provider auth listing and interactive login over agent-profile ``+auth``.

The runtime owns credentials. A local OAP login is a flow-id-scoped exchange
of start, URL/prompt/progress events, prompt replies, and one terminal.
"""

from __future__ import annotations

import inspect
import logging
from typing import Any, Dict, List, Mapping, Optional, Tuple, cast

from .errors import MakaiAuthError
from .transport import StdioTransport
from .types import (
    AuthErrorEvent,
    AuthEvent,
    AuthFlowHandlers,
    AuthKind,
    AuthProgressEvent,
    AuthPromptEvent,
    AuthStatus,
    AuthSuccessEvent,
    AuthUrlEvent,
    ProviderAuthInfo,
)

__all__ = ["AuthApi", "flatten_auth_event"]


_VALID_AUTH_KINDS = frozenset({"api_key", "oauth", "none"})


def _auth_kinds(value: object) -> Tuple[AuthKind, ...]:
    """The row's credential kinds, or none from a runtime that predates the field.

    The wire requires at least one entry, so an empty tuple means "did not say"
    rather than "needs no credential"; the schema's minItems of one keeps those
    apart. V1 evolution is additive-only, so a new client must not fail a whole
    listing against an older runtime.
    """
    if not isinstance(value, list):
        return ()
    return tuple(cast(AuthKind, kind) for kind in value if isinstance(kind, str) and kind in _VALID_AUTH_KINDS)

logger = logging.getLogger("oxap_sdk.auth")

DEFAULT_FRAME_TIMEOUT_S = 30.0

_VALID_AUTH_STATUSES = {
    "authenticated",
    "login_required",
    "expired",
    "refreshing",
    "login_in_progress",
    "failed",
    "unknown",
}

_EVENT_VARIANTS = ("auth_url", "prompt", "progress", "success", "error")


class AuthApi:
    """Auth protocol client."""

    def __init__(
        self,
        transport: StdioTransport,
        *,
        handlers: Optional[AuthFlowHandlers] = None,
        frame_timeout: float = DEFAULT_FRAME_TIMEOUT_S,
    ) -> None:
        self._transport = transport
        self._default_handlers = handlers
        self._frame_timeout = frame_timeout

    async def list_providers(self) -> List[ProviderAuthInfo]:
        """Return every auth provider the runtime knows about, with status.

        Raises:
            MakaiAuthError: the request was rejected, timed out, or the
                response was malformed.
        """
        return await self._oap_list_providers()

    async def login(
        self,
        provider_id: str,
        handlers: Optional[AuthFlowHandlers] = None,
    ) -> None:
        """Run one interactive login flow for ``provider_id``.

        Handler resolution is per-call handlers first, then the client-level
        handlers, then none (spec §3.7). OAP carries no prompt answer, so a
        ``prompt`` event cancels the flow and fails with
        ``auth_input_unavailable`` rather than hanging.

        Returns ``None`` on success -- the TypeScript SDK's ``{status:
        "success"}`` carries no additional information.

        Raises:
            asyncio.CancelledError: when the caller cancels the awaiting task.
                This propagates rather than being converted, so a cancelled
                login is indistinguishable from any other cancelled await; the
                SDK still sends ``auth.login.cancel.request`` before re-raising.
            MakaiAuthError: ``kind="cancelled"`` when the runtime reports the
                flow as cancelled; ``code="auth_input_unavailable"`` when a
                prompt arrived;
                ``kind="provider_error"`` when the provider rejected the
                login; ``kind="transport_error"`` on timeouts.
        """
        return await self._oap_login(provider_id, handlers)

    async def _oap_list_providers(self) -> List[ProviderAuthInfo]:
        from ._oap import envelope
        from ._protocol import AGENT

        request = envelope(AGENT, "auth.providers.request", {})
        async with self._transport.route(request_id=request["id"]) as route:
            await self._transport.send(request)
            frame = await route.next_frame(self._frame_timeout)
        if frame.get("type") == "error.response":
            raise _oap_auth_error(frame)
        if frame.get("type") != "auth.providers.response":
            raise MakaiAuthError("expected auth.providers.response", kind="transport_error")
        providers = _require_payload(frame).get("providers")
        if not isinstance(providers, list):
            raise MakaiAuthError("auth.providers.response has no providers array", kind="transport_error")
        result: List[ProviderAuthInfo] = []
        for item in providers:
            if not isinstance(item, dict):
                raise MakaiAuthError("auth provider is not an object", kind="transport_error")
            status = item.get("auth_status", "unknown")
            if status not in _VALID_AUTH_STATUSES:
                status = "unknown"
            result.append(ProviderAuthInfo(
                id=str(item.get("id", "")), name=str(item.get("name", "")),
                auth_kinds=_auth_kinds(item.get("auth_kinds")),
                auth_status=cast(AuthStatus, status),
                last_error=_optional_string_field(item, "last_error"),
            ))
        return result

    async def _oap_login(self, provider_id: str, handlers: Optional[AuthFlowHandlers]) -> None:
        from ._oap import envelope
        from ._protocol import AGENT

        if not provider_id:
            raise MakaiAuthError("login requires a provider id", kind="provider_error", code="invalid_request")
        effective = handlers or self._default_handlers
        start = envelope(AGENT, "auth.login.start.request", {"provider_id": provider_id})
        flow_id: Optional[str] = None
        settled = False
        expected_sequence = 1
        async with self._transport.route(request_id=start["id"]) as flow:
            try:
                await self._transport.send(start)
                response = await flow.next_frame(self._frame_timeout)
                if response.get("type") == "error.response":
                    raise _oap_auth_error(response)
                if response.get("type") != "auth.login.start.response":
                    raise MakaiAuthError("expected auth.login.start.response", kind="transport_error")
                flow_id = _require_payload(response).get("flow_id")
                if not isinstance(flow_id, str) or not flow_id:
                    raise MakaiAuthError("auth login start omitted flow_id", kind="transport_error")

                while True:
                    frame = await flow.next_frame(self._frame_timeout)
                    kind = frame.get("type")
                    if kind == "error.response":
                        raise _oap_auth_error(frame)
                    if kind not in ("auth.login.event", "auth.login.completed"):
                        raise MakaiAuthError(f"unexpected auth flow envelope: {kind}", kind="transport_error")
                    sequence = frame.get("sequence")
                    if not isinstance(sequence, int) or sequence != expected_sequence:
                        raise MakaiAuthError("auth flow sequence gap", kind="transport_error", code="protocol_violation")
                    expected_sequence += 1
                    payload = _require_payload(frame)
                    if payload.get("flow_id") != flow_id or payload.get("provider_id") != provider_id:
                        raise MakaiAuthError("auth flow identity changed", kind="transport_error", code="protocol_violation")

                    if kind == "auth.login.completed":
                        settled = True
                        status = payload.get("status")
                        if status == "success":
                            await self._emit(effective, AuthSuccessEvent(flow_id=flow_id, provider_id=provider_id))
                            return
                        raw_error = payload.get("error")
                        error = raw_error if isinstance(raw_error, dict) else {}
                        message = error.get("message") or ("auth login cancelled" if status == "cancelled" else "auth login failed")
                        raise MakaiAuthError(str(message), kind="cancelled" if status == "cancelled" else "provider_error",
                                             code=error.get("code") if isinstance(error.get("code"), str) else None)

                    event_kind = payload.get("kind")
                    if event_kind == "url":
                        event: AuthEvent = AuthUrlEvent(flow_id=flow_id, provider_id=provider_id,
                            url=str(payload.get("url", "")), instructions=_optional_string_field(payload, "instructions"))
                    elif event_kind == "progress":
                        event = AuthProgressEvent(flow_id=flow_id, provider_id=provider_id,
                                                  message=str(payload.get("message", "")))
                    elif event_kind == "prompt":
                        raise MakaiAuthError("manual login input cannot be sent over OAP",
                                             kind="provider_error", code="auth_input_unavailable")
                    else:
                        raise MakaiAuthError("unknown OAP auth event kind", kind="transport_error")
                    await self._emit(effective, event)
            except BaseException:
                if flow_id and not settled:
                    await self._transport.send_best_effort(envelope(
                        AGENT, "auth.login.cancel.request", {"flow_id": flow_id}))
                raise


    async def _emit(self, handlers: Optional[AuthFlowHandlers], event: AuthEvent) -> None:
        if handlers is None or handlers.on_event is None:
            return
        try:
            result = handlers.on_event(event)
            if inspect.isawaitable(result):
                await result
        except MakaiAuthError:
            raise
        except Exception as exc:
            raise MakaiAuthError(str(exc), kind="unknown") from exc


def flatten_auth_event(payload: Mapping[str, Any]) -> AuthEvent:
    """Convert an ``auth_event`` payload into a typed event.

    The wire shape nests the event under its variant key, for example
    ``{"prompt": {...}}``.
    """
    for variant in _EVENT_VARIANTS:
        value = payload.get(variant)
        if isinstance(value, dict):
            return _normalize(variant, value)
    raise MakaiAuthError(f"unknown auth_event variant: {dict(payload)!r}", kind="unknown")


def _oap_auth_error(frame: Mapping[str, Any]) -> MakaiAuthError:
    payload = frame.get("payload")
    if not isinstance(payload, dict):
        payload = {}
    detail = payload.get("error")
    if not isinstance(detail, dict):
        detail = payload
    code = detail.get("code")
    return MakaiAuthError(
        str(detail.get("message") or "OAP auth request failed"),
        kind="provider_error", code=code if isinstance(code, str) else None,
    )


def _normalize(variant: str, data: Mapping[str, Any]) -> AuthEvent:
    flow_id = _string_field(data, "flow_id")
    provider_id = _string_field(data, "provider_id")
    if variant == "auth_url":
        return AuthUrlEvent(
            flow_id=flow_id,
            provider_id=provider_id,
            url=_string_field(data, "url"),
            instructions=_optional_string_field(data, "instructions"),
        )
    if variant == "prompt":
        allow_empty = data.get("allow_empty")
        return AuthPromptEvent(
            flow_id=flow_id,
            prompt_id=_string_field(data, "prompt_id"),
            provider_id=provider_id,
            message=_string_field(data, "message"),
            allow_empty=allow_empty if isinstance(allow_empty, bool) else False,
        )
    if variant == "progress":
        return AuthProgressEvent(
            flow_id=flow_id, provider_id=provider_id, message=_string_field(data, "message")
        )
    if variant == "success":
        return AuthSuccessEvent(flow_id=flow_id, provider_id=provider_id)
    return AuthErrorEvent(
        flow_id=flow_id,
        provider_id=provider_id,
        message=_string_field(data, "message"),
        code=_optional_string_field(data, "code"),
    )


def _string_field(data: Mapping[str, Any], key: str) -> str:
    value = data.get(key)
    if not isinstance(value, str):
        raise MakaiAuthError(
            f'auth_event field "{key}" missing or not a string', kind="transport_error"
        )
    return value


def _optional_string_field(data: Mapping[str, Any], key: str) -> Optional[str]:
    value = data.get(key)
    if isinstance(value, str) and value:
        return value
    return None


def _require_payload(frame: Mapping[str, Any]) -> Dict[str, Any]:
    payload = frame.get("payload")
    if not isinstance(payload, dict):
        raise MakaiAuthError(
            f"envelope {frame.get('type')} missing payload object", kind="transport_error"
        )
    return payload



