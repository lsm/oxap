const std = @import("std");
const oxap_types = @import("oxap_types");
const harness_pins = @import("harness_pins");
const goquote = @import("goquote");
const gojson = @import("gojson");
const contract = @import("contract");

pub const capability_revision = harness_pins.deepseek_harness_capability_revision;
pub const endpoint_id = "deepseek.harness";
pub const execution_owner = "deepseek-harness";
const protocol_name = oxap_types.PROTOCOL;
const protocol_version = oxap_types.VERSION;
const profile = oxap_types.PROFILE;

pub const Error = error{ InvalidFrame, OutOfMemory, SessionUnusable, SessionClosed, RunActive, NoRunToOverlap, OverlapWasAccepted, UnrepresentableArguments, AlreadyInitialized };

pub const Counters = struct {
    ids: usize = 0,
    clock: i64 = 0,
    shared: ?*usize = null,
    tagged: ?*contract.TaggedIds = null,
    now_ms: ?*const fn () i64 = null,

    pub fn nextID(self: *Counters, arena: std.mem.Allocator, kind: []const u8) ![]const u8 {
        if (self.tagged) |ids| return ids.mint(arena, kind);
        if (self.shared) |counter| {
            counter.* += 1;
            return std.fmt.allocPrint(arena, "{s}-{d}", .{ kind, counter.* });
        }
        self.ids += 1;
        const scalar = 'a' + self.ids - 1;
        const point: u21 = if (scalar > 0x10FFFF) 0xFFFD else @intCast(scalar);
        return std.fmt.allocPrint(arena, "{s}-{u}", .{ kind, point });
    }

    pub fn nextTick(self: *Counters) i64 {
        if (self.now_ms) |clock| return clock();
        self.clock += 1;
        return self.clock;
    }
};

pub const Identity = struct {
    run_id: []const u8 = "",
    mint_request_id: bool = true,
};

pub const ToolState = struct {
    native_id: []const u8,
    id: []const u8,
    name: []const u8,
    args: ?std.json.Value,
    terminal: bool = false,
    started_event: []const u8 = "",
};

pub const Notification = struct {
    method: []const u8,
    params: std.json.Value,
    after_seq: i64 = 0,
};

pub const ChildState = struct {
    id: []const u8,
    terminal: bool = false,
    failed: bool = false,
};

pub const Reducer = struct {
    arena: std.mem.Allocator,
    counters: Counters = .{},
    session_id: []const u8 = "session",
    native_id: []const u8 = "",
    model: []const u8 = "deepseek-chat",
    endpoint: []const u8 = endpoint_id,
    revision: []const u8 = capability_revision,
    identity: Identity = .{},
    initialized: bool = false,
    run_id: []const u8 = "",
    message_id: []const u8 = "",
    sequence: u64 = 1,
    started: bool = false,
    terminal: bool = false,
    turn: i64 = 0,
    step: i64 = 0,
    turn_ended: bool = false,
    idle_after_end: bool = false,
    end_kind: []const u8 = "",
    refusal: []const u8 = "",
    final: ?std.json.Value = null,
    receipt: []const u8 = "",
    pending: std.ArrayList(std.json.Value) = .empty,
    tools: std.ArrayList(*ToolState) = .empty,
    children: std.ArrayList(*ChildState) = .empty,
    buffered: std.ArrayList(Notification) = .empty,
    last_seq: i64 = 0,
    seq_seen: bool = false,
    unusable: bool = false,
    closed: bool = false,
    reserved: bool = false,
    emitted: std.ArrayList(std.json.Value) = .empty,
    cursor: u64 = 0,

    pub fn init(arena: std.mem.Allocator) Reducer {
        return .{ .arena = arena };
    }

    pub fn envelopes(self: *Reducer) []std.json.Value {
        return self.emitted.items;
    }

    fn object(self: *Reducer) !*std.json.ObjectMap {
        const map = try self.arena.create(std.json.ObjectMap);
        map.* = .{};
        return map;
    }

    fn str(value: []const u8) std.json.Value {
        return .{ .string = value };
    }

    fn nativeId(self: *const Reducer) []const u8 {
        return if (self.native_id.len > 0) self.native_id else self.session_id;
    }

    fn emit(self: *Reducer, kind: []const u8, payload: std.json.Value, terminal: bool) !void {
        _ = try self.emitReplying(kind, payload, terminal, "");
    }

    fn emitReplying(self: *Reducer, kind: []const u8, payload: std.json.Value, terminal: bool, reply: []const u8) ![]const u8 {
        if (self.terminal) return "";
        const id = try self.counters.nextID(self.arena, "event");
        const now = self.counters.nextTick();
        const map = try self.object();
        try map.put(self.arena, "protocol", str(protocol_name));
        try map.put(self.arena, "version", str(protocol_version));
        try map.put(self.arena, "profile", str(profile));
        try map.put(self.arena, "type", str(kind));
        try map.put(self.arena, "id", str(id));
        try map.put(self.arena, "payload", payload);
        try map.put(self.arena, "sequence", .{ .integer = @intCast(self.sequence) });
        try map.put(self.arena, "timestamp_ms", .{ .integer = now });
        try map.put(self.arena, "session_id", str(self.session_id));
        try map.put(self.arena, "run_id", str(self.run_id));
        try map.put(self.arena, "capability_revision", str(self.revision));
        if (reply.len != 0) try map.put(self.arena, "in_reply_to", str(reply));
        if (std.mem.startsWith(u8, kind, "action.call.")) {
            if (payload.object.get("tool_call_id")) |carried| try map.put(self.arena, "tool_call_id", carried);
        }
        self.cursor = self.sequence;
        self.sequence += 1;
        try self.emitted.append(self.arena, .{ .object = map.* });
        if (terminal) self.terminal = true;
        return id;
    }
};

fn memberOf(value: std.json.Value, name: []const u8) ?std.json.Value {
    if (value != .object) return null;
    return value.object.get(name);
}

fn textOf(value: std.json.Value, name: []const u8) []const u8 {
    const found = memberOf(value, name) orelse return "";
    return switch (found) {
        .string => |s| s,
        else => "",
    };
}

fn numberOf(value: std.json.Value, name: []const u8) i64 {
    const found = memberOf(value, name) orelse return 0;
    return switch (found) {
        .integer => |n| n,
        else => 0,
    };
}

fn listed(names: []const []const u8, name: []const u8) bool {
    for (names) |candidate| {
        if (std.mem.eql(u8, candidate, name)) return true;
    }
    return false;
}

pub fn openSession(reducer: *Reducer) void {
    _ = reducer.counters.nextTick();
}

pub fn initialize(reducer: *Reducer, model: []const u8) !void {
    if (reducer.initialized) return Error.AlreadyInitialized;
    reducer.initialized = true;
    if (model.len != 0) reducer.model = model;
}

pub fn externalActivity(reducer: *Reducer, what: []const u8) !void {
    reducer.unusable = true;
    if (!reducer.reserved or reducer.terminal) return;
    try failRun(reducer, "deepseek_external_activity", what);
}

pub fn abortSubmission(reducer: *Reducer) void {
    if (reducer.terminal) return;
    reducer.terminal = true;
    reducer.reserved = false;
}

pub fn close(reducer: *Reducer) !void {
    if (reducer.closed) return;
    if (reducer.reserved and !reducer.terminal) return Error.RunActive;
    reducer.closed = true;
}

pub fn submit(reducer: *Reducer) !void {
    return submitAs(reducer, .{});
}

pub fn submitAs(reducer: *Reducer, identity: Identity) !void {
    if (reducer.closed) return Error.SessionClosed;
    if (reducer.unusable) return Error.SessionUnusable;
    if (reducer.reserved and !reducer.terminal) return Error.RunActive;
    reducer.reserved = true;
    if (identity.mint_request_id) _ = try reducer.counters.nextID(reducer.arena, "message");
    reducer.message_id = try reducer.counters.nextID(reducer.arena, "message");
    reducer.identity = identity;
    reducer.run_id = "";
    reducer.sequence = 1;
    reducer.started = false;
    reducer.terminal = false;
    reducer.turn = 0;
    reducer.step = 0;
    reducer.turn_ended = false;
    reducer.idle_after_end = false;
    reducer.end_kind = "";
    reducer.final = null;
    reducer.receipt = "";
    reducer.pending.clearRetainingCapacity();
    reducer.tools.clearRetainingCapacity();
    reducer.children.clearRetainingCapacity();
    reducer.buffered.clearRetainingCapacity();
}

pub fn rejectedSubmit(reducer: *Reducer) !void {
    if (!reducer.reserved or reducer.terminal) return Error.NoRunToOverlap;
    if (submit(reducer)) |_| return Error.OverlapWasAccepted else |err| {
        if (err != Error.RunActive) return err;
    }
    _ = try reducer.counters.nextID(reducer.arena, "message");
}

pub fn start(reducer: *Reducer) !void {
    if (reducer.started) return;
    const minted_run = try reducer.counters.nextID(reducer.arena, "run");
    reducer.run_id = if (reducer.identity.run_id.len > 0) reducer.identity.run_id else minted_run;
    reducer.started = true;
    const started_at = reducer.counters.nextTick();
    const payload = try reducer.object();
    try payload.put(reducer.arena, "session_id", Reducer.str(reducer.session_id));
    try payload.put(reducer.arena, "run_id", Reducer.str(reducer.run_id));
    try payload.put(reducer.arena, "status", Reducer.str("running"));
    try payload.put(reducer.arena, "model_id", Reducer.str(reducer.model));
    try payload.put(reducer.arena, "started_at_ms", .{ .integer = started_at });
    try reducer.emit("run.started", .{ .object = payload.* }, false);
}

fn failRun(reducer: *Reducer, code: []const u8, message: []const u8) !void {
    try failSettled(reducer, code, message, "");
}

fn settleOpenTools(reducer: *Reducer) !void {
    for (reducer.tools.items) |tool| {
        if (tool.terminal) continue;
        tool.terminal = true;
        var payload = try toolPayload(reducer, tool, false);
        const err = try reducer.object();
        try err.put(reducer.arena, "code", Reducer.str("incomplete_tool"));
        try err.put(reducer.arena, "message", Reducer.str("turn settled with an unfinished deepseek tool"));
        try payload.object.put(reducer.arena, "error", .{ .object = err.* });
        _ = try reducer.emitReplying("action.call.failed", payload, false, tool.started_event);
    }
}

fn failSettled(reducer: *Reducer, code: []const u8, message: []const u8, settled_by: []const u8) !void {
    if (!reducer.started) {
        reducer.terminal = true;
        return;
    }
    try settleOpenTools(reducer);
    const err = try reducer.object();
    try err.put(reducer.arena, "code", Reducer.str(code));
    try err.put(reducer.arena, "message", Reducer.str(message));
    const payload = try reducer.object();
    try payload.put(reducer.arena, "session_id", Reducer.str(reducer.session_id));
    try payload.put(reducer.arena, "run_id", Reducer.str(reducer.run_id));
    try payload.put(reducer.arena, "error", .{ .object = err.* });
    if (settled_by.len != 0) try payload.put(reducer.arena, "settled_by", Reducer.str(settled_by));
    try reducer.emit("run.failed", .{ .object = payload.* }, true);
}

const observed_only_events = [_][]const u8{
    "agent-preset/selected",
    "approval/asked",
    "approval/decided",
    "approval/policy",
    "command/done",
    "command/run",
    "compaction/end",
    "compaction/prune",
    "compaction/start",
    "compaction/summary",
    "deliverables/presented",
    "developer/message",
    "feedback/message-delete",
    "feedback/message-put",
    "feedback/record",
    "goal/change",
    "hook/invoked",
    "hook/result",
    "job/registered",
    "job/settled",
    "llm/retry",
    "llm/retry-started",
    "model/selection",
    "permission/preset",
    "plan/mode",
    "sandbox/mode",
    "schedule/change",
    "session-log-deepseek/delivery-accepted",
    "session/title",
    "session/title-llm-request",
    "subagent/catalog",
    "subagent/descriptor",
    "subagent/model-selection-policy",
    "system/message",
    "team/member",
    "team/message/delivered",
    "team/message/queued",
    "team/mode",
    "team/task",
    "tool-workflow/agent-end",
    "tool-workflow/agent-start",
    "tool-workflow/run-end",
    "tool-workflow/run-start",
    "tool/ptc-dispatch",
    "tool/ptc-dispatch-start",
    "web/deepseek-search-llm-request",
    "working-directory/change",
    "workspace/changes",
};

const ignored_events = [_][]const u8{
    "user/message",   "agent/inbox/spliced", "todo/write",
    "request/header", "request/context",     "session/end-seed",
};

fn sameStep(reducer: *Reducer, data: std.json.Value) !bool {
    if (reducer.turn_ended or numberOf(data, "turn") != reducer.turn or numberOf(data, "step") != reducer.step) {
        try failRun(reducer, "deepseek_invalid_grammar", "event outside open owned step");
        return false;
    }
    return true;
}

fn blankText(value: std.json.Value, name: []const u8) bool {
    const found = memberOf(value, name) orelse return true;
    return switch (found) {
        .null => true,
        .string => |s| s.len == 0,
        else => false,
    };
}

fn validUsage(carried: ?std.json.Value) bool {
    const usage = carried orelse return true;
    if (usage != .object) return true;
    for ([_][]const u8{ "inputTokens", "outputTokens", "totalTokens", "cacheReadTokens", "cacheWriteTokens", "reasoningTokens" }) |name| {
        const found = usage.object.get(name) orelse continue;
        if (found == .integer and found.integer < 0) return false;
    }
    return true;
}

pub fn applyEvent(reducer: *Reducer, event: std.json.Value) !void {
    if (reducer.terminal) return;
    const kind = textOf(event, "type");
    const data = memberOf(event, "data") orelse std.json.Value{ .null = {} };
    if (std.mem.eql(u8, kind, "turn/start")) {
        if (numberOf(data, "turn") != reducer.turn) {
            try failRun(reducer, "deepseek_invalid_grammar", "overlapping foreign turn");
        }
        return;
    }
    if (std.mem.eql(u8, kind, "step/start")) {
        const step = numberOf(data, "step");
        if (numberOf(data, "turn") != reducer.turn or step <= reducer.step) {
            try failRun(reducer, "deepseek_invalid_grammar", "invalid step start");
            return;
        }
        reducer.step = step;
        return;
    }
    if (std.mem.eql(u8, kind, "step/end")) {
        if (numberOf(data, "turn") != reducer.turn or numberOf(data, "step") != reducer.step) {
            try failRun(reducer, "deepseek_invalid_grammar", "invalid step end");
        }
        return;
    }
    if (std.mem.eql(u8, kind, "assistant/attempt")) {
        _ = try sameStep(reducer, data);
        return;
    }
    if (std.mem.eql(u8, kind, "assistant/message")) {
        if (!validUsage(memberOf(data, "usage"))) {
            try invalidEvent(reducer, "assistant/message");
            return;
        }
        if (!try sameStep(reducer, data)) return;
        if (memberOf(data, "stream")) |records| try emitStreamRecords(reducer, records);
        reducer.final = data;
        return;
    }
    if (std.mem.eql(u8, kind, "tool/call")) {
        if (blankText(data, "callId") or blankText(data, "name")) {
            try invalidEvent(reducer, "tool/call");
            return;
        }
        if (!try sameStep(reducer, data)) return;
        try startTool(reducer, data);
        return;
    }
    if (std.mem.eql(u8, kind, "tool/result")) {
        if (!try sameStep(reducer, data)) return;
        try endTool(reducer, data);
        return;
    }
    if (std.mem.eql(u8, kind, "turn/end")) {
        if (numberOf(data, "turn") != reducer.turn or reducer.turn_ended) {
            try failRun(reducer, "deepseek_invalid_grammar", "invalid turn end");
            return;
        }
        const reason = memberOf(data, "reason") orelse std.json.Value{ .null = {} };
        reducer.end_kind = textOf(reason, "kind");
        reducer.turn_ended = true;
        try trySettle(reducer);
        return;
    }
    if (listed(&ignored_events, kind)) return;
    if (listed(&observed_only_events, kind)) return;
    if (memberOf(event, "ignorable")) |flag| {
        if (flag == .bool and flag.bool) return;
    }
    const detail = try std.fmt.allocPrint(reducer.arena, "unknown required event {s}", .{goquote.quote(reducer.arena, kind)});
    try failRun(reducer, "deepseek_unknown_event", detail);
}

