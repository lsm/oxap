const std = @import("std");
const oxap_types = @import("oxap_types");
const harness_pins = @import("harness_pins");
const contract = @import("contract");
const rpc = @import("rpc");
const json_encode = @import("json_encode");

pub const capability_revision = harness_pins.claude_code_capability_revision;
pub const cost_extension = "com.anthropic.claude-code.cost";
pub const structured_output_extension = "com.anthropic.claude-code.structured_output";
const protocol_name = oxap_types.PROTOCOL;
pub const protocol_version = oxap_types.VERSION;
pub const profile = oxap_types.PROFILE;
pub const endpoint_id = "claude-code.cli";
pub const harness_owner = "claude-code";
pub const native_source = "claude-code-native";
pub const mcp_tool_prefix = "mcp__";
pub const mcp_source_prefix = "mcp:";
pub const provided_server = "oxap";
pub const provided_version = "0.1";
pub const provided_prefix = mcp_tool_prefix ++ provided_server ++ "__";

pub const Options = struct {
    session_id: []const u8 = "session",
    model: []const u8 = "claude-test",
    responder: []const u8 = "user",
    endpoint: []const u8 = endpoint_id,
    revision: []const u8 = capability_revision,
    counter: ?*usize = null,
    tagged: ?*contract.TaggedIds = null,
    now_ms: ?*const fn () i64 = null,
    turn_tag: u64 = 0,
    provided: []const []const u8 = &.{},
};

pub const Started = struct {
    submission_uuid: []const u8,
    run_id: []const u8,
};

pub const Identity = struct {
    run_id: []const u8 = "",
    submission_id: []const u8 = "",
};

pub const Decision = enum { allow, deny };

pub const ToolPolicy = struct {
    allowed: ?[]const []const u8 = null,
    disallowed: []const []const u8 = &.{},

    fn excludes(self: ToolPolicy, name: []const u8) bool {
        if (self.allowed) |allowed| {
            if (!listedName(allowed, name)) return true;
        }
        return listedName(self.disallowed, name);
    }
};

fn listedName(names: []const []const u8, name: []const u8) bool {
    for (names) |candidate| {
        if (std.mem.eql(u8, candidate, name)) return true;
    }
    return false;
}

pub const refused_by_policy = "refused_by_policy";

const compact_result_success = "success";

fn endsRun(kind: []const u8) bool {
    return std.mem.eql(u8, kind, "run.completed") or std.mem.eql(u8, kind, "run.failed") or std.mem.eql(u8, kind, "run.cancelled");
}

fn compactingStatus(message: rpc.Message) bool {
    if (!std.mem.eql(u8, message.type, "system") or !std.mem.eql(u8, message.subtype, "status")) return false;
    if (message.object != .object) return false;
    const status = rpc.lookup(message.object.object, "status") orelse return false;
    return status == .string and std.mem.eql(u8, status.string, "compacting");
}

const Run = struct {
    id: []const u8 = "",
    message_id: []const u8 = "",
    submission_id: []const u8 = "",
    submission_uuid: []const u8 = "",
    model: []const u8 = "",
    started: bool = false,
    sequence: i64 = 0,
    buffered: std.ArrayList(rpc.Message) = .empty,
    deferred: ?std.json.ObjectMap = null,
    compaction: []const u8 = "",
};

pub const CatalogEntry = struct {
    name: []const u8,
    source: []const u8,
    owner: []const u8 = harness_owner,
};

const Child = struct {
    task_id: []const u8,
    run_id: []const u8,
    task_type: []const u8,
    settled: bool = false,
};

const Tool = struct {
    native_id: []const u8,
    id: []const u8,
    run_id: []const u8,
    name: []const u8,
    source: []const u8 = "",
    started_event: []const u8 = "",
    terminal: bool = false,
    interaction_id: []const u8 = "",
    suppressed: bool = false,
    acknowledged: bool = false,
    settlement_id: []const u8 = "",
};

pub const CallArm = enum { started, result, failure };

pub const CallAnswer = struct {
    interaction_id: []const u8,
    run_id: []const u8,
    tool_call_id: []const u8,
    requested_by: []const u8,
    responded_by: []const u8,
    arm: ?CallArm,
    stated: std.json.Value = .null,
    request_id: []const u8 = "",
};

pub const CallVerdict = union(enum) {
    accepted: ?[]const u8,
    refused: struct { reason: []const u8, settlement_id: []const u8 = "" },
};

const Gate = struct {
    id: []const u8,
    run_id: []const u8,
    request_id: []const u8 = "",
    requested_event: []const u8 = "",
    resolved: bool = false,
};

