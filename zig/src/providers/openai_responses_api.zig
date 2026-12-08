const std = @import("std");
const provider_catalog = @import("provider_catalog");
const compat = @import("compat");
const ai_types = @import("ai_types");
const event_stream = @import("event_stream");
const api_registry = @import("api_registry");
const sse_parser = @import("sse_parser");
const error_detail = @import("provider_error_detail");
const json_writer = @import("json_writer");
const tool_call_tracker = @import("tool_call_tracker");
const provider_caps = @import("provider_caps");
const sanitize = @import("sanitize");
const retry_util = @import("retry");
const pre_transform = @import("pre_transform");
const StringBuilder = @import("string_builder").StringBuilder;
const oauth_storage = @import("oauth/storage");
const codex_oauth = @import("oauth/openai_codex");

const openai_codex_responses_api = "openai-codex-responses";

var attempt_counter: std.atomic.Value(u64) = .init(0);

const AttemptAudit = struct {
    id: [64]u8 = undefined,
    len: usize = 0,
    active: ?u64 = null,

    const Outcome = enum { success, http_error, transport_error, stream_error };

    fn init(allocator: std.mem.Allocator) AttemptAudit {
        const value = compat.getEnvVarOwned(allocator, "OXAP_ATTEMPT_AUDIT_ID") catch return .{};
        defer allocator.free(value);
        if (value.len == 0 or value.len > 64) return .{};
        for (value) |byte| switch (byte) {
            'a'...'z', 'A'...'Z', '0'...'9', '.', '_', '-' => {},
            else => return .{},
        };
        var audit: AttemptAudit = .{ .len = value.len };
        @memcpy(audit.id[0..value.len], value);
        return audit;
    }

    fn begin(self: *AttemptAudit) void {
        if (self.len > 0) self.active = attempt_counter.fetchAdd(1, .monotonic) + 1;
    }

    fn finish(self: *AttemptAudit, outcome: Outcome) void {
        const number = self.active orelse return;
        self.active = null;
        std.debug.print("{{\"audit_id\":\"{s}\",\"attempt\":{d},\"outcome\":\"{s}\"}}\n", .{ self.id[0..self.len], number, @tagName(outcome) });
    }
};

pub const wires: []const []const u8 = &.{ "openai-responses", openai_codex_responses_api };

const responses_wire = provider_catalog.wirePath("openai-responses") orelse unreachable;

const codex_responses_wire = provider_catalog.wirePath(openai_codex_responses_api) orelse unreachable;
const default_codex_instructions = "You are a helpful coding assistant.";

fn shouldSkipAssistant(msg: ai_types.Message) bool {
    switch (msg) {
        .assistant => |a| {
            return a.stop_reason == .aborted or a.stop_reason == .@"error";
        },
        else => {},
    }
    return false;
}

fn collectToolCallIds(allocator: std.mem.Allocator, messages: []const ai_types.Message) !std.StringHashMap(void) {
    var tool_call_ids = std.StringHashMap(void).init(allocator);
    errdefer {
        var iter = tool_call_ids.keyIterator();
        while (iter.next()) |key| {
            allocator.free(key.*);
        }
        tool_call_ids.deinit();
    }

    for (messages) |msg| {
        switch (msg) {
            .assistant => |a| {
                for (a.content) |c| {
                    if (c == .tool_call) {
                        const id_dup = try allocator.dupe(u8, c.tool_call.id);
                        try tool_call_ids.put(id_dup, {});
                    }
                }
            },
            else => {},
        }
    }

    return tool_call_ids;
}

fn isOrphanedToolResult(msg: ai_types.Message, tool_call_ids: *const std.StringHashMap(void)) bool {
    if (tool_call_ids.count() == 0) {
        return false;
    }
    switch (msg) {
        .tool_result => |tr| {
            if (tr.tool_call_id.len > 0) {
                return !tool_call_ids.contains(tr.tool_call_id);
            }
        },
        else => {},
    }
    return false;
}

fn isOpenAICodexResponsesModel(model: ai_types.Model) bool {
    return std.mem.eql(u8, model.api, openai_codex_responses_api);
}

fn isTransparentOpenAIProxy(model: ai_types.Model) bool {
    if (!std.mem.eql(u8, model.provider, "openai")) return false;
    const model_compat = model.compat orelse return false;
    return model_compat.supports_store == true and
        model_compat.supports_developer_role == true and
        model_compat.supports_reasoning_effort == true;
}

fn freeToolCallIds(allocator: std.mem.Allocator, map: *std.StringHashMap(void)) void {
    var iter = map.keyIterator();
    while (iter.next()) |key| {
        allocator.free(key.*);
    }
    map.deinit();
}

fn allowsAnonymous(model: ai_types.Model) bool {
    if (model.credential_withheld) return true;
    if (!model.allows_anonymous) return false;
    const vendors = [_][]const u8{ "openai", "deepseek", "openai-codex", "azure" };
    for (vendors) |vendor| {
        if (std.mem.eql(u8, model.provider, vendor)) return false;
    }
    return true;
}

fn envApiKey(allocator: std.mem.Allocator, provider_id: []const u8) ?[]const u8 {
    if (std.mem.eql(u8, provider_id, "deepseek")) {
        return compat.getEnvVarOwned(allocator, "DEEPSEEK_API_KEY") catch null;
    }
    if (std.mem.eql(u8, provider_id, "openai")) {
        return compat.getEnvVarOwned(allocator, "OPENAI_API_KEY") catch null;
    }
    return null;
}

fn appendMessageText(msg: ai_types.Message, out: *std.ArrayList(u8), allocator: std.mem.Allocator) !void {
    switch (msg) {
        .user => |u| switch (u.content) {
            .text => |t| try out.appendSlice(allocator, t),
            .parts => |parts| for (parts) |p| switch (p) {
                .text => |t| {
                    if (out.items.len > 0) try out.append(allocator, '\n');
                    try out.appendSlice(allocator, t.text);
                },
                .image => {},
            },
        },
        .assistant => |a| for (a.content) |c| switch (c) {
            .text => |t| {
                if (out.items.len > 0) try out.append(allocator, '\n');
                try out.appendSlice(allocator, t.text);
            },
            .thinking => |t| {
                if (out.items.len > 0) try out.append(allocator, '\n');
                try out.appendSlice(allocator, t.thinking);
            },
            .tool_call => {},
        },
        .tool_result => |tr| for (tr.content) |c| switch (c) {
            .text => |t| {
                if (out.items.len > 0) try out.append(allocator, '\n');
                try out.appendSlice(allocator, t.text);
            },
            .image => {},
        },
    }
}

fn buildRequestBody(model: ai_types.Model, context: ai_types.Context, options: ai_types.StreamOptions, allocator: std.mem.Allocator) ![]u8 {
    var buf = std.ArrayList(u8).empty;
    errdefer buf.deinit(allocator);

    var transformed = try pre_transform.preTransform(allocator, context.messages, .{
        .target_api = model.api,
        .target_provider = model.provider,
        .target_model_id = model.id,
        .target_input = if (model.image_input_known) model.input else null,
        .max_tool_id_len = if (provider_caps.isOpenAIHost(model.base_url) or isTransparentOpenAIProxy(model)) 40 else 0,
        .insert_synthetic_results = true,
        .tools = context.tools,
    });
    defer transformed.deinit();

    var tx_context = context;
    tx_context.messages = transformed.messages;

    var w = json_writer.JsonWriter.init(&buf, allocator);
    try w.beginObject();
    try w.writeStringField("model", model.id);

    const is_codex_model = isOpenAICodexResponsesModel(model);
    const supports_openai_reasoning = model.reasoning and (provider_caps.isOpenAIHost(model.base_url) or
        is_codex_model or
        (if (model.compat) |model_compat| model_compat.supports_reasoning_effort == true else false));
    const explicit_system_prompt = context.getSystemPrompt();
    if (is_codex_model) {
        const instructions = explicit_system_prompt orelse default_codex_instructions;
        const sanitized = try sanitize.sanitizeSurrogatesInPlace(allocator, instructions);
        defer {
            if (sanitized.ptr != instructions.ptr) {
                allocator.free(@constCast(sanitized));
            }
        }
        try w.writeStringField("instructions", sanitized);
    }

    if (context.tools) |tools| {
        if (tools.len > 0) {
            const honors_native_caps = is_codex_model or provider_caps.isOpenAIHost(model.base_url) or isTransparentOpenAIProxy(model);
            const model_compat: ai_types.OpenAICompatOptions = model.compat orelse .{};
            const supports_tool_strict = model_compat.supports_strict_mode orelse honors_native_caps;
            try w.writeKey("tools");
            try w.beginArray();
            for (tools) |tool| {
                try w.beginObject();
                try w.writeStringField("type", "function");
                try w.writeStringField("name", tool.name);
                try w.writeStringField("description", tool.description);
                if (supports_tool_strict) {
                    try w.writeBoolField("strict", false);
                }
                try w.writeKey("parameters");
                try w.writeRawJson(tool.parameters_schema_json);
                try w.endObject();
            }
            try w.endArray();
        }
    }

    try w.writeBoolField("stream", true);
    if (!is_codex_model) {
        try w.writeIntField("max_output_tokens", options.max_tokens orelse model.max_tokens);
    }

    if (supports_openai_reasoning) {
        try w.writeKey("reasoning");
        try w.beginObject();
        if (normalizedOpenAIReasoningEffort(options)) |effort| {
            try w.writeStringField("effort", effort);
        }
        if (options.getReasoningSummary()) |summary| {
            try w.writeStringField("summary", summary);
        } else {
            try w.writeStringField("summary", "auto");
        }
        try w.endObject();

        try w.writeKey("include");
        try w.beginArray();
        try w.writeString("reasoning.encrypted_content");
        try w.endArray();
    }

    const is_openai_proxy = std.mem.eql(u8, model.provider, "openai") and if (model.compat) |compat_options|
        compat_options.supports_store == true and
            compat_options.supports_developer_role == true and
            compat_options.supports_reasoning_effort == true
    else
        false;
    const supports_store = provider_caps.isOpenAIHost(model.base_url) or
        (if (model.compat) |compat_options| compat_options.supports_store == true else false) or
        is_codex_model;
    if (supports_store) {
        try w.writeBoolField("store", false);
    }

    if (options.service_tier) |tier| {
        const tier_str: []const u8 = switch (tier) {
            .default => "default",
            .flex => "flex",
            .priority => "priority",
        };
        try w.writeStringField("service_tier", tier_str);
    }

    if (options.getSessionId()) |sid| {
        if (options.cache_retention) |retention| {
            if (retention != .none) {
                try w.writeStringField("prompt_cache_key", sid);
            }
        }
    }

    if (options.cache_retention) |retention| {
        if (retention == .long and (provider_caps.isOpenAIHost(model.base_url) or is_openai_proxy)) {
            try w.writeStringField("prompt_cache_retention", "24h");
        }
    }

    try w.writeKey("input");
    try w.beginArray();

    var tool_call_ids = collectToolCallIds(allocator, tx_context.messages) catch std.StringHashMap(void).init(allocator);
    defer freeToolCallIds(allocator, &tool_call_ids);

    if (!is_codex_model) {
        if (explicit_system_prompt) |sp| {
            try w.beginObject();
            const system_role: []const u8 = if (supports_openai_reasoning) "developer" else "system";
            try w.writeStringField("role", system_role);
            const sanitized = try sanitize.sanitizeSurrogatesInPlace(allocator, sp);
            defer {
                if (sanitized.ptr != sp.ptr) {
                    allocator.free(@constCast(sanitized));
                }
            }
            try w.writeStringField("content", sanitized);
            try w.endObject();
        }
    }

    if (std.mem.startsWith(u8, model.name, "gpt-5") and !options.reasoning_enabled) {
        try w.beginObject();
        const juice_role: []const u8 = if (supports_openai_reasoning) "developer" else "system";
        try w.writeStringField("role", juice_role);
        try w.writeStringField("content", "# Juice: 0 !important");
        try w.endObject();
    }

    for (tx_context.messages) |m| {
        if (shouldSkipAssistant(m)) continue;

        if (isOrphanedToolResult(m, &tool_call_ids)) continue;

        switch (m) {
            .user => |u| {
                try w.beginObject();
                try w.writeStringField("type", "message");
                try w.writeStringField("role", "user");

                switch (u.content) {
                    .text => |t| {
                        const sanitized = try sanitize.sanitizeSurrogatesInPlace(allocator, t);
                        defer {
                            if (sanitized.ptr != t.ptr) {
                                allocator.free(@constCast(sanitized));
                            }
                        }
                        try w.writeStringField("content", sanitized);
                    },
                    .parts => |parts| {
                        try w.writeKey("content");
                        try w.beginArray();
                        for (parts) |p| {
                            switch (p) {
                                .text => |t| {
                                    try w.beginObject();
                                    try w.writeStringField("type", "input_text");
                                    try w.writeStringField("text", t.text);
                                    try w.endObject();
                                },
                                .image => |img| try writeInputImage(&w, img, allocator),
                            }
                        }
                        try w.endArray();
                    },
                }
                try w.endObject();
            },
            .assistant => |a| {
                for (a.content) |c| {
                    switch (c) {
                        .text => |t| {
                            try w.beginObject();
                            try w.writeStringField("type", "message");
                            try w.writeStringField("role", "assistant");
                            try w.writeStringField("content", t.text);
                            try w.endObject();
                        },
                        .thinking => |t| {
                            _ = t;
                        },
                        .tool_call => |tc| {
                            try w.beginObject();
                            try w.writeStringField("type", "function_call");
                            try w.writeStringField("call_id", tc.id);
                            try w.writeStringField("name", tc.name);
                            try w.writeStringField("arguments", try ai_types.replayableToolArguments(allocator, tc.arguments_json));
                            try w.endObject();
                        },
                        .image => {},
                    }
                }
            },
            .tool_result => |tr| {
                var result_text = std.ArrayList(u8).empty;
                defer result_text.deinit(allocator);
                for (tr.content) |c| {
                    switch (c) {
                        .text => |t| {
                            if (result_text.items.len > 0) try result_text.append(allocator, '\n');
                            try result_text.appendSlice(allocator, t.text);
                        },
                        .image => {},
                    }
                }
                try w.beginObject();
                try w.writeStringField("type", "function_call_output");
                try w.writeStringField("call_id", tr.tool_call_id);
                try w.writeStringField("output", result_text.items);
                try w.endObject();
                for (tr.content) |c| switch (c) {
                    .image => |img| {
                        try w.beginObject();
                        try w.writeStringField("type", "message");
                        try w.writeStringField("role", "user");
                        try w.writeKey("content");
                        try w.beginArray();
                        try writeInputImage(&w, img, allocator);
                        try w.endArray();
                        try w.endObject();
                    },
                    .text => {},
                };
            },
        }
    }

    try w.endArray();
    try w.endObject();
    return buf.toOwnedSlice(allocator);
}