pub fn observeStatus(reducer: *Reducer, status: []const u8) !void {
    if (!reducer.started or !reducer.turn_ended) return;
    if (!std.mem.eql(u8, status, "idle")) return;
    reducer.idle_after_end = true;
    try trySettle(reducer);
}

fn emitDelta(reducer: *Reducer, kind: []const u8, body: []const u8) !void {
    const part = try reducer.object();
    try part.put(reducer.arena, "type", Reducer.str(kind));
    try part.put(reducer.arena, kind, Reducer.str(body));
    const payload = try reducer.object();
    try payload.put(reducer.arena, "session_id", Reducer.str(reducer.session_id));
    try payload.put(reducer.arena, "run_id", Reducer.str(reducer.run_id));
    try payload.put(reducer.arena, "message_id", Reducer.str(reducer.message_id));
    try payload.put(reducer.arena, "part", .{ .object = part.* });
    try reducer.emit("content.delta", .{ .object = payload.* }, false);
}

fn emitStreamRecords(reducer: *Reducer, records: std.json.Value) !void {
    if (records != .array) return;
    for (records.array.items) |record| {
        const kind = textOf(record, "type");
        if (std.mem.eql(u8, kind, "text-chunks") or std.mem.eql(u8, kind, "reasoning-chunks")) {
            const part: []const u8 = if (std.mem.eql(u8, kind, "text-chunks")) "text" else "reasoning";
            const texts = memberOf(record, "texts") orelse continue;
            if (texts != .array) continue;
            var batch: std.ArrayList(u8) = .empty;
            var has_text = false;
            for (texts.array.items) |text| {
                if (text != .string) continue;
                has_text = true;
                try batch.appendSlice(reducer.arena, text.string);
            }
            if (has_text) try emitDelta(reducer, part, batch.items);
            continue;
        }
        if (!std.mem.eql(u8, kind, "chunk")) continue;
        const chunk = memberOf(record, "chunk") orelse continue;
        const chunk_kind = textOf(chunk, "type");
        if (std.mem.eql(u8, chunk_kind, "text-delta")) {
            try emitDelta(reducer, "text", textOf(chunk, "text"));
        } else if (std.mem.eql(u8, chunk_kind, "reasoning-delta")) {
            try emitDelta(reducer, "reasoning", textOf(chunk, "text"));
        }
    }
}

fn decodedArguments(reducer: *Reducer, carried: ?std.json.Value) !?std.json.Value {
    const value = carried orelse return null;
    if (value != .string) return value;
    return std.json.parseFromSliceLeaky(std.json.Value, reducer.arena, value.string, .{}) catch Error.UnrepresentableArguments;
}

fn findTool(reducer: *Reducer, native_id: []const u8) ?*ToolState {
    for (reducer.tools.items) |tool| {
        if (std.mem.eql(u8, tool.native_id, native_id)) return tool;
    }
    return null;
}

fn toolPayload(reducer: *Reducer, tool: *ToolState, carry_arguments: bool) !std.json.Value {
    const payload = try reducer.object();
    try payload.put(reducer.arena, "session_id", Reducer.str(reducer.session_id));
    try payload.put(reducer.arena, "run_id", Reducer.str(reducer.run_id));
    try payload.put(reducer.arena, "tool_call_id", Reducer.str(tool.id));
    try payload.put(reducer.arena, "requested_by", Reducer.str(reducer.endpoint));
    try payload.put(reducer.arena, "execution_owner", Reducer.str(execution_owner));
    try payload.put(reducer.arena, "name", Reducer.str(tool.name));
    if (carry_arguments) {
        if (tool.args) |args| try payload.put(reducer.arena, "arguments_json", args);
    }
    return .{ .object = payload.* };
}

fn startTool(reducer: *Reducer, data: std.json.Value) !void {
    const call_id = textOf(data, "callId");
    if (findTool(reducer, call_id) != null) {
        try failRun(reducer, "deepseek_tool_lifecycle", "duplicate tool call");
        return;
    }
    const tool = try reducer.arena.create(ToolState);
    tool.* = .{
        .native_id = call_id,
        .id = try reducer.counters.nextID(reducer.arena, "tool-call"),
        .name = textOf(data, "name"),
        .args = decodedArguments(reducer, memberOf(data, "arguments")) catch |err| {
            if (err != Error.UnrepresentableArguments) return err;
            try invalidEvent(reducer, "tool/call");
            return;
        },
    };
    try reducer.tools.append(reducer.arena, tool);
    const requested = try reducer.emitReplying("action.call.requested", try toolPayload(reducer, tool, true), false, "");
    tool.started_event = try reducer.emitReplying("action.call.started", try toolPayload(reducer, tool, false), false, requested);
}

fn endTool(reducer: *Reducer, data: std.json.Value) !void {
    const message = memberOf(data, "message") orelse std.json.Value{ .null = {} };
    const source = memberOf(message, "source") orelse std.json.Value{ .null = {} };
    const tool = findTool(reducer, textOf(source, "callId")) orelse {
        try failRun(reducer, "deepseek_tool_lifecycle", "unmatched tool result");
        return;
    };
    if (tool.terminal) {
        try failRun(reducer, "deepseek_tool_lifecycle", "unmatched tool result");
        return;
    }
    tool.terminal = true;
    var payload = try toolPayload(reducer, tool, false);
    if (memberOf(data, "error")) |failure| {
        if (failure != .null) {
            const err = try reducer.object();
            try err.put(reducer.arena, "code", Reducer.str(textOf(failure, "code")));
            try err.put(reducer.arena, "message", Reducer.str(textOf(failure, "name")));
            try payload.object.put(reducer.arena, "error", .{ .object = err.* });
            _ = try reducer.emitReplying("action.call.failed", payload, false, tool.started_event);
            return;
        }
    }
    if (memberOf(message, "content")) |content| {
        try payload.object.put(reducer.arena, "result", content);
    }
    _ = try reducer.emitReplying("action.call.completed", payload, false, tool.started_event);
}

fn unknownTool(reducer: *Reducer, named: []const u8) Error {
    reducer.refusal = std.fmt.allocPrint(reducer.arena, "final message references unknown tool {s}", .{goquote.quote(reducer.arena, named)}) catch return Error.OutOfMemory;
    return Error.InvalidFrame;
}

fn blocksContent(reducer: *Reducer, blocks: std.json.Value) !std.json.Value {
    var parts = std.ArrayList(std.json.Value).empty;
    if (blocks == .array) {
        for (blocks.array.items) |block| {
            const kind = textOf(block, "type");
            if (std.mem.eql(u8, kind, "text") or std.mem.eql(u8, kind, "reasoning")) {
                const shape = try reducer.object();
                try shape.put(reducer.arena, "type", Reducer.str(kind));
                try shape.put(reducer.arena, kind, Reducer.str(textOf(block, "text")));
                try parts.append(reducer.arena, .{ .object = shape.* });
                continue;
            }
            if (std.mem.eql(u8, kind, "tool-call")) {
                const named = textOf(block, "id");
                const tool = findTool(reducer, named) orelse return unknownTool(reducer, named);
                if (!std.mem.eql(u8, tool.name, textOf(block, "name"))) return unknownTool(reducer, named);
                const parsed = try decodedArguments(reducer, memberOf(block, "arguments"));
                const carried = parsed orelse return Error.UnrepresentableArguments;
                const shape = try reducer.object();
                try shape.put(reducer.arena, "type", Reducer.str("tool_call"));
                try shape.put(reducer.arena, "tool_call_id", Reducer.str(tool.id));
                try shape.put(reducer.arena, "name", Reducer.str(tool.name));
                try shape.put(reducer.arena, "arguments_json", carried);
                try parts.append(reducer.arena, .{ .object = shape.* });
                continue;
            }
            if (std.mem.eql(u8, kind, "tool-result") or std.mem.eql(u8, kind, "image")) {
                reducer.refusal = try std.fmt.allocPrint(reducer.arena, "assistant message contains invalid {s} block", .{kind});
                return Error.InvalidFrame;
            }
            reducer.refusal = try std.fmt.allocPrint(reducer.arena, "unknown assistant content block {s}", .{goquote.quote(reducer.arena, kind)});
            return Error.InvalidFrame;
        }
    }
    if (parts.items.len == 0) return Reducer.str("");
    if (parts.items.len == 1 and std.mem.eql(u8, textOf(parts.items[0], "type"), "text")) {
        return Reducer.str(textOf(parts.items[0], "text"));
    }
    return .{ .array = std.json.Array.fromOwnedSlice(reducer.arena, try parts.toOwnedSlice(reducer.arena)) };
}

fn totalTokens(reducer: *Reducer, input: i64, output: i64) !std.json.Value {
    const wrapped = input +% output;
    if (wrapped >= 0) return .{ .integer = wrapped };
    const unsigned: u64 = @bitCast(wrapped);
    return .{ .number_string = try std.fmt.allocPrint(reducer.arena, "{d}", .{unsigned}) };
}

fn trySettle(reducer: *Reducer) !void {
    if (!reducer.turn_ended or !reducer.idle_after_end or reducer.terminal) return;
    var failed_child = false;
    for (reducer.children.items) |child| {
        if (!child.terminal) return;
        failed_child = failed_child or child.failed;
    }
    try settleOpenTools(reducer);
    if (failed_child) {
        try failRun(reducer, "deepseek_child_failed", "subagent failed");
        return;
    }
    if (!std.mem.eql(u8, reducer.end_kind, "completed")) {
        const code = try std.fmt.allocPrint(reducer.arena, "deepseek_{s}", .{reducer.end_kind});
        const message = try std.fmt.allocPrint(reducer.arena, "native turn ended: {s}", .{reducer.end_kind});
        try failRun(reducer, code, message);
        return;
    }
    const final = reducer.final orelse {
        try failRun(reducer, "deepseek_missing_final_message", "completed turn omitted assistant message");
        return;
    };
    const message = memberOf(final, "message") orelse std.json.Value{ .null = {} };
    const content = blocksContent(reducer, memberOf(message, "content") orelse std.json.Value{ .null = {} }) catch |err| {
        if (err == Error.UnrepresentableArguments) {
            try invalidEvent(reducer, "assistant/message");
            return;
        }
        try failRun(reducer, "deepseek_invalid_final_message", reducer.refusal);
        return;
    };
    const response = try reducer.object();
    try response.put(reducer.arena, "id", Reducer.str(reducer.message_id));
    try response.put(reducer.arena, "role", Reducer.str("assistant"));
    try response.put(reducer.arena, "content", content);
    const payload = try reducer.object();
    try payload.put(reducer.arena, "session_id", Reducer.str(reducer.session_id));
    try payload.put(reducer.arena, "run_id", Reducer.str(reducer.run_id));
    try payload.put(reducer.arena, "final_response", .{ .object = response.* });
    try payload.put(reducer.arena, "stop_reason", Reducer.str("completed"));
    if (memberOf(final, "usage")) |carried| {
        if (carried != .null) {
            const input = numberOf(carried, "inputTokens");
            const output = numberOf(carried, "outputTokens");
            const usage = try reducer.object();
            try usage.put(reducer.arena, "input_tokens", .{ .integer = input });
            try usage.put(reducer.arena, "output_tokens", .{ .integer = output });
            try usage.put(reducer.arena, "total_tokens", try totalTokens(reducer, input, output));
            try payload.put(reducer.arena, "usage", .{ .object = usage.* });
        }
    }
    try reducer.emit("run.completed", .{ .object = payload.* }, true);
}

fn invalidEvent(reducer: *Reducer, kind: []const u8) !void {
    const message = try std.fmt.allocPrint(reducer.arena, "deepseek native: invalid pinned message: invalid {s}", .{kind});
    try transportFailed(reducer, message);
}

pub fn invalidObservation(reducer: *Reducer, event_type: []const u8) !void {
    const message = try std.fmt.allocPrint(reducer.arena, "deepseek native: invalid pinned message: unknown required event {s}", .{goquote.quote(reducer.arena, event_type)});
    try transportFailed(reducer, message);
}

pub fn transportFailed(reducer: *Reducer, message: []const u8) !void {
    reducer.unusable = true;
    if (reducer.terminal or !reducer.started) {
        reducer.terminal = true;
        return;
    }
    try failSettled(reducer, "deepseek_process_exit", message, "inferred");
}

fn directUser(source: std.json.Value) bool {
    if (source != .object or source.object.count() != 1) return false;
    const kind = source.object.get("kind") orelse return false;
    return kind == .string and std.mem.eql(u8, kind.string, "user");
}

pub fn receipt(reducer: *Reducer, message_id: []const u8) !void {
    if (message_id.len == 0) {
        reducer.unusable = true;
        abortSubmission(reducer);
        return;
    }
    reducer.receipt = message_id;
    try evaluateAdmission(reducer);
}

pub fn observe(reducer: *Reducer, event: std.json.Value) !void {
    if (reducer.started) {
        try applyEvent(reducer, event);
        return;
    }
    try reducer.pending.append(reducer.arena, event);
    try evaluateAdmission(reducer);
}

fn findChild(reducer: *Reducer, id: []const u8) ?*ChildState {
    for (reducer.children.items) |child| {
        if (std.mem.eql(u8, child.id, id)) return child;
    }
    return null;
}

fn openChild(reducer: *Reducer, id: []const u8) !void {
    const child = try reducer.arena.create(ChildState);
    child.* = .{ .id = id };
    try reducer.children.append(reducer.arena, child);
}

fn invalidNotification(reducer: *Reducer, what: []const u8) !void {
    const message = try std.fmt.allocPrint(reducer.arena, "deepseek native: invalid pinned message: {s}", .{what});
    try transportFailed(reducer, message);
}

fn oneOf(allowed: []const []const u8, value: []const u8) bool {
    for (allowed) |candidate| {
        if (std.mem.eql(u8, candidate, value)) return true;
    }
    return false;
}

fn carriesText(value: std.json.Value, member: []const u8) bool {
    return textOf(value, member).len != 0;
}

const ParamKind = enum { text, event, blocks };

const ParamMember = struct { name: []const u8, kind: ParamKind = .text };

const ParamShape = struct { go_struct: []const u8, members: []const ParamMember };