pub const Reducer = struct {
    arena: *std.heap.ArenaAllocator,
    options: Options,
    ids: usize = 0,
    identity: Identity = .{},
    clock: i64 = 0,
    current_model: []const u8,
    native_session_id: []const u8 = "",
    last_sequence: i64 = 0,
    run: ?Run = null,
    tools: std.ArrayList(Tool) = .empty,
    catalog: std.ArrayList(CatalogEntry) = .empty,
    catalog_known: bool = false,
    served: ?std.StringHashMapUnmanaged([]const u8) = null,
    attribution: std.StringHashMapUnmanaged([]const u8) = .empty,
    gates: std.ArrayList(Gate) = .empty,
    unusable: bool = false,
    children: std.ArrayList(Child) = .empty,
    tasks: std.StringArrayHashMapUnmanaged(void) = .empty,
    saved: bool = false,
    settling: bool = false,
    scheduled: bool = false,
    envelopes: std.ArrayList(std.json.Value) = .empty,
    servers: std.ArrayList([]const u8) = .empty,
    started: ?Started = null,
    policy: ToolPolicy = .{},
    policy_denied: std.ArrayList([]const u8) = .empty,

    pub fn init(arena: *std.heap.ArenaAllocator, options: Options) Reducer {
        return .{ .arena = arena, .options = options, .current_model = options.model };
    }

    fn allocator(self: *Reducer) std.mem.Allocator {
        return self.arena.allocator();
    }

    fn nextID(self: *Reducer, kind: []const u8) ![]const u8 {
        if (self.options.tagged) |ids| return ids.mint(self.allocator(), kind);
        const counter = self.options.counter orelse &self.ids;
        counter.* += 1;
        return std.fmt.allocPrint(self.allocator(), "{s}-{d}", .{ kind, counter.* });
    }

    pub fn mintTurn(self: *Reducer) ![]const u8 {
        if (self.options.turn_tag == 0) return self.nextID("turn");
        const counter = self.options.counter orelse &self.ids;
        counter.* += 1;
        return std.fmt.allocPrint(self.allocator(), "turn-{x:0>16}-{d}", .{ self.options.turn_tag, counter.* });
    }

    fn now(self: *Reducer) i64 {
        self.clock += 1;
        if (self.options.now_ms) |read| return read();
        return self.clock;
    }

    pub fn gatePending(self: *const Reducer, interaction_id: []const u8) bool {
        const run = self.run orelse return false;
        for (self.gates.items) |gate| {
            if (gate.resolved or !std.mem.eql(u8, gate.id, interaction_id)) continue;
            if (std.mem.eql(u8, gate.run_id, run.id)) return true;
        }
        return false;
    }

    pub fn excludes(self: *const Reducer, tool_name: []const u8) bool {
        const run = self.run orelse return false;
        return run.started and self.policy.excludes(self.providedName(tool_name) orelse tool_name);
    }

    pub fn refusedByPolicy(self: *Reducer, tool_use_id: []const u8) !void {
        if (tool_use_id.len == 0) return;
        try self.policy_denied.append(self.allocator(), try self.allocator().dupe(u8, tool_use_id));
    }

    fn takeDenial(self: *Reducer, tool_use_id: []const u8) bool {
        for (self.policy_denied.items, 0..) |denied, index| {
            if (!std.mem.eql(u8, denied, tool_use_id)) continue;
            _ = self.policy_denied.orderedRemove(index);
            return true;
        }
        return false;
    }

    pub fn hookCallback(self: *Reducer, callback_id: []const u8) !void {
        const what = try std.fmt.allocPrint(self.allocator(), "hook callback \"{s}\"", .{callback_id});
        try self.foreignActivity(what);
    }

    pub fn gateFor(self: *const Reducer, request_id: []const u8) ?[]const u8 {
        const run = self.run orelse return null;
        for (self.gates.items) |gate| {
            if (gate.resolved or !std.mem.eql(u8, gate.request_id, request_id)) continue;
            if (std.mem.eql(u8, gate.run_id, run.id)) return gate.id;
        }
        return null;
    }

    pub fn compactInto(self: *const Reducer, arena: *std.heap.ArenaAllocator) !Reducer {
        if (self.run != null or self.envelopes.items.len != 0) return error.ReducerBusy;
        const kept_allocator = arena.allocator();
        var kept = Reducer.init(arena, self.options);
        kept.ids = self.ids;
        kept.clock = self.clock;
        kept.unusable = self.unusable;
        kept.catalog_known = self.catalog_known;
        kept.current_model = try kept_allocator.dupe(u8, self.current_model);
        kept.native_session_id = try kept_allocator.dupe(u8, self.native_session_id);
        kept.last_sequence = self.last_sequence;
        try kept.tools.ensureTotalCapacity(kept_allocator, self.tools.items.len);
        for (self.tools.items) |tool| {
            const native_id = try kept_allocator.dupe(u8, tool.native_id);
            if (tool.interaction_id.len == 0) {
                kept.tools.appendAssumeCapacity(.{ .native_id = native_id, .id = "", .run_id = "", .name = "", .terminal = true });
                continue;
            }
            const id = try kept_allocator.dupe(u8, tool.id);
            const run_id = try kept_allocator.dupe(u8, tool.run_id);
            const interaction_id = try kept_allocator.dupe(u8, tool.interaction_id);
            const settlement_id = try kept_allocator.dupe(u8, tool.settlement_id);
            kept.tools.appendAssumeCapacity(.{ .native_id = native_id, .id = id, .run_id = run_id, .name = "", .terminal = true, .interaction_id = interaction_id, .acknowledged = tool.acknowledged, .settlement_id = settlement_id });
        }
        try kept.catalog.ensureTotalCapacity(kept_allocator, self.catalog.items.len);
        for (self.catalog.items) |entry| {
            const name = try kept_allocator.dupe(u8, entry.name);
            const source = try kept_allocator.dupe(u8, entry.source);
            const owner = if (std.mem.eql(u8, entry.owner, harness_owner)) harness_owner else self.options.responder;
            kept.catalog.appendAssumeCapacity(.{ .name = name, .source = source, .owner = owner });
        }
        try kept.servers.ensureTotalCapacity(kept_allocator, self.servers.items.len);
        for (self.servers.items) |server| {
            kept.servers.appendAssumeCapacity(try kept_allocator.dupe(u8, server));
        }
        if (self.served) |served| kept.served = try copyNames(kept_allocator, served);
        kept.attribution = try copyNames(kept_allocator, self.attribution);
        return kept;
    }

    pub fn open(self: *Reducer) void {
        _ = self.now();
    }

    pub fn submit(self: *Reducer, submission_uuid: []const u8) !void {
        return self.submitAs(submission_uuid, .{});
    }

    pub fn submitAs(self: *Reducer, submission_uuid: []const u8, identity: Identity) !void {
        if (self.unusable) return error.SessionClosed;
        if (self.run != null) return error.RunActive;
        const message_id = try self.nextID("message");
        const submission_id = if (identity.submission_id.len > 0) identity.submission_id else message_id;
        self.identity = identity;
        self.run = Run{
            .submission_id = submission_id,
            .message_id = message_id,
            .submission_uuid = submission_uuid,
            .model = self.current_model,
        };
    }

    fn object(self: *Reducer) std.json.ObjectMap {
        _ = self;
        return .empty;
    }

    fn put(self: *Reducer, map: *std.json.ObjectMap, key: []const u8, value: std.json.Value) !void {
        try map.put(self.allocator(), key, value);
    }

    fn array(self: *Reducer) std.json.Array {
        return .init(self.allocator());
    }

    fn str(text: []const u8) std.json.Value {
        return .{ .string = text };
    }

    fn int(value: i64) std.json.Value {
        return .{ .integer = value };
    }

    fn emit(self: *Reducer, run: *Run, kind: []const u8, payload: std.json.Value) ![]const u8 {
        return self.emitEnvelope(run, kind, payload, .{});
    }

    fn emitCorrelated(self: *Reducer, run: *Run, kind: []const u8, payload: std.json.Value, tool_call_id: []const u8, in_reply_to: []const u8) ![]const u8 {
        return self.emitEnvelope(run, kind, payload, .{ .tool_call_id = tool_call_id, .in_reply_to = in_reply_to });
    }

    fn emitTurn(self: *Reducer, run: *Run, kind: []const u8, payload: std.json.Value, turn_id: []const u8, in_reply_to: []const u8, tool_call_id: []const u8) ![]const u8 {
        return self.emitEnvelope(run, kind, payload, .{ .turn_id = turn_id, .in_reply_to = in_reply_to, .tool_call_id = tool_call_id });
    }

    const Correlation = struct {
        tool_call_id: []const u8 = "",
        turn_id: []const u8 = "",
        in_reply_to: []const u8 = "",
        extensions: ?std.json.Value = null,
    };

    fn emitTerminal(self: *Reducer, run: *Run, kind: []const u8, payload: std.json.Value, extensions: ?std.json.Value) ![]const u8 {
        return self.emitEnvelope(run, kind, payload, .{ .extensions = extensions });
    }

    fn reportedExtensions(self: *Reducer, frame: std.json.ObjectMap) !?std.json.Value {
        var extensions = self.object();
        var cost = self.object();
        if (frame.get("total_cost_usd")) |carried| if (carried != .null) try self.put(&cost, "total_cost_usd", carried);
        if (frame.get("num_turns")) |turns| if (turns != .null) try self.put(&cost, "num_turns", turns);
        if (frame.get("usage")) |usage| if (usage == .object) {
            for ([_][]const u8{ "cache_read_input_tokens", "cache_creation_input_tokens" }) |key| {
                if (usage.object.get(key)) |count| if (count != .null) try self.put(&cost, key, count);
            }
        };
        if (cost.count() > 0) try self.put(&extensions, cost_extension, .{ .object = cost });
        if (frame.get("structured_output")) |output| if (output != .null) {
            try self.put(&extensions, structured_output_extension, output);
        };
        if (extensions.count() == 0) return null;
        return .{ .object = extensions };
    }

    fn emitEnvelope(self: *Reducer, run: *Run, kind: []const u8, payload: std.json.Value, correlation: Correlation) ![]const u8 {
        if (run.compaction.len > 0 and endsRun(kind)) {
            const unsettled = run.compaction;
            run.compaction = "";
            const by_cancel = std.mem.eql(u8, kind, "run.cancelled");
            var ended = try self.compactionPayload(run, unsettled, if (by_cancel) "cancelled" else "failed");
            if (!by_cancel) try self.put(&ended, "error", try self.protocolError("claude_compaction_unreported", "the run ended before the CLI reported how its compaction ended"));
            _ = try self.appendEnvelope(run, "run.compaction.ended", .{ .object = ended }, .{});
        }
        return self.appendEnvelope(run, kind, payload, correlation);
    }

    fn appendEnvelope(self: *Reducer, run: *Run, kind: []const u8, payload: std.json.Value, correlation: Correlation) ![]const u8 {
        const tool_call_id = correlation.tool_call_id;
        const in_reply_to = correlation.in_reply_to;
        run.sequence += 1;
        self.last_sequence = run.sequence;
        const id = try self.nextID("event");
        var envelope = self.object();
        try self.put(&envelope, "protocol", str(protocol_name));
        try self.put(&envelope, "version", str(protocol_version));
        try self.put(&envelope, "profile", str(profile));
        try self.put(&envelope, "type", str(kind));
        try self.put(&envelope, "id", str(id));
        try self.put(&envelope, "payload", payload);
        try self.put(&envelope, "sequence", int(run.sequence));
        try self.put(&envelope, "timestamp_ms", int(self.now()));
        if (in_reply_to.len > 0) try self.put(&envelope, "in_reply_to", str(in_reply_to));
        try self.put(&envelope, "session_id", str(self.options.session_id));
        try self.put(&envelope, "run_id", str(run.id));
        if (correlation.turn_id.len > 0) try self.put(&envelope, "turn_id", str(correlation.turn_id));
        if (tool_call_id.len > 0) try self.put(&envelope, "tool_call_id", str(tool_call_id));
        try self.put(&envelope, "capability_revision", str(self.options.revision));
        if (correlation.extensions) |carried| try self.put(&envelope, "extensions", carried);
        try self.envelopes.append(self.allocator(), .{ .object = envelope });
        return id;
    }

    fn compactionPayload(self: *Reducer, run: *Run, id: []const u8, outcome: []const u8) !std.json.ObjectMap {
        var payload = self.object();
        try self.put(&payload, "session_id", str(self.options.session_id));
        try self.put(&payload, "run_id", str(run.id));
        try self.put(&payload, "compaction_id", str(id));
        try self.put(&payload, "outcome", str(outcome));
        return payload;
    }

    fn protocolError(self: *Reducer, code: []const u8, message: []const u8) !std.json.Value {
        var failure = self.object();
        try self.put(&failure, "code", str(code));
        try self.put(&failure, "message", str(message));
        return .{ .object = failure };
    }

    fn startCompaction(self: *Reducer) !void {
        if (self.run == null) return;
        const run = &self.run.?;
        if (run.compaction.len > 0) return;
        const id = try self.nextID("compaction");
        run.compaction = id;
        var payload = self.object();
        try self.put(&payload, "session_id", str(self.options.session_id));
        try self.put(&payload, "run_id", str(run.id));
        try self.put(&payload, "compaction_id", str(id));
        try self.put(&payload, "reason", str("threshold"));
        _ = try self.emit(run, "run.compaction.started", .{ .object = payload });
    }

    fn endCompaction(self: *Reducer, result: []const u8, failure: ?[]const u8) !void {
        if (self.run == null) return;
        const run = &self.run.?;
        if (run.compaction.len == 0) return;
        const settling = run.compaction;
        run.compaction = "";
        const completed = std.mem.eql(u8, result, compact_result_success);
        var ended = try self.compactionPayload(run, settling, if (completed) "completed" else "failed");
        if (!completed) {
            const message = if (failure) |text| if (text.len > 0) text else null else null;
            const reported = message orelse try std.fmt.allocPrint(self.allocator(), "the CLI reported its compaction as {s}", .{result});
            try self.put(&ended, "error", try self.protocolError("claude_compaction_failed", reported));
        }
        _ = try self.emit(run, "run.compaction.ended", .{ .object = ended });
    }

    fn toolPayload(self: *Reducer, run: *Run, tool: Tool) !std.json.ObjectMap {
        var payload = self.object();
        try self.put(&payload, "session_id", str(self.options.session_id));
        try self.put(&payload, "run_id", str(run.id));
        try self.put(&payload, "tool_call_id", str(tool.id));
        try self.put(&payload, "requested_by", str(self.options.endpoint));
        if (tool.interaction_id.len > 0) {
            try self.put(&payload, "execution_owner", str(self.options.responder));
            try self.put(&payload, "interaction_id", str(tool.interaction_id));
            try self.put(&payload, "responded_by", str(self.options.responder));
        } else {
            try self.put(&payload, "execution_owner", str(harness_owner));
        }
        if (tool.source.len > 0) try self.put(&payload, "source", str(tool.source));
        try self.put(&payload, "name", str(tool.name));
        return payload;
    }

    fn findTool(self: *Reducer, native_id: []const u8) ?*Tool {
        for (self.tools.items) |*tool| {
            if (std.mem.eql(u8, tool.native_id, native_id)) return tool;
        }
        return null;
    }

    fn startTool(self: *Reducer, native_id: []const u8, name: []const u8, input: ?std.json.Value) !void {
        if (self.run == null) return;
        const run = &self.run.?;
        if (name.len == 0) {
            try self.failRun("claude_tool_lifecycle", "tool call without a name");
            return;
        }
        if (self.findTool(native_id) != null) {
            try self.failRun("claude_tool_lifecycle", "duplicate tool call");
            return;
        }
        if (self.providedName(name)) |provided| return self.requestProvided(run, native_id, provided, input);
        const tool = Tool{
            .native_id = native_id,
            .id = try self.nextID("tool-call"),
            .run_id = run.id,
            .name = name,
            .source = self.attributionFor(name),
        };

        var requested = try self.toolPayload(run, tool);
        try self.put(&requested, "arguments_json", input orelse .null);
        const requested_id = try self.emitCorrelated(run, "action.call.requested", .{ .object = requested }, tool.id, "");

        const started = try self.toolPayload(run, tool);
        const started_id = try self.emitCorrelated(run, "action.call.started", .{ .object = started }, tool.id, requested_id);

        var stored = tool;
        stored.started_event = started_id;
        try self.tools.append(self.allocator(), stored);
    }

    fn requestProvided(self: *Reducer, run: *Run, native_id: []const u8, name: []const u8, input: ?std.json.Value) !void {
        if (self.excludes(name)) return self.tools.append(self.allocator(), .{ .native_id = native_id, .id = "", .run_id = run.id, .name = name, .terminal = true, .suppressed = true });
        const tool = Tool{
            .native_id = native_id,
            .id = try self.nextID("tool-call"),
            .run_id = run.id,
            .name = name,
            .source = native_source,
            .interaction_id = try self.nextID("interaction"),
        };
        var requested = try self.toolPayload(run, tool);
        try self.put(&requested, "arguments_json", input orelse .null);
        _ = try self.emitCorrelated(run, "action.call.requested", .{ .object = requested }, tool.id, "");
        try self.tools.append(self.allocator(), tool);
        try self.emitInteractionStatus(run);
    }

    fn cancelProvided(self: *Reducer, run: *Run, tool: *Tool) !void {
        tool.terminal = true;
        const payload = try self.toolPayload(run, tool.*);
        tool.settlement_id = try self.emitCorrelated(run, "action.call.cancelled", .{ .object = payload }, tool.id, tool.started_event);
    }

    pub fn providedCall(self: *Reducer, native_id: []const u8) ?Tool {
        const tool = self.findTool(native_id) orelse return null;
        if (tool.interaction_id.len == 0) return null;
        return tool.*;
    }

    pub fn resolveCall(self: *Reducer, answer: CallAnswer) !CallVerdict {
        const unknown = CallVerdict{ .refused = .{ .reason = "unknown_interaction" } };
        const tool = for (self.tools.items) |*candidate| {
            if (candidate.interaction_id.len > 0 and std.mem.eql(u8, candidate.interaction_id, answer.interaction_id)) break candidate;
        } else return unknown;
        if (!std.mem.eql(u8, tool.run_id, answer.run_id)) return unknown;
        if (!std.mem.eql(u8, answer.responded_by, self.options.responder) or !std.mem.eql(u8, answer.requested_by, self.options.endpoint) or
            !std.mem.eql(u8, answer.tool_call_id, tool.id)) return .{ .refused = .{ .reason = "wrong_responder" } };
        const arm = answer.arm orelse return unknown;
        if (tool.terminal) return .{ .refused = .{ .reason = "already_resolved", .settlement_id = tool.settlement_id } };
        if (arm == .started and tool.acknowledged) return .{ .refused = .{ .reason = "repeated_acknowledgement" } };
        const run = if (self.run) |*live| live else return unknown;
        if (!std.mem.eql(u8, run.id, tool.run_id)) return unknown;
        if (arm == .started or !tool.acknowledged) {
            var started = try self.toolPayload(run, tool.*);
            if (answer.request_id.len > 0) try self.put(&started, "request_id", str(answer.request_id));
            tool.started_event = try self.emitCorrelated(run, "action.call.started", .{ .object = started }, tool.id, "");
            tool.acknowledged = true;
            if (arm == .started) return .{ .accepted = null };
        }
        var settled = try self.toolPayload(run, tool.*);
        if (answer.request_id.len > 0) try self.put(&settled, "request_id", str(answer.request_id));
        try self.put(&settled, if (arm == .failure) "error" else "result", answer.stated);
        tool.settlement_id = try self.emitCorrelated(run, if (arm == .failure) "action.call.failed" else "action.call.completed", .{ .object = settled }, tool.id, tool.started_event);
        tool.terminal = true;
        try self.emitInteractionStatus(run);
        return .{ .accepted = tool.native_id };
    }

    fn endTool(self: *Reducer, native_id: []const u8, content: ?std.json.Value, is_error: bool) !void {
        if (self.run == null) return;
        const run = &self.run.?;
        const tool = self.findTool(native_id) orelse {
            try self.failRun("claude_tool_lifecycle", "unmatched tool completion");
            return;
        };
        if (!std.mem.eql(u8, tool.run_id, run.id)) return;
        if (tool.interaction_id.len > 0 or tool.suppressed) {
            _ = self.takeDenial(native_id);
            if (tool.terminal) return;
            try self.cancelProvided(run, tool);
            try self.emitInteractionStatus(run);
            return;
        }
        if (tool.terminal) {
            try self.failRun("claude_tool_lifecycle", "unmatched tool completion");
            return;
        }
        tool.terminal = true;
        var payload = try self.toolPayload(run, tool.*);
        const refused = self.takeDenial(native_id);
        if (is_error) {
            var failure = self.object();
            try self.put(&failure, "code", str(if (refused) refused_by_policy else "claude_tool_error"));
            try self.put(&failure, "message", str(toolResultText(content)));
            try self.put(&payload, "error", .{ .object = failure });
            _ = try self.emitCorrelated(run, "action.call.failed", .{ .object = payload }, tool.id, tool.started_event);
            return;
        }
        const settled = content orelse std.json.Value.null;
        try self.put(&payload, "result", if (settled == .null) str("") else settled);
        _ = try self.emitCorrelated(run, "action.call.completed", .{ .object = payload }, tool.id, tool.started_event);
    }

    pub fn pendingInteraction(self: *Reducer) ?[]const u8 {
        const run = self.run orelse return null;
        var tools = std.mem.reverseIterator(self.tools.items);
        while (tools.next()) |tool| {
            if (tool.interaction_id.len > 0 and !tool.terminal and std.mem.eql(u8, tool.run_id, run.id)) return tool.interaction_id;
        }
        var gates = std.mem.reverseIterator(self.gates.items);
        while (gates.next()) |gate| {
            if (!gate.resolved and std.mem.eql(u8, gate.run_id, run.id)) return gate.id;
        }
        return null;
    }

    fn emitInteractionStatus(self: *Reducer, run: *Run) !void {
        const pending = self.pendingInteraction() orelse "";
        _ = try self.emit(run, "run.status.updated", try self.statusPayload(run, if (pending.len > 0) "waiting_for_input" else "running", pending));
    }

    fn findGate(self: *Reducer, id: []const u8) ?*Gate {
        const run = self.run orelse return null;
        for (self.gates.items) |*gate| {
            if (std.mem.eql(u8, gate.id, id) and std.mem.eql(u8, gate.run_id, run.id)) return gate;
        }
        return null;
    }

    fn statusPayload(self: *Reducer, run: *Run, status: []const u8, pending: []const u8) !std.json.Value {
        var payload = self.object();
        try self.put(&payload, "session_id", str(self.options.session_id));
        try self.put(&payload, "run_id", str(run.id));
        try self.put(&payload, "status", str(status));
        if (pending.len > 0) try self.put(&payload, "pending_user_input_id", str(pending));
        try self.put(&payload, "updated_at_ms", int(self.now()));
        return .{ .object = payload };
    }

    fn foreignActivity(self: *Reducer, what: []const u8) !void {
        self.unusable = true;
        if (self.run == null) return;
        if (!self.run.?.started) {
            self.run = null;
            return;
        }
        try self.failRun("claude_external_activity", what);
    }

    fn cancelGate(self: *Reducer, request_id: []const u8) !void {
        const owner = self.run orelse return;
        for (self.gates.items) |*gate| {
            if (gate.resolved or !std.mem.eql(u8, gate.request_id, request_id)) continue;
            if (!std.mem.eql(u8, gate.run_id, owner.id)) continue;
            gate.resolved = true;
            const run = &self.run.?;
            if (!run.started) return;
            var payload = self.object();
            try self.put(&payload, "interaction_id", str(gate.id));
            try self.put(&payload, "requested_by", str(self.options.endpoint));
            try self.put(&payload, "responded_by", str(self.options.responder));
            try self.put(&payload, "session_id", str(self.options.session_id));
            try self.put(&payload, "run_id", str(run.id));
            try self.put(&payload, "status", str("cancelled"));
            _ = try self.emitTurn(run, "user.input.resolved", .{ .object = payload }, gate.id, gate.requested_event, "");
            try self.emitInteractionStatus(run);
            return;
        }
    }

    fn toolCallForAsk(self: *Reducer, run: *Run, native_id: []const u8) []const u8 {
        if (native_id.len == 0) return "";
        const tool = self.findTool(native_id) orelse return "";
        if (!std.mem.eql(u8, tool.run_id, run.id)) return "";
        return tool.id;
    }

    fn openGate(self: *Reducer, message: rpc.Message) !void {
        if (self.run == null or !self.run.?.started) {
            try self.foreignActivity("can_use_tool outside an owned run");
            return;
        }
        const run = &self.run.?;
        const request = message.object.object.get("request") orelse return;
        if (request != .object) return;
        const ask = request.object;
        const tool_name = stringMember(ask, "tool_name") orelse "";
        const tool_call_id = self.toolCallForAsk(run, stringMember(ask, "tool_use_id") orelse "");

        const id = try self.nextID("interaction");
        const title = stringMember(ask, "title") orelse
            try std.fmt.allocPrint(self.allocator(), "Use {s}", .{tool_name});
        const description = stringMember(ask, "description") orelse
            stringMember(ask, "decision_reason") orelse "";

        var prompt = tool_name;
        if (rpc.lookupRaw(ask, "input")) |input| {
            const encoded = try json_encode.valueAlloc(self.allocator(), input);
            if (encoded.len > 0) {
                prompt = try std.fmt.allocPrint(self.allocator(), "{s} {s}", .{ tool_name, encoded });
            }
        }

        var payload = self.object();
        try self.put(&payload, "interaction_id", str(id));
        try self.put(&payload, "requested_by", str(self.options.endpoint));
        try self.put(&payload, "responded_by", str(self.options.responder));
        try self.put(&payload, "session_id", str(self.options.session_id));
        try self.put(&payload, "run_id", str(run.id));
        if (tool_call_id.len > 0) try self.put(&payload, "tool_call_id", str(tool_call_id));
        try self.put(&payload, "title", str(title));
        if (description.len > 0) try self.put(&payload, "description", str(description));
        try self.put(&payload, "questions", try self.decisionQuestions(prompt));
        try self.put(&payload, "allow_cancel", .{ .bool = true });

        const requested = try self.emitTurn(run, "user.input.requested", .{ .object = payload }, id, "", tool_call_id);
        try self.gates.append(self.allocator(), .{ .id = id, .run_id = run.id, .request_id = message.request_id, .requested_event = requested });
        try self.emitInteractionStatus(run);
    }

    fn decisionQuestions(self: *Reducer, prompt: []const u8) !std.json.Value {
        var allow = self.object();
        try self.put(&allow, "id", str("allow"));
        try self.put(&allow, "label", str("Allow"));
        var deny = self.object();
        try self.put(&deny, "id", str("deny"));
        try self.put(&deny, "label", str("Deny"));
        var options = self.array();
        try options.append(.{ .object = allow });
        try options.append(.{ .object = deny });

        var question = self.object();
        try self.put(&question, "id", str("decision"));
        try self.put(&question, "prompt", str(prompt));
        try self.put(&question, "kind", str("single_choice"));
        try self.put(&question, "required", .{ .bool = true });
        try self.put(&question, "options", .{ .array = options });

        var questions = self.array();
        try questions.append(.{ .object = question });
        return .{ .array = questions };
    }

    pub fn resolve(self: *Reducer, interaction_id: []const u8, decision: Decision) !void {
        if (self.run == null) return;
        const run = &self.run.?;
        const gate = self.findGate(interaction_id) orelse return;
        if (gate.resolved) return;
        gate.resolved = true;

        var selected = self.array();
        try selected.append(str(@tagName(decision)));
        var answer = self.object();
        try self.put(&answer, "question_id", str("decision"));
        try self.put(&answer, "selected_option_ids", .{ .array = selected });
        var answers = self.array();
        try answers.append(.{ .object = answer });

        var payload = self.object();
        try self.put(&payload, "interaction_id", str(gate.id));
        try self.put(&payload, "requested_by", str(self.options.endpoint));
        try self.put(&payload, "responded_by", str(self.options.responder));
        try self.put(&payload, "session_id", str(self.options.session_id));
        try self.put(&payload, "run_id", str(run.id));
        try self.put(&payload, "status", str("submitted"));
        try self.put(&payload, "answers", .{ .array = answers });

        _ = try self.emitTurn(run, "user.input.resolved", .{ .object = payload }, gate.id, gate.requested_event, "");
        try self.emitInteractionStatus(run);
    }

    fn startRun(self: *Reducer) !void {
        if (self.run == null) return;
        const run = &self.run.?;
        run.started = true;
        const minted_run = try self.nextID("run");
        run.id = if (self.identity.run_id.len > 0) self.identity.run_id else minted_run;
        self.started = .{ .submission_uuid = run.submission_uuid, .run_id = run.id };
        var payload = self.object();
        try self.put(&payload, "session_id", str(self.options.session_id));
        try self.put(&payload, "run_id", str(run.id));
        try self.put(&payload, "status", str("running"));
        if (run.model.len > 0) try self.put(&payload, "model_id", str(run.model));
        try self.put(&payload, "started_at_ms", int(self.now()));
        _ = try self.emit(run, "run.started", .{ .object = payload });

        const replay = run.buffered;
        run.buffered = .empty;
        for (replay.items) |buffered| {
            if (self.run == null) return;
            try self.applyRunObservation(buffered);
        }
    }

    fn emitDelta(self: *Reducer, kind: []const u8, text: []const u8) !void {
        if (self.run == null) return;
        const run = &self.run.?;
        var part = self.object();
        if (std.mem.eql(u8, kind, "thinking")) {
            try self.put(&part, "type", str("reasoning"));
            try self.put(&part, "reasoning", str(text));
        } else {
            try self.put(&part, "type", str("text"));
            try self.put(&part, "text", str(text));
        }
        var payload = self.object();
        try self.put(&payload, "session_id", str(self.options.session_id));
        try self.put(&payload, "run_id", str(run.id));
        try self.put(&payload, "message_id", str(run.message_id));
        try self.put(&payload, "part", .{ .object = part });
        _ = try self.emit(run, "content.delta", .{ .object = payload });
    }

    fn usageOf(self: *Reducer, frame: std.json.ObjectMap) !std.json.Value {
        var totals = self.object();
        var input: ?i64 = null;
        var output: ?i64 = null;
        var cache_read: ?i64 = null;
        var cache_write: ?i64 = null;
        if (rpc.lookup(frame, "usage")) |usage| {
            if (usage == .object) {
                input = integerMember(usage.object, "input_tokens");
                output = integerMember(usage.object, "output_tokens");
                cache_read = integerMember(usage.object, "cache_read_input_tokens");
                cache_write = integerMember(usage.object, "cache_creation_input_tokens");
            }
        }
        if (input) |count| try self.put(&totals, "input_tokens", try self.tokens(count));
        if (cache_read) |count| try self.put(&totals, "cache_read_input_tokens", try self.tokens(count));
        if (cache_write) |count| try self.put(&totals, "cache_write_input_tokens", try self.tokens(count));
        if (output) |count| try self.put(&totals, "output_tokens", try self.tokens(count));
        if (input != null and output != null and cache_read != null and cache_write != null) {
            const total = input.? +% output.? +% cache_read.? +% cache_write.?;
            try self.put(&totals, "total_tokens", try self.tokens(total));
        }
        return .{ .object = totals };
    }

    fn tokens(self: *Reducer, count: i64) !std.json.Value {
        const bits: u64 = @bitCast(count);
        if (bits <= std.math.maxInt(i64)) return int(@intCast(bits));
        return .{ .number_string = try std.fmt.allocPrint(self.allocator(), "{d}", .{bits}) };
    }

    fn terminalPayload(self: *Reducer, run: *Run) !std.json.ObjectMap {
        var payload = self.object();
        try self.put(&payload, "session_id", str(self.options.session_id));
        try self.put(&payload, "run_id", str(run.id));
        return payload;
    }

    fn closeTerminal(self: *Reducer, frame: std.json.ObjectMap, payload: *std.json.ObjectMap) !void {
        try self.put(payload, "usage", try self.usageOf(frame));
        if (integerMember(frame, "duration_ms")) |duration| {
            if (duration > 0) try self.put(payload, "duration_ms", int(duration));
        }
    }

    fn settle(self: *Reducer, frame: std.json.ObjectMap) !void {
        if (self.run == null) return;
        const run = &self.run.?;
        if (!run.started) return;
        if (!self.frameEchoMatches(frame)) return;
        const queued = integerMember(frame, "queued_turn_count") orelse 0;
        if (queued > 0 or self.unsettledDeferringChildren() > 0) {
            run.deferred = frame;
            return;
        }
        try self.publishTerminal(frame);
    }

    fn unsettledDeferringChildren(self: *Reducer) usize {
        const run = self.run orelse return 0;
        var count: usize = 0;
        for (self.children.items) |child| {
            if (child.settled or !std.mem.eql(u8, child.run_id, run.id)) continue;
            if (defersTerminal(child.task_type)) count += 1;
        }
        return count;
    }

    fn trackChild(self: *Reducer, frame: std.json.ObjectMap) !void {
        const task_id = stringMember(frame, "task_id") orelse return;
        const run = self.run orelse return;
        try self.children.append(self.allocator(), .{
            .task_id = task_id,
            .run_id = run.id,
            .task_type = stringMember(frame, "task_type") orelse "",
        });
    }

    fn settleChild(self: *Reducer, frame: std.json.ObjectMap) !void {
        const task_id = stringMember(frame, "task_id") orelse return;
        const run = self.run orelse return;
        var found = false;
        for (self.children.items) |*child| {
            if (!std.mem.eql(u8, child.task_id, task_id) or child.settled) continue;
            if (!std.mem.eql(u8, child.run_id, run.id)) continue;
            child.settled = true;
            found = true;
        }
        if (!found) return;
        if (self.unsettledDeferringChildren() > 0) return;
        try self.publishDeferred();
    }

    fn publishDeferred(self: *Reducer) !void {
        if (self.run == null) return;
        const deferred = self.run.?.deferred orelse return;
        self.run.?.deferred = null;
        try self.publishTerminal(deferred);
    }

    fn publishTerminal(self: *Reducer, frame: std.json.ObjectMap) !void {
        const run = &self.run.?;
        run.deferred = null;
        self.saved = true;
        try self.sweepRun();

        var payload = try self.terminalPayload(run);
        const reported = try self.reportedExtensions(frame);
        if (cancelled(frame)) {
            const reason = try std.fmt.allocPrint(self.allocator(), "interrupt confirmed by terminal_reason {s}", .{stringMember(frame, "terminal_reason") orelse ""});
            try self.put(&payload, "reason", str(reason));
            try self.closeTerminal(frame, &payload);
            _ = try self.emitTerminal(run, "run.cancelled", .{ .object = payload }, reported);
        } else if (failed(frame)) {
            var failure = self.object();
            try self.put(&failure, "code", str(try self.failureCode(frame)));
            try self.put(&failure, "message", str(try self.errorResultText(frame)));
            try self.put(&payload, "error", .{ .object = failure });
            try self.closeTerminal(frame, &payload);
            _ = try self.emitTerminal(run, "run.failed", .{ .object = payload }, reported);
        } else {
            var response = self.object();
            try self.put(&response, "id", str(run.message_id));
            try self.put(&response, "role", str("assistant"));
            try self.put(&response, "content", str(stringMember(frame, "result") orelse ""));
            try self.put(&payload, "final_response", .{ .object = response });
            const reason: []const u8 = if (maxTurns(frame)) "max_turns" else stopReason(frame);
            try self.put(&payload, "stop_reason", str(reason));
            try self.closeTerminal(frame, &payload);
            _ = try self.emitTerminal(run, "run.completed", .{ .object = payload }, reported);
        }
        self.run = null;
    }

    fn failRun(self: *Reducer, code: []const u8, message: []const u8) !void {
        return self.failRunSettled(code, message, "");
    }

    pub fn transportFailed(self: *Reducer, detail: []const u8) !void {
        self.unusable = true;
        return self.failRunSettled("claude_process_exit", detail, "inferred");
    }

    fn failRunSettled(self: *Reducer, code: []const u8, message: []const u8, settled_by: []const u8) !void {
        if (self.run == null) return;
        const run = &self.run.?;
        if (!run.started) {
            self.run = null;
            return;
        }
        try self.sweepRun();
        var failure = self.object();
        try self.put(&failure, "code", str(code));
        try self.put(&failure, "message", str(message));
        var payload = try self.terminalPayload(run);
        try self.put(&payload, "error", .{ .object = failure });
        if (settled_by.len > 0) try self.put(&payload, "settled_by", str(settled_by));
        _ = try self.emit(run, "run.failed", .{ .object = payload });
        self.run = null;
    }

    fn errorResultText(self: *Reducer, frame: std.json.ObjectMap) ![]const u8 {
        if (rpc.lookup(frame, "errors")) |listed| {
            if (listed == .array and listed.array.items.len > 0 and everyItemIsAString(listed.array)) {
                var joined = std.ArrayList(u8).empty;
                for (listed.array.items, 0..) |entry, index| {
                    if (index > 0) try joined.appendSlice(self.allocator(), "; ");
                    if (entry == .string) try joined.appendSlice(self.allocator(), entry.string);
                }
                return joined.items;
            }
        }
        if (stringMember(frame, "result")) |result| {
            const trimmed = std.mem.trim(u8, result, " \t\r\n");
            if (trimmed.len > 0) return trimmed;
        }
        if (stringMember(frame, "subtype")) |subtype| {
            if (!std.mem.eql(u8, subtype, "success")) return subtype;
        }
        if (integerMember(frame, "api_error_status")) |status| {
            return std.fmt.allocPrint(self.allocator(), "API error (HTTP {d})", .{status});
        }
        return "unknown error";
    }

    fn failureCode(self: *Reducer, frame: std.json.ObjectMap) ![]const u8 {
        if (integerMember(frame, "api_error_status")) |status| {
            return std.fmt.allocPrint(self.allocator(), "claude_api_{d}", .{status});
        }
        const subtype = stringMember(frame, "subtype") orelse "";
        const terminal_reason = stringMember(frame, "terminal_reason") orelse "";
        if (terminal_reason.len > 0 and std.mem.eql(u8, subtype, "success")) {
            return std.fmt.allocPrint(self.allocator(), "claude_{s}", .{terminal_reason});
        }
        return std.fmt.allocPrint(self.allocator(), "claude_{s}", .{subtype});
    }

    fn sweepRun(self: *Reducer) !void {
        const run = &self.run.?;
        for (self.tools.items) |*tool| {
            if (!std.mem.eql(u8, tool.run_id, run.id) or tool.terminal) continue;
            tool.terminal = true;
            var payload = try self.toolPayload(run, tool.*);
            if (self.takeDenial(tool.native_id)) {
                var failure = self.object();
                try self.put(&failure, "code", str(refused_by_policy));
                try self.put(&failure, "message", str("refused by the run's tool_choice"));
                try self.put(&payload, "error", .{ .object = failure });
                _ = try self.emitCorrelated(run, "action.call.failed", .{ .object = payload }, tool.id, tool.started_event);
                continue;
            }
            tool.settlement_id = try self.emitCorrelated(run, "action.call.cancelled", .{ .object = payload }, tool.id, tool.started_event);
        }
        var kept_gates = std.ArrayList(Gate).empty;
        for (self.gates.items) |*gate| {
            if (!std.mem.eql(u8, gate.run_id, run.id)) {
                try kept_gates.append(self.allocator(), gate.*);
                continue;
            }
            if (gate.resolved) continue;
            gate.resolved = true;
            var payload = self.object();
            try self.put(&payload, "interaction_id", str(gate.id));
            try self.put(&payload, "requested_by", str(self.options.endpoint));
            try self.put(&payload, "responded_by", str(self.options.responder));
            try self.put(&payload, "session_id", str(self.options.session_id));
            try self.put(&payload, "run_id", str(run.id));
            try self.put(&payload, "status", str("cancelled"));
            _ = try self.emitTurn(run, "user.input.resolved", .{ .object = payload }, gate.id, gate.requested_event, "");
        }
        self.gates = kept_gates;

        var kept_children = std.ArrayList(Child).empty;
        for (self.children.items) |child| {
            if (std.mem.eql(u8, child.run_id, run.id)) continue;
            try kept_children.append(self.allocator(), child);
        }
        self.children = kept_children;
    }

    pub fn observe(self: *Reducer, message: rpc.Message) !void {
        if (message.kind == .control_cancel) {
            try self.cancelGate(message.request_id);
            return;
        }
        if (message.kind == .control_request) {
            if (std.mem.eql(u8, message.subtype, "can_use_tool")) {
                try self.openGate(message);
                return;
            }
            const what = try std.fmt.allocPrint(self.allocator(), "reverse control request \"{s}\"", .{message.subtype});
            try self.foreignActivity(what);
            return;
        }
        if (message.kind != .observation) return;
        try self.associate(message);
        try self.followTask(message);
        if (self.run) |run| {
            if (self.unusable) return;
            if (!run.started) {
                if (compactingStatus(message)) {
                    try self.startRun();
                    try self.applyRunObservation(message);
                } else if (self.echoMatches(message)) {
                    try self.startRun();
                    try self.applyRunObservation(message);
                } else {
                    try self.run.?.buffered.append(self.allocator(), message);
                }
                return;
            }
            try self.applyRunObservation(message);
            return;
        }
        try self.observeIdle(message);
    }

    pub fn holdsWork(self: *const Reducer) bool {
        return !self.saved or self.scheduled or self.settling or self.run != null or self.gates.items.len > 0 or self.tasks.count() > 0;
    }

    fn followTask(self: *Reducer, message: rpc.Message) !void {
        if (message.object != .object) return;
        const frame = message.object.object;
        if (std.mem.eql(u8, message.type, "result")) self.settling = false;
        if (std.mem.eql(u8, message.type, "assistant") and schedules(frame)) self.scheduled = true;
        if (!std.mem.eql(u8, message.type, "system")) return;
        if (std.mem.eql(u8, message.subtype, "session_state_changed")) {
            if (stringMember(frame, "state")) |state| if (std.mem.eql(u8, state, "idle")) {
                self.settling = false;
            };
            return;
        }
        const task_id = stringMember(frame, "task_id") orelse return;
        if (std.mem.eql(u8, message.subtype, "task_started")) {
            if (self.tasks.contains(task_id)) return;
            try self.tasks.put(self.allocator(), try self.allocator().dupe(u8, task_id), {});
            return;
        }
        const ended = std.mem.eql(u8, message.subtype, "task_notification") or
            (std.mem.eql(u8, message.subtype, "task_updated") and terminalTaskPatch(frame));
        if (ended and self.tasks.swapRemove(task_id)) self.settling = true;
    }

    fn associate(self: *Reducer, message: rpc.Message) !void {
        if (message.object != .object) return;
        const carried = rpc.lookup(message.object.object, "session_id") orelse return;
        if (carried != .string or carried.string.len == 0) return;
        if (std.mem.eql(u8, carried.string, self.native_session_id)) return;
        self.native_session_id = try self.allocator().dupe(u8, carried.string);
    }

    fn observeIdle(self: *Reducer, message: rpc.Message) !void {
        if (!std.mem.eql(u8, message.type, "system")) return;
        if (!std.mem.eql(u8, message.subtype, "init")) return;
        const frame = message.object.object;
        if (rpc.lookup(frame, "model")) |model| {
            if (model == .string) self.current_model = model.string;
        }
        try self.projectCatalog(frame);
    }

    fn projectCatalog(self: *Reducer, frame: std.json.ObjectMap) !void {
        var servers = std.ArrayList([]const u8).empty;
        if (rpc.lookup(frame, "mcp_servers")) |listed| {
            if (listed == .array) {
                for (listed.array.items) |entry| {
                    if (entry != .object) continue;
                    const name = stringMember(entry.object, "name") orelse continue;
                    if (containsName(servers.items, name)) continue;
                    if (self.options.provided.len > 0 and std.mem.eql(u8, name, provided_server)) continue;
                    try servers.append(self.allocator(), name);
                }
            }
        }
        self.servers = servers;
        self.catalog.clearRetainingCapacity();
        if (rpc.lookup(frame, "tools")) |listed| {
            if (listed == .array) {
                for (listed.array.items) |entry| {
                    if (entry != .string or entry.string.len == 0) continue;
                    if (self.providedName(entry.string)) |name| {
                        try self.listProvided(name);
                        continue;
                    }
                    if (self.catalogHolds(entry.string)) continue;
                    try self.catalog.append(self.allocator(), .{
                        .name = entry.string,
                        .source = toolSourceFor(self.allocator(), entry.string, servers.items) catch native_source,
                    });
                }
            }
        }
        for (self.options.provided) |name| try self.listProvided(name);
        self.catalog_known = true;
        try self.publishAttribution();
    }

    fn listProvided(self: *Reducer, name: []const u8) !void {
        const provided = CatalogEntry{ .name = name, .source = native_source, .owner = self.options.responder };
        if (self.catalogIndex(name)) |index| {
            self.catalog.items[index] = provided;
            return;
        }
        try self.catalog.append(self.allocator(), provided);
    }

    pub fn providedName(self: *const Reducer, native_name: []const u8) ?[]const u8 {
        if (!std.mem.startsWith(u8, native_name, provided_prefix)) return null;
        const name = native_name[provided_prefix.len..];
        for (self.options.provided) |provided| {
            if (std.mem.eql(u8, provided, name)) return provided;
        }
        return null;
    }

    fn catalogIndex(self: *Reducer, name: []const u8) ?usize {
        for (self.catalog.items, 0..) |entry, index| {
            if (std.mem.eql(u8, entry.name, name)) return index;
        }
        return null;
    }

    fn catalogHolds(self: *Reducer, name: []const u8) bool {
        for (self.catalog.items) |entry| {
            if (std.mem.eql(u8, entry.name, name)) return true;
        }
        return false;
    }

    fn publishAttribution(self: *Reducer) !void {
        self.attribution.clearRetainingCapacity();
        if (self.served) |served| {
            var it = served.iterator();
            while (it.next()) |entry| {
                try self.attribution.put(self.allocator(), entry.key_ptr.*, entry.value_ptr.*);
            }
            return;
        }
        for (self.catalog.items) |entry| {
            if (!std.mem.eql(u8, entry.source, native_source)) continue;
            if (!std.mem.eql(u8, entry.owner, harness_owner)) continue;
            try self.attribution.put(self.allocator(), entry.name, entry.source);
        }
    }

    pub fn listTools(self: *Reducer) !?[]const CatalogEntry {
        if (!self.catalog_known) return null;
        var served: std.StringHashMapUnmanaged([]const u8) = .empty;
        for (self.catalog.items) |entry| {
            if (entry.source.len == 0) continue;
            try served.put(self.allocator(), entry.name, entry.source);
        }
        self.served = served;
        try self.publishAttribution();
        return try self.allocator().dupe(CatalogEntry, self.catalog.items);
    }

    fn attributionFor(self: *Reducer, name: []const u8) []const u8 {
        return self.attribution.get(name) orelse "";
    }

    fn echoMatches(self: *Reducer, message: rpc.Message) bool {
        return self.frameEchoMatches(message.object.object);
    }

    fn frameEchoMatches(self: *Reducer, frame: std.json.ObjectMap) bool {
        const run = self.run orelse return false;
        if (rpc.lookup(frame, "user_message_uuid")) |single| {
            if (single == .string and std.mem.eql(u8, single.string, run.submission_uuid)) return true;
        }
        if (rpc.lookup(frame, "user_message_uuids")) |many| {
            if (many == .array) {
                for (many.array.items) |item| {
                    if (item == .string and std.mem.eql(u8, item.string, run.submission_uuid)) return true;
                }
            }
        }
        return false;
    }

    fn applyRunObservation(self: *Reducer, message: rpc.Message) !void {
        const frame = message.object.object;
        if (std.mem.eql(u8, message.type, "system")) {
            if (std.mem.eql(u8, message.subtype, "task_started")) {
                try self.trackChild(frame);
                return;
            }
            if (std.mem.eql(u8, message.subtype, "task_notification")) {
                try self.settleChild(frame);
                return;
            }
            if (std.mem.eql(u8, message.subtype, "task_updated")) {
                if (terminalTaskPatch(frame)) try self.settleChild(frame);
                return;
            }
            if (std.mem.eql(u8, message.subtype, "session_state_changed")) {
                if (stringMember(frame, "state")) |state| {
                    if (std.mem.eql(u8, state, "idle")) try self.publishDeferred();
                }
                return;
            }
            if (std.mem.eql(u8, message.subtype, "status")) {
                if (compactingStatus(message)) {
                    try self.startCompaction();
                } else if (stringMember(frame, "compact_result")) |result| {
                    try self.endCompaction(result, stringMember(frame, "compact_error"));
                }
                return;
            }
            if (std.mem.eql(u8, message.subtype, "compact_boundary")) {
                try self.endCompaction(compact_result_success, null);
                return;
            }
            try self.observeIdle(message);
            return;
        }
        if (std.mem.eql(u8, message.type, "stream_event")) {
            if (rpc.lookup(frame, "parent_tool_use_id")) |parent| {
                if (parent != .null) return;
            }
            if (namesASubmission(frame) and !self.echoMatches(message)) return;
            const event = rpc.lookup(frame, "event") orelse return;
            if (event != .object) return;
            const event_type = rpc.lookup(event.object, "type") orelse return;
            if (event_type != .string) return;
            if (std.mem.eql(u8, event_type.string, "content_block_delta")) {
                const delta = rpc.lookup(event.object, "delta") orelse return;
                if (delta != .object) return;
                const delta_type = rpc.lookup(delta.object, "type") orelse return;
                if (delta_type != .string) return;
                if (std.mem.eql(u8, delta_type.string, "text_delta")) {
                    try self.emitDelta("text", deltaText(delta.object, "text") orelse return);
                } else if (std.mem.eql(u8, delta_type.string, "thinking_delta")) {
                    try self.emitDelta("thinking", deltaText(delta.object, "thinking") orelse return);
                }
            }
            return;
        }
        if (std.mem.eql(u8, message.type, "assistant")) {
            if (rpc.lookup(frame, "parent_tool_use_id")) |parent| {
                if (parent != .null) return;
            }
            const native_message = rpc.lookup(frame, "message") orelse return;
            if (native_message != .object) return;
            const content = rpc.lookup(native_message.object, "content") orelse return;
            if (content != .array) return;
            for (content.array.items) |block| {
                if (block != .object) continue;
                const kind = rpc.lookup(block.object, "type") orelse continue;
                if (kind != .string or !std.mem.eql(u8, kind.string, "tool_use")) continue;
                const id = rpc.lookup(block.object, "id") orelse continue;
                if (id != .string or id.string.len == 0) continue;
                const named = rpc.lookup(block.object, "name") orelse std.json.Value.null;
                try self.startTool(id.string, if (named == .string) named.string else "", rpc.lookup(block.object, "input"));
            }
            return;
        }
        if (std.mem.eql(u8, message.type, "user")) {
            if (rpc.lookup(frame, "parent_tool_use_id")) |parent| {
                if (parent != .null) return;
            }
            if (rpc.lookup(frame, "origin")) |origin| {
                if (origin == .object) {
                    const kind = rpc.lookup(origin.object, "kind") orelse return;
                    if (kind != .string or !std.mem.eql(u8, kind.string, "human")) return;
                }
            }
            const native_message = rpc.lookup(frame, "message") orelse return;
            if (native_message != .object) return;
            const content = rpc.lookup(native_message.object, "content") orelse return;
            if (content != .array) return;
            if (rpc.wrongBlocks(content)) return;
            for (content.array.items) |block| {
                if (block != .object) continue;
                const kind = rpc.lookup(block.object, "type") orelse continue;
                if (kind != .string or !std.mem.eql(u8, kind.string, "tool_result")) continue;
                const id = rpc.lookup(block.object, "tool_use_id") orelse continue;
                if (id != .string or id.string.len == 0) continue;
                var errored = false;
                if (rpc.lookup(block.object, "is_error")) |flag| {
                    if (flag == .bool) errored = flag.bool;
                }
                try self.endTool(id.string, rpc.lookup(block.object, "content"), errored);
            }
            return;
        }
        if (std.mem.eql(u8, message.type, "result")) {
            try self.settle(frame);
            return;
        }
    }
};