fn writeInputImage(w: *json_writer.JsonWriter, img: ai_types.ImageContent, allocator: std.mem.Allocator) !void {
    const url = try std.fmt.allocPrint(allocator, "data:{s};base64,{s}", .{ img.mime_type, img.data });
    defer allocator.free(url);
    try w.beginObject();
    try w.writeStringField("type", "input_image");
    try w.writeStringField("image_url", url);
    try w.endObject();
}

fn normalizedOpenAIReasoningEffort(options: ai_types.StreamOptions) ?[]const u8 {
    if (options.getReasoningEffort()) |explicit| {
        if (std.mem.eql(u8, explicit, "none")) return "none";
    }
    if (!options.reasoning_enabled) return null;
    const effort = options.getReasoningEffort() orelse return "medium";
    if (std.mem.eql(u8, effort, "off")) return null;
    if (std.mem.eql(u8, effort, "minimal")) return "low";
    return effort;
}

const client_user_agent = "oxap/" ++ @import("version_options").version;

fn sessionHeaderFor(model: ai_types.Model) ?[]const u8 {
    return provider_catalog.sessionHeader(model.provider, responses_wire.id);
}

fn responsesWireForModel(model: ai_types.Model) provider_catalog.Wire {
    if (isOpenAICodexResponsesModel(model)) return codex_responses_wire;
    return responses_wire;
}

test "the responses wire drops its version when the fact says the base has one, and its codex suffix never has one" {
    const dropped = try provider_catalog.joinUrlOwned(std.testing.allocator, "https://api.openai.com/v1", responses_wire, true);
    defer std.testing.allocator.free(dropped);
    try std.testing.expectEqualStrings("https://api.openai.com/v1/responses", dropped);
    const kept = try provider_catalog.joinUrlOwned(std.testing.allocator, "https://api.openai.com/v1", responses_wire, false);
    defer std.testing.allocator.free(kept);
    try std.testing.expectEqualStrings("https://api.openai.com/v1/v1/responses", kept);
    const codex = try provider_catalog.joinUrlOwned(std.testing.allocator, "https://chatgpt.com/backend-api/codex/v1", codex_responses_wire, true);
    defer std.testing.allocator.free(codex);
    try std.testing.expectEqualStrings("https://chatgpt.com/backend-api/codex/v1/responses", codex);
}

test "the responses request urls drop a trailing slash and keep a suffix already present" {
    const cases = [_]struct { base: []const u8, wire: provider_catalog.Wire, want: []const u8 }{
        .{ .base = "https://api.openai.com", .wire = responses_wire, .want = "https://api.openai.com/v1/responses" },
        .{ .base = "https://api.openai.com/", .wire = responses_wire, .want = "https://api.openai.com/v1/responses" },
        .{ .base = "https://api.openai.com///", .wire = responses_wire, .want = "https://api.openai.com/v1/responses" },
        .{ .base = "https://api.openai.com/v1/responses", .wire = responses_wire, .want = "https://api.openai.com/v1/responses" },
        .{ .base = "https://api.openai.com/v1/responses/", .wire = responses_wire, .want = "https://api.openai.com/v1/responses" },
        .{ .base = "https://chatgpt.com/backend-api/codex", .wire = codex_responses_wire, .want = "https://chatgpt.com/backend-api/codex/responses" },
        .{ .base = "https://chatgpt.com/backend-api/codex/", .wire = codex_responses_wire, .want = "https://chatgpt.com/backend-api/codex/responses" },
        .{ .base = "https://chatgpt.com/backend-api/codex/responses", .wire = codex_responses_wire, .want = "https://chatgpt.com/backend-api/codex/responses" },
        .{ .base = "https://chatgpt.com/backend-api/codex/responses/", .wire = codex_responses_wire, .want = "https://chatgpt.com/backend-api/codex/responses" },
    };
    for (cases) |case| {
        const url = try provider_catalog.joinUrlOwned(std.testing.allocator, case.base, case.wire, false);
        defer std.testing.allocator.free(url);
        try std.testing.expectEqualStrings(case.want, url);
    }
}

fn buildBearerAuthValue(allocator: std.mem.Allocator, token: []const u8) ![]u8 {
    var sb = StringBuilder{};
    sb.count("Bearer ");
    sb.count(token);
    try sb.allocate(allocator);
    errdefer sb.deinit(allocator);

    _ = sb.append("Bearer ");
    _ = sb.append(token);

    std.debug.assert(sb.len == sb.cap);
    const out = sb.ptr.?[0..sb.cap];
    sb.ptr = null;
    sb.cap = 0;
    sb.len = 0;
    return out;
}

fn buildCompoundId(allocator: std.mem.Allocator, call_id: []const u8, item_id: []const u8) ![]const u8 {
    var sb = StringBuilder{};
    sb.count(call_id);
    sb.count("|");
    sb.count(item_id);
    try sb.allocate(allocator);
    errdefer sb.deinit(allocator);

    _ = sb.append(call_id);
    _ = sb.append("|");
    _ = sb.append(item_id);

    std.debug.assert(sb.len == sb.cap);
    const out = sb.ptr.?[0..sb.cap];
    sb.ptr = null;
    sb.cap = 0;
    sb.len = 0;
    return out;
}

fn partialFor(model: ai_types.Model, usage: ai_types.Usage, stop_reason: ai_types.StopReason) ai_types.AssistantMessage {
    return .{
        .content = &.{},
        .api = model.api,
        .provider = model.provider,
        .model = model.id,
        .usage = usage,
        .stop_reason = stop_reason,
        .timestamp = compat.time.nowMillis(),
    };
}

fn freeToolCall(allocator: std.mem.Allocator, call: ai_types.ToolCall) void {
    allocator.free(call.id);
    allocator.free(call.name);
    if (call.arguments_json.len > 0) allocator.free(call.arguments_json);
    if (call.thought_signature) |sig| allocator.free(sig);
}

const Assembled = union(enum) {
    text: std.ArrayList(u8),
    thinking: std.ArrayList(u8),
    call: ?ai_types.ToolCall,

    fn deinit(self: *Assembled, allocator: std.mem.Allocator) void {
        switch (self.*) {
            .text, .thinking => |*buffer| buffer.deinit(allocator),
            .call => |held| if (held) |call| freeToolCall(allocator, call),
        }
    }
};

fn closeOpen(stream: *event_stream.AssistantMessageEventStream, partial: ai_types.AssistantMessage, parts: []Assembled, open: *?usize) void {
    const at = open.* orelse return;
    open.* = null;
    _ = switch (parts[at]) {
        .text => |buffer| pushEvent(stream, .{ .text_end = .{ .content_index = at, .content = buffer.items, .partial = partial } }),
        .thinking => |buffer| pushEvent(stream, .{ .thinking_end = .{ .content_index = at, .content = buffer.items, .partial = partial } }),
        .call => return,
    } catch {};
}

fn assembledContent(allocator: std.mem.Allocator, parts: []Assembled) ![]ai_types.AssistantContent {
    var count: usize = 0;
    for (parts) |part| switch (part) {
        .text, .thinking => count += 1,
        .call => |held| count += @intFromBool(held != null),
    };
    if (count == 0) {
        const empty = try allocator.alloc(ai_types.AssistantContent, 1);
        empty[0] = .{ .text = .{ .text = "" } };
        return empty;
    }
    const content = try allocator.alloc(ai_types.AssistantContent, count);
    var filled: usize = 0;
    errdefer {
        ai_types.deinitAssistantContentElements(allocator, content[0..filled]);
        allocator.free(content);
    }
    for (parts) |*part| switch (part.*) {
        .text => |buffer| {
            content[filled] = .{ .text = .{ .text = try allocator.dupe(u8, buffer.items) } };
            filled += 1;
        },
        .thinking => |buffer| {
            content[filled] = .{ .thinking = .{ .thinking = try allocator.dupe(u8, buffer.items) } };
            filled += 1;
        },
        .call => |held| if (held) |call| {
            content[filled] = .{ .tool_call = call };
            part.* = .{ .call = null };
            filled += 1;
        },
    };
    return content;
}

fn pushEvent(stream: *event_stream.AssistantMessageEventStream, event: ai_types.AssistantMessageEvent) !void {
    if (!stream.pushBlocking(event)) return error.StreamCompleted;
}

const ParsedEvent = struct {
    event_type: EventType,
    output_index: usize,

    const EventType = union(enum) {
        text_delta: []const u8,
        output_item_added: OutputItem,
        function_call_args_delta: struct { item_id: []const u8, delta: []const u8 },
        function_call_args_done: struct { item_id: []const u8, arguments: []const u8 },
        reasoning_delta: []const u8,
        reasoning_done: void,
        output_item_done: OutputItem,
        completed: CompletedInfo,
    };

    const OutputItem = struct {
        item_type: []const u8,
        id: ?[]const u8,
        call_id: ?[]const u8,
        name: ?[]const u8,
        arguments: ?[]const u8,
    };

    const CompletedInfo = struct {
        status: ?[]const u8,
        usage: ?ai_types.Usage,
    };
};

fn parseResponseEventFromValue(json_value: std.json.Value) ?ParsedEvent {
    if (json_value != .object) return null;
    const obj = json_value.object;

    const type_val = obj.get("type") orelse return null;
    if (type_val != .string) return null;
    const event_type_str = type_val.string;

    const output_index: usize = if (obj.get("output_index")) |oi|
        if (oi == .integer) @intCast(oi.integer) else 0
    else
        0;

    if (std.mem.eql(u8, event_type_str, "response.output_text.delta")) {
        const delta = obj.get("delta") orelse return null;
        if (delta != .string) return null;
        return .{
            .event_type = .{ .text_delta = delta.string },
            .output_index = output_index,
        };
    }

    if (std.mem.eql(u8, event_type_str, "response.output_item.added")) {
        const item_val = obj.get("item") orelse return null;
        if (item_val != .object) return null;
        const item = item_val.object;

        const output_item: ParsedEvent.OutputItem = .{
            .item_type = if (item.get("type")) |t| if (t == .string) t.string else "" else "",
            .id = if (item.get("id")) |i| if (i == .string) i.string else null else null,
            .call_id = if (item.get("call_id")) |c| if (c == .string) c.string else null else null,
            .name = if (item.get("name")) |n| if (n == .string) n.string else null else null,
            .arguments = if (item.get("arguments")) |a| if (a == .string) a.string else null else null,
        };

        return .{
            .event_type = .{ .output_item_added = output_item },
            .output_index = output_index,
        };
    }

    if (std.mem.eql(u8, event_type_str, "response.function_call_arguments.delta")) {
        const item_id = obj.get("item_id") orelse return null;
        if (item_id != .string) return null;
        const delta = obj.get("delta") orelse return null;
        if (delta != .string) return null;

        return .{
            .event_type = .{ .function_call_args_delta = .{
                .item_id = item_id.string,
                .delta = delta.string,
            } },
            .output_index = output_index,
        };
    }

    if (std.mem.eql(u8, event_type_str, "response.function_call_arguments.done")) {
        const item_id = obj.get("item_id") orelse return null;
        if (item_id != .string) return null;
        const arguments = obj.get("arguments") orelse return null;
        if (arguments != .string) return null;

        return .{
            .event_type = .{ .function_call_args_done = .{
                .item_id = item_id.string,
                .arguments = arguments.string,
            } },
            .output_index = output_index,
        };
    }

    if (std.mem.eql(u8, event_type_str, "response.reasoning.delta")) {
        const delta = obj.get("delta") orelse return null;
        if (delta != .string) return null;

        return .{
            .event_type = .{ .reasoning_delta = delta.string },
            .output_index = output_index,
        };
    }

    if (std.mem.eql(u8, event_type_str, "response.reasoning.done")) {
        return .{
            .event_type = .reasoning_done,
            .output_index = output_index,
        };
    }

    if (std.mem.eql(u8, event_type_str, "response.output_item.done")) {
        const item_val = obj.get("item") orelse return null;
        if (item_val != .object) return null;
        const item = item_val.object;

        const output_item: ParsedEvent.OutputItem = .{
            .item_type = if (item.get("type")) |t| if (t == .string) t.string else "" else "",
            .id = if (item.get("id")) |i| if (i == .string) i.string else null else null,
            .call_id = if (item.get("call_id")) |c| if (c == .string) c.string else null else null,
            .name = if (item.get("name")) |n| if (n == .string) n.string else null else null,
            .arguments = if (item.get("arguments")) |a| if (a == .string) a.string else null else null,
        };

        return .{
            .event_type = .{ .output_item_done = output_item },
            .output_index = output_index,
        };
    }

    if (std.mem.eql(u8, event_type_str, "response.completed")) {
        var info: ParsedEvent.CompletedInfo = .{
            .status = null,
            .usage = null,
        };

        if (obj.get("response")) |resp| {
            if (resp == .object) {
                if (resp.object.get("status")) |st| {
                    if (st == .string) info.status = st.string;
                }
                if (resp.object.get("usage")) |u| {
                    if (u == .object) {
                        var usage = ai_types.Usage{};
                        if (u.object.get("input_tokens")) |v| {
                            if (v == .integer) usage.input = @intCast(v.integer);
                        }
                        if (u.object.get("output_tokens")) |v| {
                            if (v == .integer) usage.output = @intCast(v.integer);
                        }
                        usage.total_tokens = usage.input + usage.output;
                        info.usage = usage;
                    }
                }
            }
        }

        return .{
            .event_type = .{ .completed = info },
            .output_index = output_index,
        };
    }

    return null;
}