fn paramShape(method: []const u8) ?ParamShape {
    if (std.mem.eql(u8, method, "session.event")) return .{ .go_struct = "SessionEventNotification", .members = &.{ .{ .name = "sessionId" }, .{ .name = "event", .kind = .event } } };
    if (std.mem.eql(u8, method, "session.status")) return .{ .go_struct = "SessionStatusNotification", .members = &.{ .{ .name = "sessionId" }, .{ .name = "status" } } };
    if (std.mem.eql(u8, method, "subagent.started")) return .{ .go_struct = "SubagentStartedNotification", .members = &.{ .{ .name = "parentSessionId" }, .{ .name = "childSessionId" } } };
    if (std.mem.eql(u8, method, "subagent.finished")) return .{ .go_struct = "SubagentFinishedNotification", .members = &.{
        .{ .name = "provider" },                              .{ .name = "agentId" }, .{ .name = "parentSessionId" },
        .{ .name = "childSessionId" },                        .{ .name = "status" },  .{ .name = "stopReason" },
        .{ .name = "lastAssistantMessage", .kind = .blocks },
    } };
    return null;
}

fn paramMember(shape: ParamShape, name: []const u8) ?ParamMember {
    for (shape.members) |member| {
        if (gojson.foldEql(member.name, name)) return member;
    }
    return null;
}

fn goKind(value: std.json.Value) []const u8 {
    return switch (value) {
        .null => "null",
        .bool => "bool",
        .integer, .float, .number_string => "number",
        .string => "string",
        .array => "array",
        .object => "object",
    };
}

fn goType(kind: ParamKind) []const u8 {
    return switch (kind) {
        .text => "string",
        .event => "native.Event",
        .blocks => "[]native.ContentBlock",
    };
}

fn decodes(kind: ParamKind, value: std.json.Value) bool {
    if (value == .null) return true;
    return switch (kind) {
        .text => value == .string,
        .event => value == .object,
        .blocks => value == .array,
    };
}

const Refusal = union(enum) {
    said: []const u8,
    member: []const u8,
    mistyped: struct { go_struct: []const u8, name: []const u8, value: []const u8, go_type: []const u8 },
    element: struct { go_struct: []const u8, path: []const u8, value: []const u8 },
    whole: struct { go_struct: []const u8, value: []const u8 },
    envelope,
};

fn paramsRefusal(arena: std.mem.Allocator, shape: ParamShape, maybe_params: ?std.json.Value) !?Refusal {
    const params = maybe_params orelse return .{ .said = "EOF" };
    if (params == .array) return .{ .whole = .{ .go_struct = shape.go_struct, .value = goKind(params) } };
    if (params != .object) return .envelope;
    var names = params.object.iterator();
    while (names.next()) |entry| {
        const member = paramMember(shape, entry.key_ptr.*) orelse return .{ .member = entry.key_ptr.* };
        if (!decodes(member.kind, entry.value_ptr.*)) {
            return .{ .mistyped = .{ .go_struct = shape.go_struct, .name = entry.key_ptr.*, .value = goKind(entry.value_ptr.*), .go_type = goType(member.kind) } };
        }
        if (member.kind == .blocks and entry.value_ptr.* == .array) {
            if (try blocksRefusal(arena, shape.go_struct, entry.key_ptr.*, entry.value_ptr.array.items)) |refusal| return refusal;
        }
    }
    return null;
}

const BlockMember = enum { kind, text, id, name, arguments, tool_call_id, attachment, content, is_error, offloaded };

const block_members = [_]struct { name: []const u8, member: BlockMember }{
    .{ .name = "type", .member = .kind },
    .{ .name = "text", .member = .text },
    .{ .name = "attachment", .member = .attachment },
    .{ .name = "id", .member = .id },
    .{ .name = "name", .member = .name },
    .{ .name = "arguments", .member = .arguments },
    .{ .name = "toolCallId", .member = .tool_call_id },
    .{ .name = "content", .member = .content },
    .{ .name = "isError", .member = .is_error },
    .{ .name = "offloaded", .member = .offloaded },
};

fn blockMember(name: []const u8) ?BlockMember {
    for (block_members) |candidate| {
        if (gojson.foldEql(candidate.name, name)) return candidate.member;
    }
    return null;
}

fn blocksRefusal(arena: std.mem.Allocator, go_struct: []const u8, path: []const u8, elements: []const std.json.Value) !?Refusal {
    for (elements, 0..) |element, index| {
        if (element == .null) continue;
        const at = try std.fmt.allocPrint(arena, "{s}.{d}", .{ path, index });
        if (element != .object) return .{ .element = .{ .go_struct = go_struct, .path = at, .value = goKind(element) } };
        var entries = element.object.iterator();
        while (entries.next()) |entry| {
            const key = entry.key_ptr.*;
            const value = entry.value_ptr.*;
            const member = blockMember(key) orelse return .{ .member = key };
            if (value == .null) continue;
            const go_type: ?[]const u8 = switch (member) {
                .attachment, .offloaded => null,
                .is_error => if (value == .bool) null else "bool",
                .content => if (value == .array) null else "[]native.ContentBlock",
                else => if (value == .string) null else "string",
            };
            const field = try std.fmt.allocPrint(arena, "{s}.{s}", .{ at, key });
            if (go_type) |wanted| return .{ .mistyped = .{ .go_struct = go_struct, .name = field, .value = goKind(value), .go_type = wanted } };
            if (member == .content) {
                if (try blocksRefusal(arena, go_struct, field, value.array.items)) |refusal| return refusal;
            }
        }
    }
    return null;
}

const Block = struct {
    kind: []const u8 = "",
    text: []const u8 = "",
    id: []const u8 = "",
    name: []const u8 = "",
    arguments: []const u8 = "",
    tool_call_id: []const u8 = "",
    attachment: bool = false,
    offloaded: ?std.json.Value = null,
    is_error: ?bool = null,
    content: ?usize = null,
    backing: std.ArrayList(Block) = .empty,
};

fn decodeBlock(arena: std.mem.Allocator, block: *Block, value: std.json.Value) error{OutOfMemory}!void {
    if (value != .object) return;
    var entries = value.object.iterator();
    while (entries.next()) |entry| {
        const field = entry.value_ptr.*;
        const member = blockMember(entry.key_ptr.*) orelse continue;
        switch (member) {
            .attachment => block.attachment = true,
            .offloaded => block.offloaded = field,
            .is_error => block.is_error = if (field == .bool) field.bool else null,
            .content => try decodeBlocks(arena, block, field),
            else => if (field == .string) {
                const slot = switch (member) {
                    .kind => &block.kind,
                    .text => &block.text,
                    .id => &block.id,
                    .name => &block.name,
                    .arguments => &block.arguments,
                    else => &block.tool_call_id,
                };
                slot.* = field.string;
            },
        }
    }
}

fn decodeBlocks(arena: std.mem.Allocator, block: *Block, value: std.json.Value) error{OutOfMemory}!void {
    if (value != .array or value.array.items.len == 0) {
        block.backing = .empty;
        block.content = if (value == .array) 0 else null;
        return;
    }
    for (value.array.items, 0..) |element, index| {
        if (index >= block.backing.items.len) try block.backing.append(arena, .{});
        try decodeBlock(arena, &block.backing.items[index], element);
    }
    block.content = value.array.items.len;
}

fn offloadedRidesImage(offloaded: ?std.json.Value) bool {
    const value = offloaded orelse return true;
    return value == .bool and value.bool;
}

fn validBlock(arena: std.mem.Allocator, block: Block) error{OutOfMemory}!bool {
    const bare = block.content == null and block.is_error == null;
    const unnamed = block.id.len == 0 and block.name.len == 0 and block.arguments.len == 0;
    if (oneOf(&.{ "text", "reasoning" }, block.kind)) {
        return bare and unnamed and !block.attachment and block.tool_call_id.len == 0 and block.offloaded == null;
    }
    if (std.mem.eql(u8, block.kind, "image")) {
        return bare and unnamed and block.text.len == 0 and block.tool_call_id.len == 0 and offloadedRidesImage(block.offloaded);
    }
    if (std.mem.eql(u8, block.kind, "tool-call")) {
        return bare and block.text.len == 0 and !block.attachment and block.tool_call_id.len == 0 and block.offloaded == null and
            block.id.len != 0 and block.name.len != 0 and try singleUniqueValue(arena, block.arguments);
    }
    return false;
}

fn validAttachment(value: std.json.Value) bool {
    if (value != .object) return false;
    var attachment_id: []const u8 = "";
    var media_type: []const u8 = "";
    var entries = value.object.iterator();
    while (entries.next()) |entry| {
        const field = entry.value_ptr.*;
        const slot = if (gojson.foldEql(entry.key_ptr.*, "attachmentId")) &attachment_id else if (gojson.foldEql(entry.key_ptr.*, "mediaType")) &media_type else return false;
        if (field == .null) continue;
        if (field != .string) return false;
        slot.* = field.string;
    }
    return attachment_id.len != 0 and media_type.len != 0;
}

fn validBlocksRaw(arena: std.mem.Allocator, value: std.json.Value) error{OutOfMemory}!bool {
    if (value != .array) return false;
    for (value.array.items) |element| {
        if (!try validBlockRaw(arena, element)) return false;
    }
    return true;
}

fn validBlockRaw(arena: std.mem.Allocator, value: std.json.Value) error{OutOfMemory}!bool {
    if (value != .object) return false;
    const object = value.object;
    const kind = switch (object.get("type") orelse return false) {
        .null => "",
        .string => |text| text,
        else => return false,
    };
    var block: Block = .{};
    try decodeBlock(arena, &block, value);
    if (!try validBlock(arena, block)) return false;
    if (oneOf(&.{ "text", "reasoning" }, kind)) return object.contains("text");
    if (std.mem.eql(u8, kind, "image")) return validAttachment(object.get("attachment") orelse return false);
    if (std.mem.eql(u8, kind, "tool-call")) return object.contains("id") and object.contains("name") and object.contains("arguments");
    return false;
}

fn singleUniqueValue(arena: std.mem.Allocator, text: []const u8) error{OutOfMemory}!bool {
    const data = if (gojson.carriesSurrogateEscape(text)) gojson.replaceLoneSurrogates(arena, text) else text;
    var scanner = std.json.Scanner.initCompleteInput(arena, data);
    defer scanner.deinit();
    var stack: std.ArrayList(struct { is_object: bool, seen: std.StringHashMapUnmanaged(void) = .empty, expect_key: bool = false }) = .empty;
    while (true) {
        const token = scanner.nextAlloc(arena, .alloc_always) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return false,
        };
        var closed = false;
        switch (token) {
            .end_of_document => return true,
            .object_begin, .array_begin => {
                if (stack.items.len >= gojson.nesting_limit) return false;
                try stack.append(arena, .{ .is_object = token == .object_begin, .expect_key = token == .object_begin });
            },
            .object_end, .array_end => {
                _ = stack.pop();
                closed = true;
            },
            .allocated_string => |key| {
                if (stack.items.len != 0 and stack.items[stack.items.len - 1].expect_key) {
                    const top = &stack.items[stack.items.len - 1];
                    if (top.seen.contains(key)) return false;
                    try top.seen.put(arena, key, {});
                    top.expect_key = false;
                } else closed = true;
            },
            else => closed = true,
        }
        if (!closed or stack.items.len == 0) continue;
        const top = &stack.items[stack.items.len - 1];
        if (top.is_object) top.expect_key = true;
    }
}

fn canonicalParams(reducer: *Reducer, shape: ParamShape, params: std.json.Value) !std.json.Value {
    const canonical = try reducer.object();
    for (shape.members) |member| {
        var found: ?std.json.Value = null;
        var entries = params.object.iterator();
        while (entries.next()) |entry| {
            if (!gojson.foldEql(entry.key_ptr.*, member.name)) continue;
            if (entry.value_ptr.* == .null and found != null) continue;
            found = entry.value_ptr.*;
        }
        if (found) |value| try canonical.put(reducer.arena, member.name, value);
    }
    return .{ .object = canonical.* };
}

fn ruleRefusal(method: []const u8, params: std.json.Value) ?[]const u8 {
    if (std.mem.eql(u8, method, "session.event")) {
        if (!carriesText(params, "sessionId")) return "session.event sessionId is required";
        const event = memberOf(params, "event") orelse return "invalid event envelope";
        if (event == .null) return "invalid event envelope";
        return null;
    }
    if (std.mem.eql(u8, method, "session.status")) {
        if (!carriesText(params, "sessionId") or !oneOf(&.{ "idle", "running" }, textOf(params, "status"))) return "invalid session.status";
        return null;
    }
    if (std.mem.eql(u8, method, "subagent.started")) {
        if (!carriesText(params, "parentSessionId") or !carriesText(params, "childSessionId")) return "invalid subagent.started";
        return null;
    }
    if (!carriesText(params, "provider") or !carriesText(params, "agentId") or !carriesText(params, "parentSessionId") or !carriesText(params, "childSessionId")) {
        return "invalid subagent.finished identity";
    }
    if (!oneOf(&.{ "ok", "error" }, textOf(params, "status"))) return "invalid subagent status";
    if (!oneOf(&.{ "completed", "aborted", "error", "max-tokens", "refusal" }, textOf(params, "stopReason"))) return "invalid subagent stopReason";
    return null;
}