fn copyNames(allocator: std.mem.Allocator, names: std.StringHashMapUnmanaged([]const u8)) !std.StringHashMapUnmanaged([]const u8) {
    var copy: std.StringHashMapUnmanaged([]const u8) = .empty;
    try copy.ensureTotalCapacity(allocator, names.count());
    var it = names.iterator();
    while (it.next()) |entry| {
        const name = try allocator.dupe(u8, entry.key_ptr.*);
        const source = try allocator.dupe(u8, entry.value_ptr.*);
        copy.putAssumeCapacity(name, source);
    }
    return copy;
}

fn stringMember(map: std.json.ObjectMap, key: []const u8) ?[]const u8 {
    const value = rpc.lookup(map, key) orelse return null;
    if (value != .string or value.string.len == 0) return null;
    return value.string;
}

fn namesASubmission(frame: std.json.ObjectMap) bool {
    if (rpc.lookup(frame, "user_message_uuid")) |single| {
        if (single == .string and single.string.len > 0) return true;
    }
    if (rpc.lookup(frame, "user_message_uuids")) |many| {
        if (many == .array and many.array.items.len > 0) return true;
    }
    return false;
}

fn containsName(names: []const []const u8, candidate: []const u8) bool {
    for (names) |name| {
        if (std.mem.eql(u8, name, candidate)) return true;
    }
    return false;
}

