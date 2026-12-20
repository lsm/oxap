mod anthropic;
mod anthropic_event;
mod anthropic_stream;
mod azure;
mod cache;
mod chunk;
mod compat;
mod conversation;
mod credential;
pub mod custom;
mod discovery;
mod events;
mod evidence;
mod google;
mod google_event;
mod google_stream;
mod listing;
mod models_dev;
mod ollama;
mod ollama_stream;
mod pretransform;
mod rates;
mod read_loop;
mod request;
mod responses;
mod responses_event;
mod responses_stream;
mod retry;
mod sse;
mod stream;
mod types;
mod usage;
mod zai;

pub use anthropic::{
    anthropic_thinking_for_level, build_anthropic_body, build_anthropic_headers, is_oauth_token,
    AnthropicOptions, CacheRetention, BETA_FLAGS_OAUTH, BETA_FLAGS_PLAIN, OAUTH_SYSTEM_TEXT,
    OAUTH_USER_AGENT,
};
pub use anthropic_event::{
    anthropic_empty_response_reason, parse_anthropic_event, AnthropicBlockType, AnthropicDelta,
    AnthropicEvent, API_ERROR_REASON, EMPTY_RESPONSE_REASON,
};
pub use anthropic_stream::AnthropicStream;
pub use azure::{
    azure_request_url, build_azure_body, build_azure_headers, AZURE_OPENAI_RESPONSES_API,
    AZURE_RESOURCE_NAME_ENV,
};
pub use cache::{home_listing_cache, ListingCache, LISTING_MAX_AGE, MAX_LISTING_BYTES};
pub use chunk::{calculate_cost, parse_chunk, Chunk, ReasoningDetail, ToolCallDelta};
pub use compat::{
    detect_provider_type, is_anthropic_host, is_command_code_model, is_deepseek_model,
    is_openai_host, is_transparent_openai_proxy, merge_compat, MergedCompat, ProviderType,
    MAX_TOKENS_COMPLETION, MAX_TOKENS_PLAIN,
};
pub use conversation::conversation_id;
pub use credential::{
    allows_anonymous, bearer_value, resolve_api_key, CredentialEnv, MissingApiKey,
    OPENAI_ANONYMOUS_BLOCKED,
};
pub use discovery::{Discoverer, Discovery, DiscoveryMode, ListedModel, LISTING_FETCH_TIMEOUT};
pub use events::{AssistantBlock, AssistantMessage, Event, EventKind};
pub use evidence::{run_evidence, EvidenceResult};
pub use google::{
    build_google_body, build_google_headers, google_request_url, google_thinking_config,
    GOOGLE_GENERATIVE_API,
};
pub use google_event::{parse_google_event, GoogleEvent, GooglePart};
pub use google_stream::GoogleStream;
pub use listing::{parse_model_listing, DiscoveredModel, InvalidListing};
pub use models_dev::refresh_models_dev_cache;
pub use ollama::{build_ollama_body, replayable_tool_arguments};
pub use ollama_stream::{
    ollama_request_url, parse_ollama_line, OllamaLine, OllamaToolCall, OLLAMA_CLOUD_BASE_URL,
    OLLAMA_LOCAL_BASE_URL,
};
pub use pretransform::{
    from_claude_code_name, mistral_tool_id, normalize_tool_id, pre_transform, TransformConfig,
};
pub use rates::{RateLimits, RATE_FALLBACK_MILLIS};
pub use read_loop::{
    error_detail, stream_anthropic, stream_azure, stream_google, stream_ollama, stream_openai,
    stream_responses, with_output_limit_hint, CANCELLED_REASON, READ_ERROR_REASON,
    READ_FAILED_REASON,
};
pub use request::build_openai_body;
pub use responses::{
    build_responses_body, build_responses_headers, responses_request_url, ResponsesOptions,
    ServiceTier, DEFAULT_CODEX_INSTRUCTIONS, OPENAI_CODEX_RESPONSES_API, OPENAI_RESPONSES_API,
};
pub use responses_event::{
    parse_responses_event, ResponsesEvent, ResponsesEventKind, ResponsesItem,
};
pub use responses_stream::ResponsesStream;
pub use retry::{retry_after_millis, Attempts};
pub use sse::{SseError, SseEvent, SseLimits, SseParser, DEFAULT_EVENT_LIMIT, DEFAULT_LINE_LIMIT};
pub use stream::{OpenAiStream, LATE_ARGUMENTS_REASON};
pub use types::{
    ArtifactReference, AssistantContent, CompatOptions, ContentPart, Context, Cost, ImagePart,
    Message, Model, Role, StopReason, StreamOptions, TextPart, ThinkingFormat, ThinkingPart, Tool,
    ToolCall, ToolChoice, ToolResult, Usage, UserContent,
};
pub use usage::{
    decode_opencode_go, fetch_usage, usage_digest, Meter, MeterStatus, Reading, UsageAnswer,
    UsageCache, UsageClock, UsageStatus, MAX_USAGE_BYTES, USAGE_FETCH_TIMEOUT,
    USAGE_REFRESH_MILLIS,
};
pub use zai::{
    evidence_request_body, inspect_evidence_sse, validate_preset, zai_china_coding_plan,
    zai_preset, EvidenceClass, Preset, Wire,
};
