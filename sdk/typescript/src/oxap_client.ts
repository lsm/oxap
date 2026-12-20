import { parse as parseLossless, isLosslessNumber } from "lossless-json";
import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface, type Interface as ReadlineInterface } from "node:readline";
import { ulid } from "ulid";
import { resolveOxapBinary } from "./binary_resolver";
import { isAbortError, raceWithAbort } from "./abort_signal";
import { AUTH_KINDS, AUTH_STATUSES, OxapAuthError, type AuthFlowHandlers, type AuthKind, type OxapAuthApi, type OxapAuthEvent, type ProviderAuthInfo } from "./auth_protocol";
import { OxapAuthRequiredError, OxapStreamError, type AgentRunRequest, type AgentRunResponse, type AgentStreamEvent, type ChatMessage, type CompletionResponse, type ContentPart, type ProviderUsageResponse, type OxapProviderApi, type ProviderCompleteRequest, type ProviderStreamEvent, type ToolDefinition, type UsageSummary, type UnrepresentableUsageCount } from "./execution_types";
import { OxapProtocolError, type ListModelsRequest, type ListModelsResponse, type OxapModelsApi, type ModelDescriptor, type ModelCost, type ModelLifecycle, type ModelSource, type ResolveModelRequest, type ResolveModelResponse } from "./models_types";
import type { CreateOxapClientOptions, OxapAgentModelsApi, OxapClient } from "./execution_client";

export const OXAP_PROTOCOL = "oxap";
export const OXAP_VERSION = "0.2";
export const OXAP_AGENT_PROFILE = `${OXAP_PROTOCOL}.agent-control-core` as const;
export const OXAP_PROVIDER_PROFILE = `${OXAP_PROTOCOL}.model-provider-core` as const;

export type OxapEnvelope = {
  protocol: typeof OXAP_PROTOCOL;
  version: typeof OXAP_VERSION;
  profile: string;
  type: string;
  id: string;
  payload: Record<string, unknown>;
  in_reply_to?: string;
  session_id?: string;
  run_id?: string;
  inference_id?: string;
  sequence?: number;
  capability_revision?: string;
};

export class OxapUnsupportedFeatureError extends Error {
  readonly code = "unsupported_feature";
  constructor(readonly feature: string) {
    super(`OXAP endpoint does not support ${feature}`);
    this.name = "OxapUnsupportedFeatureError";
  }
}

type Pending = { resolve: (frame: OxapEnvelope) => void; reject: (error: Error) => void; timer: NodeJS.Timeout };

class FrameQueue {
  private frames: OxapEnvelope[] = [];
  private waiting: Array<{ resolve: (frame: OxapEnvelope) => void; reject: (error: Error) => void; timer?: NodeJS.Timeout; signal?: AbortSignal; onAbort?: () => void }> = [];
  private closed?: Error;

  push(frame: OxapEnvelope): void {
    const next = this.waiting.shift();
    if (next) { clearTimeout(next.timer); if (next.signal && next.onAbort) next.signal.removeEventListener("abort", next.onAbort); next.resolve(frame); }
    else this.frames.push(frame);
  }

  next(timeoutMs: number | undefined, signal?: AbortSignal): Promise<OxapEnvelope> {
    if (signal?.aborted) return Promise.reject(abortError());
    const frame = this.frames.shift();
    if (frame) return Promise.resolve(frame);
    if (this.closed) return Promise.reject(this.closed);
    return new Promise<OxapEnvelope>((resolve, reject) => {
      const waiter = { resolve, reject, timer: undefined as NodeJS.Timeout | undefined, signal, onAbort: undefined as (() => void) | undefined };
      const remove = (): void => { const index = this.waiting.indexOf(waiter); if (index >= 0) this.waiting.splice(index, 1); if (signal && waiter.onAbort) signal.removeEventListener("abort", waiter.onAbort); };
      if (timeoutMs !== undefined) {
        waiter.timer = setTimeout(() => {
          remove();
          reject(new Error(`timed out waiting for OXAP event after ${timeoutMs}ms`));
        }, timeoutMs);
      }
      if (signal) {
        waiter.onAbort = () => { clearTimeout(waiter.timer); remove(); reject(abortError()); };
        signal.addEventListener("abort", waiter.onAbort, { once: true });
      }
      this.waiting.push(waiter);
    });
  }

  close(error: Error): void {
    this.closed = error;
    for (const waiter of this.waiting.splice(0)) { clearTimeout(waiter.timer); if (waiter.signal && waiter.onAbort) waiter.signal.removeEventListener("abort", waiter.onAbort); waiter.reject(error); }
  }
}

export class OxapStdioTransport {
  private child?: ChildProcessWithoutNullStreams;
  private reader?: ReadlineInterface;
  private pending = new Map<string, Pending>();
  private subscriptions = new Map<string, FrameQueue>();
  private orphaned = new Map<string, OxapEnvelope[]>();
  private closed?: Error;
  agentRevision?: string;
  agentEndpoint = "";
  agentFeatures: ReadonlySet<string> = new Set();
  agentSource = "";
  servesProvider = false;

  constructor(private readonly command: string, private readonly args: string[], private readonly options: { cwd?: string; env?: NodeJS.ProcessEnv; timeoutMs: number; handshakeTimeoutMs?: number }) {}