fn toolSourceFor(allocator: std.mem.Allocator, name: []const u8, servers: []const []const u8) ![]const u8 {
    if (!std.mem.startsWith(u8, name, mcp_tool_prefix)) return native_source;
    const rest = name[mcp_tool_prefix.len..];
    var longest: []const u8 = "";
    for (servers) |server| {
        if (server.len <= longest.len) continue;
        if (rest.len < server.len + 2) continue;
        if (!std.mem.eql(u8, rest[0..server.len], server)) continue;
        if (!std.mem.eql(u8, rest[server.len .. server.len + 2], "__")) continue;
        longest = server;
    }
    if (longest.len == 0) return native_source;
    return std.fmt.allocPrint(allocator, mcp_source_prefix ++ "{s}", .{longest});
}

fn integerMember(map: std.json.ObjectMap, key: []const u8) ?i64 {
    const value = rpc.lookup(map, key) orelse return null;
    return switch (value) {
        .integer => |number| number,
        .float => |number| if (number >= -9223372036854775808.0 and number < 9223372036854775808.0) @intFromFloat(number) else null,
        else => null,
    };
}

fn toolResultText(content: ?std.json.Value) []const u8 {
    if (content) |value| {
        if (value == .string and value.string.len > 0) return value.string;
    }
    return "tool call failed";
}

fn schedules(frame: std.json.ObjectMap) bool {
    const native_message = rpc.lookup(frame, "message") orelse return false;
    if (native_message != .object) return false;
    const content = rpc.lookup(native_message.object, "content") orelse return false;
    if (content != .array) return false;
    for (content.array.items) |block| {
        if (block != .object) continue;
        const kind = stringMember(block.object, "type") orelse continue;
        const name = stringMember(block.object, "name") orelse continue;
        if (std.mem.eql(u8, kind, "tool_use") and std.mem.eql(u8, name, "CronCreate")) return true;
    }
    return false;
}

fn defersTerminal(task_type: []const u8) bool {
    return std.mem.eql(u8, task_type, "local_agent") or std.mem.eql(u8, task_type, "local_workflow");
}

fn terminalTaskPatch(frame: std.json.ObjectMap) bool {
    const patch = rpc.lookup(frame, "patch") orelse return false;
    if (patch != .object) return false;
    const status = stringMember(patch.object, "status") orelse return false;
    for ([_][]const u8{ "completed", "failed", "stopped", "killed" }) |terminal| {
        if (std.mem.eql(u8, status, terminal)) return true;
    }
    return false;
}

fn cancelled(frame: std.json.ObjectMap) bool {
    const reason = stringMember(frame, "terminal_reason") orelse return false;
    return std.mem.eql(u8, reason, "aborted_streaming") or std.mem.eql(u8, reason, "aborted_tools");
}

fn maxTurns(frame: std.json.ObjectMap) bool {
    if (stringMember(frame, "subtype")) |subtype| {
        if (std.mem.eql(u8, subtype, "error_max_turns")) return true;
    }
    if (stringMember(frame, "terminal_reason")) |reason| {
        if (std.mem.eql(u8, reason, "max_turns")) return true;
    }
    return false;
}

fn failed(frame: std.json.ObjectMap) bool {
    if (maxTurns(frame)) return false;
    if (rpc.lookup(frame, "is_error")) |flag| {
        if (flag == .bool and flag.bool) return true;
    }
    const subtype = stringMember(frame, "subtype") orelse return true;
    return !std.mem.eql(u8, subtype, "success");
}

fn deltaText(delta: std.json.ObjectMap, key: []const u8) ?[]const u8 {
    const value = rpc.lookup(delta, key) orelse return "";
    return if (value == .string) value.string else null;
}

fn everyItemIsAString(listed: std.json.Array) bool {
    for (listed.items) |entry| {
        if (entry == .null) continue;
        if (entry != .string) return false;
    }
    return true;
}

fn stopReason(frame: std.json.ObjectMap) []const u8 {
    if (stringMember(frame, "terminal_reason")) |reason| return reason;
    if (stringMember(frame, "stop_reason")) |reason| return reason;
    return "completed";
}

const testing = std.testing;

fn observeText(reducer: *Reducer, arena: std.mem.Allocator, text: []const u8) !void {
    const message = try rpc.parseMessage(arena, text, null);
    try reducer.observe(message);
}

fn startedModels(reducer: *Reducer, arena: std.mem.Allocator) ![]const []const u8 {
    var models = std.ArrayList([]const u8).empty;
    for (reducer.envelopes.items) |envelope| {
        const kind = envelope.object.get("type").?;
        if (!std.mem.eql(u8, kind.string, "run.started")) continue;
        try models.append(arena, envelope.object.get("payload").?.object.get("model_id").?.string);
    }
    return models.items;
}

test "ids are allocated from one counter and the submission reuses the message id" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try reducer.submit("turn-1");
    try observeText(&reducer, arena.allocator(),
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );

    try testing.expectEqualStrings("message-1", reducer.run.?.submission_id);
    try testing.expectEqualStrings("message-1", reducer.run.?.message_id);
    try testing.expectEqualStrings("run-2", reducer.run.?.id);
    try testing.expectEqualStrings("event-3", reducer.envelopes.items[0].object.get("id").?.string);
}

test "a run reports the model captured at submit, not the one init later published" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try reducer.submit("turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-a","tools":[],"uuid":"i1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
    );

    try reducer.submit("turn-2");
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-b","tools":[],"uuid":"i2"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e2","user_message_uuid":"turn-2"}
    );

    const models = try startedModels(&reducer, scratch);
    try testing.expectEqual(@as(usize, 2), models.len);
    try testing.expectEqualStrings("claude-test", models[0]);
    try testing.expectEqualStrings("model-a", models[1]);
}

test "a pending run's init is not adopted until the run starts" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try reducer.submit("turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-a","tools":[],"uuid":"i1"}
    );
    try testing.expectEqualStrings("claude-test", reducer.current_model);

    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    try testing.expectEqualStrings("model-a", reducer.current_model);
}

fn toolSources(reducer: *Reducer, arena: std.mem.Allocator) ![]const []const u8 {
    var sources = std.ArrayList([]const u8).empty;
    for (reducer.envelopes.items) |envelope| {
        const kind = envelope.object.get("type").?;
        if (!std.mem.eql(u8, kind.string, "action.call.requested")) continue;
        const payload = envelope.object.get("payload").?.object;
        const source = payload.get("source") orelse std.json.Value{ .string = "" };
        try sources.append(arena, source.string);
    }
    return sources.items;
}

test "a call is attributed to the harness only when init advertised the tool" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try reducer.submit("turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-a","tools":["Bash","mcp__files__read"],"mcp_servers":[{"name":"files"}],"uuid":"i1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"},{"type":"tool_use","id":"t2","name":"Read"},{"type":"tool_use","id":"t3","name":"mcp__files__read"}]},"uuid":"a1"}
    );

    const sources = try toolSources(&reducer, scratch);
    try testing.expectEqual(@as(usize, 3), sources.len);
    try testing.expectEqualStrings(native_source, sources[0]);
    try testing.expectEqualStrings("", sources[1]);
    try testing.expectEqualStrings("", sources[2]);
}

test "a provided tool is listed under its own name, owned by the opener also after a compaction, and the server that carries it is not a source" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{ .responder = "host", .provided = &.{"echo"} });
    reducer.open();
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-a","tools":["Bash","mcp__oxap__echo","mcp__oxap__other","mcp__files__read"],"mcp_servers":[{"name":"oxap","source":"sdk"},{"name":"files"}],"uuid":"i1"}
    );
    try testing.expectEqual(@as(usize, 1), reducer.servers.items.len);
    try testing.expectEqualStrings("files", reducer.servers.items[0]);
    const served = (try reducer.listTools()).?;
    try testing.expectEqual(@as(usize, 4), served.len);
    try testing.expectEqualStrings("echo", served[1].name);
    try testing.expectEqualStrings(native_source, served[1].source);
    try testing.expectEqualStrings("host", served[1].owner);
    try testing.expectEqualStrings("mcp__oxap__other", served[2].name);
    try testing.expectEqualStrings(harness_owner, served[2].owner);
    try testing.expectEqualStrings(harness_owner, served[0].owner);
    var compact_arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer compact_arena.deinit();
    const compacted = try reducer.compactInto(&compact_arena);
    try testing.expectEqualStrings("echo", compacted.catalog.items[1].name);
    try testing.expectEqualStrings("host", compacted.catalog.items[1].owner);
    try testing.expectEqualStrings(harness_owner, compacted.catalog.items[0].owner);

    var plain = Reducer.init(&arena, .{});
    plain.open();
    try observeText(&plain, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-a","tools":["mcp__oxap__echo"],"mcp_servers":[{"name":"oxap"}],"uuid":"i2"}
    );
    try testing.expectEqual(@as(usize, 1), plain.servers.items.len);
    const unprovided = (try plain.listTools()).?;
    try testing.expectEqualStrings("mcp__oxap__echo", unprovided[0].name);
    try testing.expectEqualStrings(harness_owner, unprovided[0].owner);
}