pub fn observeNotification(reducer: *Reducer, method: []const u8, maybe_params: ?std.json.Value) !void {
    if (reducer.closed) return Error.SessionClosed;
    const shape = paramShape(method) orelse {
        const quoted = try std.fmt.allocPrint(reducer.arena, "unknown notification {s}", .{goquote.quote(reducer.arena, method)});
        try invalidNotification(reducer, quoted);
        return;
    };
    if (try paramsRefusal(reducer.arena, shape, maybe_params)) |refusal| {
        switch (refusal) {
            .said => |what| try invalidNotification(reducer, what),
            .member => |name| {
                const said = try std.fmt.allocPrint(reducer.arena, "json: unknown field {s}", .{goquote.quote(reducer.arena, name)});
                try invalidNotification(reducer, said);
            },
            .mistyped => |found| {
                const said = try std.fmt.allocPrint(reducer.arena, "json: cannot unmarshal {s} into Go struct field {s}.{s} of type {s}", .{ found.value, found.go_struct, found.name, found.go_type });
                try invalidNotification(reducer, said);
            },
            .element => |found| {
                const said = try std.fmt.allocPrint(reducer.arena, "json: cannot unmarshal {s} into {s}.{s} of type native.ContentBlock", .{ found.value, found.go_struct, found.path });
                try invalidNotification(reducer, said);
            },
            .whole => |found| {
                const said = try std.fmt.allocPrint(reducer.arena, "json: cannot unmarshal {s} into Go value of type native.{s}", .{ found.value, found.go_struct });
                try invalidNotification(reducer, said);
            },
            .envelope => try transportFailed(reducer, "deepseek rpc: invalid JSON-RPC message: params must be an object or array"),
        }
        return;
    }
    const params = try canonicalParams(reducer, shape, maybe_params.?);
    if (ruleRefusal(method, params)) |what| {
        try invalidNotification(reducer, what);
        return;
    }
    if (std.mem.eql(u8, method, "subagent.finished")) {
        if (maybe_params.?.object.get("lastAssistantMessage")) |blocks| {
            if (!try validBlocksRaw(reducer.arena, blocks)) {
                try invalidNotification(reducer, "invalid subagent.finished lastAssistantMessage");
                return;
            }
        }
    }
    if (!reducer.reserved or reducer.terminal) {
        const own_status = std.mem.eql(u8, method, "session.status") and
            std.mem.eql(u8, textOf(params, "sessionId"), reducer.nativeId());
        if (!own_status) try externalActivity(reducer, "notification without reserved run");
        return;
    }
    if (std.mem.eql(u8, method, "session.event")) {
        if (!std.mem.eql(u8, textOf(params, "sessionId"), reducer.nativeId())) {
            try failRun(reducer, "deepseek_session_mismatch", "session.event for foreign session");
            return;
        }
        const event = memberOf(params, "event") orelse std.json.Value{ .null = {} };
        const seq = numberOf(event, "seq");
        if (reducer.seq_seen and seq <= reducer.last_seq) {
            try failRun(reducer, "deepseek_invalid_sequence", "non-monotonic native event sequence");
            return;
        }
        reducer.seq_seen = true;
        reducer.last_seq = seq;
        try observe(reducer, event);
        return;
    }

    if (!reducer.started) try reducer.buffered.append(reducer.arena, .{ .method = method, .params = params, .after_seq = reducer.last_seq });

    if (std.mem.eql(u8, method, "session.status")) {
        if (!std.mem.eql(u8, textOf(params, "sessionId"), reducer.nativeId())) {
            try failRun(reducer, "deepseek_session_mismatch", "session.status for foreign session");
            return;
        }
        try observeStatus(reducer, textOf(params, "status"));
        return;
    }
    if (std.mem.eql(u8, method, "subagent.started")) {
        const child_id = textOf(params, "childSessionId");
        if (!std.mem.eql(u8, textOf(params, "parentSessionId"), reducer.nativeId()) or std.mem.eql(u8, child_id, reducer.nativeId())) {
            try failRun(reducer, "deepseek_external_activity", "foreign or recursive subagent");
            return;
        }
        if (!reducer.started) return;
        if (findChild(reducer, child_id) != null) {
            try failRun(reducer, "deepseek_child_lifecycle", "duplicate child start");
            return;
        }
        try openChild(reducer, child_id);
        return;
    }
    if (std.mem.eql(u8, method, "subagent.finished")) {
        if (!std.mem.eql(u8, textOf(params, "parentSessionId"), reducer.nativeId())) {
            try failRun(reducer, "deepseek_external_activity", "foreign child finish");
            return;
        }
        if (!reducer.started) return;
        const child = findChild(reducer, textOf(params, "childSessionId"));
        if (child == null or child.?.terminal) {
            try failRun(reducer, "deepseek_child_lifecycle", "unmatched child finish");
            return;
        }
        child.?.terminal = true;
        child.?.failed = !std.mem.eql(u8, textOf(params, "status"), "ok") or std.mem.eql(u8, textOf(params, "stopReason"), "max-tokens");
        try trySettle(reducer);
        return;
    }
    try failRun(reducer, "deepseek_unknown_notification", "unknown notification");
}

fn drainBuffered(reducer: *Reducer, turn_end_seq: i64) !void {
    const replayed = try reducer.arena.dupe(Notification, reducer.buffered.items);
    reducer.buffered.clearRetainingCapacity();
    for (replayed) |notification| {
        if (reducer.terminal) break;
        const params = notification.params;
        const parent_matches = std.mem.eql(u8, textOf(params, "parentSessionId"), reducer.nativeId());
        if (std.mem.eql(u8, notification.method, "session.status")) {
            if (!std.mem.eql(u8, textOf(params, "sessionId"), reducer.nativeId())) {
                try failRun(reducer, "deepseek_session_mismatch", "session.status for foreign session");
            } else if (reducer.turn_ended and notification.after_seq >= turn_end_seq) {
                reducer.idle_after_end = std.mem.eql(u8, textOf(params, "status"), "idle");
            }
            continue;
        }
        const child_id = textOf(params, "childSessionId");
        if (std.mem.eql(u8, notification.method, "subagent.started")) {
            if (!parent_matches or std.mem.eql(u8, child_id, reducer.nativeId()) or findChild(reducer, child_id) != null) {
                try failRun(reducer, "deepseek_child_lifecycle", "invalid buffered child start");
            } else {
                try openChild(reducer, child_id);
            }
            continue;
        }
        if (std.mem.eql(u8, notification.method, "subagent.finished")) {
            const child = findChild(reducer, child_id);
            if (!parent_matches or child == null or child.?.terminal) {
                try failRun(reducer, "deepseek_child_lifecycle", "invalid buffered child finish");
            } else {
                child.?.terminal = true;
                child.?.failed = !std.mem.eql(u8, textOf(params, "status"), "ok") or std.mem.eql(u8, textOf(params, "stopReason"), "max-tokens");
            }
            continue;
        }
    }
    try trySettle(reducer);
}

fn evaluateAdmission(reducer: *Reducer) !void {
    if (reducer.started or reducer.terminal or reducer.receipt.len == 0) return;
    var matches: usize = 0;
    var turn: i64 = 0;
    var step: i64 = 0;
    var entered = false;
    var closed = false;
    var turn_start: ?std.json.Value = null;
    var candidate = std.ArrayList(std.json.Value).empty;
    defer candidate.deinit(reducer.arena);
    var admitted = std.ArrayList(std.json.Value).empty;
    defer admitted.deinit(reducer.arena);

    for (reducer.pending.items) |event| {
        const kind = textOf(event, "type");
        const data = memberOf(event, "data") orelse std.json.Value{ .null = {} };
        if (std.mem.eql(u8, kind, "agent/inbox/spliced")) {
            const inserted = memberOf(data, "inserted") orelse continue;
            if (inserted != .array) continue;
            for (inserted.array.items) |message| {
                if (std.mem.eql(u8, textOf(message, "id"), reducer.receipt) and
                    directUser(memberOf(message, "source") orelse std.json.Value{ .null = {} }))
                {
                    matches += 1;
                }
            }
            continue;
        }
        if (std.mem.eql(u8, kind, "turn/start")) {
            turn = numberOf(data, "turn");
            step = 0;
            closed = false;
            entered = false;
            turn_start = event;
            candidate.clearRetainingCapacity();
            try candidate.append(reducer.arena, event);
            continue;
        }
        if (std.mem.eql(u8, kind, "step/start")) {
            if (turn != numberOf(data, "turn")) continue;
            if (entered) {
                try candidate.append(reducer.arena, event);
                continue;
            }
            step = numberOf(data, "step");
            candidate.clearRetainingCapacity();
            if (turn_start) |opened| try candidate.append(reducer.arena, opened);
            try candidate.append(reducer.arena, event);
            continue;
        }
        if (std.mem.eql(u8, kind, "user/message")) {
            if (turn == 0 or step == 0) continue;
            try candidate.append(reducer.arena, event);
            if (!entered and std.mem.eql(u8, textOf(data, "id"), reducer.receipt) and
                directUser(memberOf(data, "source") orelse std.json.Value{ .null = {} }))
            {
                entered = true;
                reducer.turn = turn;
                reducer.step = step;
                admitted.clearRetainingCapacity();
                try admitted.appendSlice(reducer.arena, candidate.items);
            }
            continue;
        }
        if (std.mem.eql(u8, kind, "turn/end")) {
            if (numberOf(data, "turn") == turn) {
                try candidate.append(reducer.arena, event);
                closed = true;
                if (!entered) {
                    turn = 0;
                    step = 0;
                    candidate.clearRetainingCapacity();
                }
            }
            continue;
        }
        if (turn != 0) try candidate.append(reducer.arena, event);
    }

    if (matches != 1 or reducer.turn == 0) {
        if (closed or matches > 1) reducer.terminal = true;
        return;
    }
    if (closed) {
        admitted.clearRetainingCapacity();
        try admitted.appendSlice(reducer.arena, candidate.items);
    } else if (turn == reducer.turn and candidate.items.len > admitted.items.len) {
        admitted.clearRetainingCapacity();
        try admitted.appendSlice(reducer.arena, candidate.items);
    }

    const replayed = try reducer.arena.dupe(std.json.Value, admitted.items);
    reducer.pending.clearRetainingCapacity();
    try start(reducer);
    var turn_end_seq: i64 = 0;
    const admitted_step = reducer.step;
    for (replayed) |event| {
        if (reducer.terminal) break;
        const kind = textOf(event, "type");
        if (std.mem.eql(u8, kind, "turn/end")) turn_end_seq = numberOf(event, "seq");
        if (std.mem.eql(u8, kind, "turn/start") or std.mem.eql(u8, kind, "user/message")) continue;
        if (std.mem.eql(u8, kind, "step/start") and numberOf(memberOf(event, "data") orelse std.json.Value{ .null = {} }, "step") <= admitted_step) continue;
        try applyEvent(reducer, event);
    }
    try drainBuffered(reducer, turn_end_seq);
}

fn parse(arena: std.mem.Allocator, text: []const u8) !std.json.Value {
    return std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{});
}

fn admittedRun(arena: std.mem.Allocator) !Reducer {
    var reducer = Reducer.init(arena);
    openSession(&reducer);
    try submit(&reducer);
    try observe(&reducer, try parse(arena, "{\"type\":\"agent/inbox/spliced\",\"data\":{\"inserted\":[{\"id\":\"m-1\",\"source\":{\"kind\":\"user\"}}]}}"));
    try receipt(&reducer, "m-1");
    try observe(&reducer, try parse(arena, "{\"type\":\"turn/start\",\"data\":{\"turn\":1}}"));
    try observe(&reducer, try parse(arena, "{\"type\":\"step/start\",\"data\":{\"turn\":1,\"step\":1}}"));
    try observe(&reducer, try parse(arena, "{\"type\":\"user/message\",\"data\":{\"id\":\"m-1\",\"source\":{\"kind\":\"user\"}}}"));
    return reducer;
}

fn lastFailure(reducer: *Reducer) ?[]const u8 {
    if (reducer.emitted.items.len == 0) return null;
    const last = reducer.emitted.items[reducer.emitted.items.len - 1];
    if (!std.mem.eql(u8, textOf(last, "type"), "run.failed")) return null;
    const payload = memberOf(last, "payload") orelse return null;
    const err = memberOf(payload, "error") orelse return null;
    return textOf(err, "code");
}

fn failureMessage(reducer: *Reducer) ?[]const u8 {
    if (reducer.emitted.items.len == 0) return null;
    const last = reducer.emitted.items[reducer.emitted.items.len - 1];
    if (!std.mem.eql(u8, textOf(last, "type"), "run.failed")) return null;
    const payload = memberOf(last, "payload") orelse return null;
    const err = memberOf(payload, "error") orelse return null;
    return textOf(err, "message");
}

fn expectUnknownEvent(event_type: []const u8, want: []const u8) !void {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    const line = try std.fmt.allocPrint(arena.allocator(), "{{\"type\":{s},\"data\":{{}}}}", .{goquote.quote(arena.allocator(), event_type)});
    try applyEvent(&reducer, try parse(arena.allocator(), line));
    try std.testing.expectEqualStrings("deepseek_unknown_event", lastFailure(&reducer) orelse return error.NoRefusal);
    try std.testing.expectEqualStrings(want, failureMessage(&reducer) orelse return error.NoRefusal);
}

test "an unknown event type reaches the failure message Go-quoted" {
    try expectUnknownEvent("future/required-control", "unknown required event \"future/required-control\"");
    try expectUnknownEvent("future/say \"hi\"", "unknown required event \"future/say \\\"hi\\\"\"");
    try expectUnknownEvent("a\u{200b}b", "unknown required event \"a\\u200bb\"");
    try expectUnknownEvent("tab\there", "unknown required event \"tab\\there\"");
}

test "an invalid observation reports the refused type the way the native layer does" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    try invalidObservation(&reducer, "assistant/say \"hi\"");
    try std.testing.expectEqualStrings(
        "deepseek native: invalid pinned message: unknown required event \"assistant/say \\\"hi\\\"\"",
        failureMessage(&reducer) orelse return error.NoRefusal,
    );
}

fn expectRefusal(script: []const []const u8, code: []const u8) !void {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    for (script) |line| try applyEvent(&reducer, try parse(arena.allocator(), line));
    const raised = lastFailure(&reducer) orelse return error.NoRefusal;
    try std.testing.expectEqualStrings(code, raised);
}

test "an observed-only event is not a required one" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    try applyEvent(&reducer, try parse(arena.allocator(), "{\"type\":\"approval/asked\",\"data\":{}}"));
    try std.testing.expect(!reducer.terminal);
    try applyEvent(&reducer, try parse(arena.allocator(), "{\"type\":\"future/unheard-of\",\"data\":{}}"));
    try std.testing.expectEqualStrings("deepseek_unknown_event", lastFailure(&reducer).?);
}

test "a team mode change inside a run is observed rather than refused" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    try applyEvent(&reducer, try parse(arena.allocator(), "{\"type\":\"team/mode\",\"data\":{\"mode\":\"team\"}}"));
    try std.testing.expect(!reducer.terminal);
    try std.testing.expect(lastFailure(&reducer) == null);
}

test "a working-directory change inside a run is observed rather than refused" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    try applyEvent(&reducer, try parse(arena.allocator(), "{\"type\":\"working-directory/change\",\"data\":{\"cwd\":\"/tmp/dsh-cwd/workspace/sub\"}}"));
    try std.testing.expect(!reducer.terminal);
    try std.testing.expect(lastFailure(&reducer) == null);
}

test "a user message whose source is not the user kind does not admit the run" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = Reducer.init(a);
    openSession(&reducer);
    try submit(&reducer);
    try observe(&reducer, try parse(a, "{\"type\":\"agent/inbox/spliced\",\"data\":{\"inserted\":[{\"id\":\"m-1\",\"source\":{\"kind\":\"user\"}}]}}"));
    try receipt(&reducer, "m-1");
    try observe(&reducer, try parse(a, "{\"type\":\"turn/start\",\"data\":{\"turn\":1}}"));
    try observe(&reducer, try parse(a, "{\"type\":\"step/start\",\"data\":{\"turn\":1,\"step\":1}}"));
    try observe(&reducer, try parse(a, "{\"type\":\"user/message\",\"data\":{\"id\":\"m-1\",\"source\":{\"kind\":\"agent\"}}}"));
    try std.testing.expect(!reducer.started);
    try std.testing.expect(reducer.emitted.items.len == 0);
}

test "a user message claiming the receipt from anything but a direct user does not admit the run" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = Reducer.init(a);
    openSession(&reducer);
    try submit(&reducer);
    try observe(&reducer, try parse(a, "{\"type\":\"agent/inbox/spliced\",\"data\":{\"inserted\":[{\"id\":\"m-1\",\"source\":{\"kind\":\"user\"}}]}}"));
    try receipt(&reducer, "m-1");
    try observe(&reducer, try parse(a, "{\"type\":\"turn/start\",\"data\":{\"turn\":1}}"));
    try observe(&reducer, try parse(a, "{\"type\":\"step/start\",\"data\":{\"turn\":1,\"step\":1}}"));
    try observe(&reducer, try parse(a, "{\"type\":\"user/message\",\"data\":{\"id\":\"m-1\",\"source\":{\"kind\":\"user\",\"plugin\":\"forwarder\"}}}"));
    try std.testing.expect(!reducer.started);
    try std.testing.expect(reducer.emitted.items.len == 0);
}