  async connect(): Promise<void> {
    this.child = spawn(this.command, this.args, { cwd: this.options.cwd, env: this.options.env, stdio: "pipe" });
    this.child.on("error", (error) => this.fail(error));
    this.child.on("exit", (code, signal) => this.fail(new Error(`OXAP process exited (code=${code}, signal=${signal})`)));
    this.child.stderr.resume();
    this.reader = createInterface({ input: this.child.stdout });
    this.reader.on("line", (line) => this.receive(line));
    try {
      const initialized = await this.request(OXAP_AGENT_PROFILE, "protocol.initialize.request", {
        protocol_versions: [OXAP_VERSION], profiles: [OXAP_AGENT_PROFILE], participant: { id: "sdk" },
      }, {}, this.options.handshakeTimeoutMs);
      if (initialized.type !== "protocol.initialize.response" || initialized.payload.protocol_version !== OXAP_VERSION || initialized.payload.profile !== OXAP_AGENT_PROFILE) {
        throw new OxapProtocolError("OXAP agent initialization did not negotiate agent-control-core", "protocol_mismatch");
      }
      const capabilities = await this.request(OXAP_AGENT_PROFILE, "capabilities.request", {}, {}, this.options.handshakeTimeoutMs);
      if (capabilities.type !== "capabilities.response") throw new OxapProtocolError("OXAP agent did not return capabilities", "protocol_mismatch");
      this.agentRevision = capabilities.capability_revision;
      this.agentEndpoint = isRecord(capabilities.payload.endpoint) ? str(capabilities.payload.endpoint.id) : "";
      this.agentFeatures = new Set(isRecord(capabilities.payload.features)
        ? Object.entries(capabilities.payload.features).filter(([, support]) => !(isRecord(support) && support.level === "unavailable")).map(([name]) => name)
        : []);
      this.agentSource = declaredToolSource(capabilities.payload.sources);
      const described = await this.request(OXAP_PROVIDER_PROFILE, "provider.describe.request", {}, {}, this.options.handshakeTimeoutMs).catch((error: unknown) => {
        const refused = error instanceof OxapUnsupportedFeatureError || (error instanceof OxapProtocolError && (error.code === "invalid_request" || error.code === "unsupported_request"));
        if (refused && !this.closed) return undefined;
        throw error;
      });
      if (described && described.type !== "provider.describe.response") throw new OxapProtocolError("OXAP provider did not return a descriptor", "protocol_mismatch");
      this.servesProvider = described !== undefined;
    } catch (error) {
      await this.close();
      throw error;
    }
  }

  request(profile: string, type: string, payload: Record<string, unknown>, scope: Partial<OxapEnvelope> = {}, timeoutMs = this.options.timeoutMs): Promise<OxapEnvelope> {
    const id = ulid();
    return new Promise<OxapEnvelope>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`timed out waiting for ${type} response after ${timeoutMs}ms`));
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      try { this.send(profile, type, payload, { ...scope, id }); }
      catch (error) { clearTimeout(timer); this.pending.delete(id); reject(error as Error); }
    }).then((response) => {
      if (response.type === "error.response") throw protocolError(response);
      return response;
    });
  }

  send(profile: string, type: string, payload: Record<string, unknown>, scope: Partial<OxapEnvelope> = {}): string {
    if (!this.child || this.closed) throw this.closed ?? new Error("OXAP transport is not connected");
    const id = scope.id ?? ulid();
    const envelope: OxapEnvelope = {
      protocol: OXAP_PROTOCOL, version: OXAP_VERSION, profile, type, id, payload,
      ...(scope.inference_id ? { inference_id: scope.inference_id } : {}),
      ...(scope.session_id ? { session_id: scope.session_id } : {}),
      ...(scope.run_id ? { run_id: scope.run_id } : {}),
      ...(profile === OXAP_AGENT_PROFILE && this.agentRevision && type !== "protocol.initialize.request" && type !== "capabilities.request" ? { capability_revision: this.agentRevision } : {}),
    };
    this.child.stdin.write(`${JSON.stringify(envelope)}\n`);
    return id;
  }

  subscribe(profile: string, kind: "session" | "inference" | "flow", id: string): FrameQueue {
    const key = `${profile}|${kind}|${id}`;
    if (this.subscriptions.has(key)) throw new Error(`OXAP route already subscribed: ${key}`);
    const queue = new FrameQueue();
    if (this.closed) { queue.close(this.closed); return queue; }
    this.subscriptions.set(key, queue);
    for (const frame of this.orphaned.get(key) ?? []) queue.push(frame);
    this.orphaned.delete(key);
    return queue;
  }

  unsubscribe(profile: string, kind: "session" | "inference" | "flow", id: string): void {
    this.subscriptions.delete(`${profile}|${kind}|${id}`);
  }

  private receive(line: string): void {
    let frame: OxapEnvelope;
    try {
      const decoded = parseLossless(line);
      if (isRecord(decoded) && isRecord(decoded.payload) && Object.hasOwn(decoded.payload, "usage")) {
        decoded.payload.usage = wireUsage(decoded.payload.usage);
      }
      frame = ordinaryNumbers(decoded) as OxapEnvelope;
      if (!isRecord(frame)) throw new Error("invalid OXAP envelope");
      if (frame.protocol !== OXAP_PROTOCOL || frame.version !== OXAP_VERSION) {
        throw new OxapProtocolError(`OXAP frame is on ${String(frame.protocol)} ${String(frame.version)}, not ${OXAP_PROTOCOL} ${OXAP_VERSION}`, "version_mismatch");
      }
      if (!([OXAP_AGENT_PROFILE, OXAP_PROVIDER_PROFILE] as readonly string[]).includes(frame.profile) || typeof frame.type !== "string" || typeof frame.id !== "string" || !isRecord(frame.payload)) {
        throw new Error("invalid OXAP envelope");
      }
    } catch (error) { this.fail(error instanceof OxapProtocolError ? error : new OxapProtocolError("invalid OXAP frame", "malformed_response")); return; }
    if (frame.in_reply_to) {
      const pending = this.pending.get(frame.in_reply_to);
      if (pending) { this.pending.delete(frame.in_reply_to); clearTimeout(pending.timer); pending.resolve(frame); return; }
    }
    const flowId = frame.profile === OXAP_AGENT_PROFILE ? str(frame.payload.flow_id) : "";
    const kind = frame.inference_id ? "inference" : frame.session_id ? "session" : flowId ? "flow" : undefined;
    const routeId = frame.inference_id ?? frame.session_id ?? flowId;
    if (kind && routeId) {
      const key = `${frame.profile}|${kind}|${routeId}`;
      const queue = this.subscriptions.get(key);
      if (queue) queue.push(frame);
      else if (this.orphaned.has(key) || this.orphaned.size < 64) {
        const waiting = this.orphaned.get(key) ?? [];
        if (waiting.length < 256) waiting.push(frame);
        this.orphaned.set(key, waiting);
      }
    }
  }

  private fail(error: Error): void {
    if (this.closed) return;
    this.closed = error;
    for (const pending of this.pending.values()) { clearTimeout(pending.timer); pending.reject(error); }
    this.pending.clear();
    for (const queue of this.subscriptions.values()) queue.close(error);
  }

  async close(): Promise<void> {
    const child = this.child;
    if (!child) return;
    this.child = undefined;
    this.reader?.close();
    this.fail(new Error("OXAP transport closed"));
    child.stdin.end();
    if (child.exitCode === null && child.signalCode === null) {
      await new Promise<void>((resolve) => {
        const timer = setTimeout(() => { child.kill(); resolve(); }, 500);
        child.once("exit", () => { clearTimeout(timer); resolve(); });
      });
    }
  }
}