test "a provided tool keeps its name over a same-named native tool whichever init lists first or if it lists neither, and the run's tool choice names it bare" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    for ([_][]const u8{
        \\{"type":"system","session_id":"s","subtype":"init","model":"m","tools":["Lookup","mcp__oxap__Lookup"],"mcp_servers":[{"name":"oxap"}],"uuid":"i1"}
        ,
        \\{"type":"system","session_id":"s","subtype":"init","model":"m","tools":["mcp__oxap__Lookup","Lookup"],"mcp_servers":[{"name":"oxap"}],"uuid":"i1"}
        ,
        \\{"type":"system","session_id":"s","subtype":"init","model":"m","tools":[],"uuid":"i1"}
        ,
    }) |init| {
        var reducer = Reducer.init(&arena, .{ .responder = "host", .provided = &.{"Lookup"} });
        reducer.open();
        try observeText(&reducer, scratch, init);
        const served = (try reducer.listTools()).?;
        try testing.expectEqual(@as(usize, 1), served.len);
        try testing.expectEqualStrings("Lookup", served[0].name);
        try testing.expectEqualStrings("host", served[0].owner);
    }

    var chosen = Reducer.init(&arena, .{ .responder = "host", .provided = &.{"echo"} });
    chosen.open();
    try chosen.submit("turn-1");
    chosen.policy = .{ .allowed = &.{"echo"} };
    try observeText(&chosen, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    try testing.expect(!chosen.excludes("mcp__oxap__echo"));
    try testing.expect(chosen.excludes("Bash"));
}

fn emittedTypes(reducer: *Reducer, arena: std.mem.Allocator) ![]const []const u8 {
    var kinds = std.ArrayList([]const u8).empty;
    for (reducer.envelopes.items) |envelope| {
        try kinds.append(arena, envelope.object.get("type").?.string);
    }
    return kinds.items;
}

test "a user frame the harness did not attribute to a human settles nothing" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try reducer.submit("turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"user","session_id":"s","origin":{},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"out"}]},"uuid":"u1"}
    );

    const kinds = try emittedTypes(&reducer, scratch);
    try testing.expectEqual(@as(usize, 3), kinds.len);
    try testing.expectEqualStrings("action.call.started", kinds[2]);
}

test "a delta echoing another submission is not attributed to this run" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try reducer.submit("turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"mine"}},"uuid":"e2","user_message_uuid":"turn-1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"theirs"}},"uuid":"e3","user_message_uuid":"turn-9"}
    );

    const kinds = try emittedTypes(&reducer, scratch);
    try testing.expectEqual(@as(usize, 2), kinds.len);
    try testing.expectEqualStrings("content.delta", kinds[1]);
}

fn startedRun(reducer: *Reducer, arena: std.mem.Allocator, uuid: []const u8) !void {
    try reducer.submit(uuid);
    const text = try std.fmt.allocPrint(arena,
        \\{{"type":"stream_event","session_id":"s","event":{{"type":"message_start"}},"uuid":"e","user_message_uuid":"{s}"}}
    , .{uuid});
    try observeText(reducer, arena, text);
}

fn gateRequest(reducer: *Reducer, arena: std.mem.Allocator, extra: []const u8) !void {
    const text = try std.fmt.allocPrint(arena,
        \\{{"type":"control_request","request_id":"ask-1","request":{{"subtype":"can_use_tool","tool_use_id":"t1","tool_name":"Bash","input":{{"command":"ls"}}{s}}}}}
    , .{extra});
    try observeText(reducer, arena, text);
}

fn firstPayload(reducer: *Reducer, kind: []const u8) ?std.json.ObjectMap {
    for (reducer.envelopes.items) |envelope| {
        if (std.mem.eql(u8, envelope.object.get("type").?.string, kind)) {
            return envelope.object.get("payload").?.object;
        }
    }
    return null;
}

test "a permission ask outside an owned run opens no gate" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try gateRequest(&reducer, scratch, "");
    try testing.expectEqual(@as(usize, 0), reducer.envelopes.items.len);
    try testing.expectEqual(@as(?[]const u8, null), reducer.pendingInteraction());
    try testing.expect(reducer.unusable);

    var pending = Reducer.init(&arena, .{});
    pending.open();
    try pending.submit("turn-1");
    try gateRequest(&pending, scratch, "");
    try testing.expectEqual(@as(usize, 0), pending.envelopes.items.len);
    try testing.expectEqual(@as(?[]const u8, null), pending.pendingInteraction());
    try testing.expect(pending.unusable);
    try testing.expect(pending.run == null);
}

test "the harness names the gate when it can, and the reducer names it when it cannot" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var named = Reducer.init(&arena, .{});
    named.open();
    try startedRun(&named, scratch, "turn-1");
    try gateRequest(&named, scratch,
        \\,"title":"Run a command","decision_reason":"outside the workspace"
    );
    const named_payload = firstPayload(&named, "user.input.requested").?;
    try testing.expectEqualStrings("Run a command", named_payload.get("title").?.string);
    try testing.expectEqualStrings("outside the workspace", named_payload.get("description").?.string);

    var bare = Reducer.init(&arena, .{});
    bare.open();
    try startedRun(&bare, scratch, "turn-1");
    try gateRequest(&bare, scratch, "");
    const bare_payload = firstPayload(&bare, "user.input.requested").?;
    try testing.expectEqualStrings("Use Bash", bare_payload.get("title").?.string);
    try testing.expectEqual(@as(?std.json.Value, null), bare_payload.get("description"));
}

test "the permission ask names the tool call the run announced" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var named = Reducer.init(&arena, .{});
    named.open();
    try startedRun(&named, scratch, "turn-1");
    try observeText(&named, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]},"uuid":"a1"}
    );
    const requested = firstPayload(&named, "action.call.requested").?;
    const call = requested.get("tool_call_id").?.string;
    try gateRequest(&named, scratch, "");
    const ask = firstPayload(&named, "user.input.requested").?;
    try testing.expectEqualStrings(call, ask.get("tool_call_id").?.string);
    for (named.envelopes.items) |envelope| {
        if (!std.mem.eql(u8, envelope.object.get("type").?.string, "user.input.requested")) continue;
        try testing.expectEqualStrings(call, envelope.object.get("tool_call_id").?.string);
    }

    var unannounced = Reducer.init(&arena, .{});
    unannounced.open();
    try startedRun(&unannounced, scratch, "turn-1");
    try gateRequest(&unannounced, scratch, "");
    const bare = firstPayload(&unannounced, "user.input.requested").?;
    try testing.expectEqual(@as(?std.json.Value, null), bare.get("tool_call_id"));
    for (unannounced.envelopes.items) |envelope| {
        if (!std.mem.eql(u8, envelope.object.get("type").?.string, "user.input.requested")) continue;
        try testing.expectEqual(@as(?std.json.Value, null), envelope.object.get("tool_call_id"));
    }
}

test "a gate is resolved once, whatever the second answer says" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try gateRequest(&reducer, scratch, "");
    const pending = reducer.pendingInteraction().?;
    try reducer.resolve(pending, .allow);
    const settled = reducer.envelopes.items.len;

    try testing.expectEqual(@as(?[]const u8, null), reducer.pendingInteraction());
    try reducer.resolve(pending, .deny);
    try testing.expectEqual(settled, reducer.envelopes.items.len);
}

fn failureCodeOf(reducer: *Reducer) ?[]const u8 {
    const payload = firstPayload(reducer, "run.failed") orelse return null;
    return payload.get("error").?.object.get("code").?.string;
}

test "a failure names the terminal reason when the subtype says success" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var reasoned = Reducer.init(&arena, .{});
    reasoned.open();
    try startedRun(&reasoned, scratch, "turn-1");
    try observeText(&reasoned, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","is_error":true,"terminal_reason":"aborted_budget","user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expectEqualStrings("claude_aborted_budget", failureCodeOf(&reasoned).?);

    var subtyped = Reducer.init(&arena, .{});
    subtyped.open();
    try startedRun(&subtyped, scratch, "turn-1");
    try observeText(&subtyped, scratch,
        \\{"type":"result","session_id":"s","subtype":"error_during_execution","is_error":true,"terminal_reason":"aborted_budget","user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expectEqualStrings("claude_error_during_execution", failureCodeOf(&subtyped).?);

    var api = Reducer.init(&arena, .{});
    api.open();
    try startedRun(&api, scratch, "turn-1");
    try observeText(&api, scratch,
        \\{"type":"result","session_id":"s","subtype":"error_during_execution","is_error":true,"api_error_status":429,"user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expectEqualStrings("claude_api_429", failureCodeOf(&api).?);
}

test "a terminal naming another submission settles nothing" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"theirs","user_message_uuid":"turn-9","uuid":"r1"}
    );
    try testing.expectEqual(@as(?std.json.ObjectMap, null), firstPayload(&reducer, "run.completed"));

    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"mine","user_message_uuid":"turn-1","uuid":"r2"}
    );
    try testing.expectEqualStrings("mine", firstPayload(&reducer, "run.completed").?.get("final_response").?.object.get("content").?.string);
}

test "a call still open when the run settles is cancelled before the terminal" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"done","user_message_uuid":"turn-1","uuid":"r1"}
    );

    const kinds = try emittedTypes(&reducer, scratch);
    try testing.expectEqual(@as(usize, 5), kinds.len);
    try testing.expectEqualStrings("action.call.cancelled", kinds[3]);
    try testing.expectEqualStrings("run.completed", kinds[4]);
}

test "a transport that dies before the run starts settles nothing" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();

    var pending = Reducer.init(&arena, .{});
    pending.open();
    try pending.submit("turn-1");
    try pending.transportFailed("the test closed the transport");
    try testing.expectEqual(@as(usize, 0), pending.envelopes.items.len);

    var running = Reducer.init(&arena, .{});
    running.open();
    try startedRun(&running, arena.allocator(), "turn-1");
    try running.transportFailed("the test closed the transport");
    try testing.expectEqualStrings("run.failed", running.envelopes.items[1].object.get("type").?.string);
}

fn childRun(reducer: *Reducer, arena: std.mem.Allocator, task_type: []const u8) !void {
    reducer.open();
    try startedRun(reducer, arena, "turn-1");
    const started = try std.fmt.allocPrint(arena,
        \\{{"type":"system","session_id":"s","subtype":"task_started","description":"a child","task_id":"task-1","task_type":"{s}","uuid":"t1"}}
    , .{task_type});
    try observeText(reducer, arena, started);
    try observeText(reducer, arena,
        \\{"type":"result","session_id":"s","subtype":"success","result":"spawned","user_message_uuid":"turn-1","queued_turn_count":0,"uuid":"r1"}
    );
}

test "a terminal carries the cost the harness reported, and none when it reported none" {
    var priced = std.heap.ArenaAllocator.init(testing.allocator);
    defer priced.deinit();
    var reducer = Reducer.init(&priced, .{});
    reducer.open();
    try startedRun(&reducer, priced.allocator(), "turn-1");
    try observeText(&reducer, priced.allocator(),
        \\{"type":"result","session_id":"s","subtype":"success","result":"done","total_cost_usd":0.0001,"user_message_uuid":"turn-1","queued_turn_count":0,"uuid":"r1"}
    );
    const terminal = reducer.envelopes.items[reducer.envelopes.items.len - 1].object;
    const extensions = terminal.get("extensions") orelse return error.NoExtensions;
    const carried = extensions.object.get(cost_extension) orelse return error.NoCost;
    try testing.expect(carried.object.get("total_cost_usd") != null);
    try testing.expectEqual(@as(usize, 1), carried.object.count());

    var cached = std.heap.ArenaAllocator.init(testing.allocator);
    defer cached.deinit();
    var counted = Reducer.init(&cached, .{});
    counted.open();
    try startedRun(&counted, cached.allocator(), "turn-1");
    try observeText(&counted, cached.allocator(),
        \\{"type":"result","session_id":"s","subtype":"success","result":"done","num_turns":3,"usage":{"input_tokens":7,"output_tokens":5,"cache_read_input_tokens":715,"cache_creation_input_tokens":0},"total_cost_usd":0.0001,"user_message_uuid":"turn-1","queued_turn_count":0,"uuid":"r1"}
    );
    const reported = counted.envelopes.items[counted.envelopes.items.len - 1].object.get("extensions").?.object.get(cost_extension).?.object;
    try testing.expectEqual(@as(i64, 3), reported.get("num_turns").?.integer);
    try testing.expectEqual(@as(i64, 715), reported.get("cache_read_input_tokens").?.integer);
    try testing.expectEqual(@as(i64, 0), reported.get("cache_creation_input_tokens").?.integer);

    var free = std.heap.ArenaAllocator.init(testing.allocator);
    defer free.deinit();
    var silent = Reducer.init(&free, .{});
    silent.open();
    try startedRun(&silent, free.allocator(), "turn-1");
    try observeText(&silent, free.allocator(),
        \\{"type":"result","session_id":"s","subtype":"success","result":"done","user_message_uuid":"turn-1","queued_turn_count":0,"uuid":"r1"}
    );
    const quiet = silent.envelopes.items[silent.envelopes.items.len - 1].object;
    try testing.expect(quiet.get("extensions") == null);
}

test "a terminal carries the structured output the harness reported, and none for a null" {
    var shaped = std.heap.ArenaAllocator.init(testing.allocator);
    defer shaped.deinit();
    var reducer = Reducer.init(&shaped, .{});
    reducer.open();
    try startedRun(&reducer, shaped.allocator(), "turn-1");
    try observeText(&reducer, shaped.allocator(),
        \\{"type":"result","session_id":"s","subtype":"success","result":"done","total_cost_usd":0.0001,"structured_output":{"findings":[{"line":3}]},"user_message_uuid":"turn-1","queued_turn_count":0,"uuid":"r1"}
    );
    const terminal = reducer.envelopes.items[reducer.envelopes.items.len - 1].object;
    const extensions = terminal.get("extensions") orelse return error.NoExtensions;
    const carried = extensions.object.get(structured_output_extension) orelse return error.NoStructuredOutput;
    const findings = carried.object.get("findings") orelse return error.NoFindings;
    try testing.expectEqual(@as(usize, 1), findings.array.items.len);
    try testing.expect(extensions.object.get(cost_extension) != null);

    var nulled = std.heap.ArenaAllocator.init(testing.allocator);
    defer nulled.deinit();
    var silent = Reducer.init(&nulled, .{});
    silent.open();
    try startedRun(&silent, nulled.allocator(), "turn-1");
    try observeText(&silent, nulled.allocator(),
        \\{"type":"result","session_id":"s","subtype":"success","result":"done","structured_output":null,"user_message_uuid":"turn-1","queued_turn_count":0,"uuid":"r1"}
    );
    const quiet = silent.envelopes.items[silent.envelopes.items.len - 1].object;
    try testing.expect(quiet.get("extensions") == null);
}

test "a local child holds the terminal until it settles" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});

    try childRun(&reducer, scratch, "local_agent");
    try testing.expectEqual(@as(usize, 1), reducer.envelopes.items.len);

    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"task_notification","output_file":"/out","summary":"done","task_id":"task-1","status":"completed","uuid":"t2"}
    );
    try testing.expectEqual(@as(usize, 2), reducer.envelopes.items.len);
    try testing.expectEqualStrings("run.completed", reducer.envelopes.items[1].object.get("type").?.string);
}

test "a child of another kind holds nothing" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var reducer = Reducer.init(&arena, .{});

    try childRun(&reducer, arena.allocator(), "remote_agent");
    try testing.expectEqual(@as(usize, 2), reducer.envelopes.items.len);
    try testing.expectEqualStrings("run.completed", reducer.envelopes.items[1].object.get("type").?.string);
}

test "a patch that is not terminal leaves the child running" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});

    try childRun(&reducer, scratch, "local_workflow");
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"task_updated","task_id":"task-1","patch":{"status":"running"},"uuid":"t2"}
    );
    try testing.expectEqual(@as(usize, 1), reducer.envelopes.items.len);

    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"task_updated","task_id":"task-1","patch":{"status":"killed"},"uuid":"t3"}
    );
    try testing.expectEqual(@as(usize, 2), reducer.envelopes.items.len);
}

test "an idle session publishes a terminal its children are still holding" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});

    try childRun(&reducer, scratch, "local_agent");
    try testing.expectEqual(@as(usize, 1), reducer.envelopes.items.len);

    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"session_state_changed","state":"busy","uuid":"s1"}
    );
    try testing.expectEqual(@as(usize, 1), reducer.envelopes.items.len);

    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"session_state_changed","state":"idle","uuid":"s2"}
    );
    try testing.expectEqual(@as(usize, 2), reducer.envelopes.items.len);
    try testing.expectEqualStrings("run.completed", reducer.envelopes.items[1].object.get("type").?.string);
}