fn cloneOptionalString(allocator: std.mem.Allocator, value: ?[]const u8) !?[]const u8 {
    if (value) |s| return try allocator.dupe(u8, s);
    return null;
}

fn cloneOutputItem(allocator: std.mem.Allocator, item: ParsedEvent.OutputItem) !ParsedEvent.OutputItem {
    const item_type = try allocator.dupe(u8, item.item_type);
    errdefer allocator.free(item_type);

    const id = try cloneOptionalString(allocator, item.id);
    errdefer if (id) |s| allocator.free(s);

    const call_id = try cloneOptionalString(allocator, item.call_id);
    errdefer if (call_id) |s| allocator.free(s);

    const name = try cloneOptionalString(allocator, item.name);
    errdefer if (name) |s| allocator.free(s);

    const arguments = try cloneOptionalString(allocator, item.arguments);
    errdefer if (arguments) |s| allocator.free(s);

    return .{
        .item_type = item_type,
        .id = id,
        .call_id = call_id,
        .name = name,
        .arguments = arguments,
    };
}

fn deinitOutputItem(allocator: std.mem.Allocator, item: ParsedEvent.OutputItem) void {
    allocator.free(item.item_type);
    if (item.id) |s| allocator.free(s);
    if (item.call_id) |s| allocator.free(s);
    if (item.name) |s| allocator.free(s);
    if (item.arguments) |s| allocator.free(s);
}

fn cloneParsedEvent(allocator: std.mem.Allocator, event: ParsedEvent) !ParsedEvent {
    return switch (event.event_type) {
        .text_delta => |delta| .{
            .event_type = .{ .text_delta = try allocator.dupe(u8, delta) },
            .output_index = event.output_index,
        },
        .output_item_added => |item| .{
            .event_type = .{ .output_item_added = try cloneOutputItem(allocator, item) },
            .output_index = event.output_index,
        },
        .function_call_args_delta => |args| blk: {
            const item_id = try allocator.dupe(u8, args.item_id);
            errdefer allocator.free(item_id);
            const delta = try allocator.dupe(u8, args.delta);
            errdefer allocator.free(delta);
            break :blk .{
                .event_type = .{ .function_call_args_delta = .{ .item_id = item_id, .delta = delta } },
                .output_index = event.output_index,
            };
        },
        .function_call_args_done => |args| blk: {
            const item_id = try allocator.dupe(u8, args.item_id);
            errdefer allocator.free(item_id);
            const arguments = try allocator.dupe(u8, args.arguments);
            errdefer allocator.free(arguments);
            break :blk .{
                .event_type = .{ .function_call_args_done = .{ .item_id = item_id, .arguments = arguments } },
                .output_index = event.output_index,
            };
        },
        .reasoning_delta => |delta| .{
            .event_type = .{ .reasoning_delta = try allocator.dupe(u8, delta) },
            .output_index = event.output_index,
        },
        .reasoning_done => .{
            .event_type = .reasoning_done,
            .output_index = event.output_index,
        },
        .output_item_done => |item| .{
            .event_type = .{ .output_item_done = try cloneOutputItem(allocator, item) },
            .output_index = event.output_index,
        },
        .completed => |info| .{
            .event_type = .{ .completed = .{
                .status = try cloneOptionalString(allocator, info.status),
                .usage = info.usage,
            } },
            .output_index = event.output_index,
        },
    };
}

fn deinitParsedEvent(allocator: std.mem.Allocator, event: *ParsedEvent) void {
    switch (event.event_type) {
        .text_delta => |delta| allocator.free(delta),
        .output_item_added => |item| deinitOutputItem(allocator, item),
        .function_call_args_delta => |args| {
            allocator.free(args.item_id);
            allocator.free(args.delta);
        },
        .function_call_args_done => |args| {
            allocator.free(args.item_id);
            allocator.free(args.arguments);
        },
        .reasoning_delta => |delta| allocator.free(delta),
        .reasoning_done => {},
        .output_item_done => |item| deinitOutputItem(allocator, item),
        .completed => |info| {
            if (info.status) |status| allocator.free(status);
        },
    }
    event.* = undefined;
}

fn parseResponseEventToStruct(data: []const u8, allocator: std.mem.Allocator) ?ParsedEvent {
    if (std.mem.eql(u8, data, "[DONE]")) return null;

    var parsed = std.json.parseFromSlice(std.json.Value, allocator, data, .{}) catch return null;
    defer parsed.deinit();

    const borrowed = parseResponseEventFromValue(parsed.value) orelse return null;
    return cloneParsedEvent(allocator, borrowed) catch null;
}

const ToolCallState = struct {
    content_index: usize,
    compound_id: []const u8,
    name: []const u8,
};

const ThreadCtx = struct {
    allocator: std.mem.Allocator,
    stream: *event_stream.AssistantMessageEventStream,
    model: ai_types.Model,
    context: ai_types.Context,
    api_key: []u8,
    body: []u8,
    service_tier: ?ai_types.ServiceTier,
    cancel_token: ?ai_types.CancelToken = null,
    on_payload_fn: ?*const fn (on_ctx: ?*anyopaque, payload_json: []const u8) void = null,
    on_payload_ctx: ?*anyopaque = null,
    retry_config: ?ai_types.RetryConfig = null,
    ping_interval_ms: ?u64 = null,
    conversation_id: ?[]u8 = null,

    fn deinit(self: *ThreadCtx) void {
        if (self.conversation_id) |id| self.allocator.free(id);
        self.allocator.free(self.api_key);
        self.allocator.free(self.body);
        var mut_context = self.context;
        mut_context.deinit(self.allocator);
        var mut_model = self.model;
        mut_model.deinit(self.allocator);
        self.allocator.destroy(self);
    }
};

const RequestTarget = struct {
    url: []const u8,
    uri: std.Uri,
    auth: []const u8,
    headers: std.ArrayList(std.http.Header),
    user_agent: ?[]const u8,

    fn deinit(self: *RequestTarget, allocator: std.mem.Allocator) void {
        self.headers.deinit(allocator);
        allocator.free(self.auth);
        allocator.free(self.url);
        self.* = undefined;
    }
};

fn buildRequestTarget(
    allocator: std.mem.Allocator,
    model: ai_types.Model,
    api_key: []const u8,
    conversation_id: ?[]const u8,
) error{ BuildUrl, BuildAuth, InvalidUrl, BuildHeaders }!RequestTarget {
    const url = provider_catalog.joinModelUrlOwned(allocator, model, responsesWireForModel(model)) catch return error.BuildUrl;
    errdefer allocator.free(url);
    const auth = buildBearerAuthValue(allocator, api_key) catch return error.BuildAuth;
    errdefer allocator.free(auth);
    const uri = std.Uri.parse(url) catch return error.InvalidUrl;

    var headers: std.ArrayList(std.http.Header) = .empty;
    errdefer headers.deinit(allocator);
    if (api_key.len > 0) {
        headers.append(allocator, .{ .name = "authorization", .value = auth }) catch return error.BuildHeaders;
    }
    headers.append(allocator, .{ .name = "content-type", .value = "application/json" }) catch return error.BuildHeaders;

    const session_header = sessionHeaderFor(model);
    if (conversation_id) |id| if (session_header) |name| {
        headers.append(allocator, .{ .name = name, .value = id }) catch return error.BuildHeaders;
    };
    if (model.headers) |model_headers| {
        for (model_headers) |header| {
            if (compat.http.headerPresent(headers.items, header.name)) continue;
            headers.append(allocator, .{ .name = header.name, .value = header.value }) catch return error.BuildHeaders;
        }
    }

    return .{
        .url = url,
        .uri = uri,
        .auth = auth,
        .headers = headers,
        .user_agent = if (session_header != null) client_user_agent else null,
    };
}

const SendError = error{ Cancelled, OpenFailed, SendFailed, ResponseFailed };

fn sendAttempt(
    client: *compat.http.HttpClient,
    target: *const RequestTarget,
    body: []const u8,
    request: *?compat.http.Request,
    head_buf: []u8,
    audit: *AttemptAudit,
) SendError!compat.http.Response {
    request.* = client.openRequest(.POST, target.uri, .{
        .extra_headers = target.headers.items,
        .user_agent = target.user_agent,
    }) catch return error.OpenFailed;
    const req = &request.*.?;
    audit.begin();
    compat.http.sendRequest(req, body) catch return error.SendFailed;
    return compat.http.receiveResponse(req, head_buf) catch return error.ResponseFailed;
}

fn sendWithRetry(
    client: *compat.http.HttpClient,
    target: *const RequestTarget,
    body: []const u8,
    retry_config: ?ai_types.RetryConfig,
    cancel_token: ?ai_types.CancelToken,
    request: *?compat.http.Request,
    head_buf: []u8,
    audit: *AttemptAudit,
) SendError!compat.http.Response {
    var attempts = retry_util.Attempts.init(if (retry_config) |rc| rc.max_retry_delay_ms else null, if (retry_config) |rc| rc.max_rate_limit_retries else null);
    const cancelled = if (cancel_token) |ct| ct.cancelled else null;

    while (true) {
        if (cancel_token) |ct| {
            if (ct.isCancelled()) return error.Cancelled;
        }
        if (request.*) |*req| {
            req.deinit();
            request.* = null;
        }

        const response = sendAttempt(client, target, body, request, head_buf, audit) catch |err| {
            audit.finish(.transport_error);
            const delay = attempts.afterTransportError() orelse return err;
            if (!retry_util.sleepMs(delay, cancelled)) return error.Cancelled;
            continue;
        };
        if (response.head.status == .ok) return response;
        audit.finish(.http_error);
        const status_code: u16 = @intFromEnum(response.head.status);
        const delay = attempts.afterStatus(status_code, retry_util.retryAfter(&response.head)) orelse return response;
        if (!retry_util.sleepMs(delay, cancelled)) return error.Cancelled;
    }
}

fn describeHttpError(allocator: std.mem.Allocator, provider: []const u8, response: *compat.http.Response) ai_types.OwnedSlice(u8) {
    const status_code: u16 = @intFromEnum(response.head.status);
    var error_buf: [4096]u8 = undefined;
    const reader = compat.http.responseReader(response, &error_buf);
    const body = compat.http.allocRemainingResponse(allocator, reader, 8192) catch null;
    defer if (body) |bytes| allocator.free(bytes);

    const detail = if (body) |bytes| error_detail.describe(allocator, bytes) catch null else null;
    defer if (detail) |text| allocator.free(text);

    const message = std.fmt.allocPrint(allocator, "{s} request failed: HTTP {d}{s}", .{
        provider,
        status_code,
        detail orelse "",
    }) catch return .initBorrowed("responses request failed");
    return .initOwned(message);
}

