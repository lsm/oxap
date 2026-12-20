use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_stream::try_stream;
use futures_core::Stream;
use serde_json::json;

use crate::auth::AuthApi;
use crate::error::{Error, Result};
use crate::events::ProviderEvent;
use crate::execution::{provider_id_from_ref, ExecutionRequest};
use crate::ids::new_ulid;
use crate::transport::Transport;
use crate::types::{AuthRetryPolicy, CompletionResponse, ReasoningEffort};
use crate::wire::{Frame, PROVIDER_PROFILE};

#[derive(Clone)]
pub struct ProviderApi {
    pub(crate) transport: Arc<Transport>,
    pub(crate) auth: AuthApi,
    pub(crate) auth_retry_policy: Option<AuthRetryPolicy>,
    pub(crate) response_timeout: Duration,
}

impl std::fmt::Debug for ProviderApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderApi")
            .field("auth_retry_policy", &self.auth_retry_policy)
            .field("response_timeout", &self.response_timeout)
            .finish()
    }
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct Meter {
    pub id: String,
    pub kind: String,
    pub unit: String,
    pub used: Option<String>,
    pub limit: Option<String>,
    pub remaining: Option<String>,
    pub used_percent: Option<f64>,
    pub resets_at: Option<String>,
    pub status: String,
    pub source: String,
    pub observed_at: String,
    pub stale: bool,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ProviderUsage {
    pub provider_id: String,
    pub usage_status: String,
    pub meters: Vec<Meter>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ProviderUsageResponse {
    pub providers: Vec<ProviderUsage>,
}

impl ProviderApi {
    pub async fn usage(&self, provider_id: Option<&str>) -> Result<ProviderUsageResponse> {
        let payload = match provider_id {
            Some(id) => json!({"provider_id": id}),
            None => json!({}),
        };
        self.request_usage(payload).await
    }

    pub async fn usage_for_grant(
        &self,
        provider_id: &str,
        credential_ref: &str,
    ) -> Result<ProviderUsageResponse> {
        self.request_usage(json!({"provider_id": provider_id, "credential_ref": credential_ref}))
            .await
    }

    async fn request_usage(&self, payload: serde_json::Value) -> Result<ProviderUsageResponse> {
        let frame = self
            .transport
            .request_oxap(
                PROVIDER_PROFILE,
                "provider.usage.request",
                payload,
                None,
                self.response_timeout,
            )
            .await?;
        if frame.kind != "provider.usage.response" {
            return Err(Error::protocol(
                "unexpected OXAP usage response",
                Some("malformed_response"),
            ));
        }
        serde_json::from_value(frame.payload().clone()).map_err(|_| {
            Error::protocol(
                "invalid provider.usage.response",
                Some("malformed_response"),
            )
        })
    }

    pub async fn complete(&self, request: ExecutionRequest) -> Result<CompletionResponse> {
        request.validate()?;
        self.complete_oxap(&request).await
    }

    async fn complete_oxap(&self, request: &ExecutionRequest) -> Result<CompletionResponse> {
        let provider_id = provider_id_from_ref(&request.model_ref);
        match self.complete_oxap_once(request).await {
            Ok(response) => Ok(response),
            Err(error) if crate::oxap::is_auth_failure(&error) => {
                let Some(provider_id) = provider_id else {
                    return Err(error);
                };
                let policy = request
                    .options
                    .auth_retry_policy
                    .or(self.auth_retry_policy)
                    .unwrap_or_default();
                if policy != AuthRetryPolicy::AutoOnce {
                    return Err(Error::auth_required(
                        provider_id,
                        error.message().to_owned(),
                    ));
                }
                self.auth
                    .login(&provider_id, None)
                    .await
                    .map_err(|_| Error::auth_required(&provider_id, error.message().to_owned()))?;
                self.complete_oxap_once(request)
                    .await
                    .map_err(|retry_error| {
                        if crate::oxap::is_auth_failure(&retry_error) {
                            Error::auth_required(provider_id, retry_error.message().to_owned())
                        } else {
                            retry_error
                        }
                    })
            }
            Err(error) => Err(error),
        }
    }

    async fn complete_oxap_once(&self, request: &ExecutionRequest) -> Result<CompletionResponse> {
        let create = self
            .transport
            .request_oxap(
                PROVIDER_PROFILE,
                "inference.create.request",
                oxap_create_payload(request)?,
                None,
                self.response_timeout,
            )
            .await?;
        let inference_id = accepted_inference(&create)?;
        let mut subscription = self.transport.subscribe_inference(&inference_id);
        let mut guard = OxapInferenceGuard::new(Arc::clone(&self.transport), inference_id);
        loop {
            let frame = subscription
                .next_within(self.response_timeout, "inference.completed")
                .await?;
            match frame.kind.as_str() {
                "inference.completed" => {
                    guard.settle();
                    let final_message = frame.payload().get("message").ok_or_else(|| {
                        Error::protocol(
                            "inference.completed has no message",
                            Some("malformed_response"),
                        )
                    })?;
                    return crate::oxap::response(
                        final_message,
                        frame.payload(),
                        &request.model_ref,
                    );
                }
                "inference.failed" => {
                    guard.settle();
                    let err = frame.payload().get("error").unwrap_or(frame.payload());
                    return Err(Error::provider_stream(
                        err.get("message")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("inference failed"),
                        err.get("code")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned),
                        provider_id_from_ref(&request.model_ref),
                    ));
                }
                _ => {}
            }
        }
    }

    pub fn stream(
        &self,
        request: ExecutionRequest,
    ) -> impl Stream<Item = Result<ProviderEvent>> + Send + 'static {
        let this = self.clone();
        try_stream! {
            request.validate()?;
            let policy = request.options.auth_retry_policy.or(this.auth_retry_policy).unwrap_or_default();
            let provider_id = provider_id_from_ref(&request.model_ref);
            let mut retried = false;
            'oxap_attempt: loop {
                let inference_id = match this.transport.request_oxap(
                    PROVIDER_PROFILE, "inference.create.request", oxap_create_payload(&request)?, None, this.response_timeout,
                ).await.and_then(|frame| accepted_inference(&frame)) {
                    Ok(id) => id,
                    Err(error) if crate::oxap::is_auth_failure(&error) => {
                        let Some(provider_id) = provider_id.as_deref() else { Err(error)?; unreachable!() };
                        if !retried && policy == AuthRetryPolicy::AutoOnce {
                            retried = true;
                            this.auth.login(provider_id, None).await
                                .map_err(|_| Error::auth_required(provider_id, error.message().to_owned()))?;
                            continue 'oxap_attempt;
                        }
                        Err(Error::auth_required(provider_id, error.message().to_owned()))?
                    }
                    Err(error) => Err(error)?,
                };
                let mut subscription = this.transport.subscribe_inference(&inference_id);
                let mut guard = OxapInferenceGuard::new(Arc::clone(&this.transport), inference_id);
                let mut kinds = HashMap::<u64, String>::new();
                let mut start: Option<ProviderEvent> = None;
                let mut yielded_content = false;
                loop {
                    let frame = subscription.next_within(this.response_timeout, "inference event").await?;
                    let data = frame.payload();
                    match frame.kind.as_str() {
                        "inference.started" => {
                            let ref_parts = request.model_ref.split_once('/').and_then(|(provider, rest)| rest.split_once('@').map(|(api, model)| (provider, api, model)));
                            start = Some(ProviderEvent::MessageStart {
                                provider_id: ref_parts.map(|parts| parts.0.to_owned()),
                                api: ref_parts.map(|parts| parts.1.to_owned()),
                                model_id: ref_parts.map(|parts| parts.2.to_owned()),
                            });
                        }
                        "inference.part.started" => {
                            if let (Some(index), Some(kind)) = (data.get("part_index").and_then(serde_json::Value::as_u64), data.get("part_kind").and_then(serde_json::Value::as_str)) {
                                kinds.insert(index, kind.to_owned());
                            }
                        }
                        "inference.part.delta" => {
                            if let Some(start) = start.take() { yield start; }
                            yielded_content = true;
                            let index = data.get("part_index").and_then(serde_json::Value::as_u64).unwrap_or(0);
                            let delta = data.get("delta").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
                            match kinds.get(&index).map(String::as_str) {
                                Some("reasoning") => yield ProviderEvent::ThinkingDelta { delta },
                                Some("text") => yield ProviderEvent::TextDelta { delta },
                                Some("tool_call") => {},
                                _ => Err(Error::protocol("inference delta has no known part kind", Some("malformed_response")))?,
                            }
                        }
                        "inference.part.ended" if data.get("part_kind").and_then(serde_json::Value::as_str) == Some("tool_call") => {
                            if let Some(start) = start.take() { yield start; }
                            yielded_content = true;
                            let call = data.get("tool_call").unwrap_or(data);
                            yield ProviderEvent::ToolCall {
                                tool_call_id: call.get("tool_call_id").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned(),
                                name: call.get("name").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned(),
                                arguments_json: call.get("arguments_json").map(serde_json::Value::to_string).unwrap_or_else(|| "{}".to_owned()),
                            };
                        }
                        "inference.completed" => {
                            guard.settle();
                            if let Some(start) = start.take() { yield start; }
                            yield ProviderEvent::MessageEnd {
                                usage: crate::types::Usage::from_payload(data)?,
                                stop_reason: data.get("stop_reason").and_then(serde_json::Value::as_str).map(str::to_owned),
                                error_message: None,
                            };
                            return;
                        }
                        "inference.failed" => {
                            guard.settle();
                            let err = data.get("error").unwrap_or(data);
                            let error = Error::provider_stream(
                                err.get("message").and_then(serde_json::Value::as_str).unwrap_or("inference failed"),
                                err.get("code").and_then(serde_json::Value::as_str).map(str::to_owned),
                                provider_id.clone(),
                            );
                            if crate::oxap::is_auth_failure(&error) {
                                let Some(provider_id) = provider_id.as_deref() else { Err(error)?; unreachable!() };
                                if !yielded_content && !retried && policy == AuthRetryPolicy::AutoOnce {
                                    retried = true;
                                    this.auth.login(provider_id, None).await
                                        .map_err(|_| Error::auth_required(provider_id, error.message().to_owned()))?;
                                    continue 'oxap_attempt;
                                }
                                Err(Error::auth_required(provider_id, error.message().to_owned()))?;
                            }
                            Err(error)?;
                        }
                        _ => {}
                    }
                }
            }

        }
    }
}