fn advertise(reducer: *Reducer, arena: std.mem.Allocator) !void {
    reducer.open();
    try observeText(reducer, arena,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-a","uuid":"i1","mcp_servers":[{"name":"files__nested"},{"name":"files"}],"tools":["Bash","mcp__files__read","mcp__files__nested__read","mcp__filesXread","mcp__absent__ghost","Bash"]}
    );
}

fn callEachTool(reducer: *Reducer, arena: std.mem.Allocator) !void {
    try startedRun(reducer, arena, "turn-1");
    try observeText(reducer, arena,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"},{"type":"tool_use","id":"t2","name":"mcp__files__read"},{"type":"tool_use","id":"t3","name":"mcp__files__nested__read"},{"type":"tool_use","id":"t4","name":"mcp__filesXread"},{"type":"tool_use","id":"t5","name":"mcp__absent__ghost"}]},"uuid":"a1"}
    );
}

test "a tool's source is the longest server namespace its name matches" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});

    try advertise(&reducer, scratch);
    const served = (try reducer.listTools()).?;
    try testing.expectEqual(@as(usize, 5), served.len);

    try callEachTool(&reducer, scratch);
    const sources = try toolSources(&reducer, scratch);
    try testing.expectEqual(@as(usize, 5), sources.len);
    try testing.expectEqualStrings(native_source, sources[0]);
    try testing.expectEqualStrings("mcp:files", sources[1]);
    try testing.expectEqualStrings("mcp:files__nested", sources[2]);
    try testing.expectEqualStrings(native_source, sources[3]);
    try testing.expectEqualStrings(native_source, sources[4]);
}

test "a catalog nobody has served attributes only what the endpoint owns" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});

    reducer.open();
    try testing.expectEqual(@as(?[]const CatalogEntry, null), try reducer.listTools());

    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-a","uuid":"i1","mcp_servers":[{"name":"files__nested"},{"name":"files"}],"tools":["Bash","mcp__files__read","mcp__files__nested__read","mcp__filesXread","mcp__absent__ghost","Bash"]}
    );
    try callEachTool(&reducer, scratch);

    const sources = try toolSources(&reducer, scratch);
    try testing.expectEqualStrings(native_source, sources[0]);
    try testing.expectEqualStrings("", sources[1]);
    try testing.expectEqualStrings("", sources[2]);
    try testing.expectEqualStrings(native_source, sources[3]);
    try testing.expectEqualStrings(native_source, sources[4]);
}

fn failureMessageOf(reducer: *Reducer) ?[]const u8 {
    const payload = firstPayload(reducer, "run.failed") orelse return null;
    return payload.get("error").?.object.get("message").?.string;
}

test "a tool lifecycle the oracle refuses fails the run here too" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var duplicated = Reducer.init(&arena, .{});
    duplicated.open();
    try startedRun(&duplicated, scratch, "turn-1");
    try observeText(&duplicated, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    try observeText(&duplicated, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a2"}
    );
    const after_duplicate = try emittedTypes(&duplicated, scratch);
    try testing.expectEqual(@as(usize, 5), after_duplicate.len);
    try testing.expectEqualStrings("action.call.cancelled", after_duplicate[3]);
    try testing.expectEqualStrings("run.failed", after_duplicate[4]);
    try testing.expectEqualStrings("claude_tool_lifecycle", failureCodeOf(&duplicated).?);
    try testing.expectEqualStrings("duplicate tool call", failureMessageOf(&duplicated).?);

    var unmatched = Reducer.init(&arena, .{});
    unmatched.open();
    try startedRun(&unmatched, scratch, "turn-1");
    try observeText(&unmatched, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"nobody","content":"out"}]},"uuid":"u1"}
    );
    try testing.expectEqualStrings("unmatched tool completion", failureMessageOf(&unmatched).?);

    var twice = Reducer.init(&arena, .{});
    twice.open();
    try startedRun(&twice, scratch, "turn-1");
    try observeText(&twice, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    try observeText(&twice, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"out"}]},"uuid":"u1"}
    );
    try observeText(&twice, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"out"}]},"uuid":"u2"}
    );
    try testing.expectEqualStrings("unmatched tool completion", failureMessageOf(&twice).?);
}

test "a completion for an earlier run's call is ignored, not refused" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
    );
    const settled = reducer.envelopes.items.len;

    try startedRun(&reducer, scratch, "turn-2");
    try observeText(&reducer, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"late"}]},"uuid":"u1"}
    );
    try testing.expectEqual(settled + 1, reducer.envelopes.items.len);
    try testing.expectEqual(@as(?[]const u8, null), failureMessageOf(&reducer));
}

test "a failure message joins every error the harness reported" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var many = Reducer.init(&arena, .{});
    many.open();
    try startedRun(&many, scratch, "turn-1");
    try observeText(&many, scratch,
        \\{"type":"result","session_id":"s","subtype":"error_during_execution","is_error":true,"errors":["first","second"],"user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expectEqualStrings("first; second", failureMessageOf(&many).?);

    var status = Reducer.init(&arena, .{});
    status.open();
    try startedRun(&status, scratch, "turn-1");
    try observeText(&status, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","is_error":true,"api_error_status":503,"user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expectEqualStrings("API error (HTTP 503)", failureMessageOf(&status).?);

    var bare = Reducer.init(&arena, .{});
    bare.open();
    try startedRun(&bare, scratch, "turn-1");
    try observeText(&bare, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","is_error":true,"user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expectEqualStrings("unknown error", failureMessageOf(&bare).?);
}

test "a call the failed run left open is not swept into the next run" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"nobody","content":"out"}]},"uuid":"u1"}
    );
    try testing.expectEqualStrings("action.call.cancelled", reducer.envelopes.items[3].object.get("type").?.string);
    try testing.expectEqualStrings("run.failed", reducer.envelopes.items[4].object.get("type").?.string);
    const refused_at = reducer.envelopes.items.len;

    try startedRun(&reducer, scratch, "turn-2");
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"two","user_message_uuid":"turn-2","uuid":"r1"}
    );

    const kinds = try emittedTypes(&reducer, scratch);
    try testing.expectEqual(refused_at + 2, kinds.len);
    try testing.expectEqualStrings("run.started", kinds[refused_at]);
    try testing.expectEqualStrings("run.completed", kinds[refused_at + 1]);
}

test "a session the harness broke admits nothing further" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var reducer = Reducer.init(&arena, .{});
    reducer.open();
    try startedRun(&reducer, scratch, "turn-1");
    try reducer.transportFailed("the test closed the transport");
    const settled = reducer.envelopes.items.len;

    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-b","tools":[],"uuid":"i1"}
    );
    try testing.expectEqualStrings("model-b", reducer.current_model);

    try testing.expectError(error.SessionClosed, reducer.submit("turn-2"));
    try testing.expect(reducer.run == null);

    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"two","user_message_uuid":"turn-2","uuid":"r1"}
    );
    try testing.expectEqual(settled, reducer.envelopes.items.len);
}

test "a reverse control request the adapter does not own is external activity" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var running = Reducer.init(&arena, .{});
    running.open();
    try startedRun(&running, scratch, "turn-1");
    try observeText(&running, scratch,
        \\{"type":"control_request","request_id":"c1","request":{"subtype":"hook_callback"}}
    );
    try testing.expectEqualStrings("claude_external_activity", failureCodeOf(&running).?);
    try testing.expectEqualStrings("reverse control request \"hook_callback\"", failureMessageOf(&running).?);

    var idle = Reducer.init(&arena, .{});
    idle.open();
    try observeText(&idle, scratch,
        \\{"type":"control_request","request_id":"c1","request":{"subtype":"hook_callback"}}
    );
    try testing.expectEqual(@as(usize, 0), idle.envelopes.items.len);
    try testing.expect(idle.unusable);
}

test "a gate the CLI withdraws resolves as cancelled and releases the run" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try gateRequest(&reducer, scratch, "");
    const opened = reducer.envelopes.items.len;

    try observeText(&reducer, scratch,
        \\{"type":"control_cancel_request","request_id":"other"}
    );
    try testing.expectEqual(opened, reducer.envelopes.items.len);

    try observeText(&reducer, scratch,
        \\{"type":"control_cancel_request","request_id":"ask-1"}
    );
    const kinds = try emittedTypes(&reducer, scratch);
    try testing.expectEqual(opened + 2, kinds.len);
    try testing.expectEqualStrings("user.input.resolved", kinds[opened]);
    try testing.expectEqualStrings("run.status.updated", kinds[opened + 1]);
    try testing.expectEqualStrings("cancelled", reducer.envelopes.items[opened].object.get("payload").?.object.get("status").?.string);
    try testing.expectEqual(@as(?[]const u8, null), reducer.pendingInteraction());
}

test "a delta whose member is absent emits an empty part the oracle omits" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var absent = Reducer.init(&arena, .{});
    absent.open();
    try startedRun(&absent, scratch, "turn-1");
    try observeText(&absent, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"content_block_delta","delta":{"type":"text_delta"}},"uuid":"e2"}
    );
    try testing.expectEqualStrings("", firstPayload(&absent, "content.delta").?.get("part").?.object.get("text").?.string);

    var wrong_type = Reducer.init(&arena, .{});
    wrong_type.open();
    try startedRun(&wrong_type, scratch, "turn-1");
    try observeText(&wrong_type, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":7}},"uuid":"e2"}
    );
    try testing.expectEqual(@as(?std.json.ObjectMap, null), firstPayload(&wrong_type, "content.delta"));
}

test "a failed run leaves neither its children nor its gate to the next one" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var orphaned_child = Reducer.init(&arena, .{});
    orphaned_child.open();
    try startedRun(&orphaned_child, scratch, "turn-1");
    try observeText(&orphaned_child, scratch,
        \\{"type":"system","session_id":"s","subtype":"task_started","description":"a child","task_id":"task-1","task_type":"local_agent","uuid":"t1"}
    );
    try observeText(&orphaned_child, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"nobody","content":"out"}]},"uuid":"u1"}
    );
    try testing.expectEqualStrings("claude_tool_lifecycle", failureCodeOf(&orphaned_child).?);

    try startedRun(&orphaned_child, scratch, "turn-2");
    try observeText(&orphaned_child, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"two","user_message_uuid":"turn-2","uuid":"r1"}
    );
    const kinds = try emittedTypes(&orphaned_child, scratch);
    try testing.expectEqualStrings("run.completed", kinds[kinds.len - 1]);

    var orphaned_gate = Reducer.init(&arena, .{});
    orphaned_gate.open();
    try startedRun(&orphaned_gate, scratch, "turn-1");
    try gateRequest(&orphaned_gate, scratch, "");
    try observeText(&orphaned_gate, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"nobody","content":"out"}]},"uuid":"u1"}
    );
    try startedRun(&orphaned_gate, scratch, "turn-2");
    try testing.expectEqual(@as(?[]const u8, null), orphaned_gate.pendingInteraction());

    const before = orphaned_gate.envelopes.items.len;
    try observeText(&orphaned_gate, scratch,
        \\{"type":"control_cancel_request","request_id":"ask-1"}
    );
    try testing.expectEqual(before, orphaned_gate.envelopes.items.len);
}

test "a broken session still adopts what it is told while idle" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-a","tools":[],"uuid":"i1"}
    );
    try reducer.transportFailed("the test closed the transport");
    const settled = reducer.envelopes.items.len;

    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-b","tools":[],"uuid":"i2"}
    );
    try testing.expectEqualStrings("model-b", reducer.current_model);
    try testing.expectEqual(settled, reducer.envelopes.items.len);
}

test "a submission arriving under a live run is refused, not substituted" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try reducer.submit("turn-1");
    try testing.expectError(error.RunActive, reducer.submit("turn-2"));
    try testing.expectEqualStrings("turn-1", reducer.run.?.submission_uuid);

    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    try testing.expectError(error.RunActive, reducer.submit("turn-2"));
    try testing.expectEqual(@as(usize, 1), reducer.envelopes.items.len);

    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
    );
    try reducer.submit("turn-2");
    try testing.expectEqualStrings("turn-2", reducer.run.?.submission_uuid);
}

test "a call with no input still carries the member the schema requires" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    const requested = firstPayload(&reducer, "action.call.requested").?;
    const arguments = requested.get("arguments_json").?;
    try testing.expectEqual(std.json.Value{ .null = {} }, arguments);
}

test "a terminal omits a duration the oracle would not have sent" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var instant = Reducer.init(&arena, .{});
    instant.open();
    try startedRun(&instant, scratch, "turn-1");
    try observeText(&instant, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"one","duration_ms":0,"user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expectEqual(@as(?std.json.Value, null), firstPayload(&instant, "run.completed").?.get("duration_ms"));

    var measured = Reducer.init(&arena, .{});
    measured.open();
    try startedRun(&measured, scratch, "turn-1");
    try observeText(&measured, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"one","duration_ms":130,"user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expectEqual(@as(i64, 130), firstPayload(&measured, "run.completed").?.get("duration_ms").?.integer);
}

test "replay stops at the frame that failed the run" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try reducer.submit("turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"nobody","content":"out"}]},"uuid":"u1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-b","tools":[],"uuid":"i1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );

    try testing.expectEqualStrings("claude_tool_lifecycle", failureCodeOf(&reducer).?);
    try testing.expectEqualStrings("claude-test", reducer.current_model);
}

test "a tool block the harness left nameless fails the run rather than emitting a name the schema forbids" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1"}]},"uuid":"a1"}
    );
    try testing.expectEqual(@as(?std.json.ObjectMap, null), firstPayload(&reducer, "action.call.requested"));
    const settlement = firstPayload(&reducer, "run.failed").?;
    try testing.expectEqualStrings("claude_tool_lifecycle", settlement.get("error").?.object.get("code").?.string);
}

test "a user frame whose content is not a block list is skipped whole" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    try testing.expect(firstPayload(&reducer, "action.call.requested") != null);

    try observeText(&reducer, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[7,{"type":"tool_result","tool_use_id":"t1","content":"out"}]},"uuid":"u1"}
    );
    try testing.expectEqual(@as(?std.json.ObjectMap, null), firstPayload(&reducer, "action.call.completed"));
    try testing.expectEqual(@as(?std.json.ObjectMap, null), firstPayload(&reducer, "run.failed"));

    try observeText(&reducer, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"out","is_error":"yes"}]},"uuid":"u2"}
    );
    try testing.expectEqual(@as(?std.json.ObjectMap, null), firstPayload(&reducer, "action.call.completed"));

    try observeText(&reducer, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"out"}]},"uuid":"u3"}
    );
    try testing.expect(firstPayload(&reducer, "action.call.completed") != null);
}

test "a number outside i64 is dropped rather than converted" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var map: std.json.ObjectMap = .empty;
    try map.put(scratch, "huge", .{ .float = 1e300 });
    try map.put(scratch, "tiny", .{ .float = -1e300 });
    try map.put(scratch, "nan", .{ .float = std.math.nan(f64) });
    try map.put(scratch, "fits", .{ .float = 12.5 });
    try map.put(scratch, "exact", .{ .integer = std.math.maxInt(i64) });

    try testing.expectEqual(@as(?i64, null), integerMember(map, "huge"));
    try testing.expectEqual(@as(?i64, null), integerMember(map, "tiny"));
    try testing.expectEqual(@as(?i64, null), integerMember(map, "nan"));
    try testing.expectEqual(@as(?i64, 12), integerMember(map, "fits"));
    try testing.expectEqual(@as(?i64, std.math.maxInt(i64)), integerMember(map, "exact"));
}

test "a null tool input reaches the prompt as the literal the oracle keeps" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"control_request","request_id":"ask-1","request":{"subtype":"can_use_tool","tool_use_id":"t1","tool_name":"Bash","input":null}}
    );
    const asked = firstPayload(&reducer, "user.input.requested").?;
    const question = asked.get("questions").?.array.items[0].object;
    try testing.expectEqualStrings("Bash null", question.get("prompt").?.string);

    var absent = Reducer.init(&arena, .{});
    absent.open();
    try startedRun(&absent, scratch, "turn-2");
    try observeText(&absent, scratch,
        \\{"type":"control_request","request_id":"ask-2","request":{"subtype":"can_use_tool","tool_use_id":"t2","tool_name":"Bash","input":{"a":1}}}
    );
    const shaped = firstPayload(&absent, "user.input.requested").?;
    try testing.expectEqualStrings("Bash {\"a\":1}", shaped.get("questions").?.array.items[0].object.get("prompt").?.string);
}