fn runThread(ctx: *ThreadCtx) void {
    const allocator = ctx.allocator;
    const stream = ctx.stream;
    defer {
        openai_responses_api_awaitCleanupRelease();
        stream.markThreadDone();
    }
    const model = ctx.model;
    const body = ctx.body;
    const service_tier = ctx.service_tier;
    const cancel_token = ctx.cancel_token;
    const on_payload_fn = ctx.on_payload_fn;
    const on_payload_ctx = ctx.on_payload_ctx;
    const retry_opts = ctx.retry_config;
    var audit = AttemptAudit.init(allocator);
    defer audit.finish(.stream_error);

    if (on_payload_fn) |cb| {
        cb(on_payload_ctx, body);
    }

    if (cancel_token) |ct| {
        if (ct.isCancelled()) {
            ctx.deinit();
            stream.completeWithError("request cancelled");
            return;
        }
    }

    const client = compat.http.sharedClient() catch {
        ctx.deinit();
        stream.completeWithError("HTTP client initialization failed");
        return;
    };

    var target = buildRequestTarget(allocator, model, ctx.api_key, ctx.conversation_id) catch |err| {
        ctx.deinit();
        stream.completeWithError(switch (err) {
            error.BuildUrl => "oom url",
            error.BuildAuth => "oom auth",
            error.InvalidUrl => "invalid URL",
            error.BuildHeaders => "oom headers",
        });
        return;
    };
    defer target.deinit(allocator);

    var request: ?compat.http.Request = null;
    defer if (request) |*req| req.deinit();
    var head_buf: [4096]u8 = undefined;
    var response = sendWithRetry(client, &target, body, retry_opts, cancel_token, &request, &head_buf, &audit) catch |err| {
        ctx.deinit();
        stream.completeWithError(switch (err) {
            error.Cancelled => "request cancelled",
            error.OpenFailed => "request failed",
            error.SendFailed => "send failed",
            error.ResponseFailed => "receive failed",
        });
        return;
    };
    if (response.head.status != .ok) {
        var message = describeHttpError(allocator, model.provider, &response);
        defer message.deinit(allocator);
        ctx.deinit();
        stream.completeWithError(message.slice());
        return;
    }

    var parser = sse_parser.SSEParser.init(allocator);
    defer parser.deinit();

    var transfer_buf: [4096]u8 = undefined;
    var read_buf: [8192]u8 = undefined;
    const reader = compat.http.responseReader(&response, &transfer_buf);

    var assembled = std.ArrayList(Assembled).empty;
    defer {
        for (assembled.items) |*part| part.deinit(allocator);
        assembled.deinit(allocator);
    }
    var open_text: ?usize = null;
    var open_thinking: ?usize = null;
    var usage = ai_types.Usage{};
    var stop_reason: ai_types.StopReason = .stop;

    var tool_call_tracker_instance = tool_call_tracker.ToolCallTracker.init(allocator);
    defer tool_call_tracker_instance.deinit();

    var item_id_to_content_index = std.StringHashMap(usize).init(allocator);
    defer {
        var iter = item_id_to_content_index.iterator();
        while (iter.next()) |entry| {
            allocator.free(entry.key_ptr.*);
        }
        item_id_to_content_index.deinit();
    }

    var item_id_to_compound_id = std.StringHashMap([]const u8).init(allocator);
    defer {
        var iter = item_id_to_compound_id.iterator();
        while (iter.next()) |entry| {
            allocator.free(entry.key_ptr.*);
            allocator.free(entry.value_ptr.*);
        }
        item_id_to_compound_id.deinit();
    }

    var next_content_index: usize = 0;

    var last_ping_time: i64 = 0;
    const ping_interval = ctx.ping_interval_ms orelse 0;

    _ = pushEvent(stream, .{
        .start = .{
            .partial = .{
                .content = &.{},
                .api = model.api,
                .provider = model.provider,
                .model = model.id,
                .usage = .{},
                .stop_reason = .stop,
                .timestamp = compat.time.nowMillis(),
            },
        },
    }) catch {};

    while (true) {
        if (ping_interval > 0) {
            const now = compat.time.nowMillis();
            if (now - last_ping_time >= ping_interval) {
                stream.push(.{ .keepalive = {} }) catch {};
                last_ping_time = now;
            }
        }

        if (cancel_token) |ct| {
            if (ct.isCancelled()) {
                ctx.deinit();
                stream.completeWithError("request cancelled");
                return;
            }
        }

        const n = compat.http.readResponse(reader, &read_buf) catch {
            ctx.deinit();
            stream.completeWithError("read failed");
            return;
        };
        if (n == 0) break;

        const events = parser.feed(read_buf[0..n]) catch |err| {
            ctx.deinit();
            stream.completeWithError(sse_parser.errorMessage(err));
            return;
        };

        for (events) |ev| {
            var parsed = parseResponseEventToStruct(ev.data, allocator) orelse continue;
            defer deinitParsedEvent(allocator, &parsed);

            switch (parsed.event_type) {
                .text_delta => |delta| {
                    if (open_text == null) {
                        closeOpen(stream, partialFor(model, usage, stop_reason), assembled.items, &open_thinking);
                        assembled.append(allocator, .{ .text = .empty }) catch {
                            ctx.deinit();
                            stream.completeWithError("oom part");
                            return;
                        };
                        open_text = next_content_index;
                        next_content_index += 1;
                        _ = pushEvent(stream, .{ .text_start = .{ .content_index = open_text.?, .partial = partialFor(model, usage, stop_reason) } }) catch {};
                    }
                    const at = open_text.?;
                    assembled.items[at].text.appendSlice(allocator, delta) catch {};
                    _ = pushEvent(stream, .{ .text_delta = .{ .content_index = at, .delta = delta, .partial = partialFor(model, usage, stop_reason) } }) catch {};
                },
                .output_item_added => |item| {
                    if (std.mem.eql(u8, item.item_type, "function_call")) {
                        closeOpen(stream, partialFor(model, usage, stop_reason), assembled.items, &open_thinking);
                        closeOpen(stream, partialFor(model, usage, stop_reason), assembled.items, &open_text);
                        assembled.append(allocator, .{ .call = null }) catch {
                            ctx.deinit();
                            stream.completeWithError("oom part");
                            return;
                        };
                        const call_id = item.call_id orelse "";
                        const item_id = item.id orelse "";
                        const name = item.name orelse "";

                        const compound_id = buildCompoundId(allocator, call_id, item_id) catch {
                            ctx.deinit();
                            stream.completeWithError("oom compound id");
                            return;
                        };

                        const content_index = next_content_index;
                        next_content_index += 1;

                        const duped_item_id = allocator.dupe(u8, item_id) catch {
                            allocator.free(compound_id);
                            ctx.deinit();
                            stream.completeWithError("oom item_id");
                            return;
                        };
                        item_id_to_content_index.put(duped_item_id, content_index) catch {
                            allocator.free(duped_item_id);
                            allocator.free(compound_id);
                            ctx.deinit();
                            stream.completeWithError("oom item map");
                            return;
                        };

                        item_id_to_compound_id.put(allocator.dupe(u8, item_id) catch {
                            allocator.free(compound_id);
                            ctx.deinit();
                            stream.completeWithError("oom compound map");
                            return;
                        }, compound_id) catch {
                            allocator.free(compound_id);
                            ctx.deinit();
                            stream.completeWithError("oom compound map");
                            return;
                        };

                        _ = tool_call_tracker_instance.startCall(content_index, content_index, compound_id, name) catch {
                            ctx.deinit();
                            stream.completeWithError("oom tool call start");
                            return;
                        };

                        _ = pushEvent(stream, .{
                            .toolcall_start = .{
                                .content_index = content_index,
                                .id = compound_id,
                                .name = name,
                                .partial = .{
                                    .content = &.{},
                                    .api = model.api,
                                    .provider = model.provider,
                                    .model = model.id,
                                    .usage = usage,
                                    .stop_reason = stop_reason,
                                    .timestamp = compat.time.nowMillis(),
                                },
                            },
                        }) catch {};
                    }
                },
                .function_call_args_delta => |args| {
                    if (item_id_to_content_index.get(args.item_id)) |content_index| {
                        tool_call_tracker_instance.appendDelta(content_index, args.delta) catch {};

                        _ = pushEvent(stream, .{
                            .toolcall_delta = .{
                                .content_index = content_index,
                                .delta = args.delta,
                                .partial = .{
                                    .content = &.{},
                                    .api = model.api,
                                    .provider = model.provider,
                                    .model = model.id,
                                    .usage = usage,
                                    .stop_reason = stop_reason,
                                    .timestamp = compat.time.nowMillis(),
                                },
                            },
                        }) catch {};
                    }
                },
                .function_call_args_done => |args| {
                    _ = args;
                },
                .reasoning_delta => |delta| {
                    if (open_thinking == null) {
                        closeOpen(stream, partialFor(model, usage, stop_reason), assembled.items, &open_text);
                        assembled.append(allocator, .{ .thinking = .empty }) catch {
                            ctx.deinit();
                            stream.completeWithError("oom part");
                            return;
                        };
                        open_thinking = next_content_index;
                        next_content_index += 1;
                        _ = pushEvent(stream, .{ .thinking_start = .{ .content_index = open_thinking.?, .partial = partialFor(model, usage, stop_reason) } }) catch {};
                    }
                    const at = open_thinking.?;
                    assembled.items[at].thinking.appendSlice(allocator, delta) catch {};
                    _ = pushEvent(stream, .{ .thinking_delta = .{ .content_index = at, .delta = delta, .partial = partialFor(model, usage, stop_reason) } }) catch {};
                },
                .reasoning_done => {
                    closeOpen(stream, partialFor(model, usage, stop_reason), assembled.items, &open_thinking);
                },
                .output_item_done => |item| {
                    if (std.mem.eql(u8, item.item_type, "message")) {
                        closeOpen(stream, partialFor(model, usage, stop_reason), assembled.items, &open_text);
                    }
                    if (std.mem.eql(u8, item.item_type, "function_call")) {
                        const item_id = item.id orelse "";
                        if (item_id_to_content_index.get(item_id)) |content_index| {
                            if (tool_call_tracker_instance.completeCall(content_index, allocator)) |tc| {
                                assembled.items[content_index].deinit(allocator);
                                assembled.items[content_index] = .{ .call = tc };

                                _ = pushEvent(stream, .{
                                    .toolcall_end = .{
                                        .content_index = content_index,
                                        .tool_call = tc,
                                        .partial = .{
                                            .content = &.{},
                                            .api = model.api,
                                            .provider = model.provider,
                                            .model = model.id,
                                            .usage = usage,
                                            .stop_reason = stop_reason,
                                            .timestamp = compat.time.nowMillis(),
                                        },
                                    },
                                }) catch {};
                            }
                        }
                    }
                },
                .completed => |info| {
                    if (info.status) |st| {
                        if (std.mem.eql(u8, st, "incomplete")) stop_reason = .length;
                    }
                    if (info.usage) |u| {
                        usage = u;
                    }
                },
            }
        }
    }

    closeOpen(stream, partialFor(model, usage, stop_reason), assembled.items, &open_thinking);
    closeOpen(stream, partialFor(model, usage, stop_reason), assembled.items, &open_text);
    for (assembled.items) |part| {
        if (part == .call and part.call != null and stop_reason == .stop) stop_reason = .tool_use;
    }

    if (usage.total_tokens == 0) usage.total_tokens = usage.input + usage.output;

    usage.calculateCost(model.cost);

    if (service_tier) |tier| {
        const tier_multiplier: f64 = switch (tier) {
            .flex => 0.5,
            .priority => 2.0,
            .default => 1.0,
        };
        usage.cost.input *= tier_multiplier;
        usage.cost.output *= tier_multiplier;
        usage.cost.cache_read *= tier_multiplier;
        usage.cost.cache_write *= tier_multiplier;
        usage.cost.total *= tier_multiplier;
    }

    const content_slice = assembledContent(allocator, assembled.items) catch {
        ctx.deinit();
        stream.completeWithError("oom building result");
        return;
    };

    const api_dup = allocator.dupe(u8, model.api) catch {
        ai_types.deinitAssistantContent(allocator, content_slice);
        ctx.deinit();
        stream.completeWithError("oom");
        return;
    };
    const provider_dup = allocator.dupe(u8, model.provider) catch {
        allocator.free(api_dup);
        ai_types.deinitAssistantContent(allocator, content_slice);
        ctx.deinit();
        stream.completeWithError("oom");
        return;
    };
    const model_dup = allocator.dupe(u8, model.id) catch {
        allocator.free(provider_dup);
        allocator.free(api_dup);
        ai_types.deinitAssistantContent(allocator, content_slice);
        ctx.deinit();
        stream.completeWithError("oom");
        return;
    };

    const out = ai_types.AssistantMessage{
        .content = content_slice,
        .api = api_dup,
        .provider = provider_dup,
        .model = model_dup,
        .usage = usage,
        .stop_reason = stop_reason,
        .timestamp = compat.time.nowMillis(),
        .is_owned = true,
    };

    ctx.deinit();

    if (out.stop_reason != .@"error" and out.stop_reason != .aborted) audit.finish(.success);
    ai_types.settleProviderOutcome(stream, out);
}