fn oxap_create_payload(request: &ExecutionRequest) -> Result<serde_json::Value> {
    if request.tools.iter().any(crate::types::Tool::is_executable) {
        return Err(crate::oxap::unsupported(
            "client-executed tools on direct provider inference",
        ));
    }
    let mut payload = json!({
        "model_ref": request.model_ref,
        "messages": crate::oxap::messages(request)?,
        "stream": true,
    });
    let fields = payload
        .as_object_mut()
        .ok_or_else(|| Error::invalid_request("OXAP inference payload is not an object"))?;
    if let Some(tokens) = request.options.max_tokens {
        fields.insert("max_output_tokens".to_owned(), json!(tokens));
    }
    if let Some(temperature) = request.options.temperature {
        fields.insert("temperature".to_owned(), json!(temperature));
    }
    if let Some(reasoning) = request.options.reasoning_effort {
        fields.insert(
            "reasoning".to_owned(),
            json!({ "enabled": reasoning != ReasoningEffort::Off, "effort": format!("{reasoning:?}").to_lowercase() }),
        );
    }
    if let Some(metadata) = &request.options.metadata {
        fields.insert("metadata".to_owned(), json!(metadata));
    }
    if let Some(headers) = request
        .options
        .headers
        .as_ref()
        .filter(|headers| !headers.is_empty())
    {
        fields.insert("headers".to_owned(), json!(headers));
    }
    if !request.tools.is_empty() {
        let tools = request
            .tools
            .iter()
            .map(crate::oxap::tool_definition)
            .collect::<Result<Vec<_>>>()?;
        fields.insert("tools".to_owned(), json!(tools));
    }
    Ok(payload)
}