test "a turn that ends settles nothing until the session reports idle" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    try applyEvent(&reducer, try parse(arena.allocator(), "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}}"));
    try applyEvent(&reducer, try parse(arena.allocator(), "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try std.testing.expect(!reducer.terminal);
    try observeStatus(&reducer, "idle");
    try std.testing.expect(reducer.terminal);
}

test "a foreign turn, an out-of-order step and a repeated turn end are grammar defects" {
    try expectRefusal(&.{"{\"type\":\"turn/start\",\"data\":{\"turn\":2}}"}, "deepseek_invalid_grammar");
    try expectRefusal(&.{"{\"type\":\"step/start\",\"data\":{\"turn\":1,\"step\":1}}"}, "deepseek_invalid_grammar");
    try expectRefusal(&.{"{\"type\":\"step/end\",\"data\":{\"turn\":1,\"step\":2}}"}, "deepseek_invalid_grammar");
    try expectRefusal(&.{
        "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}",
        "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}",
    }, "deepseek_invalid_grammar");
}

test "an unknown required event is refused" {
    try expectRefusal(&.{"{\"type\":\"future/required-control\",\"data\":{}}"}, "deepseek_unknown_event");
}

test "a duplicate tool call and an unmatched tool result are lifecycle defects" {
    try expectRefusal(&.{
        "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c1\",\"name\":\"read\",\"arguments\":\"{}\"}}",
        "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c1\",\"name\":\"read\",\"arguments\":\"{}\"}}",
    }, "deepseek_tool_lifecycle");
    try expectRefusal(&.{
        "{\"type\":\"tool/result\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"source\":{\"callId\":\"nope\"}}}}",
    }, "deepseek_tool_lifecycle");
    try expectRefusal(&.{
        "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c1\",\"name\":\"read\",\"arguments\":\"{}\"}}",
        "{\"type\":\"tool/result\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"source\":{\"callId\":\"c1\"},\"content\":[]}}}",
        "{\"type\":\"tool/result\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"source\":{\"callId\":\"c1\"},\"content\":[]}}}",
    }, "deepseek_tool_lifecycle");
}

test "a completed turn with no assistant message and one with unmappable content are refused" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    try applyEvent(&reducer, try parse(arena.allocator(), "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");
    try std.testing.expectEqualStrings("deepseek_missing_final_message", lastFailure(&reducer).?);

    var second = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer second.deinit();
    var other = try admittedRun(second.allocator());
    try applyEvent(&other, try parse(second.allocator(), "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"invented\"}]}}}"));
    try applyEvent(&other, try parse(second.allocator(), "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&other, "idle");
    try std.testing.expectEqualStrings("deepseek_invalid_final_message", lastFailure(&other).?);
}

fn expectFinalRefusal(content: []const u8, want: []const u8) !void {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    const line = try std.fmt.allocPrint(a, "{{\"type\":\"assistant/message\",\"data\":{{\"turn\":1,\"step\":1,\"message\":{{\"content\":{s}}}}}}}", .{content});
    try applyEvent(&reducer, try parse(a, line));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");
    try std.testing.expectEqualStrings("deepseek_invalid_final_message", lastFailure(&reducer) orelse return error.NoRefusal);
    try std.testing.expectEqualStrings(want, failureMessage(&reducer) orelse return error.NoRefusal);
}

test "a final tool call the port cannot hold settles as the assistant event's refusal" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try applyEvent(&reducer, try parse(a, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c1\",\"name\":\"read\",\"arguments\":\"{}\"}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"tool-call\",\"id\":\"c1\",\"name\":\"read\",\"arguments\":\"not json\"}]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");
    try std.testing.expectEqualStrings("deepseek_process_exit", lastFailure(&reducer) orelse return error.NoRefusal);
    try std.testing.expectEqualStrings(
        "deepseek native: invalid pinned message: invalid assistant/message",
        failureMessage(&reducer) orelse return error.NoRefusal,
    );
}

fn lastKind(reducer: *Reducer) []const u8 {
    if (reducer.emitted.items.len == 0) return "";
    return textOf(reducer.emitted.items[reducer.emitted.items.len - 1], "type");
}

test "a retrospective admission replays the steps after the admitted one" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = Reducer.init(a);
    openSession(&reducer);
    try submit(&reducer);
    for ([_][]const u8{
        "{\"type\":\"agent/inbox/spliced\",\"seq\":1,\"data\":{\"inserted\":[{\"id\":\"m-1\",\"source\":{\"kind\":\"user\"}}]}}",
        "{\"type\":\"turn/start\",\"seq\":2,\"data\":{\"turn\":1}}",
        "{\"type\":\"step/start\",\"seq\":3,\"data\":{\"turn\":1,\"step\":1}}",
        "{\"type\":\"user/message\",\"seq\":4,\"data\":{\"id\":\"m-1\",\"source\":{\"kind\":\"user\"}}}",
        "{\"type\":\"step/end\",\"seq\":5,\"data\":{\"turn\":1,\"step\":1}}",
        "{\"type\":\"step/start\",\"seq\":6,\"data\":{\"turn\":1,\"step\":2}}",
        "{\"type\":\"assistant/message\",\"seq\":7,\"data\":{\"turn\":1,\"step\":2,\"message\":{\"id\":\"a\",\"role\":\"assistant\",\"source\":{\"kind\":\"model\",\"provider\":\"p\",\"model\":\"m\"},\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]},\"stream\":[]}}",
        "{\"type\":\"step/end\",\"seq\":8,\"data\":{\"turn\":1,\"step\":2}}",
        "{\"type\":\"turn/end\",\"seq\":9,\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}",
    }) |text| try observe(&reducer, try parse(a, text));
    try receipt(&reducer, "m-1");
    try observeStatus(&reducer, "idle");
    try std.testing.expectEqualStrings("run.completed", lastKind(&reducer));
}

test "event members the oracle refuses at decode fail the run with its text, and its admitted neighbours pass" {
    const message = "\"message\":{\"id\":\"m\",\"role\":\"assistant\",\"source\":{\"kind\":\"model\"},\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]},\"stream\":[]";
    const Case = struct { event: []const u8, said: ?[]const u8 };
    const cases = [_]Case{
        .{ .event = "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c\",\"name\":\"\",\"arguments\":\"{}\"}}", .said = "invalid tool/call" },
        .{ .event = "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"\",\"name\":\"n\",\"arguments\":\"{}\"}}", .said = "invalid tool/call" },
        .{ .event = "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"name\":\"n\",\"arguments\":\"{}\"}}", .said = "invalid tool/call" },
        .{ .event = "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":null,\"name\":\"n\",\"arguments\":\"{}\"}}", .said = "invalid tool/call" },
        .{ .event = "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c\",\"name\":null,\"arguments\":\"{}\"}}", .said = "invalid tool/call" },
        .{ .event = "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c\",\"arguments\":\"{}\"}}", .said = "invalid tool/call" },
        .{ .event = "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c\",\"name\":\"n\",\"arguments\":\"{}\"}}", .said = null },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ ",\"usage\":{\"inputTokens\":-5,\"outputTokens\":1}}}", .said = "invalid assistant/message" },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ ",\"usage\":{\"inputTokens\":5,\"outputTokens\":-1}}}", .said = "invalid assistant/message" },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ ",\"usage\":{\"inputTokens\":5,\"outputTokens\":1,\"totalTokens\":-1}}}", .said = "invalid assistant/message" },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ ",\"usage\":{\"inputTokens\":5,\"outputTokens\":1,\"cacheReadTokens\":-1}}}", .said = "invalid assistant/message" },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ ",\"usage\":{\"inputTokens\":5,\"outputTokens\":1,\"cacheWriteTokens\":-1}}}", .said = "invalid assistant/message" },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ ",\"usage\":{\"inputTokens\":5,\"outputTokens\":1,\"reasoningTokens\":-1}}}", .said = "invalid assistant/message" },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ ",\"usage\":{\"inputTokens\":0,\"outputTokens\":0,\"totalTokens\":0,\"cacheReadTokens\":0,\"cacheWriteTokens\":0,\"reasoningTokens\":0}}}", .said = null },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ ",\"usage\":{\"inputTokens\":5,\"outputTokens\":1,\"totalTokens\":null}}}", .said = null },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ ",\"usage\":null}}", .said = null },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ ",\"usage\":{}}}", .said = null },
        .{ .event = "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1," ++ message ++ "}}", .said = null },
    };
    for (cases) |case| {
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        const a = arena.allocator();
        var reducer = try admittedRun(a);
        try applyEvent(&reducer, try parse(a, case.event));
        const said = case.said orelse {
            const want: []const u8 = if (std.mem.indexOf(u8, case.event, "tool/call") != null) "action.call.started" else "run.started";
            try std.testing.expectEqualStrings(want, lastKind(&reducer));
            try std.testing.expect(!reducer.terminal);
            continue;
        };
        try std.testing.expectEqualStrings("deepseek_process_exit", lastFailure(&reducer) orelse return error.NoRefusal);
        const expected = try std.fmt.allocPrint(a, "deepseek native: invalid pinned message: {s}", .{said});
        try std.testing.expectEqualStrings(expected, failureMessage(&reducer) orelse return error.NoRefusal);
    }
}

test "an unmappable final block reports which block and why, the way the oracle does" {
    try expectFinalRefusal(
        "[{\"type\":\"invented\"}]",
        "unknown assistant content block \"invented\"",
    );
    try expectFinalRefusal(
        "[{\"type\":\"say \\\"hi\\\"\"}]",
        "unknown assistant content block \"say \\\"hi\\\"\"",
    );
    try expectFinalRefusal(
        "[{\"type\":\"tool-result\"}]",
        "assistant message contains invalid tool-result block",
    );
    try expectFinalRefusal(
        "[{\"type\":\"image\"}]",
        "assistant message contains invalid image block",
    );
    try expectFinalRefusal(
        "[{\"type\":\"tool-call\",\"id\":\"nope\",\"name\":\"read\",\"arguments\":\"{}\"}]",
        "final message references unknown tool \"nope\"",
    );
}

test "initialization is one-shot, and a later one cannot renegotiate the model" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = Reducer.init(arena.allocator());
    try std.testing.expectEqualStrings("deepseek-chat", reducer.model);
    try initialize(&reducer, "deepseek-reasoner");
    try std.testing.expectEqualStrings("deepseek-reasoner", reducer.model);
    try std.testing.expectError(Error.AlreadyInitialized, initialize(&reducer, "deepseek-other"));
    try std.testing.expectEqualStrings("deepseek-reasoner", reducer.model);
    try std.testing.expectError(Error.AlreadyInitialized, initialize(&reducer, ""));
}

test "an initialization naming no model freezes on the default rather than staying open" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = Reducer.init(arena.allocator());
    try initialize(&reducer, "");
    try std.testing.expectEqualStrings("deepseek-chat", reducer.model);
    try std.testing.expectError(Error.AlreadyInitialized, initialize(&reducer, "deepseek-reasoner"));
    try std.testing.expectEqualStrings("deepseek-chat", reducer.model);
}

test "a refusal before the run is admitted emits nothing" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = Reducer.init(arena.allocator());
    openSession(&reducer);
    try submit(&reducer);
    try transportFailed(&reducer, "gone");
    try std.testing.expect(reducer.emitted.items.len == 0);
    try std.testing.expect(reducer.terminal);
}

test "an id letter is a code point, as the oracle mints it, not a byte" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();

    const cases = [_]struct { n: usize, want: []const u8 }{
        .{ .n = 1, .want = "kind-a" },
        .{ .n = 26, .want = "kind-z" },
        .{ .n = 27, .want = "kind-{" },
        .{ .n = 31, .want = "kind-\x7f" },
        .{ .n = 32, .want = "kind-\u{80}" },
        .{ .n = 100, .want = "kind-\u{c4}" },
        .{ .n = 160, .want = "kind-\u{100}" },
        .{ .n = 55199, .want = "kind-\u{d7ff}" },
        .{ .n = 55200, .want = "kind-\u{fffd}" },
        .{ .n = 57247, .want = "kind-\u{fffd}" },
        .{ .n = 57248, .want = "kind-\u{e000}" },
        .{ .n = 1114015, .want = "kind-\u{10ffff}" },
        .{ .n = 1114016, .want = "kind-\u{fffd}" },
        .{ .n = 2097056, .want = "kind-\u{fffd}" },
    };

    for (cases) |case| {
        var counters = Counters{ .ids = case.n - 1 };
        const got = try counters.nextID(arena.allocator(), "kind");
        try std.testing.expectEqualStrings(case.want, got);
        try std.testing.expect(std.unicode.utf8ValidateSlice(got));
    }
}

fn finalContent(reducer: *Reducer) ?std.json.Value {
    var index = reducer.emitted.items.len;
    while (index > 0) {
        index -= 1;
        const envelope = reducer.emitted.items[index];
        if (!std.mem.eql(u8, textOf(envelope, "type"), "run.completed")) continue;
        const payload = memberOf(envelope, "payload") orelse return null;
        const response = memberOf(payload, "final_response") orelse return null;
        return memberOf(response, "content");
    }
    return null;
}

test "a final message carrying no content block completes with empty text, never an empty array" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try applyEvent(&reducer, try parse(a, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");

    const content = finalContent(&reducer) orelse return error.RunDidNotComplete;
    try std.testing.expect(content == .string);
    try std.testing.expectEqualStrings("", content.string);
}

fn settlementIndex(reducer: *Reducer, kind: []const u8) ?usize {
    for (reducer.emitted.items, 0..) |envelope, index| {
        if (std.mem.eql(u8, textOf(envelope, "type"), kind)) return index;
    }
    return null;
}

fn expectToolSettledBefore(reducer: *Reducer, terminal: []const u8) !void {
    const settled = settlementIndex(reducer, "action.call.failed") orelse return error.ToolNeverSettled;
    const ended = settlementIndex(reducer, terminal) orelse return error.RunNeverTerminated;
    try std.testing.expect(settled < ended);
    const payload = memberOf(reducer.emitted.items[settled], "payload") orelse return error.NoPayload;
    const failure = memberOf(payload, "error") orelse return error.NoError;
    try std.testing.expectEqualStrings("incomplete_tool", textOf(failure, "code"));
    try std.testing.expectEqualStrings("turn settled with an unfinished deepseek tool", textOf(failure, "message"));
}

test "a completed turn settles its open tool before its own terminal" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try applyEvent(&reducer, try parse(a, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c-1\",\"name\":\"read\",\"arguments\":\"{}\"}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"done\"}]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");

    try expectToolSettledBefore(&reducer, "run.completed");
}

test "a failed turn settles its open tool before its own terminal" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try applyEvent(&reducer, try parse(a, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c-1\",\"name\":\"read\",\"arguments\":\"{}\"}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"aborted\"}}}"));
    try observeStatus(&reducer, "idle");

    try expectToolSettledBefore(&reducer, "run.failed");
}

test "a run failed outside settlement still settles its open tool" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try applyEvent(&reducer, try parse(a, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c-1\",\"name\":\"read\",\"arguments\":\"{}\"}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c-1\",\"name\":\"read\",\"arguments\":\"{}\"}}"));

    try std.testing.expectEqualStrings("deepseek_tool_lifecycle", lastFailure(&reducer) orelse return error.NoRefusal);
    try expectToolSettledBefore(&reducer, "run.failed");
}