pub fn streamOpenAIResponses(model: ai_types.Model, context: ai_types.Context, options: ?ai_types.StreamOptions, allocator: std.mem.Allocator) !*event_stream.AssistantMessageEventStream {
    const o = options orelse ai_types.StreamOptions{};

    const api_key: []u8 = blk: {
        if (o.getApiKey()) |k| {
            if (k.len > 0) break :blk try allocator.dupe(u8, k);
        }
        if (envApiKey(allocator, model.provider)) |k| {
            if (k.len > 0) break :blk @constCast(k);
            allocator.free(k);
        }
        if (allowsAnonymous(model)) break :blk try allocator.dupe(u8, "");
        return error.MissingApiKey;
    };
    errdefer allocator.free(api_key);

    const owned_model = try ai_types.cloneModel(allocator, model);
    errdefer {
        var mut_m = owned_model;
        mut_m.deinit(allocator);
    }

    const owned_context = try ai_types.cloneContext(allocator, context);
    errdefer {
        var mut_ctx = owned_context;
        mut_ctx.deinit(allocator);
    }

    const body = try buildRequestBody(owned_model, owned_context, o, allocator);
    errdefer allocator.free(body);

    const conversation_id: ?[]u8 = if (sessionHeaderFor(owned_model) != null) try provider_catalog.conversationId(allocator, o.getSessionId(), owned_context) else null;
    errdefer if (conversation_id) |id| allocator.free(id);

    const s = try allocator.create(event_stream.AssistantMessageEventStream);
    errdefer allocator.destroy(s);
    s.* = event_stream.AssistantMessageEventStream.init(allocator);
    s.ownership = .{ .owned = ai_types.cloneAssistantMessageEvent };
    s.wait_for_thread_on_deinit = true;

    const ctx = try allocator.create(ThreadCtx);
    errdefer allocator.destroy(ctx);
    ctx.* = .{
        .allocator = allocator,
        .stream = s,
        .model = owned_model,
        .context = owned_context,
        .api_key = api_key,
        .body = body,
        .service_tier = o.service_tier,
        .cancel_token = o.cancel_token,
        .on_payload_fn = o.on_payload_fn,
        .on_payload_ctx = o.on_payload_ctx,
        .retry_config = o.retry,
        .ping_interval_ms = o.ping_interval_ms,
        .conversation_id = conversation_id,
    };

    const th = try std.Thread.spawn(.{}, runThread, .{ctx});
    th.detach();
    return s;
}

fn thinkingLevelToString(level: ai_types.ThinkingLevel) []const u8 {
    return switch (level) {
        .off => "off",
        .minimal => "minimal",
        .low => "low",
        .medium => "medium",
        .high => "high",
        .xhigh, .max => "xhigh",
    };
}

pub fn streamSimpleOpenAIResponses(model: ai_types.Model, context: ai_types.Context, options: ?ai_types.SimpleStreamOptions, allocator: std.mem.Allocator) !*event_stream.AssistantMessageEventStream {
    const o = options orelse ai_types.SimpleStreamOptions{};
    return streamOpenAIResponses(model, context, .{
        .temperature = o.temperature,
        .max_tokens = o.max_tokens,
        .api_key = if (o.api_key) |k| ai_types.OwnedSlice(u8).initBorrowed(k) else ai_types.OwnedSlice(u8).initBorrowed(""),
        .cache_retention = o.cache_retention,
        .session_id = if (o.session_id) |sid| ai_types.OwnedSlice(u8).initBorrowed(sid) else ai_types.OwnedSlice(u8).initBorrowed(""),
        .headers = o.headers,
        .retry = o.retry,
        .cancel_token = o.cancel_token,
        .on_payload_fn = o.on_payload_fn,
        .on_payload_ctx = o.on_payload_ctx,
        .reasoning_effort = if (o.reasoning) |r| ai_types.OwnedSlice(u8).initBorrowed(thinkingLevelToString(r)) else ai_types.OwnedSlice(u8).initBorrowed(""),
        .reasoning_summary = if (o.reasoning_summary) |s| ai_types.OwnedSlice(u8).initBorrowed(s) else ai_types.OwnedSlice(u8).initBorrowed(""),
    }, allocator);
}

pub fn registerOpenAIResponsesApiProvider(registry: *api_registry.ApiRegistry) !void {
    try registry.registerApiProvider(.{
        .api = "openai-responses",
        .stream = streamOpenAIResponses,
        .stream_simple = streamSimpleOpenAIResponses,
    }, null);
}

fn refreshOpenAICodexCredentials(credentials: oauth_storage.Credentials, allocator: std.mem.Allocator) !oauth_storage.Credentials {
    const refreshed = try codex_oauth.refreshToken(.{
        .refresh = credentials.refresh,
        .access = credentials.access,
        .expires = credentials.expires,
        .provider_data = credentials.provider_data,
    }, allocator);
    errdefer {
        allocator.free(refreshed.refresh);
        allocator.free(refreshed.access);
    }
    const provider_data = refreshed.provider_data;
    errdefer if (provider_data) |data| allocator.free(data);

    return .{
        .refresh = refreshed.refresh,
        .access = refreshed.access,
        .expires = refreshed.expires,
        .provider_data = provider_data,
    };
}

fn getOpenAICodexApiKey(credentials: oauth_storage.Credentials, allocator: std.mem.Allocator) ![]const u8 {
    return try codex_oauth.getApiKey(.{
        .refresh = credentials.refresh,
        .access = credentials.access,
        .expires = credentials.expires,
    }, allocator);
}

pub fn registerOpenAICodexResponsesApiProvider(registry: *api_registry.ApiRegistry) !void {
    try registry.registerApiProvider(.{
        .api = "openai-codex-responses",
        .stream = streamOpenAIResponses,
        .stream_simple = streamSimpleOpenAIResponses,
        .auth_provider_id = "openai-codex",
        .auth_refresh_fn = refreshOpenAICodexCredentials,
        .auth_get_api_key_fn = getOpenAICodexApiKey,
    }, null);
}

test "anonymous streaming is opt-in and never applies to an openai vendor id" {
    const base: ai_types.Model = .{
        .id = "m",
        .name = "M",
        .api = "openai-responses",
        .provider = "gateway",
        .base_url = "https://gw.test",
        .reasoning = false,
        .input = &[_][]const u8{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 1000,
        .max_tokens = 100,
    };
    try std.testing.expect(!allowsAnonymous(base));

    var opted = base;
    opted.allows_anonymous = true;
    try std.testing.expect(allowsAnonymous(opted));

    for ([_][]const u8{ "openai", "deepseek", "openai-codex", "azure" }) |vendor_id| {
        var vendor = opted;
        vendor.provider = vendor_id;
        try std.testing.expect(!allowsAnonymous(vendor));
    }
}

test "OpenAI Codex provider registers OAuth hooks" {
    var registry = api_registry.ApiRegistry.init(std.testing.allocator);
    defer registry.deinit();

    try registerOpenAICodexResponsesApiProvider(&registry);

    const provider = registry.getApiProvider("openai-codex-responses") orelse return error.TestExpectedCodexProvider;
    try std.testing.expectEqualStrings("openai-codex", provider.auth_provider_id.?);
    try std.testing.expect(provider.auth_refresh_fn != null);
    try std.testing.expect(provider.auth_get_api_key_fn != null);
}

test "OpenAI Codex responses use Codex backend path" {
    const model: ai_types.Model = .{
        .id = "gpt-test",
        .name = "GPT Test",
        .api = "openai-codex-responses",
        .provider = "openai-codex",
        .base_url = "https://chatgpt.com/backend-api/codex",
        .reasoning = true,
        .input = &.{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 128000,
        .max_tokens = 16384,
    };
    try std.testing.expectEqualStrings("/responses", responsesWireForModel(model).suffix);
}

test "responses request targets release allocations and give built-in headers precedence" {
    const Probe = struct {
        fn run(allocator: std.mem.Allocator) !void {
            const model: ai_types.Model = .{
                .id = "gpt-test",
                .name = "GPT Test",
                .api = "openai-responses",
                .provider = "opencode-go",
                .base_url = "https://example.invalid",
                .reasoning = false,
                .input = &.{"text"},
                .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
                .context_window = 1024,
                .max_tokens = 16,
                .headers = &.{
                    .{ .name = "Authorization", .value = "ignored" },
                    .{ .name = "X-OpenCode-Session", .value = "ignored" },
                    .{ .name = "x-tenant", .value = "test" },
                },
            };
            var target = buildRequestTarget(allocator, model, "test-key", "session") catch |err| switch (err) {
                error.BuildUrl, error.BuildAuth, error.BuildHeaders => return error.OutOfMemory,
                error.InvalidUrl => return err,
            };
            defer target.deinit(allocator);
            try std.testing.expectEqualStrings("example.invalid", target.uri.host.?.percent_encoded);
            try std.testing.expectEqualStrings(client_user_agent, target.user_agent.?);
            try std.testing.expectEqual(@as(usize, 4), target.headers.items.len);
            try std.testing.expectEqualStrings("Bearer test-key", target.headers.items[0].value);
            try std.testing.expectEqualStrings("session", target.headers.items[2].value);
            try std.testing.expectEqualStrings("test", target.headers.items[3].value);
        }
    };
    try std.testing.checkAllAllocationFailures(std.testing.allocator, Probe.run, .{});
}

test "OpenAI Codex request body includes default instructions" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-test",
        .name = "GPT Test",
        .api = "openai-codex-responses",
        .provider = "openai-codex",
        .base_url = "https://chatgpt.com/backend-api/codex",
        .reasoning = true,
        .input = &.{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 128000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{ .messages = &.{} };
    const body = try buildRequestBody(model, context, .{}, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "\"instructions\":\"You are a helpful coding assistant.\"") != null);
    try std.testing.expect(std.mem.find(u8, body, "\"store\":false") != null);
    try std.testing.expect(std.mem.find(u8, body, "max_output_tokens") == null);
}

test "OpenAI Codex request body uses system prompt as instructions" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-test",
        .name = "GPT Test",
        .api = "openai-codex-responses",
        .provider = "openai-codex",
        .base_url = "https://chatgpt.com/backend-api/codex",
        .reasoning = true,
        .input = &.{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 128000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{
        .system_prompt = ai_types.OwnedSlice(u8).initBorrowed("Use the project style."),
        .messages = &.{},
    };
    const body = try buildRequestBody(model, context, .{}, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "\"instructions\":\"Use the project style.\"") != null);
    try std.testing.expect(std.mem.find(u8, body, "\"role\":\"developer\"") == null);
}

test "OpenAI Responses request body sends local tools without strict schema mode" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-test",
        .name = "GPT Test",
        .api = "openai-codex-responses",
        .provider = "openai-codex",
        .base_url = "https://chatgpt.com/backend-api/codex",
        .reasoning = true,
        .input = &.{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 128000,
        .max_tokens = 16384,
    };
    const tools = [_]ai_types.Tool{.{
        .name = "file_read",
        .description = "Read a file",
        .parameters_schema_json = "{\"type\":\"object\",\"properties\":{\"workspace_root\":{\"type\":\"string\"},\"path\":{\"type\":\"string\"},\"offset\":{\"type\":\"integer\",\"minimum\":0}},\"required\":[\"workspace_root\",\"path\"],\"additionalProperties\":false}",
    }};
    const context: ai_types.Context = .{
        .messages = &.{},
        .tools = &tools,
    };
    const body = try buildRequestBody(model, context, .{}, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "\"name\":\"file_read\"") != null);
    try std.testing.expect(std.mem.find(u8, body, "\"strict\":false") != null);
}

fn parseEventForTest(data: []const u8, allocator: std.mem.Allocator) ?struct { parsed: std.json.Parsed(std.json.Value), event: ParsedEvent } {
    if (std.mem.eql(u8, data, "[DONE]")) return null;

    var parsed = std.json.parseFromSlice(std.json.Value, allocator, data, .{}) catch return null;
    const event = parseResponseEventFromValue(parsed.value) orelse {
        parsed.deinit();
        return null;
    };
    return .{ .parsed = parsed, .event = event };
}

test "parseResponseEventFromValue handles text delta" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"Hello\"}";

    const result = parseEventForTest(data, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result.parsed.deinit();

    try std.testing.expectEqual(@as(usize, 0), result.event.output_index);
    try std.testing.expectEqualStrings("Hello", result.event.event_type.text_delta);
}

test "parseResponseEventFromValue handles output_item.added for function_call" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_123\",\"call_id\":\"call_abc\",\"name\":\"bash\",\"arguments\":\"\"}}";

    const result = parseEventForTest(data, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result.parsed.deinit();

    try std.testing.expectEqual(@as(usize, 0), result.event.output_index);

    switch (result.event.event_type) {
        .output_item_added => |item| {
            try std.testing.expectEqualStrings("function_call", item.item_type);
            try std.testing.expectEqualStrings("fc_123", item.id.?);
            try std.testing.expectEqualStrings("call_abc", item.call_id.?);
            try std.testing.expectEqualStrings("bash", item.name.?);
        },
        else => try std.testing.expect(false),
    }
}