function isRecord(value: unknown): value is Record<string, unknown> { return value !== null && typeof value === "object" && !Array.isArray(value); }
function abortError(): Error { const error = new Error("operation aborted"); error.name = "AbortError"; return error; }
function str(value: unknown): string { return typeof value === "string" ? value : ""; }

function declaredToolSource(sources: unknown): string {
  if (!Array.isArray(sources)) return "";
  let first = "";
  for (const source of sources) {
    if (!isRecord(source)) continue;
    const id = str(source.id);
    if (!id) continue;
    if (source.kind === "native") return id;
    if (!first) first = id;
  }
  return first;
}
function payload(frame: OxapEnvelope): Record<string, unknown> { return frame.payload; }
function protocolError(frame: OxapEnvelope): Error {
  const error = isRecord(frame.payload.error) ? frame.payload.error : frame.payload;
  if (error.code === "unsupported_feature") return new OxapUnsupportedFeatureError(str(error.message) || frame.type);
  return new OxapProtocolError(str(error.message) || `${frame.type} failed`, str(error.code) || undefined);
}
function unsupported(feature: string): never { throw new OxapUnsupportedFeatureError(feature); }
function authFailure(error: unknown): boolean {
  const code = error instanceof OxapStreamError || error instanceof OxapProtocolError ? error.code : undefined;
  return code === "auth_required" || code === "credential_missing" || code === "credential_expired" || code === "credential_rejected" || code === "auth_expired";
}
function providerFromRef(modelRef: string): string | undefined {
  const slash = modelRef.indexOf("/");
  return slash > 0 ? modelRef.slice(0, slash) : undefined;
}

function toOxapMessages(messages: ChatMessage[]): Array<{ role: ChatMessage["role"]; content: string | Record<string, unknown>[] }> {
  return messages.map((message) => {
    const content = typeof message.content === "string" ? message.content : message.content.map((part) => {
      switch (part.type) {
        case "text": return { type: "text", text: part.text };
        case "thinking": return { type: "reasoning", reasoning: part.thinking, ...(part.thinking_signature ? { carry: part.thinking_signature } : {}) };
        case "tool_call": return { type: "tool_call", tool_call_id: part.tool_call_id, name: part.name, arguments_json: JSON.parse(part.arguments_json), ...(part.carry ? { carry: part.carry } : {}) };
        case "tool_result": return { type: "tool_result", tool_call_id: part.tool_call_id, result: part.content, is_error: part.is_error ?? false };
        case "image": return { type: "image", image: { data: part.data, media_type: part.mime_type } };
      }
    });
    if (message.role === "tool") {
      if (!message.tool_call_id) throw new OxapProtocolError("tool message requires tool_call_id on OXAP", "invalid_request");
      if (Array.isArray(content) && content.length === 1 && content[0]?.type === "tool_result") {
        if (content[0].tool_call_id !== message.tool_call_id) throw new OxapProtocolError("tool result id disagrees with message tool_call_id", "invalid_request");
        return { role: "tool", content };
      }
      return { role: "tool", content: [{ type: "tool_result", tool_call_id: message.tool_call_id, result: content }] };
    }
    return { role: message.role, content };
  });
}

function fromOxapContent(content: unknown): string | ContentPart[] {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content.flatMap((raw): ContentPart[] => {
    if (!isRecord(raw)) return [];
    if (raw.type === "text") return [{ type: "text", text: str(raw.text) }];
    if (raw.type === "reasoning") return [{ type: "thinking", thinking: str(raw.reasoning), ...(typeof raw.carry === "string" ? { thinking_signature: raw.carry } : {}) }];
    if (raw.type === "tool_call") return [{ type: "tool_call", tool_call_id: str(raw.tool_call_id), name: str(raw.name), arguments_json: JSON.stringify(raw.arguments_json ?? {}), ...(typeof raw.carry === "string" ? { carry: raw.carry } : {}) }];
    if (raw.type === "tool_result") return [{ type: "tool_result", tool_call_id: str(raw.tool_call_id), tool_name: "", content: typeof raw.result === "string" ? raw.result : JSON.stringify(raw.result ?? ""), is_error: raw.is_error === true }];
    if (raw.type === "image") {
      const value = isRecord(raw.image) ? raw.image : {};
      if (typeof value.data === "string" && typeof value.media_type === "string") return [{ type: "image", data: value.data, mime_type: value.media_type }];
      unsupported("URL image content in an OXAP response");
    }
    unsupported(`OXAP response content part ${str(raw.type) || "unknown"}`);
  });
}

function parseInputSchema(raw: string): unknown {
  try { return JSON.parse(raw); }
  catch { throw new OxapProtocolError("tool parameters_schema_json is not valid JSON", "invalid_request"); }
}

const USAGE_FIELDS = {
  input_tokens: "input", output_tokens: "output", total_tokens: "total",
  cache_read_input_tokens: "cache_read", cache_write_input_tokens: "cache_write", reasoning_tokens: "reasoning",
} as const;

function wireUsage(value: unknown): Record<string, unknown> {
  if (!isRecord(value) || isLosslessNumber(value)) throw new OxapProtocolError("OXAP usage must be an object", "malformed_response");
  const result: Record<string, unknown> = {};
  const unrepresentable: UnrepresentableUsageCount[] = [];
  for (const field of Object.keys(USAGE_FIELDS) as Array<keyof typeof USAGE_FIELDS>) {
    if (!Object.hasOwn(value, field)) continue;
    const raw = value[field];
    if (!isLosslessNumber(raw) || !/^(0|[1-9][0-9]*)$/.test(raw.value) || BigInt(raw.value) > 18446744073709551615n) {
      throw new OxapProtocolError(`OXAP usage ${field} must be an unsigned 64-bit integer`, "malformed_response");
    }
    if (BigInt(raw.value) > BigInt(Number.MAX_SAFE_INTEGER)) {
      unrepresentable.push({ code: "unrepresentable_count", field, value: raw.value });
    } else result[field] = Number(raw.value);
  }
  if (unrepresentable.length) result.unrepresentable_counts = unrepresentable;
  return result;
}

function ordinaryNumbers(value: unknown): unknown {
  if (isLosslessNumber(value)) return Number(value.value);
  if (Array.isArray(value)) return value.map(ordinaryNumbers);
  if (isRecord(value)) return Object.fromEntries(Object.entries(value).map(([key, member]) => [key, ordinaryNumbers(member)]));
  return value;
}