test "a tool that reported its result is not settled again at the terminal" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try applyEvent(&reducer, try parse(a, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c-1\",\"name\":\"read\",\"arguments\":\"{}\"}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"tool/result\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"source\":{\"kind\":\"tool\",\"callId\":\"c-1\"},\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"done\"}]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");

    try std.testing.expect(settlementIndex(&reducer, "action.call.failed") == null);
    try std.testing.expect(settlementIndex(&reducer, "action.call.completed") != null);
    try std.testing.expect(settlementIndex(&reducer, "run.completed") != null);
}

test "a final tool call carries the arguments of the final block, not those of the call event" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try applyEvent(&reducer, try parse(a, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c-1\",\"name\":\"grep\",\"arguments\":\"{\\\"q\\\":\\\"first\\\"}\"}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"tool-call\",\"id\":\"c-1\",\"name\":\"grep\",\"arguments\":\"{\\\"q\\\":\\\"final\\\"}\"}]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");

    const content = finalContent(&reducer) orelse return error.RunDidNotComplete;
    try std.testing.expect(content == .array);
    try std.testing.expect(content.array.items.len == 1);
    const carried = memberOf(content.array.items[0], "arguments_json") orelse return error.NoArguments;
    try std.testing.expectEqualStrings("final", textOf(carried, "q"));
}

fn notify(reducer: *Reducer, arena: std.mem.Allocator, method: []const u8, params_text: []const u8) !void {
    try observeNotification(reducer, method, try parse(arena, params_text));
}

test "a notification naming another session is a mismatch, on events and on status alike" {
    var first = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer first.deinit();
    var reducer = try admittedRun(first.allocator());
    try notify(&reducer, first.allocator(), "session.event", "{\"sessionId\":\"elsewhere\",\"event\":{\"type\":\"turn/end\",\"seq\":99,\"data\":{\"turn\":1}}}");
    try std.testing.expectEqualStrings("deepseek_session_mismatch", lastFailure(&reducer).?);

    var second = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer second.deinit();
    var other = try admittedRun(second.allocator());
    try notify(&other, second.allocator(), "session.status", "{\"sessionId\":\"elsewhere\",\"status\":\"idle\"}");
    try std.testing.expectEqualStrings("deepseek_session_mismatch", lastFailure(&other).?);
}

test "a native sequence that repeats or goes backwards is refused" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try notify(&reducer, a, "session.event", "{\"sessionId\":\"session\",\"event\":{\"type\":\"step/end\",\"seq\":7,\"data\":{\"turn\":1,\"step\":1}}}");
    try std.testing.expect(lastFailure(&reducer) == null);
    try notify(&reducer, a, "session.event", "{\"sessionId\":\"session\",\"event\":{\"type\":\"step/end\",\"seq\":7,\"data\":{\"turn\":1,\"step\":1}}}");
    try std.testing.expectEqualStrings("deepseek_invalid_sequence", lastFailure(&reducer).?);
}

test "an event outside the open owned step is a grammar defect, not a frame to drop" {
    try expectRefusal(&.{
        "{\"type\":\"assistant/message\",\"data\":{\"turn\":2,\"step\":1,\"message\":{\"content\":[]}}}",
    }, "deepseek_invalid_grammar");
    try expectRefusal(&.{
        "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}",
        "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c\",\"name\":\"n\",\"arguments\":\"{}\"}}",
    }, "deepseek_invalid_grammar");
}

test "idle arms settlement only once the owned turn has ended" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try observeStatus(&reducer, "idle");
    try std.testing.expect(!reducer.idle_after_end);
    try applyEvent(&reducer, try parse(a, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try std.testing.expect(!reducer.terminal);
    try observeStatus(&reducer, "idle");
    try std.testing.expect(reducer.terminal);
}

fn preAdmissionRun(arena: std.mem.Allocator, tail: []const []const u8) !Reducer {
    var reducer = Reducer.init(arena);
    openSession(&reducer);
    try submit(&reducer);
    const head = [_][]const u8{
        "{\"sessionId\":\"session\",\"event\":{\"type\":\"agent/inbox/spliced\",\"seq\":1,\"data\":{\"inserted\":[{\"id\":\"m-1\",\"source\":{\"kind\":\"user\"}}]}}}",
        "{\"sessionId\":\"session\",\"event\":{\"type\":\"turn/start\",\"seq\":2,\"data\":{\"turn\":1}}}",
        "{\"sessionId\":\"session\",\"event\":{\"type\":\"step/start\",\"seq\":3,\"data\":{\"turn\":1,\"step\":1}}}",
        "{\"sessionId\":\"session\",\"event\":{\"type\":\"user/message\",\"seq\":4,\"data\":{\"id\":\"m-1\",\"source\":{\"kind\":\"user\"}}}}",
        "{\"sessionId\":\"session\",\"event\":{\"type\":\"assistant/message\",\"seq\":5,\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"done\"}]}}}}",
    };
    for (head) |line| try notify(&reducer, arena, "session.event", line);
    for (tail) |line| {
        const method = if (std.mem.indexOf(u8, line, "\"event\"") != null) "session.event" else "session.status";
        try notify(&reducer, arena, method, line);
    }
    try receipt(&reducer, "m-1");
    return reducer;
}

const status_idle = "{\"sessionId\":\"session\",\"status\":\"idle\"}";
const status_running = "{\"sessionId\":\"session\",\"status\":\"running\"}";
const step_end_6 = "{\"sessionId\":\"session\",\"event\":{\"type\":\"step/end\",\"seq\":6,\"data\":{\"turn\":1,\"step\":1}}}";
const turn_end_7 = "{\"sessionId\":\"session\",\"event\":{\"type\":\"turn/end\",\"seq\":7,\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}}";

test "a buffered idle arms settlement only if it arrived after the turn ended" {
    var early = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer early.deinit();
    const before_end = try preAdmissionRun(early.allocator(), &.{ status_idle, step_end_6, turn_end_7 });
    try std.testing.expect(!before_end.idle_after_end);
    try std.testing.expect(!before_end.terminal);

    var late = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer late.deinit();
    const after_end = try preAdmissionRun(late.allocator(), &.{ step_end_6, turn_end_7, status_idle });
    try std.testing.expect(after_end.idle_after_end);
    try std.testing.expect(after_end.terminal);

    var resumed = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer resumed.deinit();
    const back_to_running = try preAdmissionRun(resumed.allocator(), &.{ step_end_6, turn_end_7, status_idle, status_running });
    try std.testing.expect(!back_to_running.idle_after_end);
    try std.testing.expect(!back_to_running.terminal);
}

test "a subagent that is foreign, recursive or repeated is refused" {
    var first = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer first.deinit();
    var reducer = try admittedRun(first.allocator());
    try notify(&reducer, first.allocator(), "subagent.started", "{\"parentSessionId\":\"elsewhere\",\"childSessionId\":\"c-1\"}");
    try std.testing.expectEqualStrings("deepseek_external_activity", lastFailure(&reducer).?);

    var second = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer second.deinit();
    var recursive = try admittedRun(second.allocator());
    try notify(&recursive, second.allocator(), "subagent.started", "{\"parentSessionId\":\"session\",\"childSessionId\":\"session\"}");
    try std.testing.expectEqualStrings("deepseek_external_activity", lastFailure(&recursive).?);

    var third = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer third.deinit();
    var repeated = try admittedRun(third.allocator());
    try notify(&repeated, third.allocator(), "subagent.started", "{\"parentSessionId\":\"session\",\"childSessionId\":\"c-1\"}");
    try notify(&repeated, third.allocator(), "subagent.started", "{\"parentSessionId\":\"session\",\"childSessionId\":\"c-1\"}");
    try std.testing.expectEqualStrings("deepseek_child_lifecycle", lastFailure(&repeated).?);
}

test "a running child holds the terminal, and a failed one decides it" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try notify(&reducer, a, "subagent.started", "{\"parentSessionId\":\"session\",\"childSessionId\":\"c-1\"}");
    try applyEvent(&reducer, try parse(a, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");
    try std.testing.expect(!reducer.terminal);
    try notify(&reducer, a, "subagent.finished", "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c-1\",\"status\":\"error\",\"stopReason\":\"error\"}");
    try std.testing.expectEqualStrings("deepseek_child_failed", lastFailure(&reducer).?);

    var second = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer second.deinit();
    const b = second.allocator();
    var capped = try admittedRun(b);
    try notify(&capped, b, "subagent.started", "{\"parentSessionId\":\"session\",\"childSessionId\":\"c-1\"}");
    try applyEvent(&capped, try parse(b, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}}"));
    try applyEvent(&capped, try parse(b, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&capped, "idle");
    try notify(&capped, b, "subagent.finished", "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c-1\",\"status\":\"ok\",\"stopReason\":\"max-tokens\"}");
    try std.testing.expectEqualStrings("deepseek_child_failed", lastFailure(&capped).?);
}

test "the notification params the oracle refuses are refused here, with its text" {
    const cases = [_]struct { method: []const u8, params: []const u8, said: []const u8 }{
        .{
            .method = "session.event",
            .params = "{\"sessionId\":\"\",\"event\":{\"type\":\"turn/start\",\"seq\":9,\"data\":{\"turn\":1}}}",
            .said = "session.event sessionId is required",
        },
        .{ .method = "session.status", .params = "{\"sessionId\":\"\",\"status\":\"idle\"}", .said = "invalid session.status" },
        .{ .method = "session.status", .params = "{\"sessionId\":\"session\",\"status\":\"thinking\"}", .said = "invalid session.status" },
        .{ .method = "subagent.started", .params = "{\"parentSessionId\":\"\",\"childSessionId\":\"c\"}", .said = "invalid subagent.started" },
        .{ .method = "subagent.started", .params = "{\"parentSessionId\":\"session\",\"childSessionId\":\"\"}", .said = "invalid subagent.started" },
        .{
            .method = "subagent.finished",
            .params = "{\"provider\":\"\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\"}",
            .said = "invalid subagent.finished identity",
        },
        .{
            .method = "subagent.finished",
            .params = "{\"provider\":\"p\",\"agentId\":\"\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\"}",
            .said = "invalid subagent.finished identity",
        },
        .{
            .method = "subagent.finished",
            .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"maybe\",\"stopReason\":\"completed\"}",
            .said = "invalid subagent status",
        },
        .{
            .method = "subagent.finished",
            .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"invented\"}",
            .said = "invalid subagent stopReason",
        },
        .{
            .method = "session.event",
            .params = "{\"sessionId\":\"session\"}",
            .said = "invalid event envelope",
        },
        .{
            .method = "session.status",
            .params = "{\"sessionId\":\"session\",\"status\":\"idle\",\"extra\":1}",
            .said = "json: unknown field \"extra\"",
        },
        .{
            .method = "session.event",
            .params = "{\"sessionId\":\"session\",\"event\":{\"type\":\"turn/start\",\"seq\":9,\"data\":{\"turn\":1}},\"extra\":1}",
            .said = "json: unknown field \"extra\"",
        },
        .{
            .method = "subagent.started",
            .params = "{\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"extra\":1}",
            .said = "json: unknown field \"extra\"",
        },
        .{
            .method = "subagent.finished",
            .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"extra\":1}",
            .said = "json: unknown field \"extra\"",
        },
        .{
            .method = "session.event",
            .params = "{\"sessionId\":5}",
            .said = "json: cannot unmarshal number into Go struct field SessionEventNotification.sessionId of type string",
        },
        .{
            .method = "session.event",
            .params = "{\"sessionId\":\"session\",\"event\":null}",
            .said = "invalid event envelope",
        },
        .{
            .method = "session.event",
            .params = "{\"sessionId\":\"session\",\"event\":5}",
            .said = "json: cannot unmarshal number into Go struct field SessionEventNotification.event of type native.Event",
        },
        .{
            .method = "session.event",
            .params = "{\"sessionId\":\"session\",\"event\":[]}",
            .said = "json: cannot unmarshal array into Go struct field SessionEventNotification.event of type native.Event",
        },
        .{
            .method = "session.status",
            .params = "{\"sessionId\":{},\"status\":\"idle\"}",
            .said = "json: cannot unmarshal object into Go struct field SessionStatusNotification.sessionId of type string",
        },
        .{
            .method = "session.status",
            .params = "{\"sessionId\":null,\"status\":\"idle\"}",
            .said = "invalid session.status",
        },
        .{
            .method = "session.status",
            .params = "[\"s\",\"idle\"]",
            .said = "json: cannot unmarshal array into Go value of type native.SessionStatusNotification",
        },
        .{
            .method = "session.status",
            .params = "{\"sessionId\":5,\"extra\":1}",
            .said = "json: cannot unmarshal number into Go struct field SessionStatusNotification.sessionId of type string",
        },
        .{
            .method = "session.status",
            .params = "{\"extra\":1,\"sessionId\":5}",
            .said = "json: unknown field \"extra\"",
        },
        .{
            .method = "subagent.started",
            .params = "{\"parentSessionId\":1.5,\"childSessionId\":\"c\"}",
            .said = "json: cannot unmarshal number into Go struct field SubagentStartedNotification.parentSessionId of type string",
        },
        .{
            .method = "session.status",
            .params = "{\"sessionId\":\"session\",\"K\":1}",
            .said = "json: unknown field \"K\"",
        },
        .{
            .method = "session.status",
            .params = "{\"sessionId\":\"session\",\"sessionid\":\"\",\"status\":\"idle\"}",
            .said = "invalid session.status",
        },
        .{
            .method = "session.status",
            .params = "{\"sessionId\":\"session\",\"status\":\"IDLE\"}",
            .said = "invalid session.status",
        },
        .{
            .method = "session.status",
            .params = "{\"sessionid\":5,\"status\":\"idle\"}",
            .said = "json: cannot unmarshal number into Go struct field SessionStatusNotification.sessionid of type string",
        },
        .{
            .method = "session.event",
            .params = "{\"SessionID\":\"session\",\"EVENT\":null}",
            .said = "invalid event envelope",
        },
        .{
            .method = "subagent.finished",
            .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":\"x\"}",
            .said = "json: cannot unmarshal string into Go struct field SubagentFinishedNotification.lastAssistantMessage of type []native.ContentBlock",
        },
    };
    for (cases) |case| {
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        var reducer = try admittedRun(arena.allocator());
        try notify(&reducer, arena.allocator(), case.method, case.params);
        try std.testing.expectEqualStrings("deepseek_process_exit", lastFailure(&reducer) orelse return error.NoRefusal);
        const expected = try std.fmt.allocPrint(arena.allocator(), "deepseek native: invalid pinned message: {s}", .{case.said});
        try std.testing.expectEqualStrings(expected, failureMessage(&reducer) orelse return error.NoRefusal);
    }
}

test "the notification shapes the oracle admits are admitted here" {
    const cases = [_]struct { method: []const u8, params: []const u8 }{
        .{ .method = "session.status", .params = "{\"sessionId\":\"session\",\"status\":\"running\"}" },
        .{ .method = "subagent.started", .params = "{\"parentSessionId\":\"session\",\"childSessionId\":\"c-9\"}" },
    };
    for (cases) |case| {
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        var reducer = try admittedRun(arena.allocator());
        try notify(&reducer, arena.allocator(), case.method, case.params);
        try std.testing.expect(lastFailure(&reducer) == null);
    }
}

test "a notification this port does not know kills the transport, naming the method" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    try notify(&reducer, arena.allocator(), "future.unheard-of", "{\"sessionId\":\"session\"}");
    try std.testing.expectEqualStrings("deepseek_process_exit", lastFailure(&reducer).?);
    try std.testing.expectEqualStrings(
        "deepseek native: invalid pinned message: unknown notification \"future.unheard-of\"",
        failureMessage(&reducer).?,
    );
}

test "an attempt outside the open owned step is a grammar defect like any other event" {
    try expectRefusal(&.{
        "{\"type\":\"assistant/attempt\",\"data\":{\"turn\":2,\"step\":1}}",
    }, "deepseek_invalid_grammar");
}

test "a child of an earlier run does not decide a later one" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();

    var reducer = try admittedRun(a);
    try notify(&reducer, a, "subagent.started", "{\"parentSessionId\":\"session\",\"childSessionId\":\"c-1\"}");
    try notify(&reducer, a, "subagent.finished", "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c-1\",\"status\":\"error\",\"stopReason\":\"error\"}");
    try applyEvent(&reducer, try parse(a, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");
    try std.testing.expectEqualStrings("deepseek_child_failed", lastFailure(&reducer).?);

    try submit(&reducer);
    try observe(&reducer, try parse(a, "{\"type\":\"agent/inbox/spliced\",\"data\":{\"inserted\":[{\"id\":\"m-2\",\"source\":{\"kind\":\"user\"}}]}}"));
    try receipt(&reducer, "m-2");
    try observe(&reducer, try parse(a, "{\"type\":\"turn/start\",\"data\":{\"turn\":2}}"));
    try observe(&reducer, try parse(a, "{\"type\":\"step/start\",\"data\":{\"turn\":2,\"step\":1}}"));
    try observe(&reducer, try parse(a, "{\"type\":\"user/message\",\"data\":{\"id\":\"m-2\",\"source\":{\"kind\":\"user\"}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"assistant/message\",\"data\":{\"turn\":2,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":2,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");

    try std.testing.expect(lastFailure(&reducer) == null);
    try std.testing.expect(reducer.terminal);
}

test "a session whose transport died refuses a later submission" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try transportFailed(&reducer, "gone");
    try std.testing.expectError(Error.SessionUnusable, submit(&reducer));
}

test "activity between runs retires the session, except its own status" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = try admittedRun(a);
    try applyEvent(&reducer, try parse(a, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}}"));
    try applyEvent(&reducer, try parse(a, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&reducer, "idle");
    try std.testing.expect(reducer.terminal);

    try notify(&reducer, a, "session.status", "{\"sessionId\":\"session\",\"status\":\"idle\"}");
    try std.testing.expect(!reducer.unusable);
    try submit(&reducer);

    var second = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer second.deinit();
    const b = second.allocator();
    var other = try admittedRun(b);
    try applyEvent(&other, try parse(b, "{\"type\":\"assistant/message\",\"data\":{\"turn\":1,\"step\":1,\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}}"));
    try applyEvent(&other, try parse(b, "{\"type\":\"turn/end\",\"data\":{\"turn\":1,\"reason\":{\"kind\":\"completed\"}}}"));
    try observeStatus(&other, "idle");
    try notify(&other, b, "session.event", "{\"sessionId\":\"session\",\"event\":{\"type\":\"turn/start\",\"seq\":99,\"data\":{\"turn\":9}}}");
    try std.testing.expect(other.unusable);
    try std.testing.expectError(Error.SessionUnusable, submit(&other));
}

test "a shut-down session takes no further submission or notification" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = Reducer.init(a);
    openSession(&reducer);
    try close(&reducer);
    try close(&reducer);
    try std.testing.expectError(Error.SessionClosed, submit(&reducer));
    try std.testing.expectError(Error.SessionClosed, notify(&reducer, a, "session.status", "{\"sessionId\":\"session\",\"status\":\"idle\"}"));
}

test "activity before the first submission retires the session too" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();

    var reducer = Reducer.init(a);
    openSession(&reducer);
    try notify(&reducer, a, "session.status", "{\"sessionId\":\"session\",\"status\":\"running\"}");
    try std.testing.expect(!reducer.unusable);
    try submit(&reducer);

    var second = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer second.deinit();
    const b = second.allocator();
    var early = Reducer.init(b);
    openSession(&early);
    try notify(&early, b, "session.event", "{\"sessionId\":\"session\",\"event\":{\"type\":\"turn/start\",\"seq\":1,\"data\":{\"turn\":1}}}");
    try std.testing.expect(early.unusable);
    try std.testing.expect(early.pending.items.len == 0);
    try std.testing.expectError(Error.SessionUnusable, submit(&early));

    var third = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer third.deinit();
    const c = third.allocator();
    var child = Reducer.init(c);
    openSession(&child);
    try notify(&child, c, "subagent.started", "{\"parentSessionId\":\"session\",\"childSessionId\":\"c-1\"}");
    try std.testing.expect(child.unusable);
}

test "a submission while a run is reserved is refused, and the corpus path proves it" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();

    var reducer = Reducer.init(a);
    openSession(&reducer);
    try submit(&reducer);
    try std.testing.expectError(Error.RunActive, submit(&reducer));

    const before = reducer.counters.ids;
    try rejectedSubmit(&reducer);
    try std.testing.expectEqual(before + 1, reducer.counters.ids);

    var fresh = Reducer.init(a);
    openSession(&fresh);
    try std.testing.expectError(Error.NoRunToOverlap, rejectedSubmit(&fresh));
}

test "a prompt reply without a message id retires the session" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = Reducer.init(a);
    openSession(&reducer);
    try submit(&reducer);
    try receipt(&reducer, "");

    try std.testing.expect(reducer.unusable);
    try std.testing.expect(reducer.terminal);
    try std.testing.expect(!reducer.reserved);
    try std.testing.expect(reducer.envelopes().len == 0);
    try std.testing.expectError(Error.SessionUnusable, submit(&reducer));
}