fn accepted_inference(frame: &Frame) -> Result<String> {
    if frame.kind != "inference.create.response" {
        return Err(Error::protocol(
            "unexpected OXAP inference response",
            Some("malformed_response"),
        ));
    }
    if frame
        .payload()
        .get("accepted")
        .and_then(serde_json::Value::as_bool)
        != Some(true)
    {
        let err = frame.payload().get("error").unwrap_or(frame.payload());
        return Err(Error::provider_stream(
            err.get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("inference rejected"),
            err.get("code")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            None,
        ));
    }
    frame.inference_id.clone().ok_or_else(|| {
        Error::protocol(
            "inference.create.response has no inference_id",
            Some("malformed_response"),
        )
    })
}

struct OxapInferenceGuard {
    transport: Arc<Transport>,
    id: String,
    settled: bool,
}

impl OxapInferenceGuard {
    fn new(transport: Arc<Transport>, id: String) -> Self {
        Self {
            transport,
            id,
            settled: false,
        }
    }
    fn settle(&mut self) {
        self.settled = true;
    }
}

impl Drop for OxapInferenceGuard {
    fn drop(&mut self) {
        if !self.settled {
            let _ = self.transport.send_oxap(
                PROVIDER_PROFILE,
                "inference.cancel.request",
                &new_ulid(),
                json!({ "reason": "client aborted" }),
                Some(("inference_id", &self.id)),
            );
        }
    }
}

#[cfg(test)]
mod create_payload_tests {
    use super::*;

    #[test]
    fn a_provider_call_carries_its_headers_and_a_call_without_them_sends_none() {
        let headed = ExecutionRequest::prompt(
            "opencode-go/openai-chat-completions@deepseek-v4.1-flash",
            "hello",
        )
        .with_header("x-opencode-session", "video-7");
        let payload = oxap_create_payload(&headed).expect("payload");
        assert_eq!(
            payload["headers"],
            json!({ "x-opencode-session": "video-7" })
        );
        let plain = ExecutionRequest::prompt("fixture/openai-responses@mock", "hello");
        let payload = oxap_create_payload(&plain).expect("payload");
        assert!(payload.get("headers").is_none());
    }

    #[test]
    fn reasoning_off_asks_the_endpoint_to_disable_reasoning() {
        for (effort, enabled, name) in [
            (ReasoningEffort::Off, false, "off"),
            (ReasoningEffort::Low, true, "low"),
        ] {
            let options = crate::types::RunOptions {
                reasoning_effort: Some(effort),
                ..Default::default()
            };
            let request = ExecutionRequest::prompt("fixture/openai-responses@mock", "hello")
                .with_options(options);
            let payload = oxap_create_payload(&request).expect("payload");
            assert_eq!(
                payload["reasoning"],
                json!({ "enabled": enabled, "effort": name })
            );
        }
    }
}