test "a served catalog outlives the init that replaces it" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"init","session_id":"s","model":"model-a","tools":["Bash","Read"],"uuid":"i1"}
    );
    const served = (try reducer.listTools()).?;
    try testing.expectEqual(@as(usize, 2), served.len);
    try testing.expectEqualStrings("Bash", served[0].name);
    try testing.expectEqualStrings("Read", served[1].name);

    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"init","session_id":"s","model":"model-a","tools":["Grep","Edit"],"uuid":"i2"}
    );
    try testing.expectEqualStrings("Bash", served[0].name);
    try testing.expectEqualStrings("Read", served[1].name);

    const reserved = (try reducer.listTools()).?;
    try testing.expectEqualStrings("Grep", reserved[0].name);
}

test "a negative duration is omitted rather than emitted past the schema floor" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"x","user_message_uuid":"turn-1","uuid":"r1","duration_ms":-5}
    );
    const completed = firstPayload(&reducer, "run.completed").?;
    try testing.expectEqual(@as(?std.json.Value, null), completed.get("duration_ms"));

    var positive = Reducer.init(&arena, .{});
    positive.open();
    try startedRun(&positive, scratch, "turn-2");
    try observeText(&positive, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"x","user_message_uuid":"turn-2","uuid":"r2","duration_ms":5}
    );
    try testing.expectEqual(@as(i64, 5), firstPayload(&positive, "run.completed").?.get("duration_ms").?.integer);
}

test "a token count is emitted unsigned the way the oracle emits it" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-1","uuid":"r1","usage":{"input_tokens":9223372036854775807,"output_tokens":1,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}
    );
    const usage = firstPayload(&reducer, "run.completed").?.get("usage").?.object;
    try testing.expectEqual(@as(i64, std.math.maxInt(i64)), usage.get("input_tokens").?.integer);
    try testing.expectEqualStrings("9223372036854775808", usage.get("total_tokens").?.number_string);

    var negative = Reducer.init(&arena, .{});
    negative.open();
    try startedRun(&negative, scratch, "turn-2");
    try observeText(&negative, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-2","uuid":"r2","usage":{"input_tokens":-1,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}
    );
    const wrapped = firstPayload(&negative, "run.completed").?.get("usage").?.object;
    try testing.expectEqualStrings("18446744073709551615", wrapped.get("input_tokens").?.number_string);
    try testing.expectEqualStrings("18446744073709551615", wrapped.get("total_tokens").?.number_string);
    try testing.expectEqual(@as(i64, 0), wrapped.get("output_tokens").?.integer);
}

test "core usage carries the cache counts and totals only when both are reported" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var both = Reducer.init(&arena, .{});
    both.open();
    try startedRun(&both, scratch, "turn-1");
    try observeText(&both, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-1","uuid":"r1","usage":{"input_tokens":7,"output_tokens":5,"cache_read_input_tokens":715,"cache_creation_input_tokens":0}}
    );
    const reported = firstPayload(&both, "run.completed").?.get("usage").?.object;
    try testing.expectEqual(@as(i64, 715), reported.get("cache_read_input_tokens").?.integer);
    try testing.expectEqual(@as(i64, 0), reported.get("cache_write_input_tokens").?.integer);
    try testing.expectEqual(@as(i64, 727), reported.get("total_tokens").?.integer);

    var half = Reducer.init(&arena, .{});
    half.open();
    try startedRun(&half, scratch, "turn-2");
    try observeText(&half, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-2","uuid":"r2","usage":{"input_tokens":7,"output_tokens":5,"cache_read_input_tokens":715}}
    );
    const partial = firstPayload(&half, "run.completed").?.get("usage").?.object;
    try testing.expectEqual(@as(i64, 715), partial.get("cache_read_input_tokens").?.integer);
    try testing.expectEqual(@as(?std.json.Value, null), partial.get("cache_write_input_tokens"));
    try testing.expectEqual(@as(?std.json.Value, null), partial.get("total_tokens"));
}

test "a delta member is folded and a null one is empty rather than dropped" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","uuid":"d1","event":{"type":"content_block_delta","delta":{"type":"text_delta","TEXT":"hi"}}}
    );
    const delta = firstPayload(&reducer, "content.delta").?;
    try testing.expectEqualStrings("hi", delta.get("part").?.object.get("text").?.string);

    var empty = Reducer.init(&arena, .{});
    empty.open();
    try startedRun(&empty, scratch, "turn-2");
    try observeText(&empty, scratch,
        \\{"type":"stream_event","session_id":"s","uuid":"d2","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":null}}}
    );
    try testing.expect(firstPayload(&empty, "content.delta") != null);
}

test "a null among the errors joins as an empty string" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"error_during_execution","is_error":true,"user_message_uuid":"turn-1","uuid":"r1","errors":["a",null]}
    );
    const settlement = firstPayload(&reducer, "run.failed").?;
    try testing.expectEqualStrings("a; ", settlement.get("error").?.object.get("message").?.string);
}

test "the three shapes a harness writes as null follow what the oracle decodes" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t0","name":null}]},"uuid":"a0"}
    );
    const settlement = firstPayload(&reducer, "run.failed").?;
    try testing.expectEqualStrings("claude_tool_lifecycle", settlement.get("error").?.object.get("code").?.string);

    var second = Reducer.init(&arena, .{});
    second.open();
    try startedRun(&second, scratch, "turn-2");
    try observeText(&second, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    try observeText(&second, scratch,
        \\{"type":"user","session_id":"s","origin":null,"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":null}]},"uuid":"u1"}
    );
    const completed = firstPayload(&second, "action.call.completed").?;
    try testing.expectEqualStrings("", completed.get("result").?.string);
}

test "a folded member name is read the way the oracle reads a struct tag" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"init","SESSION_ID":"s","MODEL":"model-b","TOOLS":["Bash"],"uuid":"i1"}
    );
    try testing.expectEqualStrings("model-b", reducer.current_model);
    try testing.expectEqual(@as(usize, 1), reducer.catalog.items.len);
    try testing.expectEqualStrings("Bash", reducer.catalog.items[0].name);

    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","MESSAGE":{"MODEL":"model-b","CONTENT":[{"TYPE":"tool_use","ID":"t1","NAME":"Bash"}]},"uuid":"a1"}
    );
    const requested = firstPayload(&reducer, "action.call.requested").?;
    try testing.expectEqualStrings("Bash", requested.get("name").?.string);

    try observeText(&reducer, scratch,
        \\{"type":"user","session_id":"s","MESSAGE":{"ROLE":"user","CONTENT":[{"TYPE":"tool_result","TOOL_USE_ID":"t1","CONTENT":"out"}]},"uuid":"u1"}
    );
    try testing.expect(firstPayload(&reducer, "action.call.completed") != null);
    try testing.expectEqual(@as(?std.json.ObjectMap, null), firstPayload(&reducer, "run.failed"));

    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","SUBTYPE":"success","TERMINAL_REASON":"completed","RESULT":"one","USER_MESSAGE_UUID":"turn-1","DURATION_MS":12,"uuid":"r1"}
    );
    const completed = firstPayload(&reducer, "run.completed").?;
    try testing.expectEqual(@as(i64, 12), completed.get("duration_ms").?.integer);
    try testing.expectEqualStrings("one", completed.get("final_response").?.object.get("content").?.string);
    try testing.expectEqualStrings("completed", completed.get("stop_reason").?.string);
}

test "a settled run leaves neither its gates nor its children behind" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"task_started","task_id":"k1","description":"d","uuid":"t1","session_id":"s"}
    );
    try gateRequest(&reducer, scratch, "");
    try testing.expect(reducer.children.items.len > 0);
    try testing.expect(reducer.gates.items.len > 0);

    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expectEqual(@as(usize, 0), reducer.children.items.len);
    try testing.expectEqual(@as(usize, 0), reducer.gates.items.len);
}

test "a task holds the session past its run until the turn its end starts settles" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();
    try testing.expect(reducer.holdsWork());

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"task_started","task_id":"k1","task_type":"local_bash","description":"d","uuid":"t1","session_id":"s"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expect(reducer.run == null);
    try testing.expect(reducer.holdsWork());

    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"task_notification","output_file":"/out","summary":"done","task_id":"k1","status":"completed","uuid":"t2"}
    );
    try testing.expect(reducer.holdsWork());
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"told","origin":{"kind":"task-notification"},"uuid":"r2"}
    );
    try testing.expect(!reducer.holdsWork());
}

test "a terminal task update ends a task and an idle report then frees the session" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"task_started","task_id":"k1","task_type":"local_bash","description":"d","uuid":"t1","session_id":"s"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"task_updated","task_id":"k1","patch":{"status":"running"},"uuid":"t2"}
    );
    try testing.expect(reducer.holdsWork());
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"task_updated","task_id":"k1","patch":{"status":"killed"},"uuid":"t3"}
    );
    try testing.expect(reducer.holdsWork());
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"session_state_changed","state":"idle","uuid":"t4"}
    );
    try testing.expect(!reducer.holdsWork());
}

test "a CronCreate call, a subagent's included, holds the session for its life" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    for ([_][]const u8{ "null", "\"call-1\"" }) |parent| {
        var reducer = Reducer.init(&arena, .{});
        reducer.open();
        try startedRun(&reducer, scratch, "turn-1");
        const frame = try std.fmt.allocPrint(scratch,
            \\{{"type":"assistant","session_id":"s","parent_tool_use_id":{s},"message":{{"model":"model-a","content":[{{"type":"tool_use","id":"c1","name":"CronCreate","input":{{"cron":"* * * * *","prompt":"p"}}}}]}},"uuid":"a1"}}
        , .{parent});
        try observeText(&reducer, scratch, frame);
        try observeText(&reducer, scratch,
            \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
        );
        try testing.expect(reducer.run == null);
        try testing.expect(reducer.holdsWork());
        try observeText(&reducer, scratch,
            \\{"type":"system","session_id":"s","subtype":"session_state_changed","state":"idle","uuid":"t4"}
        );
        try testing.expect(reducer.holdsWork());
    }
}

test "a settled turn that scheduled nothing frees the session" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();
    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"CronList","input":{}}]},"uuid":"a1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expect(!reducer.holdsWork());
}

test "an init outside a pending run is adopted when it arrives" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try observeText(&reducer, arena.allocator(),
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-a","tools":[],"uuid":"i1"}
    );
    try testing.expectEqualStrings("model-a", reducer.current_model);
}

test "a run that starts before any init frame, with no configured model, names none" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{ .model = "" });
    reducer.open();

    try reducer.submit("turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );

    const started = reducer.envelopes.items[0].object.get("payload").?.object;
    try testing.expectEqualStrings("run.started", reducer.envelopes.items[0].object.get("type").?.string);
    try testing.expect(started.get("model_id") == null);

    var named = Reducer.init(&arena, .{ .model = "model-a" });
    named.open();
    try named.submit("turn-1");
    try observeText(&named, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    try testing.expectEqualStrings("model-a", named.envelopes.items[0].object.get("payload").?.object.get("model_id").?.string);
}

fn playIdentity(arena: *std.heap.ArenaAllocator, identity: Identity, options: Options) !Reducer {
    const scratch = arena.allocator();
    var reducer = Reducer.init(arena, options);
    reducer.open();
    try reducer.submitAs("turn-1", identity);
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","terminal_reason":"completed","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
    );
    return reducer;
}

fn envelopeIDs(reducer: *Reducer, scratch: std.mem.Allocator) ![]const []const u8 {
    var ids = std.ArrayList([]const u8).empty;
    for (reducer.envelopes.items) |envelope| {
        try ids.append(scratch, envelope.object.get("id").?.string);
    }
    return ids.items;
}

test "an injected run id takes the place of the minted one without taking its letter" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();

    var minted = try playIdentity(&arena, .{}, .{});
    const minted_ids = try envelopeIDs(&minted, scratch);

    var injected = try playIdentity(&arena, .{ .run_id = "01JB0RUN", .submission_id = "01JB0SUB" }, .{});
    const injected_ids = try envelopeIDs(&injected, scratch);

    try testing.expectEqualStrings("run.started", minted.envelopes.items[0].object.get("type").?.string);
    try testing.expectEqualStrings("run-2", minted.envelopes.items[0].object.get("run_id").?.string);
    try testing.expectEqualStrings("01JB0RUN", injected.envelopes.items[0].object.get("run_id").?.string);

    try testing.expectEqual(minted_ids.len, injected_ids.len);
    for (minted_ids, injected_ids) |mint, inject| {
        try testing.expectEqualStrings(mint, inject);
    }
    for (injected.envelopes.items) |envelope| {
        try testing.expectEqualStrings("01JB0RUN", envelope.object.get("run_id").?.string);
    }
}

fn callingRun(arena: *std.heap.ArenaAllocator, options: Options) !Reducer {
    const scratch = arena.allocator();
    var reducer = Reducer.init(arena, options);
    reducer.open();
    try reducer.submit("turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"assistant","message":{"id":"msg_1","model":"claude-sonnet-4-5","content":[{"type":"tool_use","id":"toolu_01","name":"Bash","input":{"command":"touch /tmp/x"}}],"stop_reason":null,"usage":{"input_tokens":7}},"parent_tool_use_id":null,"session_id":"s","uuid":"a1","user_message_uuid":"turn-1"}
    );
    return reducer;
}

fn providedRun(arena: *std.heap.ArenaAllocator, tool_use_id: []const u8, policy: ToolPolicy) !Reducer {
    const scratch = arena.allocator();
    var reducer = Reducer.init(arena, .{ .responder = "host", .provided = &.{"echo"} });
    reducer.open();
    try reducer.submit("turn-1");
    reducer.policy = policy;
    try observeText(&reducer, scratch,
        \\{"type":"stream_event","session_id":"s","event":{"type":"message_start"},"uuid":"e1","user_message_uuid":"turn-1"}
    );
    const frame = try std.fmt.allocPrint(scratch, "{{\"type\":\"assistant\",\"message\":{{\"id\":\"msg_1\",\"model\":\"m\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"{s}\",\"name\":\"mcp__oxap__echo\",\"input\":{{\"text\":\"hi\"}}}}]}},\"parent_tool_use_id\":null,\"session_id\":\"s\",\"uuid\":\"a1\",\"user_message_uuid\":\"turn-1\"}}", .{tool_use_id});
    try observeText(&reducer, scratch, frame);
    return reducer;
}

fn answerFor(reducer: *Reducer, arm: ?CallArm) CallAnswer {
    const requested = firstPayload(reducer, "action.call.requested").?;
    return .{
        .interaction_id = requested.get("interaction_id").?.string,
        .run_id = requested.get("run_id").?.string,
        .tool_call_id = requested.get("tool_call_id").?.string,
        .requested_by = endpoint_id,
        .responded_by = "host",
        .arm = arm,
        .stated = .{ .string = "hi back" },
        .request_id = "resolve-1",
    };
}

test "a provided call is requested of the opener, and its resolutions are refused by rank, acknowledged once and settled once" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var reducer = try providedRun(&arena, "toolu_p", .{});
    const requested = firstPayload(&reducer, "action.call.requested").?;
    try testing.expectEqualStrings("echo", requested.get("name").?.string);
    try testing.expectEqualStrings("host", requested.get("execution_owner").?.string);
    try testing.expectEqualStrings(native_source, requested.get("source").?.string);
    try testing.expectEqual(@as(usize, 0), countKind(&reducer, "action.call.started"));
    try testing.expectEqualStrings(requested.get("interaction_id").?.string, reducer.pendingInteraction().?);

    var stranger = answerFor(&reducer, .result);
    stranger.interaction_id = "interaction-none";
    try testing.expectEqualStrings("unknown_interaction", (try reducer.resolveCall(stranger)).refused.reason);
    try testing.expectEqualStrings("unknown_interaction", (try reducer.resolveCall(answerFor(&reducer, null))).refused.reason);
    var foreign = answerFor(&reducer, .result);
    foreign.responded_by = "someone";
    try testing.expectEqualStrings("wrong_responder", (try reducer.resolveCall(foreign)).refused.reason);

    try testing.expectEqual(@as(?[]const u8, null), (try reducer.resolveCall(answerFor(&reducer, .started))).accepted);
    try testing.expectEqual(@as(usize, 1), countKind(&reducer, "action.call.started"));
    try testing.expectEqualStrings("repeated_acknowledgement", (try reducer.resolveCall(answerFor(&reducer, .started))).refused.reason);
    try testing.expectEqualStrings("toolu_p", (try reducer.resolveCall(answerFor(&reducer, .result))).accepted.?);
    try testing.expectEqual(@as(usize, 1), countKind(&reducer, "action.call.completed"));
    try testing.expectEqual(@as(usize, 1), countKind(&reducer, "action.call.started"));
    try testing.expectEqual(@as(?[]const u8, null), reducer.pendingInteraction());
    const settled = (try reducer.resolveCall(answerFor(&reducer, .failure))).refused;
    try testing.expectEqualStrings("already_resolved", settled.reason);
    try testing.expect(settled.settlement_id.len > 0);

    try observeText(&reducer, arena.allocator(),
        \\{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_p","type":"tool_result","content":"hi back"}]},"parent_tool_use_id":null,"session_id":"s","uuid":"u1"}
    );
    try testing.expectEqual(@as(usize, 1), countKind(&reducer, "action.call.completed"));
    try testing.expectEqual(@as(usize, 0), countKind(&reducer, "action.call.failed"));
}