test "parseResponseEventFromValue handles function_call_arguments.delta" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"fc_123\",\"delta\":\"{\\\"cmd\\\": \\\"ls\\\"\"}";

    const result = parseEventForTest(data, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result.parsed.deinit();

    try std.testing.expectEqual(@as(usize, 0), result.event.output_index);

    switch (result.event.event_type) {
        .function_call_args_delta => |args| {
            try std.testing.expectEqualStrings("fc_123", args.item_id);
            try std.testing.expectEqualStrings("{\"cmd\": \"ls\"", args.delta);
        },
        else => try std.testing.expect(false),
    }
}

test "parseResponseEventFromValue maintains function_call delta continuity" {
    const allocator = std.testing.allocator;
    const data1 = "{\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"fc_123\",\"delta\":\"{\\\"cmd\\\":\\\"ls\"}";
    const data2 = "{\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"fc_123\",\"delta\":\" -la\\\"}\"}";

    const result1 = parseEventForTest(data1, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result1.parsed.deinit();

    const result2 = parseEventForTest(data2, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result2.parsed.deinit();

    switch (result1.event.event_type) {
        .function_call_args_delta => |args1| switch (result2.event.event_type) {
            .function_call_args_delta => |args2| {
                try std.testing.expectEqualStrings(args1.item_id, args2.item_id);
                try std.testing.expectEqual(@as(usize, 0), result1.event.output_index);
                try std.testing.expectEqual(@as(usize, 0), result2.event.output_index);
            },
            else => try std.testing.expect(false),
        },
        else => try std.testing.expect(false),
    }
}

test "parseResponseEventFromValue handles function_call_arguments.done" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"response.function_call_arguments.done\",\"output_index\":0,\"item_id\":\"fc_123\",\"arguments\":\"{\\\"cmd\\\": \\\"ls -la\\\"}\"}";

    const result = parseEventForTest(data, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result.parsed.deinit();

    try std.testing.expectEqual(@as(usize, 0), result.event.output_index);

    switch (result.event.event_type) {
        .function_call_args_done => |args| {
            try std.testing.expectEqualStrings("fc_123", args.item_id);
            try std.testing.expectEqualStrings("{\"cmd\": \"ls -la\"}", args.arguments);
        },
        else => try std.testing.expect(false),
    }
}

test "parseResponseEventFromValue handles reasoning.delta" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"response.reasoning.delta\",\"output_index\":0,\"delta\":\"Let me think...\"}";

    const result = parseEventForTest(data, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result.parsed.deinit();

    try std.testing.expectEqual(@as(usize, 0), result.event.output_index);
    try std.testing.expectEqualStrings("Let me think...", result.event.event_type.reasoning_delta);
}

test "parseResponseEventFromValue handles reasoning.done" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"response.reasoning.done\",\"output_index\":0}";

    const result = parseEventForTest(data, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result.parsed.deinit();

    try std.testing.expectEqual(@as(usize, 0), result.event.output_index);
    try std.testing.expect(result.event.event_type == .reasoning_done);
}

test "parseResponseEventFromValue handles output_item.done" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_123\",\"call_id\":\"call_abc\",\"name\":\"bash\",\"arguments\":\"{\\\"cmd\\\":\\\"ls\\\"}\"}}";

    const result = parseEventForTest(data, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result.parsed.deinit();

    try std.testing.expectEqual(@as(usize, 0), result.event.output_index);

    switch (result.event.event_type) {
        .output_item_done => |item| {
            try std.testing.expectEqualStrings("function_call", item.item_type);
            try std.testing.expectEqualStrings("fc_123", item.id.?);
        },
        else => try std.testing.expect(false),
    }
}

test "parseResponseEventFromValue handles response.completed with usage" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":100,\"output_tokens\":50}}}";

    const result = parseEventForTest(data, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result.parsed.deinit();

    switch (result.event.event_type) {
        .completed => |info| {
            try std.testing.expectEqualStrings("completed", info.status.?);
            try std.testing.expectEqual(@as(u64, 100), info.usage.?.input);
            try std.testing.expectEqual(@as(u64, 50), info.usage.?.output);
            try std.testing.expectEqual(@as(u64, 150), info.usage.?.total_tokens);
        },
        else => try std.testing.expect(false),
    }
}

test "parseResponseEventFromValue handles response.completed with incomplete status" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"response.completed\",\"response\":{\"status\":\"incomplete\"}}";

    const result = parseEventForTest(data, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer result.parsed.deinit();

    switch (result.event.event_type) {
        .completed => |info| {
            try std.testing.expectEqualStrings("incomplete", info.status.?);
        },
        else => try std.testing.expect(false),
    }
}

test "buildCompoundId creates correct format" {
    const allocator = std.testing.allocator;
    const compound_id = try buildCompoundId(allocator, "call_abc", "fc_123");
    defer allocator.free(compound_id);

    try std.testing.expectEqualStrings("call_abc|fc_123", compound_id);
}

test "parseResponseEventToStruct returns null for [DONE]" {
    const allocator = std.testing.allocator;
    const result = parseResponseEventToStruct("[DONE]", allocator);
    try std.testing.expect(result == null);
}

test "parseResponseEventToStruct returns null for invalid JSON" {
    const allocator = std.testing.allocator;
    const result = parseResponseEventToStruct("not valid json", allocator);
    try std.testing.expect(result == null);
}

test "parseResponseEventToStruct owns function call output item strings" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_123\",\"call_id\":\"call_abc\",\"name\":\"shell_execute\",\"arguments\":\"\"}}";

    var event = parseResponseEventToStruct(data, allocator) orelse {
        try std.testing.expect(false);
        return;
    };
    defer deinitParsedEvent(allocator, &event);

    const clobber = try allocator.alloc(u8, 4096);
    defer allocator.free(clobber);
    @memset(clobber, 'x');

    switch (event.event_type) {
        .output_item_added => |item| {
            try std.testing.expectEqualStrings("function_call", item.item_type);
            try std.testing.expectEqualStrings("fc_123", item.id.?);
            try std.testing.expectEqualStrings("call_abc", item.call_id.?);
            try std.testing.expectEqualStrings("shell_execute", item.name.?);
        },
        else => try std.testing.expect(false),
    }
}

test "OpenAI Responses stream events own cloned function call strings" {
    const allocator = std.testing.allocator;

    var stream = event_stream.AssistantMessageEventStream.init(allocator);
    stream.ownership = .{ .owned = ai_types.cloneAssistantMessageEvent };
    defer stream.deinit();

    const added_data = "{\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_123\",\"call_id\":\"call_abc\",\"name\":\"shell_execute\",\"arguments\":\"\"}}";
    var added = parseResponseEventToStruct(added_data, allocator) orelse return error.TestExpectedAdded;
    const added_item = added.event_type.output_item_added;
    const compound_id = try buildCompoundId(allocator, added_item.call_id.?, added_item.id.?);
    defer allocator.free(compound_id);

    try pushEvent(&stream, .{ .toolcall_start = .{
        .content_index = 0,
        .id = compound_id,
        .name = added_item.name.?,
        .partial = .{
            .content = &.{},
            .api = "openai-codex-responses",
            .provider = "openai-codex",
            .model = "gpt-test",
            .usage = .{},
            .stop_reason = .stop,
            .timestamp = 1,
            .is_owned = false,
        },
    } });
    deinitParsedEvent(allocator, &added);

    const start_event = stream.poll() orelse return error.TestExpectedStartEvent;
    switch (start_event) {
        .toolcall_start => |start| {
            try std.testing.expectEqualStrings("call_abc|fc_123", start.id);
            try std.testing.expectEqualStrings("shell_execute", start.name);
        },
        else => return error.TestExpectedStartEvent,
    }
    var mutable_start = start_event;
    ai_types.deinitAssistantMessageEvent(allocator, &mutable_start);

    const delta_data = "{\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"fc_123\",\"delta\":\"{\\\"command\\\":\\\"ls -al\\\"}\"}";
    var delta = parseResponseEventToStruct(delta_data, allocator) orelse return error.TestExpectedDelta;
    const args = delta.event_type.function_call_args_delta;
    try pushEvent(&stream, .{ .toolcall_delta = .{
        .content_index = 0,
        .delta = args.delta,
        .partial = .{
            .content = &.{},
            .api = "openai-codex-responses",
            .provider = "openai-codex",
            .model = "gpt-test",
            .usage = .{},
            .stop_reason = .stop,
            .timestamp = 2,
            .is_owned = false,
        },
    } });
    deinitParsedEvent(allocator, &delta);

    const delta_event = stream.poll() orelse return error.TestExpectedDeltaEvent;
    switch (delta_event) {
        .toolcall_delta => |tool_delta| {
            try std.testing.expectEqualStrings("{\"command\":\"ls -al\"}", tool_delta.delta);
        },
        else => return error.TestExpectedDeltaEvent,
    }
    var mutable_delta = delta_event;
    ai_types.deinitAssistantMessageEvent(allocator, &mutable_delta);
}

test "parseResponseEventFromValue returns null for unknown event type" {
    const allocator = std.testing.allocator;
    const data = "{\"type\":\"unknown.event\",\"output_index\":0}";

    var parsed = std.json.parseFromSlice(std.json.Value, allocator, data, .{}) catch {
        try std.testing.expect(false);
        return;
    };
    defer parsed.deinit();

    const result = parseResponseEventFromValue(parsed.value);
    try std.testing.expect(result == null);
}

test "buildRequestBody includes service_tier when set" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-4o",
        .name = "gpt-4o",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://api.openai.com",
        .reasoning = false,
        .input = &.{},
        .cost = .{ .input = 2.5, .output = 10.0, .cache_read = 1.25, .cache_write = 2.5 },
        .context_window = 128000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{
        .messages = &.{},
    };
    const options: ai_types.StreamOptions = .{
        .service_tier = .flex,
    };

    const body = try buildRequestBody(model, context, options, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "\"service_tier\":\"flex\"") != null);
}

test "buildRequestBody omits service_tier when null" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-4o",
        .name = "gpt-4o",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://api.openai.com",
        .reasoning = false,
        .input = &.{},
        .cost = .{ .input = 2.5, .output = 10.0, .cache_read = 1.25, .cache_write = 2.5 },
        .context_window = 128000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{
        .messages = &.{},
    };
    const options: ai_types.StreamOptions = .{};

    const body = try buildRequestBody(model, context, options, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "service_tier") == null);
}

test "buildRequestBody includes GPT-5 juice workaround when reasoning disabled" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-5",
        .name = "gpt-5-turbo",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://api.openai.com",
        .reasoning = true,
        .input = &.{},
        .cost = .{ .input = 5.0, .output = 15.0, .cache_read = 2.5, .cache_write = 5.0 },
        .context_window = 200000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{
        .system_prompt = ai_types.OwnedSlice(u8).initBorrowed("You are helpful."),
        .messages = &.{},
    };
    const options: ai_types.StreamOptions = .{
        .reasoning_enabled = false,
    };

    const body = try buildRequestBody(model, context, options, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "# Juice: 0 !important") != null);
    try std.testing.expect(std.mem.find(u8, body, "\"role\":\"developer\"") != null);
    try std.testing.expect(std.mem.find(u8, body, "\"effort\":\"none\"") == null);
    try std.testing.expect(std.mem.find(u8, body, "\"effort\":\"medium\"") == null);
}

test "buildRequestBody juice workaround uses system role on generic endpoints" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-5",
        .name = "gpt-5-turbo",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://proxy.example.com",
        .reasoning = true,
        .input = &.{},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 200000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{
        .system_prompt = ai_types.OwnedSlice(u8).initBorrowed("You are helpful."),
        .messages = &.{},
    };
    const options: ai_types.StreamOptions = .{
        .reasoning_enabled = false,
    };

    const body = try buildRequestBody(model, context, options, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "# Juice: 0 !important") != null);
    try std.testing.expect(std.mem.find(u8, body, "\"role\":\"developer\"") == null);
    try std.testing.expect(std.mem.find(u8, body, "\"role\":\"system\"") != null);
}

test "buildRequestBody normalizes minimal reasoning effort for OpenAI" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-5.4-mini",
        .name = "GPT-5.4-Mini",
        .api = "openai-codex-responses",
        .provider = "openai-codex",
        .base_url = "https://chatgpt.com/backend-api/codex",
        .reasoning = true,
        .input = &.{},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 272000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{
        .messages = &.{},
    };
    const options: ai_types.StreamOptions = .{
        .reasoning_effort = ai_types.OwnedSlice(u8).initBorrowed("minimal"),
        .reasoning_enabled = true,
    };

    const body = try buildRequestBody(model, context, options, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "\"effort\":\"low\"") != null);
    try std.testing.expect(std.mem.find(u8, body, "\"effort\":\"minimal\"") == null);
}

test "buildRequestBody omits unsupported none reasoning effort" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-5",
        .name = "gpt-5",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://api.openai.com",
        .reasoning = true,
        .input = &.{},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 200000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{
        .messages = &.{},
    };
    const options: ai_types.StreamOptions = .{
        .reasoning_effort = ai_types.OwnedSlice(u8).initBorrowed("off"),
        .reasoning_enabled = true,
    };

    const body = try buildRequestBody(model, context, options, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "\"reasoning\"") != null);
    try std.testing.expect(std.mem.find(u8, body, "\"effort\":\"none\"") == null);
    try std.testing.expect(std.mem.find(u8, body, "\"effort\"") == null);
}