function usage(value: unknown): UsageSummary | undefined {
  if (!isRecord(value)) return undefined;
  const result: UsageSummary = {};
  for (const [wire, field] of Object.entries(USAGE_FIELDS)) {
    if (typeof value[wire] === "number") result[field] = value[wire];
  }
  if (Array.isArray(value.unrepresentable_counts)) result.unrepresentable_counts = value.unrepresentable_counts as UnrepresentableUsageCount[];
  return result;
}

function modelCost(raw: Record<string, unknown>): ModelCost {
  return {
    ...(typeof raw.input === "number" ? { input: raw.input } : {}),
    ...(typeof raw.output === "number" ? { output: raw.output } : {}),
    ...(typeof raw.cache_read === "number" ? { cache_read: raw.cache_read } : {}),
    ...(typeof raw.cache_write === "number" ? { cache_write: raw.cache_write } : {}),
  };
}

function modelParts(modelRef: string): { provider_id: string; api: string; model_id: string } {
  const match = /^([^/]+)\/([^@]+)@(.+)$/.exec(modelRef);
  if (!match) throw new TypeError("model_ref must be provider_id/wire@model_id");
  return { provider_id: match[1], api: match[2], model_id: match[3] };
}

class StdioProviderApi implements OxapProviderApi {
  constructor(private readonly transport: OxapStdioTransport, private readonly idleTimeoutMs: number | undefined, private readonly authRetryPolicy?: string, private readonly auth?: OxapAuthApi, private readonly authHandlers?: AuthFlowHandlers) {}

  async usage(request: { provider_id?: string; credential_ref?: string } = {}): Promise<ProviderUsageResponse> {
    if (!this.transport.servesProvider) unsupported("the model-provider-core profile");
    const frame = await this.transport.request(OXAP_PROVIDER_PROFILE, "provider.usage.request", {
      ...(request.provider_id === undefined ? {} : { provider_id: request.provider_id }),
      ...(request.credential_ref === undefined ? {} : { credential_ref: request.credential_ref }),
    });
    const providers = frame.payload.providers;
    if (frame.type !== "provider.usage.response" || !Array.isArray(providers) ||
        providers.some(p => typeof p?.provider_id !== "string" || typeof p.usage_status !== "string" || !Array.isArray(p.meters))) {
      throw new OxapProtocolError("invalid provider.usage.response", "malformed_response");
    }
    return { providers };
  }

  async complete(request: ProviderCompleteRequest): Promise<CompletionResponse> {
    if (!this.transport.servesProvider) unsupported("the model-provider-core profile");
    let final: CompletionResponse | undefined;
    let text = "";
    for await (const event of this.stream(request)) {
      if (event.type === "text_delta") text += event.delta;
      if (event.type === "message_end") {
        const ref = modelParts(request.model_ref);
        final = { message: event.message ?? { role: "assistant", content: text }, usage: event.usage, stop_reason: event.stop_reason, ...ref };
      }
    }
    if (!final) throw new OxapStreamError("inference ended without inference.completed", { kind: "transport_error" });
    return final;
  }

  async *stream(request: ProviderCompleteRequest): AsyncIterable<ProviderStreamEvent> {
    let retried = false;
    for (;;) {
      let yieldedContent = false;
      const preamble: ProviderStreamEvent[] = [];
      try {
        for await (const event of this.streamOnce(request)) {
          if (!yieldedContent && event.type === "message_start") { preamble.push(event); continue; }
          if (!yieldedContent) { yieldedContent = true; for (const earlier of preamble) yield earlier; }
          yield event;
        }
        return;
      } catch (error) {
        if (authFailure(error)) {
          const providerId = providerFromRef(request.model_ref);
          if (!yieldedContent && !retried && providerId && (request.options?.auth_retry_policy ?? this.authRetryPolicy) === "auto_once" && this.auth) {
            retried = true;
            try { await this.auth.login(providerId, this.authHandlers, { signal: request.options?.signal }); }
            catch (loginError) {
              if (request.options?.signal?.aborted) throw new OxapStreamError("provider inference aborted", { kind: "aborted" });
              throw new OxapAuthRequiredError(providerId, error instanceof Error ? error.message : "authentication required");
            }
            continue;
          }
          if (providerId) throw new OxapAuthRequiredError(providerId, error instanceof Error ? error.message : "authentication required");
        }
        throw error;
      }
    }
  }

  private async *streamOnce(request: ProviderCompleteRequest): AsyncIterable<ProviderStreamEvent> {
    if (!this.transport.servesProvider) unsupported("the model-provider-core profile");
    const signal = request.options?.signal;
    if (signal?.aborted) throw abortError();
    if (request.tools?.some((tool) => tool.execute)) unsupported("client-executed tools on direct provider inference");
    const create = await this.transport.request(OXAP_PROVIDER_PROFILE, "inference.create.request", {
      model_ref: request.model_ref, messages: toOxapMessages(request.messages), stream: true,
      ...(request.tools?.length ? { tools: request.tools.map((tool) => ({ name: tool.name, description: tool.description, input_schema: parseInputSchema(tool.parameters_schema_json) })) } : {}),
      ...(request.options?.max_tokens !== undefined ? { max_output_tokens: request.options.max_tokens } : {}),
      ...(request.options?.temperature !== undefined ? { temperature: request.options.temperature } : {}),
      ...(request.options?.reasoning_effort ? { reasoning: { enabled: request.options.reasoning_effort !== "off", effort: request.options.reasoning_effort } } : {}),
      ...(request.options?.metadata ? { metadata: request.options.metadata } : {}),
      ...(request.options?.headers && Object.keys(request.options.headers).length ? { headers: request.options.headers } : {}),
    });
    if (create.type !== "inference.create.response") throw new OxapProtocolError(`unexpected ${create.type}`, "malformed_response");
    if (create.payload.accepted !== true) {
      const err = isRecord(create.payload.error) ? create.payload.error : {};
      throw new OxapStreamError(str(err.message) || "inference rejected", { kind: "provider_error", code: str(err.code) || undefined });
    }
    const inferenceId = create.inference_id;
    if (!inferenceId) throw new OxapProtocolError("inference.create.response has no inference_id", "malformed_response");
    const queue = this.transport.subscribe(OXAP_PROVIDER_PROFILE, "inference", inferenceId);
    const ref = modelParts(request.model_ref);
    const partKinds = new Map<number, string>();
    let settled = false;
    try {
      while (true) {
        if (signal?.aborted) throw abortError();
        const frame = await queue.next(this.idleTimeoutMs, signal);
        const data = payload(frame);
        if (frame.type === "inference.started") { yield { type: "message_start", ...ref }; continue; }
        if (frame.type === "inference.part.started") {
          if (typeof data.part_index === "number") partKinds.set(data.part_index, str(data.part_kind));
          continue;
        }
        if (frame.type === "inference.part.delta") {
          const kind = partKinds.get(typeof data.part_index === "number" ? data.part_index : -1);
          if (kind === "reasoning") yield { type: "thinking_delta", delta: str(data.delta) };
          else if (kind === "text") yield { type: "text_delta", delta: str(data.delta) };
          else if (kind !== "tool_call") throw new OxapProtocolError("inference delta has no known part kind", "malformed_response");
          continue;
        }
        if (frame.type === "inference.part.ended" && data.part_kind === "tool_call" && isRecord(data.tool_call)) {
          yield { type: "tool_call", tool_call_id: str(data.tool_call.tool_call_id), name: str(data.tool_call.name), arguments_json: JSON.stringify(data.tool_call.arguments_json ?? {}) };
          continue;
        }
        if (frame.type === "inference.completed") {
          settled = true;
          const finalMessage = isRecord(data.message) ? data.message : {};
          yield { type: "message_end", usage: usage(data.usage), stop_reason: str(data.stop_reason), message: { role: "assistant", content: fromOxapContent(finalMessage.content) } };
          return;
        }
        if (frame.type === "inference.failed") {
          settled = true;
          const err = isRecord(data.error) ? data.error : {};
          throw new OxapStreamError(str(err.message) || "inference failed", { kind: "provider_error", code: str(err.code) || undefined });
        }
      }
    } finally {
      this.transport.unsubscribe(OXAP_PROVIDER_PROFILE, "inference", inferenceId);
      if (!settled) {
        try { this.transport.send(OXAP_PROVIDER_PROFILE, "inference.cancel.request", { reason: "client stopped" }, { inference_id: inferenceId }); } catch {}
      }
    }
  }
}