test "a provided call the CLI settles before any resolution is cancelled, as is one a run leaves open, and both stay resolved after a compaction" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var reducer = try providedRun(&arena, "toolu_p", .{});
    try observeText(&reducer, arena.allocator(),
        \\{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_p","type":"tool_result","content":"MCP tool call timed out","is_error":true}]},"parent_tool_use_id":null,"session_id":"s","uuid":"u1"}
    );
    try testing.expectEqual(@as(usize, 0), countKind(&reducer, "action.call.failed"));
    try testing.expectEqual(@as(usize, 1), countKind(&reducer, "action.call.cancelled"));
    const timed_out = (try reducer.resolveCall(answerFor(&reducer, .result))).refused;
    try testing.expectEqualStrings("already_resolved", timed_out.reason);
    try testing.expectEqualStrings(settlementOf(&reducer, "action.call.cancelled"), timed_out.settlement_id);

    var open_arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer open_arena.deinit();
    var left = try providedRun(&open_arena, "toolu_q", .{});
    try observeText(&left, open_arena.allocator(),
        \\{"type":"result","subtype":"success","session_id":"s","result":"ok","user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expectEqual(@as(usize, 1), countKind(&left, "action.call.cancelled"));
    const answer = answerFor(&left, .result);
    left.envelopes.clearRetainingCapacity();
    var compact_arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer compact_arena.deinit();
    var compacted = try left.compactInto(&compact_arena);
    const late = (try compacted.resolveCall(answer)).refused;
    try testing.expectEqualStrings("already_resolved", late.reason);
    try testing.expect(late.settlement_id.len > 0);
}

fn settlementOf(reducer: *Reducer, kind: []const u8) []const u8 {
    for (reducer.envelopes.items) |envelope| {
        if (std.mem.eql(u8, envelope.object.get("type").?.string, kind)) return envelope.object.get("id").?.string;
    }
    return "";
}

test "a provided call the run's tool_choice excludes is never requested of the opener, and its tool_result settles nothing" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var reducer = try providedRun(&arena, "toolu_x", .{ .disallowed = &.{"echo"} });
    try observeText(&reducer, arena.allocator(),
        \\{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_x","type":"tool_result","content":"echo is excluded by this run's tool_choice","is_error":true}]},"parent_tool_use_id":null,"session_id":"s","uuid":"u1"}
    );
    try testing.expect(reducer.pendingInteraction() == null);
    try testing.expect(reducer.providedCall("toolu_x") == null);
    for (reducer.envelopes.items) |envelope| {
        const kind = envelope.object.get("type").?.string;
        try testing.expect(!std.mem.startsWith(u8, kind, "action.call."));
        try testing.expect(!std.mem.eql(u8, kind, "run.failed"));
        if (envelope.object.get("payload").?.object.get("status")) |status| try testing.expect(!std.mem.eql(u8, status.string, "waiting_for_input"));
    }
}

fn citedBy(reducer: *Reducer, kind: []const u8, member: []const u8) ?[]const u8 {
    for (reducer.envelopes.items) |envelope| {
        if (!std.mem.eql(u8, envelope.object.get("type").?.string, kind)) continue;
        const cited = envelope.object.get("payload").?.object.get(member) orelse continue;
        return cited.string;
    }
    return null;
}

test "the endpoint an action call names as its requester is the one the caller supplied" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();

    var stock = try callingRun(&arena, .{});
    try testing.expectEqualStrings(endpoint_id, citedBy(&stock, "action.call.requested", "requested_by") orelse return error.NoActionCall);

    var supplied = try callingRun(&arena, .{ .endpoint = "oxap.agent-control" });
    try testing.expectEqualStrings("oxap.agent-control", citedBy(&supplied, "action.call.requested", "requested_by") orelse return error.NoActionCall);
}

test "the revision every envelope cites is the one the caller supplied" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();

    const stock = try callingRun(&arena, .{});
    for (stock.envelopes.items) |envelope| {
        try testing.expectEqualStrings(capability_revision, envelope.object.get("capability_revision").?.string);
    }

    var supplied = try callingRun(&arena, .{ .revision = "oxap-core-v1" });
    try testing.expect(supplied.envelopes.items.len > 1);
    for (supplied.envelopes.items) |envelope| {
        try testing.expectEqualStrings("oxap-core-v1", envelope.object.get("capability_revision").?.string);
    }
    try testing.expect(citedBy(&supplied, "run.failed", "error") == null);
}

test "reducers drawing on one shared counter never mint the same id" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var counter: usize = 0;

    var first = try callingRun(&arena, .{ .counter = &counter });
    var second = try callingRun(&arena, .{ .counter = &counter });
    const first_ids = try envelopeIDs(&first, arena.allocator());
    const second_ids = try envelopeIDs(&second, arena.allocator());
    for (first_ids) |mine| {
        for (second_ids) |theirs| try testing.expect(!std.mem.eql(u8, mine, theirs));
    }
    try testing.expect(!std.mem.eql(u8, first.envelopes.items[0].object.get("run_id").?.string, second.envelopes.items[0].object.get("run_id").?.string));
    try testing.expectEqual(@as(usize, 0), first.ids);
}

fn fixedClock() i64 {
    return 1_700_000_000_123;
}

test "a supplied clock stamps every time the run reports" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var reducer = try callingRun(&arena, .{ .now_ms = fixedClock });

    for (reducer.envelopes.items) |envelope| {
        try testing.expectEqual(@as(i64, 1_700_000_000_123), envelope.object.get("timestamp_ms").?.integer);
    }
    try testing.expectEqual(@as(i64, 1_700_000_000_123), firstPayload(&reducer, "run.started").?.get("started_at_ms").?.integer);
}

test "the run that starts is recorded against the submission that asked for it" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try reducer.submit("turn-1");
    try testing.expectEqual(@as(?Started, null), reducer.started);
    try observeText(&reducer, arena.allocator(),
        \\{"type":"result","session_id":"s","subtype":"success","result":"at once","user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expect(reducer.run == null);
    try testing.expectEqualStrings("turn-1", reducer.started.?.submission_uuid);
    try testing.expectEqualStrings(reducer.envelopes.items[0].object.get("run_id").?.string, reducer.started.?.run_id);
}

test "a gate is pending only within the run that opened it, and is found by the ask that raised it" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();

    try startedRun(&reducer, scratch, "turn-1");
    try gateRequest(&reducer, scratch, "");
    const interaction = reducer.gateFor("ask-1").?;
    try testing.expect(reducer.gatePending(interaction));
    try testing.expectEqual(@as(?[]const u8, null), reducer.gateFor("ask-9"));

    try observeText(&reducer, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"nobody","content":"out"}]},"uuid":"u1"}
    );
    try testing.expect(!reducer.gatePending(interaction));
    try testing.expectEqual(@as(?[]const u8, null), reducer.gateFor("ask-1"));
}

fn settledSession(arena: *std.heap.ArenaAllocator) !Reducer {
    const scratch = arena.allocator();
    var reducer = Reducer.init(arena, .{ .model = "" });
    reducer.open();
    try observeText(&reducer, scratch,
        \\{"type":"system","session_id":"s","subtype":"init","model":"model-a","uuid":"i1","mcp_servers":[{"name":"files"},{"name":"idle"}],"tools":["Bash","mcp__files__read"]}
    );
    _ = try reducer.listTools();
    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    try gateRequest(&reducer, scratch, "");
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
    );
    reducer.envelopes.clearRetainingCapacity();
    return reducer;
}

test "a compacted reducer keeps what later runs and state consult and none of what the settled run held" {
    var source = std.heap.ArenaAllocator.init(testing.allocator);
    var reducer = try settledSession(&source);
    const ids_before = reducer.ids;
    const cursor_before = reducer.last_sequence;

    var target = std.heap.ArenaAllocator.init(testing.allocator);
    defer target.deinit();
    var kept = try reducer.compactInto(&target);
    source.deinit();

    try testing.expectEqual(ids_before, kept.ids);
    try testing.expect(cursor_before > 0);
    try testing.expectEqual(cursor_before, kept.last_sequence);
    try testing.expectEqualStrings("s", kept.native_session_id);
    try testing.expectEqualStrings("model-a", kept.current_model);
    try testing.expectEqual(@as(usize, 0), kept.gates.items.len);
    try testing.expectEqual(@as(usize, 1), kept.tools.items.len);
    try testing.expectEqualStrings("t1", kept.tools.items[0].native_id);
    try testing.expectEqual(@as(usize, 2), kept.servers.items.len);
    try testing.expectEqualStrings("idle", kept.servers.items[1]);

    const scratch = target.allocator();
    try startedRun(&kept, scratch, "turn-2");
    try observeText(&kept, scratch,
        \\{"type":"user","session_id":"s","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"late"}]},"uuid":"u1"}
    );
    try testing.expectEqual(@as(?std.json.ObjectMap, null), firstPayload(&kept, "run.failed"));
    try observeText(&kept, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t2","name":"mcp__files__read"}]},"uuid":"a2"}
    );
    try testing.expectEqualStrings("mcp:files", firstPayload(&kept, "action.call.requested").?.get("source").?.string);
    try testing.expectEqualStrings("model-a", firstPayload(&kept, "run.started").?.get("model_id").?.string);
    try observeText(&kept, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a3"}
    );
    try testing.expectEqualStrings("duplicate tool call", firstPayload(&kept, "run.failed").?.get("error").?.object.get("message").?.string);
}

test "compaction refuses a reducer with a run in flight or envelopes not yet drained" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var target = std.heap.ArenaAllocator.init(testing.allocator);
    defer target.deinit();

    var reducer = Reducer.init(&arena, .{});
    reducer.open();
    try startedRun(&reducer, arena.allocator(), "turn-1");
    try testing.expectError(error.ReducerBusy, reducer.compactInto(&target));

    try observeText(&reducer, arena.allocator(),
        \\{"type":"result","session_id":"s","subtype":"success","result":"one","user_message_uuid":"turn-1","uuid":"r1"}
    );
    try testing.expect(reducer.run == null);
    try testing.expectError(error.ReducerBusy, reducer.compactInto(&target));
}

fn compactProbe(allocator: std.mem.Allocator, reducer: *const Reducer) !void {
    var target = std.heap.ArenaAllocator.init(allocator);
    defer target.deinit();
    _ = try reducer.compactInto(&target);
}

test "compaction frees what it built when any allocation fails" {
    var source = std.heap.ArenaAllocator.init(testing.allocator);
    defer source.deinit();
    const reducer = try settledSession(&source);
    try testing.checkAllAllocationFailures(std.heap.smp_allocator, compactProbe, .{&reducer});
}

test "a policy-denied call still open when the child dies settles refused_by_policy before the run fails" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();
    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"assistant","session_id":"s","message":{"model":"model-a","content":[{"type":"tool_use","id":"t1","name":"Bash"}]},"uuid":"a1"}
    );
    try reducer.refusedByPolicy("t1");
    try reducer.transportFailed("the child exited");
    const kinds = try emittedTypes(&reducer, scratch);
    try testing.expectEqualStrings("action.call.failed", kinds[kinds.len - 2]);
    try testing.expectEqualStrings("run.failed", kinds[kinds.len - 1]);
    const settled = reducer.envelopes.items[kinds.len - 2].object.get("payload").?.object.get("error").?.object;
    try testing.expectEqualStrings(refused_by_policy, settled.get("code").?.string);
}

test "a tagged reducer mints turn ids no other session or process repeats, and an untagged one keeps the corpus's turn-N" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    var plain = Reducer.init(&arena, .{});
    try std.testing.expectEqualStrings("turn-1", try plain.mintTurn());
    var first = Reducer.init(&arena, .{ .turn_tag = 0xabc });
    var second = Reducer.init(&arena, .{ .turn_tag = 0xdef });
    const a = try first.mintTurn();
    const b = try second.mintTurn();
    try std.testing.expectEqualStrings("turn-0000000000000abc-1", a);
    try std.testing.expect(!std.mem.eql(u8, a, b));
}

fn envelopeKinds(reducer: *Reducer, arena: std.mem.Allocator) ![]const []const u8 {
    var kinds = std.ArrayList([]const u8).empty;
    for (reducer.envelopes.items) |envelope| try kinds.append(arena, envelope.object.get("type").?.string);
    return kinds.items;
}

fn countKind(reducer: *Reducer, kind: []const u8) usize {
    var count: usize = 0;
    for (reducer.envelopes.items) |envelope| {
        if (std.mem.eql(u8, envelope.object.get("type").?.string, kind)) count += 1;
    }
    return count;
}

test "a compacting status before the echo starts the run and opens its compaction, and its result ends it completed" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();
    try reducer.submit("turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"status","status":"compacting","session_id":"s","uuid":"st1"}
    );
    const opened = try envelopeKinds(&reducer, scratch);
    try testing.expectEqual(@as(usize, 2), opened.len);
    try testing.expectEqualStrings("run.started", opened[0]);
    try testing.expectEqualStrings("run.compaction.started", opened[1]);
    try testing.expectEqualStrings("threshold", firstPayload(&reducer, "run.compaction.started").?.get("reason").?.string);
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"status","status":null,"compact_result":"success","session_id":"s","uuid":"st2"}
    );
    const ended = firstPayload(&reducer, "run.compaction.ended").?;
    try testing.expectEqualStrings("completed", ended.get("outcome").?.string);
    try testing.expectEqualStrings(firstPayload(&reducer, "run.compaction.started").?.get("compaction_id").?.string, ended.get("compaction_id").?.string);
    try testing.expect(ended.get("error") == null);
}

test "a failed compaction carries the CLI's error" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();
    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"status","status":"compacting","session_id":"s","uuid":"st1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"status","status":null,"compact_result":"failed","compact_error":"API Error: 400 refused","session_id":"s","uuid":"st2"}
    );
    const ended = firstPayload(&reducer, "run.compaction.ended").?;
    try testing.expectEqualStrings("failed", ended.get("outcome").?.string);
    try testing.expectEqualStrings("claude_compaction_failed", ended.get("error").?.object.get("code").?.string);
    try testing.expectEqualStrings("API Error: 400 refused", ended.get("error").?.object.get("message").?.string);
}

test "a compaction the CLI never reports ends failed just before the terminal" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();
    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"status","status":"compacting","session_id":"s","uuid":"st1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"success","is_error":false,"terminal_reason":"completed","result":"done","user_message_uuid":"turn-1","uuid":"r1"}
    );
    const kinds = try envelopeKinds(&reducer, scratch);
    try testing.expectEqualStrings("run.compaction.ended", kinds[kinds.len - 2]);
    try testing.expectEqualStrings("run.completed", kinds[kinds.len - 1]);
    const ended = firstPayload(&reducer, "run.compaction.ended").?;
    try testing.expectEqualStrings("failed", ended.get("outcome").?.string);
    try testing.expectEqualStrings("claude_compaction_unreported", ended.get("error").?.object.get("code").?.string);
}

test "a cancelled run ends its open compaction cancelled" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();
    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"status","status":"compacting","session_id":"s","uuid":"st1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"result","session_id":"s","subtype":"error_during_execution","is_error":true,"terminal_reason":"aborted_streaming","user_message_uuid":"turn-1","uuid":"r1"}
    );
    const kinds = try envelopeKinds(&reducer, scratch);
    try testing.expectEqualStrings("run.cancelled", kinds[kinds.len - 1]);
    const ended = firstPayload(&reducer, "run.compaction.ended").?;
    try testing.expectEqualStrings("cancelled", ended.get("outcome").?.string);
    try testing.expect(ended.get("error") == null);
}

test "a compact boundary ends a compaction no status settled, and a repeated compacting status opens one" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const scratch = arena.allocator();
    var reducer = Reducer.init(&arena, .{});
    reducer.open();
    try startedRun(&reducer, scratch, "turn-1");
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"status","status":"compacting","session_id":"s","uuid":"st1"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"status","status":"compacting","session_id":"s","uuid":"st2"}
    );
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"status","status":"requesting","session_id":"s","uuid":"st3"}
    );
    try testing.expectEqual(@as(usize, 0), countKind(&reducer, "run.compaction.ended"));
    try observeText(&reducer, scratch,
        \\{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto","pre_tokens":38},"session_id":"s","uuid":"cb1"}
    );
    try testing.expectEqual(@as(usize, 1), countKind(&reducer, "run.compaction.started"));
    try testing.expectEqual(@as(usize, 1), countKind(&reducer, "run.compaction.ended"));
    try testing.expectEqualStrings("completed", firstPayload(&reducer, "run.compaction.ended").?.get("outcome").?.string);
}