fn settledBy(reducer: *Reducer) ?[]const u8 {
    if (reducer.emitted.items.len == 0) return null;
    const last = reducer.emitted.items[reducer.emitted.items.len - 1];
    const payload = memberOf(last, "payload") orelse return null;
    return textOf(payload, "settled_by");
}

test "tool arguments the port cannot hold settle the way the native refusal does" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();

    var refused = try admittedRun(a);
    try applyEvent(&refused, try parse(a, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c-1\",\"name\":\"read\",\"arguments\":\"not json\"}}"));
    try std.testing.expectEqualStrings("deepseek_process_exit", lastFailure(&refused) orelse return error.NoRefusal);
    try std.testing.expectEqualStrings(
        "deepseek native: invalid pinned message: invalid tool/call",
        failureMessage(&refused) orelse return error.NoRefusal,
    );
    try std.testing.expectEqualStrings("inferred", settledBy(&refused) orelse return error.NoRefusal);

    var accepted = try admittedRun(a);
    try applyEvent(&accepted, try parse(a, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c-1\",\"name\":\"read\",\"arguments\":\"{\\\"x\\\":1}\"}}"));
    try std.testing.expect(lastFailure(&accepted) == null);
}

test "duplicate keys in tool arguments are refused although the bytes parse" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();

    const duplicated = "{\"x\":1,\"x\":2}";
    const parsed = try std.json.parseFromSliceLeaky(std.json.Value, a, duplicated, .{ .duplicate_field_behavior = .use_last });
    try std.testing.expect(parsed == .object);

    var reducer = try admittedRun(a);
    try applyEvent(&reducer, try parse(a, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c-1\",\"name\":\"read\",\"arguments\":\"{\\\"x\\\":1,\\\"x\\\":2}\"}}"));
    try std.testing.expectEqualStrings("deepseek_process_exit", lastFailure(&reducer) orelse return error.NoRefusal);
    try std.testing.expectEqualStrings(
        "deepseek native: invalid pinned message: invalid tool/call",
        failureMessage(&reducer) orelse return error.NoRefusal,
    );
}

test "closing over a reserved run is refused, and closing twice is not" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();

    var reserved = Reducer.init(a);
    openSession(&reserved);
    try submit(&reserved);
    try std.testing.expectError(Error.RunActive, close(&reserved));
    try std.testing.expect(!reserved.closed);

    abortSubmission(&reserved);
    try close(&reserved);
    try std.testing.expect(reserved.closed);
}

test "a token total past the signed range stays nonnegative, as the oracle reinterprets it" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    var reducer = Reducer.init(a);

    const ordinary = try totalTokens(&reducer, 3, 4);
    try std.testing.expect(ordinary == .integer);
    try std.testing.expectEqual(@as(i64, 7), ordinary.integer);

    const overflowed = try totalTokens(&reducer, std.math.maxInt(i64), 1);
    try std.testing.expect(overflowed == .number_string);
    try std.testing.expectEqualStrings("9223372036854775808", overflowed.number_string);

    const both = try totalTokens(&reducer, std.math.maxInt(i64), std.math.maxInt(i64));
    try std.testing.expect(both == .number_string);
    try std.testing.expectEqualStrings("18446744073709551614", both.number_string);
}

fn admitsWithSource(a: std.mem.Allocator, source_text: []const u8) !bool {
    var reducer = Reducer.init(a);
    openSession(&reducer);
    try submit(&reducer);
    const spliced = try std.fmt.allocPrint(a, "{{\"type\":\"agent/inbox/spliced\",\"data\":{{\"inserted\":[{{\"id\":\"m-1\",\"source\":{s}}}]}}}}", .{source_text});
    try observe(&reducer, try parse(a, spliced));
    try receipt(&reducer, "m-1");
    try observe(&reducer, try parse(a, "{\"type\":\"turn/start\",\"data\":{\"turn\":1}}"));
    try observe(&reducer, try parse(a, "{\"type\":\"step/start\",\"data\":{\"turn\":1,\"step\":1}}"));
    const message = try std.fmt.allocPrint(a, "{{\"type\":\"user/message\",\"data\":{{\"id\":\"m-1\",\"source\":{s}}}}}", .{source_text});
    try observe(&reducer, try parse(a, message));
    return reducer.started;
}

test "a source carrying any member besides kind disqualifies the ownership proof" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();

    try std.testing.expect(try admitsWithSource(a, "{\"kind\":\"user\"}"));

    for ([_][]const u8{
        "{\"kind\":\"user\",\"plugin\":\"\"}",
        "{\"kind\":\"user\",\"plugin\":null}",
        "{\"kind\":\"user\",\"rpcId\":\"r\"}",
        "{\"kind\":\"runtime-context\"}",
        "{\"kind\":\"user\",\"sections\":[]}",
        "{\"kind\":\"user\",\"sections\":null}",
        "{\"kind\":\"user\",\"sections\":{}}",
        "{\"kind\":\"user\",\"sections\":[\"a\"]}",
        "{\"kind\":\"user\",\"replayState\":[]}",
        "{\"kind\":\"user\",\"replayState\":null}",
        "{\"kind\":\"user\",\"plugin\":7}",
    }) |source| {
        try std.testing.expect(!try admitsWithSource(a, source));
    }
}

fn admittedAs(arena: std.mem.Allocator, identity: Identity, reducer: *Reducer) !void {
    reducer.* = Reducer.init(arena);
    openSession(reducer);
    try submitAs(reducer, identity);
    try observe(reducer, try parse(arena, "{\"type\":\"agent/inbox/spliced\",\"data\":{\"inserted\":[{\"id\":\"m-1\",\"source\":{\"kind\":\"user\"}}]}}"));
    try receipt(reducer, "m-1");
    try observe(reducer, try parse(arena, "{\"type\":\"turn/start\",\"data\":{\"turn\":1}}"));
    try observe(reducer, try parse(arena, "{\"type\":\"step/start\",\"data\":{\"turn\":1,\"step\":1}}"));
    try observe(reducer, try parse(arena, "{\"type\":\"user/message\",\"data\":{\"id\":\"m-1\",\"source\":{\"kind\":\"user\"}}}"));
}

fn emittedIDs(reducer: *Reducer, arena: std.mem.Allocator) ![]const []const u8 {
    var ids = std.ArrayList([]const u8).empty;
    for (reducer.emitted.items) |envelope| {
        try ids.append(arena, envelope.object.get("id").?.string);
    }
    return ids.items;
}

test "an injected run id takes the place of the minted one without taking its letter" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var minted: Reducer = undefined;
    try admittedAs(scratch, .{}, &minted);
    const minted_ids = try emittedIDs(&minted, scratch);

    var injected: Reducer = undefined;
    try admittedAs(scratch, .{ .run_id = "01JB0RUN" }, &injected);
    const injected_ids = try emittedIDs(&injected, scratch);

    try std.testing.expectEqualStrings("run-c", minted.run_id);
    try std.testing.expectEqualStrings("01JB0RUN", injected.run_id);
    try std.testing.expectEqual(minted_ids.len, injected_ids.len);
    for (minted_ids, injected_ids) |mint, inject| {
        try std.testing.expectEqualStrings(mint, inject);
    }
    try std.testing.expectEqual(minted.counters.ids, injected.counters.ids);
}

fn callingRun(arena: std.mem.Allocator, reducer: *Reducer) !void {
    try admittedAs(arena, .{}, reducer);
    try applyEvent(reducer, try parse(arena, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c1\",\"name\":\"read\",\"arguments\":\"{}\"}}"));
}

fn citedBy(reducer: *Reducer, kind: []const u8, member: []const u8) ?[]const u8 {
    for (reducer.emitted.items) |envelope| {
        const typed = envelope.object.get("type") orelse continue;
        if (!std.mem.eql(u8, typed.string, kind)) continue;
        const payload = envelope.object.get("payload") orelse continue;
        const cited = payload.object.get(member) orelse continue;
        return cited.string;
    }
    return null;
}

test "the endpoint an action call names as its requester is the one the caller supplied" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var stock: Reducer = undefined;
    try callingRun(scratch, &stock);
    try std.testing.expectEqualStrings(endpoint_id, citedBy(&stock, "action.call.requested", "requested_by") orelse return error.NoActionCall);

    var supplied: Reducer = undefined;
    try admittedAs(scratch, .{}, &supplied);
    supplied.endpoint = "makai.agent-control";
    try applyEvent(&supplied, try parse(scratch, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c1\",\"name\":\"read\",\"arguments\":\"{}\"}}"));
    try std.testing.expectEqualStrings("makai.agent-control", citedBy(&supplied, "action.call.requested", "requested_by") orelse return error.NoActionCall);
}

test "the revision every envelope cites is the one the caller supplied" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var stock: Reducer = undefined;
    try callingRun(scratch, &stock);
    for (stock.emitted.items) |envelope| {
        try std.testing.expectEqualStrings(capability_revision, envelope.object.get("capability_revision").?.string);
    }

    var supplied: Reducer = undefined;
    try admittedAs(scratch, .{}, &supplied);
    supplied.revision = "makai-oap-core-v1";
    try applyEvent(&supplied, try parse(scratch, "{\"type\":\"tool/call\",\"data\":{\"turn\":1,\"step\":1,\"callId\":\"c1\",\"name\":\"read\",\"arguments\":\"{}\"}}"));

    const last = supplied.emitted.items[supplied.emitted.items.len - 1];
    try std.testing.expectEqualStrings("action.call.started", last.object.get("type").?.string);
    try std.testing.expectEqualStrings("makai-oap-core-v1", last.object.get("capability_revision").?.string);
}