function oxapModelLifecycle(value: unknown): { lifecycle?: ModelLifecycle } {
  if (value === undefined) {
    return {};
  }
  if (value === "stable" || value === "preview" || value === "deprecated") {
    return { lifecycle: value };
  }
  throw new OxapProtocolError(
    "provider model entry lifecycle must be stable, preview or deprecated when present",
    "malformed_response",
  );
}

function oxapModelAuthStatus(value: unknown): { auth_status: ModelDescriptor["auth_status"] } {
  if (value === undefined) {
    return { auth_status: "unknown" };
  }
  if (typeof value === "string" && (AUTH_STATUSES as readonly string[]).includes(value)) {
    return { auth_status: value as ModelDescriptor["auth_status"] };
  }
  throw new OxapProtocolError(
    "provider model entry auth_status must be one of authenticated, login_required, expired, refreshing, login_in_progress, failed or unknown when present",
    "malformed_response",
  );
}

function oxapModelSource(value: unknown): { source?: ModelSource } {
  if (value === undefined) {
    return {};
  }
  if (value === "discovered") {
    return { source: "dynamic" };
  }
  if (value === "fallback") {
    return { source: "static_fallback" };
  }
  throw new OxapProtocolError(
    "provider model entry source must be discovered or fallback when present",
    "malformed_response",
  );
}

class StdioModelsApi implements OxapModelsApi {
  constructor(private readonly transport: OxapStdioTransport) {}
  async list(request: ListModelsRequest = {}): Promise<ListModelsResponse> {
    if (!this.transport.servesProvider) unsupported("the model-provider-core profile");
    const frame = await this.transport.request(OXAP_PROVIDER_PROFILE, "provider.models.list.request", request.provider_id ? { provider_id: request.provider_id } : {});
    if (frame.type !== "provider.models.list.response" || !Array.isArray(frame.payload.models)) throw new OxapProtocolError("invalid provider.models.list.response", "malformed_response");
    const models: ModelDescriptor[] = frame.payload.models.map((raw) => {
      if (!isRecord(raw)) throw new OxapProtocolError("provider model entry must be an object", "malformed_response");
      return ({
      model_ref: str(raw.model_ref), model_id: str(raw.model_id), display_name: str(raw.display_name) || str(raw.model_id),
      provider_id: str(raw.provider_id), api: str(raw.wire), ...oxapModelAuthStatus(raw.auth_status),
      ...oxapModelLifecycle(raw.lifecycle),
      capabilities: Array.isArray(raw.capabilities) ? raw.capabilities.filter((v): v is ModelDescriptor["capabilities"][number] => typeof v === "string") : [],
      ...oxapModelSource(raw.source),
      ...(typeof raw.context_window === "number" ? { context_window: raw.context_window } : {}),
      ...(typeof raw.max_output_tokens === "number" ? { max_output_tokens: raw.max_output_tokens } : {}),
      ...(isRecord(raw.cost) ? { cost: modelCost(raw.cost) } : {}),
      ...(Array.isArray(raw.input_modalities) ? { input_modalities: raw.input_modalities.filter((v): v is string => typeof v === "string") as NonNullable<ModelDescriptor["input_modalities"]> } : {}),
      ...(Array.isArray(raw.output_modalities) ? { output_modalities: raw.output_modalities.filter((v): v is string => typeof v === "string") as NonNullable<ModelDescriptor["output_modalities"]> } : {}),
      ...(Array.isArray(raw.reasoning_levels) ? { reasoning_levels: raw.reasoning_levels.filter((v): v is string => typeof v === "string") as NonNullable<ModelDescriptor["reasoning_levels"]> } : {}),
      ...(typeof raw.release_date === "string" ? { release_date: raw.release_date } : {}),
      ...(typeof raw.family === "string" ? { family: raw.family } : {}),
    });
    }).filter((model) => (!request.api || model.api === request.api) && (!request.model_id || model.model_id === request.model_id) && (request.include_deprecated || model.lifecycle !== "deprecated") && (request.include_login_required || model.auth_status !== "login_required"));
    const catalog = isRecord(frame.payload.catalog)
      ? {
          ...(typeof frame.payload.catalog.observed_at_ms === "number" ? { observed_at_ms: frame.payload.catalog.observed_at_ms } : {}),
          ...(typeof frame.payload.catalog.complete === "boolean" ? { complete: frame.payload.catalog.complete } : {}),
        }
      : undefined;
    return { models, ...(catalog ? { catalog } : {}), fetched_at_ms: Date.now(), cache_max_age_ms: 0 };
  }
  async resolve(request: ResolveModelRequest): Promise<ResolveModelResponse> {
    const listed = await this.list({ provider_id: request.provider_id, api: request.api, model_id: request.model_id, include_deprecated: true, include_login_required: true });
    const model = listed.models[0];
    if (!model) throw new OxapProtocolError("model not found", "model_not_found");
    return { model };
  }
}

