import type { ApiId, ProviderId, ReasoningLevel } from "./models_types";
import type { AuthFlowHandlers } from "./auth_protocol";
import type { TimeoutDiagnostics } from "./timeout_diagnostics";
import type { OxapLogger } from "./logger";

export type AuthRetryPolicy = "manual" | "auto_once";

export type StopReason =
  | "end_turn"
  | "max_tokens"
  | "tool_use"
  | "stop_sequence"
  | "max_turns"
  | string;

export type TextContentPart = {
  type: "text";
  text: string;
  text_signature?: string;
};

export type ThinkingContentPart = {
  type: "thinking";
  thinking: string;
  thinking_signature?: string;
};

export type ImageContentPart = {
  type: "image";
  data: string;
  mime_type: string;
};

export type ToolCallContentPart = {
  type: "tool_call";
  tool_call_id: string;
  name: string;
  arguments_json: string;
  carry?: string;
};

export type ToolResultContentPart = {
  type: "tool_result";
  tool_call_id: string;
  tool_name: string;
  content: string | TextContentPart[];
  is_error?: boolean;
  details_json?: string;
};

export type ContentPart =
  | TextContentPart
  | ThinkingContentPart
  | ImageContentPart
  | ToolCallContentPart
  | ToolResultContentPart;

export interface ChatMessage {
  role: "system" | "developer" | "user" | "assistant" | "tool";
  content: string | ContentPart[];
  name?: string;
  tool_call_id?: string;
}

export interface ToolDefinition {
  name: string;
  description: string;
  parameters_schema_json: string;
  execute?: (args: Record<string, unknown>, context: { tool_call_id: string; tool_name: string; args_json: string }) => Promise<string | TextContentPart[]> | string | TextContentPart[];
}

export interface RunOptions {
  temperature?: number;
  max_tokens?: number;
  reasoning_effort?: ReasoningLevel;
  auth_retry_policy?: AuthRetryPolicy;
  session_id?: string;
  metadata?: Record<string, string>;
  headers?: Record<string, string>;
  signal?: AbortSignal;
}

export type UsageCountField = "input_tokens" | "output_tokens" | "total_tokens"
  | "cache_read_input_tokens" | "cache_write_input_tokens" | "reasoning_tokens";

export interface UnrepresentableUsageCount {
  code: "unrepresentable_count";
  field: UsageCountField;
  value: string;
}

export interface UsageSummary {
  input?: number;
  output?: number;
  cache_read?: number;
  cache_write?: number;
  reasoning?: number;
  total?: number;
  unrepresentable_counts?: UnrepresentableUsageCount[];
}

export interface AgentRunRequest {
  model_ref: string;
  messages: ChatMessage[];
  tools?: ToolDefinition[];
  options?: RunOptions;
}

export interface CompletionResponse {
  message: {
    role: "assistant";
    content: string | ContentPart[];
  };
  usage?: UsageSummary;
  provider_id: ProviderId;
  api: ApiId;
  model_id: string;
  stop_reason?: StopReason;
  error_message?: string;
}

export type AgentRunResponse = CompletionResponse;

export type ProviderStreamEvent =
  | { type: "message_start"; provider_id?: ProviderId; api?: ApiId; model_id?: string }
  | { type: "text_delta"; delta: string }
  | { type: "thinking_delta"; delta: string }
  | { type: "tool_call"; name: string; arguments_json: string; tool_call_id: string }
  | { type: "message_end"; usage?: UsageSummary; stop_reason?: StopReason; error_message?: string; message?: { role: "assistant"; content: string | ContentPart[] } }
  | { type: "error"; message: string; code?: string; provider_id?: string };

export type AgentStreamEvent =
  | ProviderStreamEvent
  | { type: "agent_start"; session_id?: string }
  | { type: "agent_end"; stop_reason?: StopReason; usage?: UsageSummary; error_message?: string; provider_id?: ProviderId; api?: ApiId; model_id?: string; message?: { role: "assistant"; content: string | ContentPart[] } }
  | { type: "turn_start" }
  | { type: "turn_end"; stop_reason?: StopReason; error_message?: string }
  | { type: "tool_execution_start"; tool_call_id: string; tool_name: string }
  | { type: "tool_execution_end"; tool_call_id: string; is_error?: boolean; result?: unknown };

export interface ProviderCompleteRequest {
  model_ref: string;
  messages: ChatMessage[];
  tools?: ToolDefinition[];
  options?: RunOptions;
}

export type ProviderCompleteResponse = CompletionResponse;

export interface OxapAgentApi {
  run(request: AgentRunRequest): Promise<AgentRunResponse>;
  stream(request: AgentRunRequest): AsyncIterable<AgentStreamEvent>;
  switchModel(sessionId: string, modelId: string): Promise<void>;
  runSelected(sessionId: string, messages: ChatMessage[]): Promise<AgentRunResponse>;
  streamSelected(sessionId: string, messages: ChatMessage[]): AsyncIterable<AgentStreamEvent>;
}

export interface Meter {
  id: string;
  kind: "window" | "rate" | "spend" | "balance";
  unit: "requests" | "tokens" | "credits" | "usd" | "cny" | "percent";
  used?: string;
  limit?: string;
  remaining?: string;
  used_percent?: number;
  resets_at?: string;
  status: "ok" | "warning" | "exhausted" | "unlimited";
  source: "endpoint" | "headers";
  observed_at: string;
  stale: boolean;
}

export interface ProviderUsage {
  provider_id: ProviderId;
  usage_status: "ok" | "unsupported" | "unavailable" | "error";
  meters: Meter[];
}

export interface ProviderUsageResponse {
  providers: ProviderUsage[];
}

export interface OxapProviderApi {
  usage(request?: { provider_id?: ProviderId; credential_ref?: string }): Promise<ProviderUsageResponse>;
  complete(request: ProviderCompleteRequest): Promise<ProviderCompleteResponse>;
  stream(request: ProviderCompleteRequest): AsyncIterable<ProviderStreamEvent>;
}

export type OxapStreamErrorKind = "provider_error" | "transport_error" | "aborted" | "unknown";

export class OxapStreamError extends Error {
  public readonly kind: OxapStreamErrorKind;
  public readonly code?: string;
  public readonly provider_id?: string;
  public readonly diagnostics?: TimeoutDiagnostics;

  constructor(message: string, options: { kind?: OxapStreamErrorKind; code?: string; provider_id?: string; diagnostics?: TimeoutDiagnostics } = {}) {
    super(message);
    this.name = "OxapStreamError";
    this.kind = options.kind ?? "unknown";
    this.code = options.code;
    this.provider_id = options.provider_id;
    this.diagnostics = options.diagnostics;
  }
}

export class OxapAuthRequiredError extends OxapStreamError {
  public readonly code = "auth_required";
  public readonly provider_id: ProviderId;

  constructor(providerId: ProviderId, message = `authentication required for provider ${providerId}`) {
    super(message, { kind: "provider_error", code: "auth_required", provider_id: providerId });
    this.name = "OxapAuthRequiredError";
    this.provider_id = providerId;
  }
}

export interface OxapClientOptions {
  auth?: {
    auth_retry_policy?: AuthRetryPolicy;
    handlers?: AuthFlowHandlers;
  };
  responseTimeoutMs?: number;
  idleTimeoutMs?: number;
  frameTimeoutMs?: number;
  logger?: OxapLogger;
}