test "absent params are refused the way decoding an empty document is, after the method is known" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    try observeNotification(&reducer, "session.status", null);
    try std.testing.expectEqualStrings("deepseek_process_exit", lastFailure(&reducer) orelse return error.NoRefusal);
    try std.testing.expectEqualStrings("deepseek native: invalid pinned message: EOF", failureMessage(&reducer) orelse return error.NoRefusal);

    var second = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer second.deinit();
    var unnamed = try admittedRun(second.allocator());
    try observeNotification(&unnamed, "future.unheard-of", null);
    try std.testing.expectEqualStrings(
        "deepseek native: invalid pinned message: unknown notification \"future.unheard-of\"",
        failureMessage(&unnamed) orelse return error.NoRefusal,
    );
}

test "an event that is null or not an object ends the session before admission as after it" {
    const events = [_][]const u8{
        "{\"sessionId\":\"session\",\"event\":null}",
        "{\"sessionId\":\"session\",\"event\":5}",
        "{\"sessionId\":\"session\"}",
    };
    for (events) |params| {
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        const a = arena.allocator();
        var reducer = Reducer.init(a);
        openSession(&reducer);
        try submit(&reducer);
        try notify(&reducer, a, "session.event", params);
        try std.testing.expect(reducer.terminal);
        try std.testing.expect(reducer.unusable);
        try std.testing.expectEqual(@as(usize, 0), reducer.emitted.items.len);
    }
}

test "a params member is matched the way encoding/json matches a tag, and the last spelling that is not null decides" {
    const admitted = [_]struct { method: []const u8, params: []const u8 }{
        .{ .method = "session.status", .params = "{\"sessionid\":\"session\",\"status\":\"idle\"}" },
        .{ .method = "session.status", .params = "{\"SESSIONID\":\"session\",\"STATUS\":\"idle\"}" },
        .{ .method = "session.status", .params = "{\"\u{17f}essionId\":\"session\",\"status\":\"idle\"}" },
        .{ .method = "session.status", .params = "{\"sessionid\":\"\",\"sessionId\":\"session\",\"status\":\"idle\"}" },
        .{ .method = "session.status", .params = "{\"sessionId\":\"session\",\"sessionid\":null,\"status\":\"idle\"}" },
        .{ .method = "subagent.started", .params = "{\"parentsessionid\":\"session\",\"CHILDSESSIONID\":\"c-9\"}" },
    };
    for (admitted) |case| {
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        var reducer = try admittedRun(arena.allocator());
        try notify(&reducer, arena.allocator(), case.method, case.params);
        try std.testing.expect(lastFailure(&reducer) == null);
    }

    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    try notify(&reducer, arena.allocator(), "session.status", "{\"SessionId\":\"elsewhere\",\"status\":\"idle\"}");
    try std.testing.expectEqualStrings("deepseek_session_mismatch", lastFailure(&reducer) orelse return error.NoRefusal);
}

test "params the codec refuses are refused with the codec's text, and only an array reaches the decode" {
    const refused = [_][]const u8{ "null", "\"x\"", "5", "true" };
    for (refused) |params| {
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        var reducer = try admittedRun(arena.allocator());
        try notify(&reducer, arena.allocator(), "session.status", params);
        try std.testing.expectEqualStrings("deepseek_process_exit", lastFailure(&reducer) orelse return error.NoRefusal);
        try std.testing.expectEqualStrings("deepseek rpc: invalid JSON-RPC message: params must be an object or array", failureMessage(&reducer) orelse return error.NoRefusal);
    }

    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var reducer = try admittedRun(arena.allocator());
    try notify(&reducer, arena.allocator(), "session.status", "[]");
    try std.testing.expectEqualStrings(
        "deepseek native: invalid pinned message: json: cannot unmarshal array into Go value of type native.SessionStatusNotification",
        failureMessage(&reducer) orelse return error.NoRefusal,
    );
}

test "lastAssistantMessage blocks the oracle refuses are refused here with its words" {
    const cases = [_]struct { params: []const u8, said: []const u8 }{
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[{\"type\":\"text\",\"text\":\"x\"}]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"isError\":true}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"isError\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"text\":\"\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"isError\":true,\"ISERROR\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"CONTENT\":[{\"type\":\"text\",\"text\":\"x\"},{\"type\":\"bogus\"}],\"content\":[{\"type\":\"text\",\"text\":\"y\"}]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[{\"type\":\"text\",\"text\":\"y\"}],\"Content\":[null]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"CONTENT\":[{\"type\":\"text\",\"text\":\"x\",\"id\":\"i\"},{\"type\":\"text\",\"text\":\"z\"}],\"Content\":[],\"content\":[{\"type\":\"text\",\"text\":\"y\"}]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"CONTENT\":[{\"type\":\"text\",\"text\":\"x\",\"id\":\"i\"}],\"Content\":null,\"content\":[{\"type\":\"text\",\"text\":\"y\"}]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":null}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"bogus\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":5}]}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.text of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"extra\":1}]}", .said = "json: unknown field \"extra\"" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"attachment\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"attachment\":{}}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"id\":\"i\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"content\":[]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"isError\":false}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"offloaded\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"offloaded\":true}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\"}}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\",\"x\":1}}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"offloaded\":false}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"offloaded\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"text\":\"t\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"content\":[]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":5}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\\\"a\\\":1,\\\"a\\\":2}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"1x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{} x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"nul\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"[1,]\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"\",\"name\":\"n\",\"arguments\":\"{}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"\",\"arguments\":\"{}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":null,\"name\":\"n\",\"arguments\":\"{}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\",\"attachment\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\",\"content\":[]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\",\"offloaded\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[{\"type\":\"bogus\"}]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"\",\"content\":[]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"isError\":\"x\"}]}", .said = "json: cannot unmarshal string into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.isError of type bool" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"attachment\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"offloaded\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[{\"type\":\"text\",\"text\":\"x\",\"bad\":1}]}]}", .said = "json: unknown field \"bad\"" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[{\"type\":\"text\",\"text\":5}]}]}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.content.0.text of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":5}]}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.content of type []native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[{\"type\":\"tool-result\",\"toolCallId\":\"u\",\"content\":[{\"type\":\"bogus\"}]}]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"Type\":\"text\",\"text\":\"x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"Text\":\"x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"TEXT\",\"text\":\"x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":null,\"text\":\"x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":5}]}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.type of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"text\":\"x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[5]}", .said = "json: cannot unmarshal number into SubagentFinishedNotification.lastAssistantMessage.0 of type native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[null]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[\"x\"]}", .said = "json: cannot unmarshal string into SubagentFinishedNotification.lastAssistantMessage.0 of type native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[[]]}", .said = "json: cannot unmarshal array into SubagentFinishedNotification.lastAssistantMessage.0 of type native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\"},{\"type\":\"bogus\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":{}}", .said = "json: cannot unmarshal object into Go struct field SubagentFinishedNotification.lastAssistantMessage of type []native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":5}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastAssistantMessage of type []native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":5,\"extra\":1}]}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.text of type string" },
        .{ .params = "{\"provider\":\"\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"bogus\"}]}", .said = "invalid subagent.finished identity" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":5}],\"extra\":1}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.text of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"bogus\"}],\"LASTASSISTANTMESSAGE\":[]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"TEXT\":5}]}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.TEXT of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\"},{\"type\":\"text\",\"text\":true}]}", .said = "json: cannot unmarshal bool into Go struct field SubagentFinishedNotification.lastAssistantMessage.1.text of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[5]}]}", .said = "json: cannot unmarshal number into SubagentFinishedNotification.lastAssistantMessage.0.content.0 of type native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[{\"type\":\"text\",\"text\":\"x\"},null,\"s\"]}]}", .said = "json: cannot unmarshal string into SubagentFinishedNotification.lastAssistantMessage.0.content.2 of type native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":5,\"name\":\"n\",\"arguments\":\"{}\"}]}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.id of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":[],\"arguments\":\"{}\"}]}", .said = "json: cannot unmarshal array into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.name of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":{}}]}", .said = "json: cannot unmarshal object into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.arguments of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":false,\"content\":[]}]}", .said = "json: cannot unmarshal bool into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.toolCallId of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"isError\":1}]}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.isError of type bool" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"attachment\":5,\"offloaded\":\"z\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"id\":\"i\",\"ID\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"ID\":\"i\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"Attachment\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"ATTACHMENT\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"attachment\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"offloaded\":true,\"Offloaded\":false}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"CONTENT\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[{\"type\":\"bogus\"}],\"CONTENT\":[]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"CONTENT\":[{\"type\":\"bogus\"}]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"TYPE\":\"image\",\"text\":\"x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"TYPE\":\"text\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"}}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\",\"ARGUMENTS\":\"{\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\",\"ID\":\"\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\\\"a\\\":{\\\"b\\\":1,\\\"b\\\":2}}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\\\"\\\\u0061\\\":1,\\\"a\\\":2}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"5 x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"5x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"\\\"s\\\" ,\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"true false\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\\\"a\\\":1}x\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"[1 2]\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\\\"a\\\" 1}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"]\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"01\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\\\"a\\\":01}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"-\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"\\\"\\\\x\\\"\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"content\":[5]}]}", .said = "json: cannot unmarshal number into SubagentFinishedNotification.lastAssistantMessage.0.content.0 of type native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"content\":[{\"zz\":1}]}]}", .said = "json: unknown field \"zz\"" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":5,\"mediaType\":\"m\"}}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":null}}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":[]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"CONTENT\":[{\"type\":\"text\",\"text\":\"x\",\"id\":\"i\"}],\"content\":[{\"type\":\"text\",\"text\":\"y\"}]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[],\"CONTENT\":[5]}]}", .said = "json: cannot unmarshal number into SubagentFinishedNotification.lastAssistantMessage.0.CONTENT.0 of type native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"content\":[{\"type\":\"tool-result\",\"toolCallId\":\"u\",\"content\":[],\"CONTENT\":null}]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"isError\":null,\"offloaded\":null}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"Type\":\"image\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastassistantmessage\":[{\"type\":\"text\",\"text\":5}]}", .said = "json: cannot unmarshal number into Go struct field SubagentFinishedNotification.lastassistantmessage.0.text of type string" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":null,\"LastAssistantMessage\":[]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\\\"\\\\ud800\\\":1,\\\"\\\\udbff\\\":2}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\\\"a\\\":[],\\\"a\\\":1}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"extra\":1,\"type\":5}]}", .said = "json: unknown field \"extra\"" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"}},\"x\",{\"bad\":1}]}", .said = "json: cannot unmarshal string into SubagentFinishedNotification.lastAssistantMessage.1 of type native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"content\":\"s\"}]}", .said = "json: cannot unmarshal string into Go struct field SubagentFinishedNotification.lastAssistantMessage.0.content of type []native.ContentBlock" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"toolCallId\":\"t\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\",\"text\":\"t\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"ARGUMENTS\":\"{}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"ID\":\"i\",\"name\":\"n\",\"arguments\":\"{}\"}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"TOOLCALLID\":\"t\",\"content\":[]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"Content\":[]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
        .{ .params = "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-result\",\"toolCallId\":\"t\",\"CONTENT\":[{\"type\":\"text\",\"text\":\"a\"},{\"type\":\"text\",\"text\":\"b\",\"id\":\"i\"}],\"Content\":[{\"type\":\"text\",\"text\":\"c\"}],\"content\":[{\"type\":\"text\",\"text\":\"d\"},{\"type\":\"text\",\"text\":\"e\"}]}]}", .said = "invalid subagent.finished lastAssistantMessage" },
    };
    for (cases) |case| {
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        var reducer = try admittedRun(arena.allocator());
        try notify(&reducer, arena.allocator(), "subagent.finished", case.params);
        try std.testing.expectEqualStrings("deepseek_process_exit", lastFailure(&reducer) orelse return error.NoRefusal);
        const expected = try std.fmt.allocPrint(arena.allocator(), "deepseek native: invalid pinned message: {s}", .{case.said});
        try std.testing.expectEqualStrings(expected, failureMessage(&reducer) orelse return error.NoRefusal);
    }
}

test "lastAssistantMessage blocks the oracle admits are admitted here" {
    const cases = [_][]const u8{
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"id\":\"\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"id\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"content\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"isError\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"reasoning\",\"text\":\"x\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"}}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"offloaded\":true}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"offloaded\": true }]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"text\":\"\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"text\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"isError\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"content\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\" 5 \"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\",\"text\":\"\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\",\"toolCallId\":\"\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\",\"content\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{}\",\"isError\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"TEXT\":\"y\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastassistantmessage\":[{\"type\":\"bogus\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastassistantmessage\":null}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[],\"LASTASSISTANTMESSAGE\":[{\"type\":\"bogus\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"ATTACHMENT\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"OFFLOADED\":true}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"isError\":true,\"ISERROR\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"TYPE\":null,\"text\":\"x\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\",\"ARGUMENTS\":\"{}\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"[{\\\"a\\\":1},{\\\"a\\\":2}]\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\",\"attachmentid\":\"b\"}}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"MediaType\":\"m\"}}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"TEXT\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"text\",\"text\":\"x\",\"Type\":null}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\"},\"Offloaded\":null,\"offloaded\":true}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"\\\"\\\\ud800\\\"\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"\\t{\\\"a\\\":[1,{\\\"a\\\":2}]}\\n\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{\\\"a\\\":{},\\\"b\\\":{\\\"a\\\":1}}\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"reasoning\",\"text\":\"x\",\"toolCallId\":\"\"}]}",
        "{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{\"type\":\"image\",\"attachment\":{\"attachmentId\":\"a\",\"mediaType\":\"m\",\"MediaType\":null}}]}",
    };
    for (cases) |params| {
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        var reducer = try admittedRun(arena.allocator());
        try notify(&reducer, arena.allocator(), "subagent.started", "{\"parentSessionId\":\"session\",\"childSessionId\":\"c\"}");
        try notify(&reducer, arena.allocator(), "subagent.finished", params);
        if (lastFailure(&reducer)) |code| {
            std.debug.print("{s}: {s}\n", .{ params, failureMessage(&reducer) orelse code });
            return error.Refused;
        }
    }
}

test "tool-call arguments nest as deep as the oracle decodes and no deeper" {
    const cases = [_]struct { depth: usize, admitted: bool }{ .{ .depth = 10000, .admitted = true }, .{ .depth = 10001, .admitted = false } };
    for (cases) |case| {
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        defer arena.deinit();
        const a = arena.allocator();
        const opens = try a.alloc(u8, case.depth);
        @memset(opens, '[');
        const closes = try a.alloc(u8, case.depth);
        @memset(closes, ']');
        const params = try std.fmt.allocPrint(a, "{{\"provider\":\"p\",\"agentId\":\"a\",\"parentSessionId\":\"session\",\"childSessionId\":\"c\",\"status\":\"ok\",\"stopReason\":\"completed\",\"lastAssistantMessage\":[{{\"type\":\"tool-call\",\"id\":\"i\",\"name\":\"n\",\"arguments\":\"{s}{s}\"}}]}}", .{ opens, closes });
        var reducer = try admittedRun(a);
        try notify(&reducer, a, "subagent.started", "{\"parentSessionId\":\"session\",\"childSessionId\":\"c\"}");
        try notify(&reducer, a, "subagent.finished", params);
        if (case.admitted) {
            try std.testing.expect(lastFailure(&reducer) == null);
        } else {
            try std.testing.expectEqualStrings("deepseek native: invalid pinned message: invalid subagent.finished lastAssistantMessage", failureMessage(&reducer) orelse return error.NoRefusal);
        }
    }
}