class StdioAuthApi implements OxapAuthApi {
  constructor(private readonly transport: OxapStdioTransport, private readonly timeoutMs: number, private readonly defaults?: AuthFlowHandlers) {}

  async listProviders(): Promise<ProviderAuthInfo[]> {
    const frame = await this.transport.request(OXAP_AGENT_PROFILE, "auth.providers.request", {});
    if (frame.type !== "auth.providers.response" || !Array.isArray(frame.payload.providers)) {
      throw new OxapProtocolError("invalid auth.providers.response", "malformed_response");
    }
    return frame.payload.providers.map((raw) => {
      if (!isRecord(raw) || !str(raw.id) || !str(raw.name) || !AUTH_STATUSES.some((status) => status === raw.auth_status)) {
        throw new OxapProtocolError("invalid auth provider descriptor", "malformed_response");
      }
      const kinds = raw.auth_kinds;
      return {
        id: str(raw.id), name: str(raw.name),
        auth_kinds: Array.isArray(kinds)
          ? kinds.filter((kind): kind is AuthKind => AUTH_KINDS.includes(kind as AuthKind))
          : [],
        auth_status: raw.auth_status as ProviderAuthInfo["auth_status"],
        ...(typeof raw.last_error === "string" ? { last_error: raw.last_error } : {}),
        ...(str(raw.override_host) ? { override_host: str(raw.override_host) } : {}),
      };
    });
  }

  async login(providerId: string, handlers?: AuthFlowHandlers, options?: { signal?: AbortSignal }): Promise<{ status: "success" }> {
    const signal = options?.signal;
    if (signal?.aborted) throw new OxapAuthError("auth login aborted", { kind: "cancelled" });
    const started = await this.transport.request(OXAP_AGENT_PROFILE, "auth.login.start.request", { provider_id: providerId });
    if (started.type !== "auth.login.start.response" || !str(started.payload.flow_id)) {
      throw new OxapProtocolError("invalid auth.login.start.response", "malformed_response");
    }
    const flowId = str(started.payload.flow_id);
    const queue = this.transport.subscribe(OXAP_AGENT_PROFILE, "flow", flowId);
    const effective = handlers ?? this.defaults;
    const notify = (event: OxapAuthEvent): void => {
      try { effective?.onEvent?.(event); }
      catch (error) { throw new OxapAuthError(error instanceof Error ? error.message : String(error), { kind: "unknown" }); }
    };
    let settled = false;
    let sequence = 0;
    try {
      while (true) {
        let frame: OxapEnvelope;
        try { frame = await queue.next(this.timeoutMs, signal); }
        catch (error) {
          if (isAbortError(error)) throw new OxapAuthError("auth login aborted", { kind: "cancelled" });
          throw error;
        }
        if (!Number.isInteger(frame.sequence) || frame.sequence !== sequence + 1) {
          throw new OxapProtocolError("auth flow sequence is not contiguous", "malformed_response");
        }
        sequence = frame.sequence;
        const data = frame.payload;
        if (str(data.flow_id) !== flowId || str(data.provider_id) !== providerId) {
          throw new OxapProtocolError("auth flow identity mismatch", "malformed_response");
        }
        if (frame.type === "auth.login.event") {
          let event: OxapAuthEvent;
          if (data.kind === "url" && str(data.url)) {
            event = { type: "auth_url", flow_id: flowId, provider_id: providerId, url: str(data.url), ...(typeof data.instructions === "string" ? { instructions: data.instructions } : {}) };
          } else if (data.kind === "prompt") {
            throw new OxapAuthError("manual login input cannot be sent over OXAP", { kind: "provider_error", code: "auth_input_unavailable" });
          } else if (data.kind === "progress" && str(data.message)) {
            event = { type: "progress", flow_id: flowId, provider_id: providerId, message: str(data.message) };
          } else {
            throw new OxapProtocolError("invalid auth.login.event", "malformed_response");
          }
          notify(event);
          continue;
        }
        if (frame.type !== "auth.login.completed") throw new OxapProtocolError(`unexpected auth flow frame: ${frame.type}`, "malformed_response");
        settled = true;
        if (data.status === "success") {
          notify({ type: "success", flow_id: flowId, provider_id: providerId });
          return { status: "success" };
        }
        const err = isRecord(data.error) ? data.error : {};
        const message = str(err.message) || (data.status === "cancelled" ? "auth login cancelled" : "auth login failed");
        notify({ type: "error", flow_id: flowId, provider_id: providerId, message, ...(str(err.code) ? { code: str(err.code) } : {}) });
        if (data.status === "cancelled") throw new OxapAuthError(message, { kind: "cancelled", code: str(err.code) || undefined });
        if (data.status === "failed") throw new OxapAuthError(message, { kind: "provider_error", code: str(err.code) || undefined });
        throw new OxapProtocolError("invalid auth.login.completed status", "malformed_response");
      }
    } finally {
      this.transport.unsubscribe(OXAP_AGENT_PROFILE, "flow", flowId);
      if (!settled) {
        try { this.transport.send(OXAP_AGENT_PROFILE, "auth.login.cancel.request", { flow_id: flowId }); } catch {}
      }
    }
  }
}

const SDK_PARTICIPANT = "sdk";
const OXAP_AGENT_ENDPOINT = "oxap.agent";

async function resolveProvidedCall(call: Record<string, unknown>, tools: ToolDefinition[], sessionId: string, runId: string): Promise<Record<string, unknown>> {
  const toolCallId = str(call.tool_call_id);
  const toolName = str(call.name);
  const argsJson = typeof call.arguments_json === "string" ? call.arguments_json : JSON.stringify(call.arguments_json ?? {});
  const answer: Record<string, unknown> = {
    interaction_id: str(call.interaction_id), session_id: sessionId, run_id: runId, tool_call_id: toolCallId,
    requested_by: str(call.requested_by), responded_by: SDK_PARTICIPANT,
  };
  const tool = tools.find((candidate) => candidate.name === toolName);
  if (!tool?.execute) return { ...answer, error: { code: "tool_unavailable", message: `Tool '${toolName}' is not executable by this client` } };
  try {
    const parsed: unknown = argsJson ? JSON.parse(argsJson) : {};
    if (!isRecord(parsed)) throw new Error("tool arguments must be a JSON object");
    const result = await tool.execute(parsed, { tool_call_id: toolCallId, tool_name: toolName, args_json: argsJson });
    return { ...answer, result: typeof result === "string" ? result : result.map((part) => part.text).join("") };
  } catch (error) {
    const message = error instanceof Error ? error.message || error.name : String(error);
    return { ...answer, error: { code: "tool_failed", message: message || "the tool failed" } };
  }
}