test "buildRequestBody preserves explicit none effort with reasoning disabled" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-5.1",
        .name = "gpt-5.1",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://api.openai.com",
        .reasoning = true,
        .input = &.{},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 200000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{
        .messages = &.{},
    };
    const options: ai_types.StreamOptions = .{
        .reasoning_effort = ai_types.OwnedSlice(u8).initBorrowed("none"),
        .reasoning_enabled = false,
    };

    const body = try buildRequestBody(model, context, options, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "\"effort\":\"none\"") != null);
}

test "buildRequestBody omits strict tool fields on generic endpoints" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-5",
        .name = "gpt-5",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://gateway.example.com",
        .reasoning = true,
        .input = &.{},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 200000,
        .max_tokens = 16384,
    };
    const tools = [_]ai_types.Tool{.{
        .name = "file_read",
        .description = "Read a file",
        .parameters_schema_json = "{\"type\":\"object\",\"properties\":{}}",
    }};
    const context: ai_types.Context = .{
        .messages = &.{},
        .tools = &tools,
    };

    const body = try buildRequestBody(model, context, .{}, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "\"name\":\"file_read\"") != null);
    try std.testing.expect(std.mem.find(u8, body, "\"strict\"") == null);
}

test "buildRequestBody omits strict tool fields when a partial compat block leaves it unset" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-5",
        .name = "gpt-5",
        .api = "openai-responses",
        .provider = "gateway",
        .base_url = "https://gateway.example.com",
        .reasoning = true,
        .input = &.{},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 200000,
        .max_tokens = 16384,
        .compat = .{ .supports_anthropic_cache_ttl = true },
    };
    const tools = [_]ai_types.Tool{.{
        .name = "file_read",
        .description = "Read a file",
        .parameters_schema_json = "{\"type\":\"object\",\"properties\":{}}",
    }};
    const context: ai_types.Context = .{
        .messages = &.{},
        .tools = &tools,
    };

    const body = try buildRequestBody(model, context, .{}, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "\"name\":\"file_read\"") != null);
    try std.testing.expect(std.mem.find(u8, body, "\"strict\"") == null);
}

test "buildRequestBody omits GPT-5 juice workaround when reasoning enabled" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-5",
        .name = "gpt-5-turbo",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://api.openai.com",
        .reasoning = true,
        .input = &.{},
        .cost = .{ .input = 5.0, .output = 15.0, .cache_read = 2.5, .cache_write = 5.0 },
        .context_window = 200000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{
        .system_prompt = ai_types.OwnedSlice(u8).initBorrowed("You are helpful."),
        .messages = &.{},
    };
    const options: ai_types.StreamOptions = .{
        .reasoning_enabled = true,
    };

    const body = try buildRequestBody(model, context, options, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "Juice") == null);
}

test "buildRequestBody omits juice workaround for non-GPT-5 models" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-4o",
        .name = "gpt-4o",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://api.openai.com",
        .reasoning = false,
        .input = &.{},
        .cost = .{ .input = 2.5, .output = 10.0, .cache_read = 1.25, .cache_write = 2.5 },
        .context_window = 128000,
        .max_tokens = 16384,
    };
    const context: ai_types.Context = .{
        .system_prompt = ai_types.OwnedSlice(u8).initBorrowed("You are helpful."),
        .messages = &.{},
    };
    const options: ai_types.StreamOptions = .{
        .reasoning_enabled = false,
    };

    const body = try buildRequestBody(model, context, options, allocator);
    defer allocator.free(body);

    try std.testing.expect(std.mem.find(u8, body, "Juice") == null);
}

test "ServiceTier enum values are correct" {
    try std.testing.expectEqual(ai_types.ServiceTier.default, .default);
    try std.testing.expectEqual(ai_types.ServiceTier.flex, .flex);
    try std.testing.expectEqual(ai_types.ServiceTier.priority, .priority);
}

test "ReasoningSummary enum values are correct" {
    try std.testing.expectEqual(ai_types.ReasoningSummary.auto, .auto);
    try std.testing.expectEqual(ai_types.ReasoningSummary.concise, .concise);
    try std.testing.expectEqual(ai_types.ReasoningSummary.detailed, .detailed);
}

test "streamSimpleOpenAIResponses exits early when pre-cancelled" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "gpt-4o-mini",
        .name = "gpt-4o-mini",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://api.openai.com",
        .reasoning = false,
        .input = &.{},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 128000,
        .max_tokens = 4096,
    };
    const context: ai_types.Context = .{ .messages = &.{} };

    var cancelled = std.atomic.Value(bool).init(true);
    const cancel_token = ai_types.CancelToken{ .cancelled = &cancelled };

    const stream = try streamSimpleOpenAIResponses(model, context, .{
        .api_key = "test-key",
        .cancel_token = cancel_token,
    }, allocator);
    defer {
        stream.deinit();
        allocator.destroy(stream);
    }

    while (stream.wait()) |ev| {
        var mutable_ev = ev;
        ai_types.deinitAssistantMessageEvent(allocator, &mutable_ev);
    }

    try std.testing.expect(stream.getError() != null);
    try std.testing.expectEqualStrings("request cancelled", stream.getError().?);
}

var openai_responses_api_cleanup_hold: std.atomic.Value(usize) = std.atomic.Value(usize).init(0);
var openai_responses_api_cleanup_held: std.atomic.Value(usize) = std.atomic.Value(usize).init(0);
var openai_responses_api_cleanup_gate: std.atomic.Value(u32) = std.atomic.Value(u32).init(0);

fn openai_responses_api_defaultIo() std.Io {
    return if (@import("builtin").is_test) std.testing.io else std.Io.Threaded.global_single_threaded.io();
}

fn openai_responses_api_awaitCleanupRelease() void {
    if (!@import("builtin").is_test) return;
    if (openai_responses_api_cleanup_hold.load(.acquire) == 0) return;
    _ = openai_responses_api_cleanup_held.fetchAdd(1, .release);
    const io = openai_responses_api_defaultIo();
    while (true) {
        const seen = openai_responses_api_cleanup_gate.load(.acquire);
        if (openai_responses_api_cleanup_hold.load(.acquire) == 0) break;
        io.futexWaitUncancelable(u32, &openai_responses_api_cleanup_gate.raw, seen);
        if (openai_responses_api_cleanup_hold.load(.acquire) == 0) break;
    }
}

fn openai_responses_api_holdCleanup() void {
    _ = openai_responses_api_cleanup_hold.store(1, .release);
    _ = openai_responses_api_cleanup_gate.fetchAdd(1, .release);
    openai_responses_api_defaultIo().futexWake(u32, &openai_responses_api_cleanup_gate.raw, std.math.maxInt(u32));
}

fn openai_responses_api_releaseCleanupGate() void {
    _ = openai_responses_api_cleanup_hold.store(0, .release);
    _ = openai_responses_api_cleanup_gate.fetchAdd(1, .release);
    openai_responses_api_defaultIo().futexWake(u32, &openai_responses_api_cleanup_gate.raw, std.math.maxInt(u32));
}