type OpenSession = { declared: string; reasoning?: string; maxTokens?: number; tools: ToolDefinition[] };

function canonical(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(canonical);
  if (!isRecord(value)) return value;
  return Object.fromEntries(Object.keys(value).sort().map((key) => [key, canonical(value[key])]));
}

function declaredTools(tools: ToolDefinition[] | undefined): string {
  return JSON.stringify((tools ?? [])
    .map((tool) => [tool.name, tool.description, canonical(parseInputSchema(tool.parameters_schema_json))])
    .sort((left, right) => String(left[0]).localeCompare(String(right[0]))));
}

class StdioAgentApi {
  readonly models: OxapModelsApi;
  private readonly selectedModels = new Map<string, string>();
  private readonly openSessions = new Map<string, OpenSession>();
  constructor(private readonly transport: OxapStdioTransport, private readonly idleTimeoutMs: number | undefined, models: OxapModelsApi, private readonly authRetryPolicy?: string, private readonly auth?: OxapAuthApi, private readonly authHandlers?: AuthFlowHandlers) { this.models = models; }

  async run(request: AgentRunRequest): Promise<AgentRunResponse> {
    let text = "";
    let end: Extract<AgentStreamEvent, { type: "agent_end" }> | undefined;
    for await (const event of this.stream(request)) {
      if (event.type === "text_delta") text += event.delta;
      if (event.type === "agent_end") end = event;
    }
    if (!end) throw new OxapStreamError("agent run ended without run.completed", { kind: "transport_error" });
    return { message: end.message ?? { role: "assistant", content: text }, usage: end.usage, stop_reason: end.stop_reason, ...modelParts(request.model_ref || end.model_id || "") };
  }

  async runSelected(sessionId: string, messages: ChatMessage[]): Promise<AgentRunResponse> {
    return this.run({ model_ref: "", messages, options: { session_id: sessionId } });
  }

  streamSelected(sessionId: string, messages: ChatMessage[]): AsyncIterable<AgentStreamEvent> {
    return this.stream({ model_ref: "", messages, options: { session_id: sessionId } });
  }

  async *stream(request: AgentRunRequest): AsyncIterable<AgentStreamEvent> {
    let retried = false;
    for (;;) {
      let yieldedContent = false;
      const progress = { toolsRan: false };
      const preamble: AgentStreamEvent[] = [];
      try {
        for await (const event of this.streamOnce(request, progress)) {
          if (!yieldedContent && (event.type === "agent_start" || event.type === "message_start" || event.type === "turn_start")) { preamble.push(event); continue; }
          if (!yieldedContent) { yieldedContent = true; for (const earlier of preamble) yield earlier; }
          yield event;
        }
        return;
      } catch (error) {
        if (authFailure(error)) {
          const modelRef = request.model_ref || this.selectedModels.get(request.options?.session_id ?? "") || "";
          const providerId = providerFromRef(modelRef);
          if (!yieldedContent && !progress.toolsRan && !retried && providerId && (request.options?.auth_retry_policy ?? this.authRetryPolicy) === "auto_once" && this.auth) {
            retried = true;
            try { await this.auth.login(providerId, this.authHandlers, { signal: request.options?.signal }); }
            catch {
              if (request.options?.signal?.aborted) throw new OxapStreamError("agent run aborted", { kind: "aborted" });
              throw new OxapAuthRequiredError(providerId, error instanceof Error ? error.message : "authentication required");
            }
            continue;
          }
          if (providerId) throw new OxapAuthRequiredError(providerId, error instanceof Error ? error.message : "authentication required");
        }
        throw error;
      }
    }
  }

  private async *streamOnce(request: AgentRunRequest, progress: { toolsRan: boolean } = { toolsRan: false }): AsyncIterable<AgentStreamEvent> {
    if (request.options?.temperature !== undefined) unsupported("temperature on an agent run");
    if (request.options?.reasoning_effort === "minimal") unsupported("minimal reasoning, which the agent loop runs as low");
    if (request.options?.headers && Object.keys(request.options.headers).length) unsupported("request headers on an agent run; they reach a provider only on a direct provider call");
    const maxTokens = request.options?.max_tokens;
    if (maxTokens !== undefined && (!Number.isInteger(maxTokens) || maxTokens < 1 || maxTokens > 4_294_967_295)) throw new OxapProtocolError("max_tokens must be an integer between 1 and 4294967295", "invalid_request");
    if (request.tools?.length && !this.transport.agentFeatures.has("action.tools.provide")) unsupported("client tools on an endpoint that does not advertise action.tools.provide");
    const readsOxapSettings = this.transport.agentEndpoint === OXAP_AGENT_ENDPOINT;
    if (maxTokens !== undefined && !readsOxapSettings) unsupported("an output limit on an endpoint other than the oxap agent loop");
    const sessionId = request.options?.session_id ?? ulid();
    const reasoning = request.options?.reasoning_effort;
    let session = this.openSessions.get(sessionId);
    if (session) {
      const changed = (request.tools !== undefined && declaredTools(request.tools) !== session.declared)
        || (reasoning !== undefined && reasoning !== session.reasoning)
        || (maxTokens !== undefined && maxTokens !== session.maxTokens);
      if (changed) unsupported("changing the tools, reasoning effort or output limit of a session already open");
      if (request.tools !== undefined) {
        session = { ...session, tools: request.tools };
        this.openSessions.set(sessionId, session);
      }
    } else {
      const opened = await this.transport.request(OXAP_AGENT_PROFILE, "session.open.request", {
        session_id: sessionId,
        ...(request.tools?.length ? { tools: request.tools.map((tool) => ({ name: tool.name, description: tool.description, input_schema: parseInputSchema(tool.parameters_schema_json), execution_owner: SDK_PARTICIPANT, ...(this.transport.agentSource ? { source: this.transport.agentSource } : {}) })) } : {}),
        ...(request.options?.reasoning_effort ? { reasoning_level: request.options.reasoning_effort } : {}),
        ...(readsOxapSettings ? { metadata: { oxap: { user_input: false, ...(maxTokens !== undefined ? { output: maxTokens } : {}) } } } : {}),
      }, { session_id: sessionId });
      if (opened.type !== "session.open.response") throw new OxapProtocolError(`unexpected ${opened.type}`, "malformed_response");
      session = { declared: declaredTools(request.tools), reasoning, maxTokens, tools: request.tools ?? [] };
      this.openSessions.set(sessionId, session);
    }
    const tools = session.tools;
    const queue = this.transport.subscribe(OXAP_AGENT_PROFILE, "session", sessionId);
    let runId: string | undefined;
    let settled = false;
    try {
      const submitted = await this.transport.request(OXAP_AGENT_PROFILE, "session.message.submit.request", {
        session_id: sessionId, messages: toOxapMessages(request.messages),
        ...(request.model_ref ? { model_id: request.model_ref } : {}), delivery: "auto",
      }, { session_id: sessionId });
      if (submitted.type !== "session.message.submit.response" || submitted.payload.accepted !== true) throw new OxapProtocolError(`unexpected ${submitted.type}`, "malformed_response");
      runId = str(submitted.payload.run_id);
      while (true) {
        if (request.options?.signal?.aborted) {
          throw abortError();
        }
        const frame = await queue.next(this.idleTimeoutMs, request.options?.signal);
        if (runId && frame.run_id && frame.run_id !== runId) continue;
        const data = payload(frame);
        if (frame.type === "run.started") { yield { type: "agent_start", session_id: sessionId }; continue; }
        if (frame.type === "action.call.requested") {
          if (str(data.execution_owner) === SDK_PARTICIPANT) {
            progress.toolsRan = true;
            const answer = await raceWithAbort(resolveProvidedCall(data, tools, sessionId, runId ?? ""), request.options?.signal, "agent run aborted")
              .catch((error: unknown) => { throw isAbortError(error) ? abortError() : error; });
            this.transport.send(OXAP_AGENT_PROFILE, "action.call.resolve.request", answer, { session_id: sessionId, run_id: runId ?? "" });
          }
          continue;
        }
        if (frame.type === "action.call.resolve.response") {
          if (data.accepted === false && str(data.reason) !== "already_resolved") throw new OxapProtocolError(`the endpoint refused a tool result: ${str(data.reason)}`, "malformed_response");
          continue;
        }
        if (frame.type === "action.call.started") { yield { type: "tool_execution_start", tool_call_id: str(data.tool_call_id), tool_name: str(data.name) }; continue; }
        if (frame.type === "action.call.completed" || frame.type === "action.call.failed" || frame.type === "action.call.cancelled") {
          yield {
            type: "tool_execution_end", tool_call_id: str(data.tool_call_id),
            is_error: frame.type !== "action.call.completed" || (data.name === "codex.command" && (!isRecord(data.result) || data.result.exitCode !== 0)),
            ...("result" in data ? { result: data.result } : {}),
          };
          continue;
        }
        if (frame.type === "content.delta" && isRecord(data.part)) {
          if (data.part.type === "text") yield { type: "text_delta", delta: str(data.part.text) };
          if (data.part.type === "reasoning") yield { type: "thinking_delta", delta: str(data.part.reasoning) };
          continue;
        }
        if (frame.type === "run.completed") {
          settled = true;
          const finalMessage = isRecord(data.final_response) ? data.final_response : {};
          yield { type: "agent_end", stop_reason: str(data.stop_reason), usage: usage(data.usage), model_id: str(data.model_id), message: { role: "assistant", content: fromOxapContent(finalMessage.content) } };
          return;
        }
        if (frame.type === "run.failed") {
          settled = true;
          const err = isRecord(data.error) ? data.error : {};
          throw new OxapStreamError(str(err.message) || "agent run failed", { kind: "provider_error", code: str(err.code) || undefined });
        }
        if (frame.type === "run.cancelled") { settled = true; throw new OxapStreamError("agent run cancelled", { kind: "aborted" }); }
      }
    } finally {
      this.transport.unsubscribe(OXAP_AGENT_PROFILE, "session", sessionId);
      if (runId && !settled) {
        try { this.transport.send(OXAP_AGENT_PROFILE, "run.cancel.request", { session_id: sessionId, run_id: runId }, { session_id: sessionId, run_id: runId }); } catch {}
      }
    }
  }

  async switchModel(sessionId: string, modelId: string): Promise<void> {
    const response = await this.transport.request(OXAP_AGENT_PROFILE, "session.model.switch.request", { session_id: sessionId, model_id: modelId }, { session_id: sessionId });
    if (response.type !== "session.model.switch.response") throw new OxapProtocolError(`unexpected ${response.type}`, "malformed_response");
    this.selectedModels.set(sessionId, modelId);
  }
}

export async function createOxapClient(options: CreateOxapClientOptions = {}): Promise<OxapClient> {
  const resolver = options.logger ? { ...options.resolver, logger: options.logger } : options.resolver ?? {};
  const command = options.command ?? await resolveOxapBinary(resolver);
  let directory: string | undefined;
  let transport: OxapStdioTransport;
  try {
    let args = options.args;
    if (args === undefined) {
      directory = await mkdtemp(resolve(tmpdir(), "oxap-server-"));
      const path = join(directory, "server.json");
      await writeFile(path, `{"agent":{"stdio":"raw","adapter":"builtin","adapters":{"builtin":{"type":"oxap"}}},"provider":{"stdio":"raw"}}`, { mode: 0o600 });
      args = ["serve", "--config", path];
    }
    transport = new OxapStdioTransport(command, args, {
      cwd: options.cwd, env: options.env, timeoutMs: options.responseTimeoutMs ?? options.frameTimeoutMs ?? 30_000,
      handshakeTimeoutMs: options.handshakeTimeoutMs ?? 10_000,
    });
    await transport.connect();
  } finally {
    if (directory !== undefined) await rm(directory, { recursive: true, force: true });
  }
  const models = new StdioModelsApi(transport);
  const auth = new StdioAuthApi(transport, options.frameTimeoutMs ?? 30_000, options.auth?.handlers);
  return {
    auth, models,
    provider: new StdioProviderApi(transport, options.idleTimeoutMs, options.auth?.auth_retry_policy, auth, options.auth?.handlers),
    agent: new StdioAgentApi(transport, options.idleTimeoutMs, models, options.auth?.auth_retry_policy, auth, options.auth?.handlers) as OxapAgentModelsApi,
    close: () => transport.close(),
  };
}