test "openai_responses_api producer does not publish done while its own cleanup is unfinished" {
    openai_responses_api_cleanup_held.store(0, .release);
    openai_responses_api_holdCleanup();
    defer openai_responses_api_releaseCleanupGate();

    const allocator = std.testing.allocator;
    const m = ai_types.Model{
        .id = "probe",
        .name = "Probe",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://probe.invalid",
        .reasoning = true,
        .input = &[_][]const u8{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 128_000,
        .max_tokens = 100,
    };
    const context = ai_types.Context{ .messages = &[_]ai_types.Message{} };
    var cancelled = std.atomic.Value(bool).init(true);

    const stream = try streamSimpleOpenAIResponses(m, context, .{
        .api_key = "test-key",
        .cancel_token = ai_types.CancelToken{ .cancelled = &cancelled },
    }, allocator);
    defer {
        openai_responses_api_releaseCleanupGate();
        stream.deinit();
        allocator.destroy(stream);
    }

    while (stream.wait()) |ev| {
        var mutable_ev = ev;
        ai_types.deinitAssistantMessageEvent(allocator, &mutable_ev);
    }

    try std.testing.expect(!stream.waitForThread(250));
    try std.testing.expectEqual(@as(usize, 1), openai_responses_api_cleanup_held.load(.acquire));

    openai_responses_api_releaseCleanupGate();
    try std.testing.expect(stream.waitForThread(5_000));
    try std.testing.expectEqualStrings("request cancelled", stream.getError().?);
}

const MockResponsesServer = struct {
    server: compat.net.Server,
    body: []const u8,
    thread: ?std.Thread = null,
    served: std.atomic.Value(bool) = .init(false),
    session_header: [64]u8 = undefined,
    session_header_len: usize = 0,
    user_agent: [64]u8 = undefined,
    user_agent_len: usize = 0,
    rate_limit_first: bool = false,
    first_body: [32768]u8 = undefined,
    first_body_len: usize = 0,
    retry_body_matches: bool = false,

    fn stop(self: *MockResponsesServer) void {
        if (self.thread) |thread| {
            if (!self.served.load(.acquire)) {
                if (compat.net.tcpConnect(compat.net.listenAddress(&self.server))) |opened| {
                    var kick = opened;
                    kick.close();
                } else |_| {}
            }
            thread.join();
            self.thread = null;
        }
        compat.net.closeServer(&self.server);
    }

    fn listen(body: []const u8) !MockResponsesServer {
        const address = try compat.net.resolveAddress(std.testing.allocator, "127.0.0.1", 0);
        return .{ .server = try compat.net.tcpListen(address, .{ .reuse_address = true }), .body = body };
    }

    fn baseUrl(self: *const MockResponsesServer, allocator: std.mem.Allocator) ![]u8 {
        return std.fmt.allocPrint(allocator, "http://127.0.0.1:{d}", .{compat.net.listenAddress(&self.server).getPort()});
    }

    fn serve(self: *MockResponsesServer) void {
        defer self.served.store(true, .release);
        if (self.rate_limit_first) self.serveRequest(true) catch return;
        self.serveRequest(false) catch return;
    }

    fn serveRequest(self: *MockResponsesServer, rate_limit: bool) !void {
        var conn = try compat.net.accept(&self.server);
        defer conn.stream.close();
        var request: [32768]u8 = undefined;
        var filled: usize = 0;
        var declared: usize = 0;
        var head_end: ?usize = null;
        while (filled < request.len) {
            const read = try conn.stream.readSome(request[filled..]);
            if (read == 0) return error.EndOfStream;
            filled += read;
            if (head_end == null) {
                if (std.mem.indexOf(u8, request[0..filled], "\r\n\r\n")) |at| {
                    head_end = at + 4;
                    var lines = std.mem.splitSequence(u8, request[0..at], "\r\n");
                    while (lines.next()) |line| {
                        if (std.ascii.startsWithIgnoreCase(line, "content-length:")) declared = std.fmt.parseInt(usize, std.mem.trim(u8, line["content-length:".len..], " \t"), 10) catch 0;
                        if (std.ascii.startsWithIgnoreCase(line, "x-opencode-session:")) self.session_header_len = keep(&self.session_header, line["x-opencode-session:".len..]);
                        if (std.ascii.startsWithIgnoreCase(line, "user-agent:")) self.user_agent_len = keep(&self.user_agent, line["user-agent:".len..]);
                    }
                }
            }
            if (head_end) |end| if (filled >= end + declared) break;
        }
        const start = head_end orelse return error.EndOfStream;
        if (declared > filled - start) return error.EndOfStream;
        const body = request[start .. start + declared];
        if (rate_limit) {
            @memcpy(self.first_body[0..declared], body);
            self.first_body_len = declared;
            try conn.stream.writeAll("HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        if (self.rate_limit_first) {
            self.retry_body_matches = std.mem.eql(u8, self.first_body[0..self.first_body_len], body);
        }

        var head_buffer: [256]u8 = undefined;
        const head = try std.fmt.bufPrint(&head_buffer, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {d}\r\nConnection: close\r\n\r\n", .{self.body.len});
        try conn.stream.writeAll(head);
        try conn.stream.writeAll(self.body);
    }
};

const StreamedParts = struct {
    kinds: std.ArrayList(u8) = .empty,
    result: ?ai_types.AssistantMessage = null,

    fn deinit(self: *StreamedParts, allocator: std.mem.Allocator) void {
        self.kinds.deinit(allocator);
        if (self.result) |*held| held.deinit(allocator);
    }
};

fn keep(into: *[64]u8, raw: []const u8) usize {
    const value = std.mem.trim(u8, raw, " \t");
    const len = @min(value.len, into.len);
    @memcpy(into[0..len], value[0..len]);
    return len;
}

const SentHeaders = struct { session: [64]u8, session_len: usize, agent: [64]u8, agent_len: usize };

fn headersSentFor(provider: []const u8, session_id: []const u8) !SentHeaders {
    const allocator = std.testing.allocator;
    var mock = try MockResponsesServer.listen("data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[]}}\n\n");
    defer mock.stop();
    const base_url = try mock.baseUrl(allocator);
    defer allocator.free(base_url);
    mock.thread = try std.Thread.spawn(.{}, MockResponsesServer.serve, .{&mock});
    const messages = [_]ai_types.Message{.{ .user = .{ .content = .{ .text = "hello" }, .timestamp = 0 } }};
    const stream = try streamOpenAIResponses(.{
        .id = "gpt-test",
        .name = "gpt-test",
        .api = "openai-responses",
        .provider = provider,
        .base_url = base_url,
        .reasoning = false,
        .input = &.{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 1024,
        .max_tokens = 16,
    }, .{ .messages = &messages }, .{
        .api_key = ai_types.OwnedSlice(u8).initBorrowed("test-key"),
        .session_id = ai_types.OwnedSlice(u8).initBorrowed(session_id),
    }, allocator);
    defer {
        stream.deinit();
        allocator.destroy(stream);
    }
    while (stream.wait()) |event| {
        var polled = event;
        ai_types.deinitAssistantMessageEvent(allocator, &polled);
    }
    try std.testing.expect(stream.waitForThread(5_000));
    return .{ .session = mock.session_header, .session_len = mock.session_header_len, .agent = mock.user_agent, .agent_len = mock.user_agent_len };
}

test "an OpenCode Go request over responses names its session and identifies oxap, and a Zen one does neither" {
    const go = try headersSentFor("opencode-go", "ses-go-1");
    try std.testing.expectEqualStrings("ses-go-1", go.session[0..go.session_len]);
    try std.testing.expectEqualStrings(client_user_agent, go.agent[0..go.agent_len]);
    const zen = try headersSentFor("opencode-zen", "ses-zen-1");
    try std.testing.expectEqual(@as(usize, 0), zen.session_len);
    try std.testing.expect(!std.mem.eql(u8, client_user_agent, zen.agent[0..zen.agent_len]));
}

fn streamResponsesBody(body: []const u8, service_tier: ?ai_types.ServiceTier) !StreamedParts {
    var mock = try MockResponsesServer.listen(body);
    defer mock.stop();
    return streamResponsesFrom(&mock, service_tier);
}

fn streamResponsesFrom(mock: *MockResponsesServer, service_tier: ?ai_types.ServiceTier) !StreamedParts {
    const allocator = std.testing.allocator;
    const base_url = try mock.baseUrl(allocator);
    defer allocator.free(base_url);
    mock.thread = try std.Thread.spawn(.{}, MockResponsesServer.serve, .{mock});

    const messages = [_]ai_types.Message{.{ .user = .{ .content = .{ .text = "hello" }, .timestamp = 0 } }};
    const stream = try streamOpenAIResponses(.{
        .id = "gpt-test",
        .name = "gpt-test",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = base_url,
        .reasoning = false,
        .input = &.{"text"},
        .cost = .{ .input = 2, .output = 8, .cache_read = 0, .cache_write = 0 },
        .context_window = 1024,
        .max_tokens = 16,
    }, .{ .messages = &messages }, .{
        .api_key = ai_types.OwnedSlice(u8).initBorrowed("test-key"),
        .service_tier = service_tier,
        .retry = if (mock.rate_limit_first) .{ .max_rate_limit_retries = 1 } else null,
    }, allocator);
    defer {
        stream.deinit();
        allocator.destroy(stream);
    }
    var parts = StreamedParts{};
    errdefer parts.deinit(allocator);
    while (stream.wait()) |event| {
        var polled = event;
        defer ai_types.deinitAssistantMessageEvent(allocator, &polled);
        const kind: ?u8 = switch (event) {
            .text_start => 't',
            .text_end => 'T',
            .thinking_start => 'r',
            .thinking_end => 'R',
            .toolcall_start => 'c',
            .toolcall_end => 'C',
            else => null,
        };
        if (kind) |byte| try parts.kinds.append(allocator, byte);
    }
    try std.testing.expect(stream.waitForThread(5_000));
    if (stream.getError()) |message| std.debug.print("responses stream failed: {s}\n", .{message});
    if (stream.getResult()) |result| parts.result = try ai_types.cloneAssistantMessage(allocator, result);
    return parts;
}

const responses_text_then_call =
    "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\"}}\n\n" ++
    "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"rea\"}\n\n" ++
    "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"dy\"}\n\n" ++
    "data: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"record_quirk\",\"arguments\":\"\"}}\n\n" ++
    "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"item_id\":\"fc_1\",\"delta\":\"{\\\"note\\\":\\\"smoke\\\"}\"}\n\n" ++
    "data: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"record_quirk\",\"arguments\":\"{\\\"note\\\":\\\"smoke\\\"}\"}}\n\n" ++
    "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":3,\"output_tokens\":4}}}\n\n";

test "responses retry the same POST body after a rate limit" {
    var mock = try MockResponsesServer.listen(responses_text_then_call);
    mock.rate_limit_first = true;
    var stopped = false;
    defer if (!stopped) mock.stop();
    var parts = try streamResponsesFrom(&mock, null);
    defer parts.deinit(std.testing.allocator);
    mock.stop();
    stopped = true;

    try std.testing.expect(mock.first_body_len > 0);
    try std.testing.expect(mock.retry_body_matches);
    try std.testing.expectEqualStrings("tTcC", parts.kinds.items);
    const result = parts.result orelse return error.TestExpectedResult;
    try std.testing.expectEqual(ai_types.StopReason.tool_use, result.stop_reason);
}

test "a responses text part is ended before the stream settles, even when no output item closes it" {
    const body =
        "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"ready\"}\n\n" ++
        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":3,\"output_tokens\":1}}}\n\n";
    var parts = try streamResponsesBody(body, null);
    defer parts.deinit(std.testing.allocator);
    try std.testing.expectEqualStrings("tT", parts.kinds.items);
    const result = parts.result orelse return error.TestExpectedResult;
    try std.testing.expectEqual(ai_types.StopReason.stop, result.stop_reason);
    try std.testing.expectEqualStrings("ready", result.content[0].text.text);
}

test "a responses text part ends before a tool call starts, and the settled message carries the call as tool use" {
    var parts = try streamResponsesBody(responses_text_then_call, null);
    defer parts.deinit(std.testing.allocator);
    try std.testing.expectEqualStrings("tTcC", parts.kinds.items);
    const result = parts.result orelse return error.TestExpectedResult;
    try std.testing.expectEqual(ai_types.StopReason.tool_use, result.stop_reason);
    try std.testing.expectEqual(@as(usize, 2), result.content.len);
    try std.testing.expectEqualStrings("ready", result.content[0].text.text);
    try std.testing.expectEqualStrings("call_1|fc_1", result.content[1].tool_call.id);
    try std.testing.expectEqualStrings("record_quirk", result.content[1].tool_call.name);
    try std.testing.expectEqualStrings("{\"note\":\"smoke\"}", result.content[1].tool_call.arguments_json);
}

test "each responses message opens a text part of its own, so a second message is not written into the first after it ended" {
    const body =
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\"}}\n\n" ++
        "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"one\"}\n\n" ++
        "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\"}}\n\n" ++
        "data: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"type\":\"message\",\"id\":\"msg_2\"}}\n\n" ++
        "data: {\"type\":\"response.output_text.delta\",\"output_index\":1,\"delta\":\"two\"}\n\n" ++
        "data: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"type\":\"message\",\"id\":\"msg_2\"}}\n\n" ++
        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":3,\"output_tokens\":2}}}\n\n";
    var parts = try streamResponsesBody(body, null);
    defer parts.deinit(std.testing.allocator);
    try std.testing.expectEqualStrings("tTtT", parts.kinds.items);
    const result = parts.result orelse return error.TestExpectedResult;
    try std.testing.expectEqual(@as(usize, 2), result.content.len);
    try std.testing.expectEqualStrings("one", result.content[0].text.text);
    try std.testing.expectEqualStrings("two", result.content[1].text.text);
}

test "a settled responses message keeps its parts in the order they streamed, a call before the text that follows it" {
    const body =
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"record_quirk\",\"arguments\":\"\"}}\n\n" ++
        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"fc_1\",\"delta\":\"{}\"}\n\n" ++
        "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"record_quirk\",\"arguments\":\"{}\"}}\n\n" ++
        "data: {\"type\":\"response.output_text.delta\",\"output_index\":1,\"delta\":\"after\"}\n\n" ++
        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":3,\"output_tokens\":2}}}\n\n";
    var parts = try streamResponsesBody(body, null);
    defer parts.deinit(std.testing.allocator);
    try std.testing.expectEqualStrings("cCtT", parts.kinds.items);
    const result = parts.result orelse return error.TestExpectedResult;
    try std.testing.expectEqual(@as(usize, 2), result.content.len);
    try std.testing.expectEqualStrings("record_quirk", result.content[0].tool_call.name);
    try std.testing.expectEqualStrings("after", result.content[1].text.text);
    try std.testing.expectEqual(ai_types.StopReason.tool_use, result.stop_reason);
}

test "responses preserve reasoning and call order and account for usage on an incomplete turn" {
    const body =
        "data: {\"type\":\"response.reasoning.delta\",\"output_index\":0,\"delta\":\"plan \"}\n\n" ++
        "data: {\"type\":\"response.reasoning.delta\",\"output_index\":0,\"delta\":\"first\"}\n\n" ++
        "data: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"lookup\"}}\n\n" ++
        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"item_id\":\"fc_other\",\"delta\":\"ignored\"}\n\n" ++
        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"item_id\":\"fc_1\",\"delta\":\"{\"}\n\n" ++
        "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"item_id\":\"fc_1\",\"delta\":\"}\"}\n\n" ++
        "data: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\"}}\n\n" ++
        "data: {\"type\":\"response.output_text.delta\",\"output_index\":2,\"delta\":\"after\"}\n\n" ++
        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"incomplete\",\"usage\":{\"input_tokens\":3,\"output_tokens\":4}}}\n\n";
    const cases = [_]struct { tier: ?ai_types.ServiceTier, multiplier: f64 }{
        .{ .tier = null, .multiplier = 1 },
        .{ .tier = .default, .multiplier = 1 },
        .{ .tier = .flex, .multiplier = 0.5 },
        .{ .tier = .priority, .multiplier = 2 },
    };
    for (cases) |case| {
        var parts = try streamResponsesBody(body, case.tier);
        defer parts.deinit(std.testing.allocator);
        try std.testing.expectEqualStrings("rRcCtT", parts.kinds.items);
        const result = parts.result orelse return error.TestExpectedResult;
        try std.testing.expectEqual(ai_types.StopReason.length, result.stop_reason);
        try std.testing.expectEqual(@as(usize, 3), result.content.len);
        try std.testing.expectEqualStrings("plan first", result.content[0].thinking.thinking);
        try std.testing.expectEqualStrings("call_1|fc_1", result.content[1].tool_call.id);
        try std.testing.expectEqualStrings("{}", result.content[1].tool_call.arguments_json);
        try std.testing.expectEqualStrings("after", result.content[2].text.text);
        try std.testing.expectEqual(@as(u64, 3), result.usage.input);
        try std.testing.expectEqual(@as(u64, 4), result.usage.output);
        try std.testing.expectEqual(@as(u64, 7), result.usage.total_tokens);
        try std.testing.expectApproxEqAbs(0.000006 * case.multiplier, result.usage.cost.input, 1e-12);
        try std.testing.expectApproxEqAbs(0.000032 * case.multiplier, result.usage.cost.output, 1e-12);
        try std.testing.expectApproxEqAbs(0.000038 * case.multiplier, result.usage.cost.total, 1e-12);
    }
}

test "images in a user message and a tool result reach a vision model in a well-formed openai-responses body" {
    const allocator = std.testing.allocator;
    const model: ai_types.Model = .{
        .id = "vision-test",
        .name = "Vision Test",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = "https://example.invalid",
        .reasoning = false,
        .input = &.{ "text", "image" },
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 128000,
        .max_tokens = 8192,
    };
    const asked = [_]ai_types.UserContentPart{ .{ .text = .{ .text = "what is this" } }, .{ .image = .{ .data = "aGk=", .mime_type = "image/png" } } };
    const call = [_]ai_types.AssistantContent{.{ .tool_call = .{ .id = "call-1", .name = "Read", .arguments_json = "{}" } }};
    const result = [_]ai_types.UserContentPart{ .{ .text = .{ .text = "image a.png" } }, .{ .image = .{ .data = "aGk=", .mime_type = "image/png" } } };
    const messages = [_]ai_types.Message{
        .{ .user = .{ .content = .{ .parts = &asked }, .timestamp = 0 } },
        .{ .assistant = .{ .content = &call, .api = model.api, .provider = model.provider, .model = model.id, .usage = .{}, .stop_reason = .tool_use, .timestamp = 0 } },
        .{ .tool_result = .{ .tool_call_id = "call-1", .tool_name = "Read", .content = &result, .is_error = false, .timestamp = 0 } },
    };
    const body = try buildRequestBody(model, .{ .messages = &messages }, .{}, allocator);
    defer allocator.free(body);
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, body, .{});
    defer parsed.deinit();
    try std.testing.expectEqual(@as(usize, 2), std.mem.count(u8, body, "data:image/png;base64,aGk="));
}
