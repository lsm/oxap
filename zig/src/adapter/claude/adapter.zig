const repeat = @import("repeat").repeat;
const std = @import("std");
const harness_pins = @import("harness_pins");
const builtin = @import("builtin");
const contract = @import("contract");
const oxap_types = @import("oxap_types");
const backend = @import("backend");
const session = @import("session");
const rpc = @import("rpc");
const compat = @import("compat");
const json_encode = @import("json_encode");

pub const permission_hook = @import("permission_hook.zig");
pub const native_list = @import("native_list.zig");
pub const native_read = @import("native_read.zig");
pub const endpoint_id = session.endpoint_id;
pub const capability_revision = harness_pins.claude_code_capability_revision;
pub const pinned_version = harness_pins.claude_code_endpoint_version;
pub const denied_message = "Denied by the operator";
const harness_owner = session.harness_owner;
const native_source = session.native_source;
const mcp_protocol_version = "2025-11-25";
const max_provided_tools = 64;
const image_feature = "content.image";
const max_encoded_image = 5 << 20;
const max_encoded_images = 6 << 20;
const EmptyObject = struct {};
const provided_name_limit = 64 - session.provided_prefix.len;
const provided_dialect = "https://json-schema.org/draft/2020-12/schema";
const provided_name_pattern = "^(?:[a-ln-zA-Z0-9_-][a-zA-Z0-9_-]{0,52}|m(?:[abd-zA-Z0-9_-][a-zA-Z0-9_-]{0,51})?|mc(?:[a-oq-zA-Z0-9_-][a-zA-Z0-9_-]{0,50})?|mcp(?:[a-zA-Z0-9-][a-zA-Z0-9_-]{0,49})?|mcp_(?:[a-zA-Z0-9-][a-zA-Z0-9_-]{0,48})?)$";
const provided_limits_json = std.fmt.comptimePrint("{{\"max_tools\":{d},\"name_pattern\":\"{s}\",\"schema_dialect\":\"{s}\"}}", .{ max_provided_tools, provided_name_pattern, provided_dialect });

const features = [_]contract.Feature{
    .{ .key = "protocol.initialize", .level = .emulated, .reason = "initialize control exchange at open; no capability negotiation" },
    .{ .key = "capabilities", .level = .emulated, .reason = "conservative descriptor; per-turn system/init refresh recorded as evidence" },
    .{ .key = "session.open", .level = .emulated, .reason = "process spawn + initialize; CLI session UUID observed on frames" },
    .{ .key = contract.feature_open_reopen, .level = .native, .reason = "--resume reloads the bound conversation; get_settings reports the loader model and effort, not persisted configuration" },
    .{ .key = "session.state", .level = .degraded, .reason = "reducer-owned live projection" },
    .{ .key = contract.feature_session_reasoning, .level = .native, .reason = "apply_flag_settings sets effortLevel after initialize and again between runs; low through max, and the CLI has no off or minimal level, so those are refused", .modes = &.{ contract.mode_session_open, contract.mode_session_live } },
    .{ .key = contract.feature_compaction_policy, .level = .emulated, .reason = "apply_flag_settings sets autoCompactEnabled and autoCompactWindow, at open and between runs; tokens is the window the CLI compacts within, and share is refused", .modes = &.{ contract.mode_session_open, contract.mode_session_live } },
    .{ .key = "session.message.submit", .level = .degraded, .reason = "host-minted turn uuid correlated by the user_message_uuid echo" },
    .{ .key = image_feature, .level = .native, .reason = "inline PNG, JPEG, GIF or WebP input as base64 image blocks of the user turn, up to 5 MiB of base64 an image and 6 MiB a submission; the configured model must read images" },
    .{ .key = "session.message.delivery.auto", .level = .degraded, .reason = "accepted only when the CLI session is idle" },
    .{ .key = "session.message.delivery.queue", .level = .unavailable, .reason = "queued continuation turns are not exposed in v1" },
    .{ .key = "session.message.delivery.steer", .level = .unavailable, .reason = "shouldQuery/priority are unexercised" },
    .{ .key = "run.compaction", .level = .native, .reason = "system/status compacting opens a compaction and the status carrying compact_result closes it, completed or failed with compact_error; the CLI does not say why it compacts, so the reason is threshold for an overflow too, and one still open at the terminal ends failed, or cancelled for a cancel" },
    .{ .key = "run.streaming", .level = .native, .reason = "stream_event deltas with --include-partial-messages always on" },
    .{ .key = "run.status", .level = .emulated },
    .{ .key = "run.cancel", .level = .degraded, .reason = "interrupt intent; settlement only via terminal_reason aborted_*" },
    .{ .key = "run.resume", .level = .degraded, .reason = "OXAP run resume replays the adapter journal; conversation reload uses session.open.reopen" },
    .{ .key = "run.replay", .level = .degraded, .reason = "bounded adapter journal; gaps are explicit and transcript persistence is not event replay" },
    .{ .key = "run.reconciliation", .level = .degraded, .reason = "system/init and session state frames corroborate" },
    .{ .key = "run.tool_selection", .level = .emulated, .scope = "run", .reason = "enforced per call: a PreToolUse hook, and the can_use_tool gate behind it, refuse an excluded tool before it runs and the call settles refused_by_policy; not retained past the run" },
    .{ .key = "action.tools", .level = .degraded, .reason = "tool_use/tool_result projection; started synthesized; tool_progress observed-only" },
    .{ .key = "action.tools.execute", .level = .unavailable, .reason = "the CLI executes tools internally" },
    .{ .key = contract.feature_tools_provide, .level = .native, .reason = "an SDK MCP server on the control channel lists the opener's tools for the session, and each tools/call waits for the opener's resolution", .limits_json = provided_limits_json },
    .{ .key = contract.feature_tools_list, .level = .degraded, .reason = "system/init republishes the tool and MCP server lists per turn; there is none before the first" },
    .{ .key = "action.permissions", .level = .native, .reason = "can_use_tool reverse control requests" },
    .{ .key = "user_input", .level = .native, .reason = "permission gates over the control plane" },
};

const native_sources = [_]oxap_types.ToolSourceDescriptor{
    .{ .id = native_source, .kind = "native", .display_name = "Claude Code built-in tools" },
};

pub const descriptor = contract.Descriptor{
    .endpoint = .{ .id = endpoint_id, .name = "Claude Code Adapter", .version = pinned_version, .adapter = "claude-code-stream-json" },
    .capability_revision = capability_revision,
    .features = &features,
    .sources = &native_sources,
};

const claude_levels = [_][]const u8{ "low", "medium", "high", "xhigh", "max" };

fn claudeFlags(arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure![]const u8 {
    return settingsFlags(arena, request.reasoning_level, request.compaction_policy_json, false, refusal);
}

fn settingsFlags(arena: std.mem.Allocator, reasoning_level: ?[]const u8, compaction_policy_json: ?[]const u8, live: bool, refusal: *contract.Refusal) contract.Failure![]const u8 {
    var effort: []const u8 = "";
    if (reasoning_level) |level| {
        for (claude_levels) |known| {
            if (std.mem.eql(u8, known, level)) effort = known;
        }
        if (effort.len == 0) return refusal.unsupportedField(contract.feature_session_reasoning, contract.reason_unsatisfiable, "reasoning_level");
    }
    var enabled: ?bool = null;
    var window: ?i64 = null;
    var clear_enabled = false;
    var clear_window = false;
    if (compaction_policy_json) |raw| {
        const parsed = std.json.parseFromSliceLeaky(std.json.Value, arena, raw, .{}) catch return refusal.unsupportedField(contract.feature_compaction_policy, contract.reason_unsatisfiable, "compaction_policy");
        const kind = if (parsed == .object) (if (parsed.object.get("kind")) |value| (if (value == .string) value.string else "") else "") else "";
        if (std.mem.eql(u8, kind, "off")) {
            enabled = false;
            clear_window = live;
        } else if (std.mem.eql(u8, kind, "tokens")) {
            const tokens = parsed.object.get("tokens") orelse return refusal.unsupportedField(contract.feature_compaction_policy, contract.reason_unsatisfiable, "compaction_policy");
            if (tokens != .integer) return refusal.unsupportedField(contract.feature_compaction_policy, contract.reason_unsatisfiable, "compaction_policy");
            enabled = true;
            window = tokens.integer;
        } else if (std.mem.eql(u8, kind, "auto")) {
            clear_enabled = live;
            clear_window = live;
        } else {
            return refusal.unsupportedField(contract.feature_compaction_policy, contract.reason_unsatisfiable, "compaction_policy");
        }
    }
    if (effort.len == 0 and enabled == null and !clear_enabled and !clear_window) return "";
    var out: std.Io.Writer.Allocating = .init(arena);
    var json: std.json.Stringify = .{ .writer = &out.writer };
    json.beginObject() catch return error.OutOfMemory;
    if (enabled) |value| {
        json.objectField("autoCompactEnabled") catch return error.OutOfMemory;
        json.write(value) catch return error.OutOfMemory;
    } else if (clear_enabled) {
        json.objectField("autoCompactEnabled") catch return error.OutOfMemory;
        json.write(null) catch return error.OutOfMemory;
    }
    if (window) |value| {
        json.objectField("autoCompactWindow") catch return error.OutOfMemory;
        json.write(value) catch return error.OutOfMemory;
    } else if (clear_window) {
        json.objectField("autoCompactWindow") catch return error.OutOfMemory;
        json.write(null) catch return error.OutOfMemory;
    }
    if (effort.len != 0) {
        json.objectField("effortLevel") catch return error.OutOfMemory;
        json.write(effort) catch return error.OutOfMemory;
    }
    json.endObject() catch return error.OutOfMemory;
    return out.written();
}

const decision_question = contract.Question{ .id = "decision", .kind = .single_choice, .options = &.{ "allow", "deny" } };

pub const Config = struct {
    ids: ?*contract.TaggedIds = null,
    backend: backend.Config,
    initialize_timeout_ns: u64 = 60 * std.time.ns_per_s,
    admission_timeout_ns: u64 = 10 * 60 * std.time.ns_per_s,
    control_timeout_ns: u64 = 60 * std.time.ns_per_s,
    poll_ns: u64 = 5 * std.time.ns_per_ms,
};

fn turnTag() u64 {
    var bytes: [8]u8 = undefined;
    compat.random.fillSecureBytes(&bytes);
    return std.mem.readInt(u64, &bytes, .little) | 1;
}

fn wallClock() i64 {
    return compat.time.nowMillis();
}

fn monotonic() u64 {
    return compat.time.monotonicNanos() catch 0;
}

const link_cache_ns: u64 = 10 * std.time.ns_per_s;

pub const Adapter = struct {
    allocator: std.mem.Allocator,
    config: Config,
    ids: usize = 0,
    links: ?std.heap.ArenaAllocator = null,
    link_records: std.StringHashMapUnmanaged([]const u8) = .empty,
    links_read_at: u64 = 0,

    pub fn init(allocator: std.mem.Allocator, config: Config) Adapter {
        return .{ .allocator = allocator, .config = config };
    }

    pub fn adapter(self: *Adapter) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = open, .native_list = nativeList, .native_link = nativeLink, .native_read = nativeRead } };
    }

    fn nativeLink(ptr: *anyopaque, arena: std.mem.Allocator, native_id: []const u8) std.mem.Allocator.Error![]const u8 {
        const self: *Adapter = @ptrCast(@alignCast(ptr));
        if (builtin.os.tag != .macos) return "";
        const now = monotonic();
        if (self.links == null or now -| self.links_read_at > link_cache_ns) {
            if (self.links) |*old| old.deinit();
            self.links = std.heap.ArenaAllocator.init(self.allocator);
            self.link_records = .empty;
            self.links_read_at = now;
            const kept = self.links.?.allocator();
            const home = compat.getEnvVarOwned(kept, "HOME") catch return "";
            const desktop = try std.fs.path.join(kept, &.{ home, "Library", "Application Support", "Claude", "claude-code-sessions" });
            self.link_records = try native_list.localIds(kept, desktop);
        }
        const local_id = self.link_records.get(native_id) orelse return "";
        return native_list.appLink(arena, local_id);
    }

    pub fn deinit(self: *Adapter) void {
        if (self.links) |*kept| kept.deinit();
        self.links = null;
    }

    fn nativeList(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.NativeListRequest, refusal: *contract.Refusal) contract.Failure![]const contract.NativeSession {
        const self: *Adapter = @ptrCast(@alignCast(ptr));
        _ = refusal;
        const home = compat.getEnvVarOwned(arena, "HOME") catch return &.{};
        const desktop = if (builtin.os.tag == .macos) try std.fs.path.join(arena, &.{ home, "Library", "Application Support", "Claude", "claude-code-sessions" }) else "";
        const directory = if (request.directory.len > 0) request.directory else self.config.backend.working_directory orelse "";
        return try native_list.list(arena, .{ .home = home, .desktop_sessions = desktop }, directory, request.limit);
    }

    fn nativeRead(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.NativeReadRequest, refusal: *contract.Refusal) contract.Failure![]const contract.NativeTurn {
        const self: *Adapter = @ptrCast(@alignCast(ptr));
        _ = refusal;
        const home = compat.getEnvVarOwned(arena, "HOME") catch return &.{};
        const directory = if (request.directory.len > 0) request.directory else self.config.backend.working_directory orelse "";
        return try native_read.read(arena, home, directory, request.native_id);
    }

    fn mint(self: *Adapter, allocator: std.mem.Allocator, kind: []const u8) ![]u8 {
        if (self.config.ids) |ids| return ids.mint(allocator, kind);
        self.ids += 1;
        return std.fmt.allocPrint(allocator, "{s}-{d}", .{ kind, self.ids });
    }

    fn probe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
        _ = ptr;
        _ = refusal;
        return descriptor;
    }

    fn open(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
        const self: *Adapter = @ptrCast(@alignCast(ptr));
        const opened = try Session.open(self, arena, request, refusal);
        return opened.handle();
    }
};

const Ask = struct {
    request_id: []u8,
    input_json: []u8,
    interaction_id: []u8 = &.{},

    fn deinit(self: Ask, allocator: std.mem.Allocator) void {
        allocator.free(self.request_id);
        allocator.free(self.input_json);
        allocator.free(self.interaction_id);
    }
};

const Call = struct {
    request_id: []u8,
    kind: ControlKind = .initialize,
    answered: bool = false,
    failure: ?[]u8 = null,
};

const ControlKind = enum { initialize, apply_flag_settings, get_settings, interrupt };

const HeldCall = struct {
    tool_use_id: []u8,
    request_id: []u8 = &.{},
    rpc_id: []u8 = &.{},
    reply: []u8 = &.{},

    fn deinit(self: HeldCall, allocator: std.mem.Allocator) void {
        allocator.free(self.tool_use_id);
        allocator.free(self.request_id);
        allocator.free(self.rpc_id);
        allocator.free(self.reply);
    }
};

pub const Session = struct {
    owner: *Adapter,
    gpa: std.mem.Allocator,
    id: []u8,
    participant: []u8,
    reducer_arena: *std.heap.ArenaAllocator,
    engine: backend.Backend,
    requests: usize = 0,
    asks: std.ArrayList(Ask) = .empty,
    call: ?Call = null,
    flags_json: []const u8 = "",
    reported_level: ?[]const u8 = null,
    reported_policy: ?[]const u8 = null,
    settings_arena: std.heap.ArenaAllocator,
    recovered: bool = false,
    provided: []const oxap_types.ToolDefinition = &.{},
    held: std.ArrayList(HeldCall) = .empty,

    fn open(owner: *Adapter, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!*Session {
        if (request.reopen) {
            if (!validSessionUUID(request.native_session_id)) return refusal.unsupported(contract.feature_open_reopen, contract.reason_unsatisfiable);
            if (hasSessionSelector(owner.config.backend.args)) return refusal.unsupported(contract.feature_open_reopen, contract.reason_unsatisfiable);
        }
        const flags = try claudeFlags(arena, request, refusal);
        const provided = try admitProvided(arena, request.participant, request.tools_json, refusal);
        const self = try construct(owner, arena, request, provided, refusal);
        errdefer self.destroy();
        self.control(arena, .initialize, owner.config.initialize_timeout_ns, refusal) catch |err| {
            if (request.reopen and err == error.BackendFailed) {
                refusal.feature = contract.feature_open_reopen;
                refusal.reason = contract.reason_unsatisfiable;
                return error.UnsupportedFeature;
            }
            return err;
        };
        if (flags.len != 0) {
            self.flags_json = flags;
            try self.control(arena, .apply_flag_settings, owner.config.initialize_timeout_ns, refusal);
        }
        const kept = self.settings_arena.allocator();
        if (request.reasoning_level) |level| self.reported_level = try kept.dupe(u8, level);
        if (request.compaction_policy_json) |policy| self.reported_policy = try kept.dupe(u8, policy);
        if (request.reopen) {
            try self.control(arena, .get_settings, owner.config.initialize_timeout_ns, refusal);
            if (self.engine.reducer.native_session_id.len > 0 and !std.mem.eql(u8, self.engine.reducer.native_session_id, request.native_session_id)) return refusal.fail(error.BackendFailed, "Claude Code resumed another session");
            self.recovered = true;
        }
        return self;
    }

    fn construct(owner: *Adapter, arena: std.mem.Allocator, request: contract.OpenRequest, provided: []const oxap_types.ToolDefinition, refusal: *contract.Refusal) contract.Failure!*Session {
        const gpa = owner.allocator;
        var settings = std.heap.ArenaAllocator.init(gpa);
        errdefer settings.deinit();
        const kept_tools = try settings.allocator().alloc(oxap_types.ToolDefinition, provided.len);
        const provided_names = try settings.allocator().alloc([]const u8, provided.len);
        for (provided, kept_tools, provided_names) |definition, *slot, *name| {
            slot.* = try copyDefinition(settings.allocator(), definition);
            name.* = slot.name;
        }
        const self = try gpa.create(Session);
        errdefer gpa.destroy(self);
        const id = if (request.session_id.len > 0) try gpa.dupe(u8, request.session_id) else try owner.mint(gpa, "session");
        errdefer gpa.free(id);
        const participant = try gpa.dupe(u8, request.participant);
        errdefer gpa.free(participant);
        const reducer_arena = try gpa.create(std.heap.ArenaAllocator);
        errdefer gpa.destroy(reducer_arena);
        reducer_arena.* = std.heap.ArenaAllocator.init(gpa);
        errdefer reducer_arena.deinit();
        var config = owner.config.backend;
        config.resume_session_id = if (request.reopen) request.native_session_id else "";
        config.user_settings = request.adopted;
        config.provided = provided_names;
        config.native_session_id = "";
        if (!request.reopen and !hasSessionSelector(config.args)) {
            var bytes: [16]u8 = undefined;
            compat.random.fillSecureBytes(&bytes);
            bytes[6] = (bytes[6] & 0x0f) | 0x40;
            bytes[8] = (bytes[8] & 0x3f) | 0x80;
            const hex = std.fmt.bytesToHex(bytes, .lower);
            config.native_session_id = try std.fmt.allocPrint(reducer_arena.allocator(), "{s}-{s}-{s}-{s}-{s}", .{ hex[0..8], hex[8..12], hex[12..16], hex[16..20], hex[20..32] });
        }
        const native_id = if (request.reopen) try reducer_arena.allocator().dupe(u8, request.native_session_id) else config.native_session_id;
        var engine = backend.Backend.open(reducer_arena, config, .{
            .session_id = id,
            .model = owner.config.backend.model,
            .responder = participant,
            .endpoint = endpoint_id,
            .revision = capability_revision,
            .counter = &owner.ids,
            .tagged = owner.config.ids,
            .now_ms = wallClock,
            .turn_tag = turnTag(),
            .provided = provided_names,
        }) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            const message = try std.fmt.allocPrint(arena, "the claude child could not start: {s}", .{@errorName(err)});
            return refusal.fail(error.BackendFailed, message);
        };
        engine.reducer.native_session_id = native_id;
        engine.reducer.saved = request.reopen;
        self.* = .{
            .owner = owner,
            .gpa = gpa,
            .id = id,
            .participant = participant,
            .reducer_arena = reducer_arena,
            .engine = engine,
            .settings_arena = settings,
            .provided = kept_tools,
        };
        return self;
    }

    fn handle(self: *Session) contract.Session {
        return .{ .ptr = self, .vtable = &vtable };
    }

    const vtable = contract.Session.VTable{
        .id = idOf,
        .native_id = nativeId,
        .state = state,
        .submit = submit,
        .resolve = resolve,
        .cancel = cancel,
        .pump = pump,
        .drain = drain,
        .readable = readable,
        .activity = activity,
        .live_work = liveWork,
        .close = close,
        .tools = tools,
        .update_settings = updateSettings,
        .resolve_call = resolveCall,
    };

    fn updateSettings(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.SessionSettingsUpdateRequest, refusal: *contract.Refusal) contract.Failure!contract.Updated {
        const self = cast(ptr);
        try contract.refuseUnadvertisedLiveSettings(descriptor, request, refusal);
        const flags = try settingsFlags(arena, request.reasoning_level, request.compaction_policy_json, true, refusal);
        if (self.engine.reducer.unusable) return error.SessionClosed;
        if (!std.mem.eql(u8, request.session_id, self.id)) return error.RunNotFound;
        if (self.engine.reducer.run != null) return error.RunActive;
        self.flags_json = flags;
        try self.control(arena, .apply_flag_settings, self.owner.config.control_timeout_ns, refusal);
        const kept = self.settings_arena.allocator();
        var response = oxap_types.SessionSettingsUpdateResponse{ .session_id = self.id };
        if (request.reasoning_level) |level| {
            response.previous_reasoning_level = self.reported_level;
            self.reported_level = try kept.dupe(u8, level);
            response.reasoning_level = self.reported_level;
        }
        if (request.compaction_policy_json) |policy| {
            response.previous_compaction_policy_json = self.reported_policy;
            self.reported_policy = try kept.dupe(u8, policy);
            response.compaction_policy_json = self.reported_policy;
        }
        return .{ .response = response, .state = try state(ptr, arena, refusal) };
    }

    fn cast(ptr: *anyopaque) *Session {
        return @ptrCast(@alignCast(ptr));
    }

    fn destroy(self: *Session) void {
        const gpa = self.gpa;
        self.engine.close();
        for (self.asks.items) |ask| ask.deinit(gpa);
        self.asks.deinit(gpa);
        for (self.held.items) |held| held.deinit(gpa);
        self.held.deinit(gpa);
        self.clearCall();
        self.reducer_arena.deinit();
        gpa.destroy(self.reducer_arena);
        self.settings_arena.deinit();
        gpa.free(self.id);
        gpa.free(self.participant);
        gpa.destroy(self);
    }

    fn clearCall(self: *Session) void {
        const call = self.call orelse return;
        self.gpa.free(call.request_id);
        if (call.failure) |failure| self.gpa.free(failure);
        self.call = null;
    }

    fn step(self: *Session, wait_ns: u64) contract.Failure!bool {
        const received = self.engine.receive(wait_ns) catch |err| return lift(err);
        switch (received) {
            .quiet => return false,
            .settled => {
                try self.releaseOrphans();
                return true;
            },
            .message => |message| {
                self.route(message) catch |err| return lift(err);
                try self.releaseOrphans();
                return true;
            },
        }
    }

    fn route(self: *Session, message: rpc.Message) !void {
        switch (message.kind) {
            .control_response => {
                const response = message.response orelse return;
                const call = if (self.call) |*pending| pending else return;
                if (!std.mem.eql(u8, call.request_id, response.request_id) or call.answered) return;
                if (!response.success) call.failure = try self.gpa.dupe(u8, response.err);
                if (response.success and call.kind == .get_settings) try self.reportSettings(response.response orelse return error.BackendFailed);
                call.answered = true;
            },
            .control_cancel => {
                if (self.askIndex(message.request_id)) |index| {
                    const withdrawn = self.asks.orderedRemove(index);
                    withdrawn.deinit(self.gpa);
                }
                try self.engine.reducer.observe(message);
            },
            .control_request => {
                if (std.mem.eql(u8, message.subtype, "hook_callback")) return self.answerHook(message);
                if (std.mem.eql(u8, message.subtype, "mcp_message")) return self.answerMcp(message);
                if (!std.mem.eql(u8, message.subtype, "can_use_tool")) return self.engine.reducer.observe(message);
                if (try self.refuseExcludedAsk(message)) return;
                try self.recordAsk(message);
                try self.engine.reducer.observe(message);
                try self.bindAsk(message.request_id);
            },
            .observation => try self.engine.reducer.observe(message),
        }
    }

    fn requestOf(message: rpc.Message) ?std.json.ObjectMap {
        const request = message.object.object.get("request") orelse return null;
        return if (request == .object) request.object else null;
    }

    fn member(map: std.json.ObjectMap, key: []const u8) []const u8 {
        const value = map.get(key) orelse return "";
        return if (value == .string) value.string else "";
    }

    fn policyRefusal(arena: std.mem.Allocator, tool_name: []const u8) ![]const u8 {
        return std.fmt.allocPrint(arena, "{s} is excluded by this run's tool_choice", .{tool_name});
    }

    fn answerHook(self: *Session, message: rpc.Message) !void {
        var scratch = std.heap.ArenaAllocator.init(self.gpa);
        defer scratch.deinit();
        const a = scratch.allocator();
        const request = requestOf(message) orelse std.json.ObjectMap.empty;
        const callback_id = member(request, "callback_id");
        const input = if (request.get("input")) |carried| (if (carried == .object) carried.object else std.json.ObjectMap.empty) else std.json.ObjectMap.empty;
        if (!std.mem.eql(u8, callback_id, backend.tool_selection_hook) or !std.mem.eql(u8, member(input, "hook_event_name"), backend.pre_tool_use)) {
            try self.writeFrame(try backend.controlError(a, message.request_id, "claude adapter: unregistered hook callback"));
            return self.engine.reducer.hookCallback(callback_id);
        }
        const tool_name = member(input, "tool_name");
        if (!self.engine.reducer.excludes(tool_name)) return self.writeFrame(try backend.hookContinue(a, message.request_id));
        try self.writeFrame(try backend.hookDeny(a, message.request_id, try policyRefusal(a, tool_name)));
        try self.engine.reducer.refusedByPolicy(member(input, "tool_use_id"));
    }

    fn providedDefinition(self: *const Session, entry: session.CatalogEntry) ?oxap_types.ToolDefinition {
        if (std.mem.eql(u8, entry.owner, harness_owner)) return null;
        for (self.provided) |definition| if (std.mem.eql(u8, definition.name, entry.name)) return definition;
        return null;
    }

    fn answerMcp(self: *Session, message: rpc.Message) !void {
        var scratch = std.heap.ArenaAllocator.init(self.gpa);
        defer scratch.deinit();
        const a = scratch.allocator();
        const request = requestOf(message) orelse std.json.ObjectMap.empty;
        if (self.provided.len == 0 or !std.mem.eql(u8, member(request, "server_name"), session.provided_server)) {
            return self.writeFrame(try backend.controlError(a, message.request_id, "claude adapter: no such SDK MCP server"));
        }
        const carried = request.get("message") orelse std.json.Value.null;
        const rpc_message = if (carried == .object) carried.object else std.json.ObjectMap.empty;
        const id = rpc_message.get("id") orelse return self.writeFrame(try backend.hookContinue(a, message.request_id));
        const method = member(rpc_message, "method");
        if (std.mem.eql(u8, method, "initialize")) {
            const params = rpc_message.get("params") orelse std.json.Value.null;
            const version = if (params == .object) member(params.object, "protocolVersion") else "";
            return self.answerRpc(a, message.request_id, id, .{
                .protocolVersion = if (version.len > 0) version else mcp_protocol_version,
                .capabilities = .{ .tools = EmptyObject{} },
                .serverInfo = .{ .name = session.provided_server, .version = session.provided_version },
            });
        }
        if (std.mem.eql(u8, method, "ping")) return self.answerRpc(a, message.request_id, id, EmptyObject{});
        if (std.mem.eql(u8, method, "tools/call")) return self.holdCall(a, message.request_id, id, rpc_message);
        if (std.mem.eql(u8, method, "tools/list")) {
            var listed = std.json.Array.init(a);
            for (self.provided) |definition| {
                var tool = std.json.ObjectMap.empty;
                try tool.put(a, "name", .{ .string = definition.name });
                if (definition.description) |description| try tool.put(a, "description", .{ .string = description });
                try tool.put(a, "inputSchema", try std.json.parseFromSliceLeaky(std.json.Value, a, definition.input_schema_json, .{}));
                try listed.append(.{ .object = tool });
            }
            var result = std.json.ObjectMap.empty;
            try result.put(a, "tools", .{ .array = listed });
            return self.answerRpc(a, message.request_id, id, std.json.Value{ .object = result });
        }
        const failure = try std.json.Stringify.valueAlloc(a, .{ .jsonrpc = "2.0", .id = id, .@"error" = .{ .code = -32601, .message = "method not found" } }, .{});
        try self.writeFrame(try backend.mcpResponse(a, message.request_id, failure));
    }

    fn holdCall(self: *Session, a: std.mem.Allocator, request_id: []const u8, id: std.json.Value, rpc_message: std.json.ObjectMap) !void {
        const params = rpc_message.get("params") orelse std.json.Value.null;
        const meta = if (params == .object) params.object.get("_meta") orelse std.json.Value.null else std.json.Value.null;
        const tool_use_id = if (meta == .object) member(meta.object, "claudecode/toolUseId") else "";
        const rpc_id = try std.json.Stringify.valueAlloc(a, id, .{});
        if (tool_use_id.len == 0 or self.engine.reducer.providedCall(tool_use_id) == null) {
            const failure = try std.json.Stringify.valueAlloc(a, .{ .jsonrpc = "2.0", .id = id, .@"error" = .{ .code = -32602, .message = "no provided call matches this tools/call" } }, .{});
            return self.writeFrame(try backend.mcpResponse(a, request_id, failure));
        }
        if (self.heldIndex(tool_use_id)) |index| {
            const stashed = self.held.items[index];
            if (stashed.reply.len > 0) {
                _ = self.held.orderedRemove(index);
                defer stashed.deinit(self.gpa);
                return self.writeFrame(try backend.mcpResponse(a, request_id, try callReply(a, rpc_id, stashed.reply)));
            }
        }
        const owned_id = try self.gpa.dupe(u8, tool_use_id);
        errdefer self.gpa.free(owned_id);
        const owned_request = try self.gpa.dupe(u8, request_id);
        errdefer self.gpa.free(owned_request);
        const owned_rpc = try self.gpa.dupe(u8, rpc_id);
        errdefer self.gpa.free(owned_rpc);
        try self.held.append(self.gpa, .{ .tool_use_id = owned_id, .request_id = owned_request, .rpc_id = owned_rpc });
    }

    fn heldIndex(self: *const Session, tool_use_id: []const u8) ?usize {
        for (self.held.items, 0..) |held, index| if (std.mem.eql(u8, held.tool_use_id, tool_use_id)) return index;
        return null;
    }

    fn answerCall(self: *Session, tool_use_id: []const u8, result: []const u8) !void {
        var scratch = std.heap.ArenaAllocator.init(self.gpa);
        defer scratch.deinit();
        const a = scratch.allocator();
        if (self.heldIndex(tool_use_id)) |index| {
            const held = self.held.orderedRemove(index);
            defer held.deinit(self.gpa);
            return self.writeFrame(try backend.mcpResponse(a, held.request_id, try callReply(a, held.rpc_id, result)));
        }
        const owned_id = try self.gpa.dupe(u8, tool_use_id);
        errdefer self.gpa.free(owned_id);
        const owned_reply = try self.gpa.dupe(u8, result);
        errdefer self.gpa.free(owned_reply);
        try self.held.append(self.gpa, .{ .tool_use_id = owned_id, .reply = owned_reply });
    }

    fn resolveCall(ptr: *anyopaque, arena: std.mem.Allocator, request_id: []const u8, request: *const oxap_types.CallResolveRequest, refusal: *contract.Refusal) contract.Failure!oxap_types.CallResolveResponse {
        _ = refusal;
        const self = cast(ptr);
        var answer = oxap_types.CallResolveResponse{ .interaction_id = request.interaction_id, .session_id = request.session_id, .run_id = request.run_id, .tool_call_id = request.tool_call_id, .accepted = false };
        if (self.engine.settled or !std.mem.eql(u8, request.session_id, self.id)) {
            answer.reason = "unknown_interaction";
            return answer;
        }
        const arms = @as(usize, @intFromBool(request.started)) + @intFromBool(request.result_json != null) + @intFromBool(request.err != null);
        const keep = self.reducer_arena.allocator();
        const arm: ?session.CallArm = if (arms != 1) null else if (request.started) .started else if (request.err != null) .failure else .result;
        const stated: std.json.Value = if (request.err) |failure| try failureValue(keep, failure) else if (request.result_json) |written| std.json.parseFromSliceLeaky(std.json.Value, keep, written, .{ .allocate = .alloc_always, .parse_numbers = false }) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return error.InvalidResolution,
        } else .null;
        const verdict = self.engine.reducer.resolveCall(.{
            .interaction_id = request.interaction_id,
            .run_id = request.run_id,
            .tool_call_id = request.tool_call_id,
            .requested_by = request.requested_by,
            .responded_by = request.responded_by,
            .arm = arm,
            .stated = stated,
            .request_id = try keep.dupe(u8, request_id),
        }) catch |err| return lift(err);
        switch (verdict) {
            .refused => |refused| {
                answer.reason = refused.reason;
                if (refused.settlement_id.len > 0) answer.settlement_id = try arena.dupe(u8, refused.settlement_id);
                return answer;
            },
            .accepted => |settled| {
                answer.accepted = true;
                const tool_use_id = settled orelse return answer;
                var scratch = std.heap.ArenaAllocator.init(self.gpa);
                defer scratch.deinit();
                self.answerCall(tool_use_id, try toolResult(scratch.allocator(), arm.?, stated)) catch |err| return lift(err);
                return answer;
            },
        }
    }

    fn answerRpc(self: *Session, a: std.mem.Allocator, request_id: []const u8, id: std.json.Value, result: anytype) !void {
        const reply = try std.json.Stringify.valueAlloc(a, .{ .jsonrpc = "2.0", .id = id, .result = result }, .{});
        try self.writeFrame(try backend.mcpResponse(a, request_id, reply));
    }

    fn refuseExcludedAsk(self: *Session, message: rpc.Message) !bool {
        const request = requestOf(message) orelse return false;
        const tool_name = member(request, "tool_name");
        if (!self.engine.reducer.excludes(tool_name)) return false;
        var scratch = std.heap.ArenaAllocator.init(self.gpa);
        defer scratch.deinit();
        const a = scratch.allocator();
        try self.writeFrame(try backend.permissionDeny(a, message.request_id, try policyRefusal(a, tool_name)));
        try self.engine.reducer.refusedByPolicy(member(request, "tool_use_id"));
        return true;
    }

    fn writeFrame(self: *Session, frame: []const u8) !void {
        if (self.engine.settled) return;
        self.engine.writeControl(frame) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
        };
    }

    fn recordAsk(self: *Session, message: rpc.Message) !void {
        const request = message.object.object.get("request") orelse return;
        if (request != .object) return;
        const input = rpc.lookupRaw(request.object, "input") orelse std.json.Value.null;
        try self.asks.ensureUnusedCapacity(self.gpa, 1);
        const input_json = try json_encode.valueAlloc(self.gpa, input);
        errdefer self.gpa.free(input_json);
        const request_id = try self.gpa.dupe(u8, message.request_id);
        self.asks.appendAssumeCapacity(.{ .request_id = request_id, .input_json = input_json });
    }

    fn bindAsk(self: *Session, request_id: []const u8) !void {
        const index = self.askIndex(request_id) orelse return;
        if (self.engine.reducer.gateFor(request_id)) |interaction_id| {
            self.asks.items[index].interaction_id = try self.gpa.dupe(u8, interaction_id);
            return;
        }
        try self.refuseAsk(index, "claude adapter: permission ask outside an owned run");
    }

    fn askIndex(self: *Session, request_id: []const u8) ?usize {
        for (self.asks.items, 0..) |ask, index| {
            if (std.mem.eql(u8, ask.request_id, request_id)) return index;
        }
        return null;
    }

    fn askFor(self: *Session, interaction_id: []const u8) ?usize {
        for (self.asks.items, 0..) |ask, index| {
            if (std.mem.eql(u8, ask.interaction_id, interaction_id)) return index;
        }
        return null;
    }

    fn refuseAsk(self: *Session, index: usize, message: []const u8) contract.Failure!void {
        const ask = self.asks.orderedRemove(index);
        defer ask.deinit(self.gpa);
        if (self.engine.settled) return;
        var scratch = std.heap.ArenaAllocator.init(self.gpa);
        defer scratch.deinit();
        const frame = try backend.controlError(scratch.allocator(), ask.request_id, message);
        self.engine.writeControl(frame) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
        };
    }

    fn releaseOrphans(self: *Session) contract.Failure!void {
        var index: usize = 0;
        while (index < self.asks.items.len) {
            const ask = self.asks.items[index];
            if (ask.interaction_id.len > 0 and !self.engine.reducer.gatePending(ask.interaction_id)) {
                try self.refuseAsk(index, "claude adapter: run settled while the permission ask was open");
                continue;
            }
            index += 1;
        }
    }

    fn control(self: *Session, arena: std.mem.Allocator, kind: ControlKind, timeout_ns: u64, refusal: *contract.Refusal) contract.Failure!void {
        self.requests += 1;
        var entropy: [4]u8 = undefined;
        compat.random.fillSecureBytes(&entropy);
        const request_id = try std.fmt.allocPrint(self.gpa, "req_{d}_{x}", .{ self.requests, entropy });
        self.call = .{ .request_id = request_id, .kind = kind };
        defer self.clearCall();
        const frame = switch (kind) {
            .initialize => try backend.initializeRequest(arena, request_id, self.provided.len > 0),
            .apply_flag_settings => try backend.applyFlagsRequest(arena, request_id, self.flags_json),
            .get_settings => try std.json.Stringify.valueAlloc(arena, .{ .type = "control_request", .request_id = request_id, .request = .{ .subtype = "get_settings" } }, .{}),
            .interrupt => try backend.interruptRequest(arena, request_id),
        };
        self.engine.writeControl(frame) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            const message = try std.fmt.allocPrint(arena, "the claude child did not take the {s} request: {s}", .{ @tagName(kind), @errorName(err) });
            return refusal.fail(error.BackendFailed, message);
        };
        const started = monotonic();
        while (!self.call.?.answered) {
            if (self.engine.settled) {
                const message = try std.fmt.allocPrint(arena, "the claude child exited before answering {s}", .{@tagName(kind)});
                return refusal.fail(error.BackendFailed, message);
            }
            if (monotonic() -| started > timeout_ns) {
                const message = try std.fmt.allocPrint(arena, "the claude child did not answer {s} within {d} ms", .{ @tagName(kind), timeout_ns / std.time.ns_per_ms });
                return refusal.fail(error.BackendFailed, message);
            }
            _ = try self.step(self.owner.config.poll_ns);
        }
        if (self.call.?.failure) |failure| {
            const message = try std.fmt.allocPrint(arena, "claude rpc error for request {s}: {s}", .{ request_id, failure });
            return refusal.fail(error.BackendFailed, message);
        }
    }

    fn reportSettings(self: *Session, value: std.json.Value) !void {
        if (value != .object) return error.BackendFailed;
        const applied = value.object.get("applied") orelse return error.BackendFailed;
        const effective = value.object.get("effective") orelse return error.BackendFailed;
        if (applied != .object or effective != .object) return error.BackendFailed;
        const model = applied.object.get("model") orelse return error.BackendFailed;
        if (model != .string or model.string.len == 0) return error.BackendFailed;
        self.engine.reducer.current_model = try self.reducer_arena.allocator().dupe(u8, model.string);
        const kept = self.settings_arena.allocator();
        self.reported_level = null;
        if (applied.object.get("effort")) |effort| {
            if (effort == .string) {
                for ([_][]const u8{ "low", "medium", "high", "xhigh", "max" }) |level| {
                    if (std.mem.eql(u8, level, effort.string)) self.reported_level = try kept.dupe(u8, level);
                }
            }
        }
        var policy: []const u8 = "{\"kind\":\"auto\"}";
        const enabled = effective.object.get("autoCompactEnabled");
        if (enabled != null and enabled.? == .bool and !enabled.?.bool) {
            policy = "{\"kind\":\"off\"}";
        } else if (effective.object.get("autoCompactWindow")) |window| {
            if (window == .integer and window.integer > 0) policy = try std.json.Stringify.valueAlloc(kept, .{ .kind = "tokens", .tokens = window.integer }, .{});
        }
        self.reported_policy = try kept.dupe(u8, policy);
    }

    fn nativeId(ptr: *anyopaque) []const u8 {
        return cast(ptr).engine.reducer.native_session_id;
    }

    fn idOf(ptr: *anyopaque) []const u8 {
        return cast(ptr).id;
    }

    fn state(ptr: *anyopaque, arena: std.mem.Allocator, refusal: *contract.Refusal) contract.Failure!oxap_types.SessionState {
        _ = refusal;
        const self = cast(ptr);
        if (self.engine.reducer.unusable) return error.SessionClosed;
        const reducer = &self.engine.reducer;
        const active = if (reducer.run) |run| run.started else false;
        const active_run_id: ?[]const u8 = if (active) try arena.dupe(u8, reducer.run.?.id) else null;
        const current_model_id: ?[]const u8 = if (reducer.current_model.len > 0) try arena.dupe(u8, reducer.current_model) else null;
        const metadata_json: ?[]const u8 = if (reducer.native_session_id.len > 0) try std.json.Stringify.valueAlloc(arena, .{ .claude_native_session_id = reducer.native_session_id }, .{}) else null;
        const transcript_cursor: ?[]const u8 = if (reducer.last_sequence > 0) try std.fmt.allocPrint(arena, "{d}", .{reducer.last_sequence}) else null;
        const reasoning_level: ?[]const u8 = if (self.reported_level) |level| try arena.dupe(u8, level) else null;
        const compaction_policy_json: ?[]const u8 = if (self.reported_policy) |policy| try arena.dupe(u8, policy) else null;
        return .{
            .session_id = self.id,
            .status = if (!active) .idle else if (reducer.pendingInteraction() != null) .waiting_for_input else .running,
            .active_run_id = active_run_id,
            .current_model_id = current_model_id,
            .recovered = self.recovered,
            .recovery_reason = if (self.recovered) try arena.dupe(u8, reopen_reason) else null,
            .updated_at_ms = wallClock(),
            .transcript_cursor = transcript_cursor,
            .metadata_json = metadata_json,
            .reasoning_level = reasoning_level,
            .compaction_policy_json = compaction_policy_json,
        };
    }

    fn submit(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
        _ = envelope_id;
        const self = cast(ptr);
        const content = try submissionContent(arena, request, refusal);
        if (self.engine.settled or self.engine.reducer.unusable) return error.SessionClosed;
        if (self.engine.reducer.run != null) return error.RunActive;
        const policy: session.ToolPolicy = if (request.tool_choice_json) |choice_json| chosen: {
            const choice = contract.parseToolChoice(self.engine.reducer.arena.allocator(), choice_json) catch |err| switch (err) {
                error.OutOfMemory => return error.OutOfMemory,
                error.InvalidPolicy => {
                    refusal.* = .{ .feature = "run.tool_selection", .reason = contract.reason_unsatisfiable, .message = "tool_choice is not the typed policy" };
                    return error.UnsupportedFeature;
                },
            };
            break :chosen .{ .allowed = choice.allowed, .disallowed = choice.disallowed };
        } else .{};
        const uuid = try self.engine.reducer.mintTurn();
        self.engine.reducer.policy = policy;
        self.engine.reducer.started = null;
        self.engine.submitContent(uuid, content, .{}) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            error.SessionClosed => return error.SessionClosed,
            error.RunActive => return error.RunActive,
            else => {
                const message = try std.fmt.allocPrint(arena, "the claude child did not take the turn: {s}", .{@errorName(err)});
                return refusal.fail(error.BackendFailed, message);
            },
        };
        const pending = self.engine.reducer.run orelse return refusal.fail(error.BackendFailed, "the claude session dropped the turn before it was written");
        const submission_id = try arena.dupe(u8, pending.submission_id);
        const message_id = try arena.dupe(u8, pending.message_id);
        const model = try arena.dupe(u8, pending.model);

        const started = monotonic();
        while (true) {
            if (self.engine.reducer.started) |admitted| {
                if (std.mem.eql(u8, admitted.submission_uuid, uuid)) break;
            }
            if (self.engine.reducer.run == null) return refusal.fail(error.BackendFailed, "the claude child ended the turn before acknowledging it");
            if (monotonic() -| started > self.owner.config.admission_timeout_ns) {
                self.engine.abandon("the claude child did not acknowledge the turn in time") catch |err| return lift(err);
                return refusal.fail(error.BackendFailed, "the claude child did not acknowledge the turn in time");
            }
            _ = try self.step(self.owner.config.poll_ns);
        }
        const run_id = try arena.dupe(u8, self.engine.reducer.started.?.run_id);
        const message_ids = try arena.dupe([]const u8, &.{message_id});
        return .{
            .session_id = self.id,
            .accepted = true,
            .submission_id = submission_id,
            .requested_delivery = .auto,
            .effective_delivery = .start,
            .delivery_resolution = "session_idle",
            .admission = .started,
            .run_id = run_id,
            .status = .running,
            .model_id = if (model.len > 0) model else null,
            .message_ids = message_ids,
        };
    }

    fn resolve(ptr: *anyopaque, arena: std.mem.Allocator, resolution: contract.Resolution, refusal: *contract.Refusal) contract.Failure!void {
        const self = cast(ptr);
        const request = switch (resolution) {
            .input => |input| input,
            .permission => return refusal.fail(error.InteractionNotFound, "the claude backend raises its asks as user.input gates; no permission interaction is open"),
        };
        const index = self.askFor(request.interaction_id) orelse return error.InteractionNotFound;
        if (!self.engine.reducer.gatePending(request.interaction_id)) return error.InteractionNotFound;
        const run_id = self.engine.reducer.run.?.id;
        if (!std.mem.eql(u8, request.run_id, run_id)) return error.InvalidResolution;
        if (!std.mem.eql(u8, request.session_id, self.id)) return error.InvalidResolution;
        if (!std.mem.eql(u8, request.responded_by, self.participant)) return error.InvalidResolution;
        if (!std.mem.eql(u8, request.requested_by, endpoint_id)) return error.InvalidResolution;
        if (request.answers.len != 1 or !contract.validInputAnswer(decision_question, request.answers[0])) return error.InvalidResolution;
        const decision: session.Decision = if (std.mem.eql(u8, request.answers[0].selected_option_ids[0], "allow")) .allow else .deny;

        const ask = self.asks.items[index];
        const frame = switch (decision) {
            .allow => try backend.permissionAllow(arena, ask.request_id, ask.input_json),
            .deny => try backend.permissionDeny(arena, ask.request_id, denied_message),
        };
        self.engine.writeControl(frame) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            const message = try std.fmt.allocPrint(arena, "the claude child did not take the answer: {s}", .{@errorName(err)});
            return refusal.fail(error.BackendFailed, message);
        };
        const answered = self.asks.orderedRemove(index);
        answered.deinit(self.gpa);
        self.engine.reducer.resolve(request.interaction_id, decision) catch |err| return lift(err);
    }

    fn cancel(ptr: *anyopaque, arena: std.mem.Allocator, run_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.RunCancelResponse {
        const self = cast(ptr);
        const run = self.engine.reducer.run orelse return error.RunNotFound;
        if (!run.started or !std.mem.eql(u8, run.id, run_id)) return error.RunNotFound;
        const cancelled = try arena.dupe(u8, run_id);
        try self.control(arena, .interrupt, self.owner.config.control_timeout_ns, refusal);
        return .{ .session_id = self.id, .run_id = cancelled, .accepted = true, .status = .cancelling };
    }

    fn readable(ptr: *anyopaque) ?std.Io.File.Handle {
        const self = cast(ptr);
        return self.engine.transport.readable();
    }

    fn pump(ptr: *anyopaque, wait_ns: u64) contract.Failure!bool {
        const self = cast(ptr);
        _ = self.engine.compact() catch |err| return lift(err);
        var progressed = false;
        var wait = wait_ns;
        var frames: usize = 0;
        while (frames < 256) : (frames += 1) {
            if (!try self.step(wait)) break;
            progressed = true;
            wait = std.time.ns_per_ms;
        }
        return progressed;
    }

    fn drain(ptr: *anyopaque, allocator: std.mem.Allocator, out: *std.ArrayList(contract.Event)) contract.Failure!void {
        const self = cast(ptr);
        try appendEvents(allocator, self.engine.reducer.envelopes.items, out);
        self.engine.reducer.envelopes.clearRetainingCapacity();
    }

    fn liveWork(ptr: *anyopaque) bool {
        return cast(ptr).engine.reducer.holdsWork();
    }

    fn activity(ptr: *anyopaque) contract.Activity {
        const self = cast(ptr);
        const run = self.engine.reducer.run orelse return .idle;
        if (run.started and self.engine.reducer.pendingInteraction() != null) return .waiting;
        return .running;
    }

    fn close(ptr: *anyopaque, force: bool) contract.Failure!void {
        _ = force;
        cast(ptr).destroy();
    }

    fn tools(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.ToolsListRequest, refusal: *contract.Refusal) contract.Failure!contract.ToolSet {
        const self = cast(ptr);
        if (!request.allowsDegraded(contract.feature_tools_list)) return refusal.degraded(contract.feature_tools_list);
        const reducer = &self.engine.reducer;
        if (request.session_id == null or !reducer.catalog_known) {
            const sources = try arena.dupe(oxap_types.ToolSourceDescriptor, &native_sources);
            const supplied = if (request.session_id == null) &.{} else self.provided;
            const definitions = try arena.alloc(oxap_types.ToolDefinition, supplied.len);
            for (supplied, definitions) |provided, *definition| definition.* = try copyDefinition(arena, provided);
            return .{ .revision = capability_revision, .response = .{
                .session_id = request.session_id,
                .sources = sources,
                .tools = definitions,
            } };
        }
        const served = (reducer.listTools() catch |err| return lift(err)) orelse &.{};
        const sources = try arena.alloc(oxap_types.ToolSourceDescriptor, 1 + reducer.servers.items.len);
        sources[0] = native_sources[0];
        for (reducer.servers.items, sources[1..]) |server, *source| {
            const id = try std.fmt.allocPrint(arena, "{s}{s}", .{ session.mcp_source_prefix, server });
            const display_name = try arena.dupe(u8, server);
            source.* = .{ .id = id, .kind = "process", .protocol = "mcp", .display_name = display_name };
        }
        const unexecuted = try arena.dupe(oxap_types.Feature, &.{.{ .key = "action.tools.execute", .level = .unavailable, .reason = "the CLI executes its own tools" }});
        const definitions = try arena.alloc(oxap_types.ToolDefinition, served.len);
        for (served, definitions) |entry, *definition| {
            if (self.providedDefinition(entry)) |provided| {
                definition.* = try copyDefinition(arena, provided);
                continue;
            }
            const name = try arena.dupe(u8, entry.name);
            const source = try arena.dupe(u8, entry.source);
            definition.* = .{
                .name = name,
                .input_schema_json = "{\"type\":\"object\"}",
                .execution_owner = harness_owner,
                .source = source,
                .features = unexecuted,
            };
        }
        return .{ .revision = capability_revision, .response = .{
            .session_id = request.session_id,
            .sources = sources,
            .tools = definitions,
        } };
    }
};

fn admitProvided(arena: std.mem.Allocator, participant: []const u8, carried: ?[]const u8, refusal: *contract.Refusal) contract.Failure![]const oxap_types.ToolDefinition {
    const text = carried orelse return &.{};
    const document = std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{ .parse_numbers = false }) catch |err| {
        if (err == error.OutOfMemory) return error.OutOfMemory;
        return refuseTool(arena, refusal, "", "the provided tools are not a list of tool definitions");
    };
    if (document != .array) return refuseTool(arena, refusal, "", "the provided tools are not a list of tool definitions");
    const items = document.array.items;
    if (items.len > max_provided_tools) return refuseTool(arena, refusal, textOf(items[max_provided_tools], "name"), std.fmt.comptimePrint("at most {d} tools may be provided", .{max_provided_tools}));
    const provided = try arena.alloc(oxap_types.ToolDefinition, items.len);
    for (items, provided, 0..) |item, *slot, index| {
        const name = textOf(item, "name");
        if (name.len == 0) return refuseTool(arena, refusal, "", "a provided tool needs a name");
        if (!std.mem.eql(u8, textOf(item, "execution_owner"), participant)) return refuseTool(arena, refusal, name, "execution_owner must be the opening participant");
        const source = textOf(item, "source");
        if (!std.mem.eql(u8, source, native_source)) {
            refusal.* = .{ .feature = contract.feature_tools_provide, .reason = contract.reason_unsatisfiable, .tool = try arena.dupe(u8, name), .source = try arena.dupe(u8, source), .detail = "a provided tool names the source " ++ native_source ++ ", the one this adapter declares" };
            return error.UnsupportedFeature;
        }
        for (provided[0..index]) |earlier| if (std.mem.eql(u8, earlier.name, name)) return refuseTool(arena, refusal, name, "the name is provided twice");
        if (!providedNameFits(name)) return refuseTool(arena, refusal, name, "the name is outside the disclosed name_pattern " ++ provided_name_pattern);
        const schema = if (item == .object) item.object.get("input_schema") else null;
        if (!admissibleDialect(schema)) return refuseTool(arena, refusal, name, "the input schema declares a dialect outside the disclosed " ++ provided_dialect);
        const description = textOf(item, "description");
        slot.* = .{
            .name = name,
            .description = if (description.len > 0) description else null,
            .input_schema_json = if (schema) |value| (if (value == .null) "{\"type\":\"object\"}" else try std.json.Stringify.valueAlloc(arena, value, .{})) else "{\"type\":\"object\"}",
            .execution_owner = participant,
            .source = native_source,
        };
    }
    return provided;
}

fn callReply(a: std.mem.Allocator, rpc_id: []const u8, result: []const u8) ![]const u8 {
    return std.mem.concat(a, u8, &.{ "{\"jsonrpc\":\"2.0\",\"id\":", rpc_id, ",\"result\":", result, "}" });
}

const McpBlock = struct {
    type: []const u8,
    text: ?[]const u8 = null,
    data: ?[]const u8 = null,
    mimeType: ?[]const u8 = null,
};

fn contentResult(a: std.mem.Allocator, stated: std.json.Value) !?[]const McpBlock {
    if (stated != .array or stated.array.items.len == 0) return null;
    const blocks = try a.alloc(McpBlock, stated.array.items.len);
    var encoded: usize = 0;
    for (stated.array.items, blocks) |part, *block| {
        if (part != .object or part.object.count() != 2) return null;
        const kind = textOf(part, "type");
        if (std.mem.eql(u8, kind, "text")) {
            const text = part.object.get("text") orelse return null;
            if (text != .string) return null;
            block.* = .{ .type = "text", .text = text.string };
            continue;
        }
        if (!std.mem.eql(u8, kind, "image")) return null;
        const image = resultImage(part.object.get("image") orelse return null) orelse return null;
        var refusal = contract.Refusal{};
        admitImage(a, image, &encoded, &refusal) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            block.* = .{ .type = "text", .text = try std.fmt.allocPrint(a, "[image left out: {s}]", .{refusal.message}) };
            continue;
        };
        block.* = .{ .type = "image", .data = image.data, .mimeType = image.media_type };
    }
    return blocks;
}

fn resultImage(source: std.json.Value) ?oxap_types.ImagePart {
    if (source != .object) return null;
    const url = textOf(source, "url");
    if (url.len > 0) return if (source.object.count() == 1) .{ .url = url } else null;
    const data = textOf(source, "data");
    const media_type = textOf(source, "media_type");
    if (source.object.count() != 2 or data.len == 0 or media_type.len == 0) return null;
    return .{ .data = data, .media_type = media_type };
}

fn toolResult(a: std.mem.Allocator, arm: session.CallArm, stated: std.json.Value) ![]const u8 {
    if (arm == .result) if (try contentResult(a, stated)) |content| {
        return std.json.Stringify.valueAlloc(a, .{ .content = content, .isError = false }, .{ .emit_null_optional_fields = false });
    };
    const text = switch (stated) {
        .string => |written| written,
        .object => |failure| if (arm == .failure) textOf(.{ .object = failure }, "message") else try std.json.Stringify.valueAlloc(a, stated, .{}),
        else => try std.json.Stringify.valueAlloc(a, stated, .{}),
    };
    return std.json.Stringify.valueAlloc(a, .{ .content = .{.{ .type = "text", .text = text }}, .isError = arm == .failure }, .{});
}

fn failureValue(keep: std.mem.Allocator, failure: oxap_types.ProtocolError) !std.json.Value {
    var stated = std.json.ObjectMap.empty;
    try stated.put(keep, "code", .{ .string = try keep.dupe(u8, failure.code) });
    try stated.put(keep, "message", .{ .string = try keep.dupe(u8, failure.message) });
    if (failure.retriable) |retriable| try stated.put(keep, "retriable", .{ .bool = retriable });
    if (failure.details.len > 0) {
        var details = std.json.ObjectMap.empty;
        for (failure.details) |entry| try details.put(keep, try keep.dupe(u8, entry.key), .{ .string = try keep.dupe(u8, entry.value) });
        try stated.put(keep, "details", .{ .object = details });
    }
    return .{ .object = stated };
}

fn copyDefinition(keep: std.mem.Allocator, definition: oxap_types.ToolDefinition) !oxap_types.ToolDefinition {
    const name = try keep.dupe(u8, definition.name);
    errdefer keep.free(name);
    const description: ?[]const u8 = if (definition.description) |text| try keep.dupe(u8, text) else null;
    errdefer if (description) |text| keep.free(text);
    const schema = try keep.dupe(u8, definition.input_schema_json);
    errdefer keep.free(schema);
    const owner = try keep.dupe(u8, definition.execution_owner);
    return .{ .name = name, .description = description, .input_schema_json = schema, .execution_owner = owner, .source = native_source };
}

fn refuseTool(arena: std.mem.Allocator, refusal: *contract.Refusal, tool: []const u8, detail: []const u8) contract.Failure {
    refusal.* = .{ .feature = contract.feature_tools_provide, .reason = contract.reason_unsatisfiable, .tool = try arena.dupe(u8, tool), .detail = try arena.dupe(u8, detail) };
    return error.UnsupportedFeature;
}

fn textOf(value: std.json.Value, key: []const u8) []const u8 {
    if (value != .object) return "";
    const carried = value.object.get(key) orelse return "";
    return if (carried == .string) carried.string else "";
}

fn providedNameFits(name: []const u8) bool {
    if (name.len == 0 or name.len > provided_name_limit or std.mem.startsWith(u8, name, session.mcp_tool_prefix)) return false;
    for (name) |c| {
        if (!(std.ascii.isAlphanumeric(c) or c == '_' or c == '-')) return false;
    }
    return true;
}

fn admissibleDialect(schema: ?std.json.Value) bool {
    const value = schema orelse return true;
    if (value == .null) return true;
    if (value != .object) return false;
    const declared = value.object.get("$schema") orelse return true;
    if (declared == .null) return true;
    if (declared != .string) return false;
    return declared.string.len == 0 or std.mem.eql(u8, declared.string, provided_dialect);
}

fn appendEvents(allocator: std.mem.Allocator, emitted: []const std.json.Value, out: *std.ArrayList(contract.Event)) contract.Failure!void {
    try out.ensureUnusedCapacity(allocator, emitted.len);
    const first = out.items.len;
    errdefer {
        for (out.items[first..]) |event| {
            allocator.free(event.line);
            allocator.free(event.run_id);
        }
        out.shrinkRetainingCapacity(first);
    }
    for (emitted) |value| {
        const line = try json_encode.valueAlloc(allocator, value);
        errdefer allocator.free(line);
        const run_id = try allocator.dupe(u8, value.object.get("run_id").?.string);
        const sequence: u64 = @intCast(value.object.get("sequence").?.integer);
        out.appendAssumeCapacity(.{ .line = line, .run_id = run_id, .sequence = sequence });
    }
}

fn lift(err: anyerror) contract.Failure {
    if (err == error.OutOfMemory) return error.OutOfMemory;
    return error.BackendFailed;
}

fn submissionContent(arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, refusal: *contract.Refusal) contract.Failure![]const u8 {
    if (request.session_id.len == 0 or request.messages.len != 1 or request.delivery != .auto) return error.InvalidSubmission;
    const message = request.messages[0];
    if (message.role != .user) return error.InvalidSubmission;
    const parts = switch (message.content) {
        .text => |text| return backend.goJSONString(arena, text),
        .parts => |parts| parts,
    };
    const pictured = for (parts) |part| {
        if (part == .image) break true;
    } else false;
    var content = std.ArrayList(u8).empty;
    var encoded: usize = 0;
    if (pictured) try content.append(arena, '[');
    for (parts, 0..) |part, index| {
        if (index > 0) try content.append(arena, if (pictured) ',' else '\n');
        try content.appendSlice(arena, switch (part) {
            .text => |text| if (pictured) try backend.textBlock(arena, text) else text,
            .image => |image| blk: {
                try admitImage(arena, image, &encoded, refusal);
                break :blk try backend.imageBlock(arena, image.media_type.?, image.data.?);
            },
            else => return error.InvalidSubmission,
        });
    }
    if (!pictured) return backend.goJSONString(arena, content.items);
    try content.append(arena, ']');
    return content.items;
}

fn admitImage(arena: std.mem.Allocator, image: oxap_types.ImagePart, total: *usize, refusal: *contract.Refusal) contract.Failure!void {
    const data = image.data orelse "";
    const media_type = image.media_type orelse "";
    if (image.url != null or data.len == 0) return refusal.fail(error.InvalidSubmission, "image input requires inline base64 data");
    for ([_][]const u8{ "image/png", "image/jpeg", "image/gif", "image/webp" }) |allowed| {
        if (std.mem.eql(u8, media_type, allowed)) break;
    } else return refusal.fail(error.InvalidSubmission, "inline images require PNG, JPEG, GIF or WebP media_type");
    if (data.len > max_encoded_image) return refusal.fail(error.InvalidSubmission, "an inline image exceeds 5 MiB of base64");
    if (data.len > max_encoded_images - total.*) return refusal.fail(error.InvalidSubmission, "inline images exceed 6 MiB of base64 per submission");
    const invalid = "image input requires valid standard base64";
    const decoder = std.base64.standard.Decoder;
    const size = decoder.calcSizeForSlice(data) catch return refusal.fail(error.InvalidSubmission, invalid);
    decoder.decode(try arena.alloc(u8, size), data) catch return refusal.fail(error.InvalidSubmission, invalid);
    total.* += data.len;
}

const testing = std.testing;

pub const FakeClaude = struct {
    tmp: std.testing.TmpDir,
    path: []u8,

    pub fn init(allocator: std.mem.Allocator, script: []const u8) !FakeClaude {
        if (builtin.os.tag == .windows) return error.SkipZigTest;
        var tmp = std.testing.tmpDir(.{});
        errdefer tmp.cleanup();
        try tmp.dir.writeFile(testing.io, .{ .sub_path = "claude", .data = script, .flags = .{ .permissions = .executable_file } });
        const cwd = try std.process.currentPathAlloc(testing.io, allocator);
        defer allocator.free(cwd);
        const path = try std.Io.Dir.path.join(allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..], "claude" });
        return .{ .tmp = tmp, .path = path };
    }

    pub fn deinit(self: *FakeClaude, allocator: std.mem.Allocator) void {
        allocator.free(self.path);
        self.tmp.cleanup();
    }

    pub fn written(self: *FakeClaude, allocator: std.mem.Allocator) ![]u8 {
        const file = try self.tmp.dir.openFile(testing.io, "stdin.log", .{});
        defer file.close(testing.io);
        var out = std.ArrayList(u8).empty;
        errdefer out.deinit(allocator);
        var buffer: [4096]u8 = undefined;
        while (true) {
            const count = file.readStreaming(testing.io, &.{&buffer}) catch |err| switch (err) {
                error.EndOfStream => break,
                else => |failure| return failure,
            };
            if (count == 0) break;
            try out.appendSlice(allocator, buffer[0..count]);
        }
        return out.toOwnedSlice(allocator);
    }

    pub fn config(self: *const FakeClaude) Config {
        return .{
            .backend = .{
                .executable = self.path,
                .environment = &.{"PATH=/usr/bin:/bin"},
                .tools = .unrestricted,
                .exit_grace_ns = 2 * std.time.ns_per_s,
            },
            .initialize_timeout_ns = 10 * std.time.ns_per_s,
            .admission_timeout_ns = 10 * std.time.ns_per_s,
            .control_timeout_ns = 10 * std.time.ns_per_s,
            .poll_ns = 2 * std.time.ns_per_ms,
        };
    }
};

pub const fake_prelude =
    \\#!/bin/sh
    \\exec 3>>"$(dirname "$0")/stdin.log"
    \\take() { IFS= read -r line || exit 0; printf '%s\n' "$line" >&3; }
    \\field() { printf '%s' "$line" | sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p"; }
    \\take; printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$(field request_id)"
    \\
;

pub fn fakeGatedTurn(comptime tool_id: []const u8, comptime ask_id: []const u8) []const u8 {
    return fakeGatedTurnWithInput(tool_id, ask_id, "{\"command\":\"touch /tmp/x\"}");
}

fn fakeGatedTurnWithInput(comptime tool_id: []const u8, comptime ask_id: []const u8, comptime input: []const u8) []const u8 {
    return "take; uuid=$(field uuid)\n" ++
        "printf '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"native-1\",\"tools\":[\"Bash\",\"Read\",\"mcp__files__read\"],\"mcp_servers\":[{\"name\":\"files\",\"status\":\"connected\"}],\"model\":\"claude-fake\",\"uuid\":\"i1\"}\\n'\n" ++
        "printf '{\"type\":\"stream_event\",\"event\":{\"type\":\"message_start\"},\"session_id\":\"native-1\",\"parent_tool_use_id\":null,\"uuid\":\"e1\",\"user_message_uuid\":\"%s\"}\\n' \"$uuid\"\n" ++
        "printf '{\"type\":\"assistant\",\"message\":{\"id\":\"msg_1\",\"model\":\"claude-fake\",\"content\":[{\"type\":\"tool_use\",\"id\":\"" ++ tool_id ++ "\",\"name\":\"Bash\",\"input\":" ++ input ++ "}]},\"parent_tool_use_id\":null,\"session_id\":\"native-1\",\"uuid\":\"a1\"}\\n'\n" ++
        "printf '{\"type\":\"control_request\",\"request_id\":\"" ++ ask_id ++ "\",\"request\":{\"subtype\":\"can_use_tool\",\"tool_name\":\"Bash\",\"input\":" ++ input ++ ",\"tool_use_id\":\"" ++ tool_id ++ "\"}}\\n'\n" ++
        "take; behavior=$(field behavior)\n" ++
        "printf '{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"tool_use_id\":\"" ++ tool_id ++ "\",\"type\":\"tool_result\",\"content\":\"%s\",\"is_error\":false}]},\"parent_tool_use_id\":null,\"session_id\":\"native-1\",\"uuid\":\"u1\"}\\n' \"$behavior\"\n" ++
        "printf '{\"type\":\"stream_event\",\"event\":{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"done\"}},\"session_id\":\"native-1\",\"parent_tool_use_id\":null,\"uuid\":\"e2\"}\\n'\n" ++
        "printf '{\"type\":\"result\",\"subtype\":\"success\",\"duration_ms\":12,\"is_error\":false,\"num_turns\":1,\"session_id\":\"native-1\",\"stop_reason\":\"end_turn\",\"usage\":{\"input_tokens\":7,\"output_tokens\":5},\"terminal_reason\":\"completed\",\"result\":\"answered %s\",\"user_message_uuid\":\"%s\",\"queued_turn_count\":0,\"uuid\":\"r1\"}\\n' \"$behavior\" \"$uuid\"\n";
}

pub const fake_gated_turn = fakeGatedTurn("toolu_1", "ask-1");
pub const fake_second_gated_turn = fakeGatedTurn("toolu_2", "ask-2");

pub const fake_interrupted_turn =
    \\take; uuid=$(field uuid)
    \\printf '{"type":"stream_event","event":{"type":"message_start"},"session_id":"native-1","parent_tool_use_id":null,"uuid":"e3","user_message_uuid":"%s"}\n' "$uuid"
    \\printf '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"partial"}},"session_id":"native-1","parent_tool_use_id":null,"uuid":"e4"}\n'
    \\take; printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{"still_queued":[]}}}\n' "$(field request_id)"
    \\printf '{"type":"result","subtype":"error_during_execution","duration_ms":66,"is_error":true,"num_turns":2,"session_id":"native-1","stop_reason":null,"usage":{"input_tokens":7,"output_tokens":5},"terminal_reason":"aborted_streaming","errors":["interrupted"],"user_message_uuid":"%s","queued_turn_count":0,"uuid":"r2"}\n' "$uuid"
    \\
;

pub const fake_idle = "while take; do :; done\n";

const Probe = struct {
    fake: FakeClaude,
    adapter: Adapter,
    arena: std.heap.ArenaAllocator,
    handle: ?contract.Session = null,

    fn init(self: *Probe, script: []const u8) !void {
        self.fake = try FakeClaude.init(testing.allocator, script);
        self.adapter = Adapter.init(testing.allocator, self.fake.config());
        self.arena = std.heap.ArenaAllocator.init(testing.allocator);
        self.handle = null;
    }

    fn deinit(self: *Probe) void {
        if (self.handle) |opened| opened.teardown();
        self.arena.deinit();
        self.fake.deinit(testing.allocator);
    }

    fn open(self: *Probe, refusal: *contract.Refusal) !contract.Session {
        const opened = try self.adapter.adapter().open(self.arena.allocator(), .{ .session_id = "s1", .participant = "user" }, refusal);
        self.handle = opened;
        return opened;
    }

    fn submit(self: *Probe, text: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
        const messages = try self.arena.allocator().dupe(oxap_types.Message, &.{.{ .role = .user, .content = .{ .text = text } }});
        const request = oxap_types.MessageSubmitRequest{ .session_id = "s1", .messages = messages, .delivery = .auto };
        return self.handle.?.submit(self.arena.allocator(), &request, "", refusal);
    }

    fn submitChoosing(self: *Probe, text: []const u8, choice: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
        const messages = try self.arena.allocator().dupe(oxap_types.Message, &.{.{ .role = .user, .content = .{ .text = text } }});
        const request = oxap_types.MessageSubmitRequest{ .session_id = "s1", .messages = messages, .delivery = .auto, .tool_choice_json = choice };
        return self.handle.?.submit(self.arena.allocator(), &request, "", refusal);
    }

    fn events(self: *Probe) ![]contract.Event {
        var drained = std.ArrayList(contract.Event).empty;
        try self.handle.?.drain(self.arena.allocator(), &drained);
        return drained.items;
    }

    fn pumpUntil(self: *Probe, comptime kind: []const u8, seen: *std.ArrayList(contract.Event)) !contract.Event {
        var rounds: usize = 0;
        while (rounds < 2000) : (rounds += 1) {
            _ = try self.handle.?.pump(5 * std.time.ns_per_ms);
            const batch = try self.events();
            try seen.appendSlice(self.arena.allocator(), batch);
            for (batch) |event| {
                if (std.mem.indexOf(u8, event.line, "\"type\":\"" ++ kind ++ "\"") != null) return event;
            }
        }
        return error.EventNeverArrived;
    }

    fn answer(self: *Probe, event: contract.Event, decision: []const u8, refusal: *contract.Refusal) !void {
        const scratch = self.arena.allocator();
        const parsed = try std.json.parseFromSliceLeaky(std.json.Value, scratch, event.line, .{});
        const payload = parsed.object.get("payload").?.object;
        const selected = try scratch.dupe([]const u8, &.{decision});
        const answers = try scratch.dupe(oxap_types.InputAnswer, &.{.{ .question_id = "decision", .selected_option_ids = selected }});
        const request = oxap_types.UserInputResolveRequest{
            .interaction_id = payload.get("interaction_id").?.string,
            .requested_by = payload.get("requested_by").?.string,
            .responded_by = payload.get("responded_by").?.string,
            .session_id = payload.get("session_id").?.string,
            .run_id = payload.get("run_id").?.string,
            .answers = answers,
        };
        return self.handle.?.resolve(scratch, .{ .input = &request }, refusal);
    }

    fn waitWritten(self: *Probe, needle: []const u8) ![]u8 {
        var rounds: usize = 0;
        while (rounds < 400) : (rounds += 1) {
            const written = try self.fake.written(self.arena.allocator());
            if (std.mem.indexOf(u8, written, needle) != null) return written;
            _ = try self.handle.?.pump(5 * std.time.ns_per_ms);
        }
        return error.FrameNeverWritten;
    }
};

fn expectMintedRequest(text: []const u8, prefix: []const u8, suffix: []const u8) !void {
    try testing.expect(std.mem.startsWith(u8, text, prefix));
    try testing.expect(std.mem.endsWith(u8, text, suffix));
    try testing.expectEqual(prefix.len + 8 + suffix.len, text.len);
    for (text[prefix.len .. prefix.len + 8]) |char| try testing.expect(std.ascii.isDigit(char) or (char >= 'a' and char <= 'f'));
}

test "an open applies its effort and compaction window after initialize and reports them" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++
        \\take; printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$(field request_id)"
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .reasoning_level = "max", .compaction_policy_json = "{\"kind\":\"tokens\",\"tokens\":150000}" }, &refusal);
    probe.handle = opened;
    const written = try probe.fake.written(probe.arena.allocator());
    try testing.expect(std.mem.indexOf(u8, written, "{\"request\":{\"settings\":{\"autoCompactEnabled\":true,\"autoCompactWindow\":150000,\"effortLevel\":\"max\"},\"subtype\":\"apply_flag_settings\"},\"request_id\":\"req_2_") != null);
    const reported = try opened.state(probe.arena.allocator(), &refusal);
    try testing.expectEqualStrings("max", reported.reasoning_level.?);
    try testing.expectEqualStrings("{\"kind\":\"tokens\",\"tokens\":150000}", reported.compaction_policy_json.?);
}

test "the reported effort and compaction window read back unchanged after the arena compaction that follows a run" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++
        \\take; printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$(field request_id)"
        \\
    ++ fake_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .reasoning_level = "max", .compaction_policy_json = "{\"kind\":\"tokens\",\"tokens\":150000}" }, &refusal);
    probe.handle = opened;
    const live: *Session = @ptrCast(@alignCast(opened.ptr));
    live.engine.compact_above = 0;
    try testing.expect(live.engine.reducer.options.turn_tag != 0);
    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.submit("one", &refusal);
    try probe.answer(try probe.pumpUntil("user.input.requested", &seen), "allow", &refusal);
    _ = try probe.pumpUntil("run.completed", &seen);
    _ = try opened.pump(std.time.ns_per_ms);
    try testing.expect(live.engine.retained > 0);
    const reported = try opened.state(probe.arena.allocator(), &refusal);
    try testing.expectEqualStrings("max", reported.reasoning_level.?);
    try testing.expectEqualStrings("{\"kind\":\"tokens\",\"tokens\":150000}", reported.compaction_policy_json.?);
}

test "a level or compaction form Claude Code lacks is refused before the child starts" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    try testing.expectError(error.UnsupportedFeature, probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .reasoning_level = "minimal" }, &refusal));
    try testing.expectEqualStrings("reasoning_level", refusal.field);
    try testing.expectError(error.UnsupportedFeature, probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .compaction_policy_json = "{\"kind\":\"share\",\"share_percent\":50}" }, &refusal));
    try testing.expectEqualStrings("compaction_policy", refusal.field);
    try testing.expectError(error.FileNotFound, probe.fake.written(probe.arena.allocator()));
}

test "an open runs the initialize exchange before handing the session out" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.open(&refusal);
    try testing.expectEqualStrings("s1", opened.id());
    const written = try probe.fake.written(probe.arena.allocator());
    try expectMintedRequest(written, "{\"request\":{\"hooks\":{\"PreToolUse\":[{\"matcher\":null,\"hookCallbackIds\":[\"oxap_tool_selection\"]}]},\"subtype\":\"initialize\"},\"request_id\":\"req_1_", "\",\"type\":\"control_request\"}\n");
}

test "an open whose initialize the child refuses, or leaves unanswered at exit, is refused naming why" {
    var refused: Probe = undefined;
    try refused.init(
        \\#!/bin/sh
        \\read -r line; id=$(printf '%s' "$line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p'); printf '{"type":"control_response","response":{"subtype":"error","request_id":"%s","error":"hooks are off"}}\n' "$id"; read -r rest
        \\
    );
    defer refused.deinit();
    var refusal = contract.Refusal{};
    try testing.expectError(error.BackendFailed, refused.open(&refusal));
    try expectMintedRequest(refusal.message, "claude rpc error for request req_1_", ": hooks are off");

    var gone: Probe = undefined;
    try gone.init("#!/bin/sh\nread -r line; exit 3\n");
    defer gone.deinit();
    refusal = .{};
    try testing.expectError(error.BackendFailed, gone.open(&refusal));
    try testing.expectEqualStrings("the claude child exited before answering initialize", refusal.message);
}

test "an admission waits for the turn's echo and names the run it started" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);

    const admission = try probe.submit("fix it", &refusal);
    try testing.expect(admission.accepted);
    try testing.expectEqual(oxap_types.Admission.started, admission.admission);
    try testing.expectEqual(oxap_types.EffectiveDelivery.start, admission.effective_delivery);
    try testing.expectEqual(oxap_types.RunStatus.running, admission.status.?);
    try testing.expectEqual(@as(usize, 1), admission.message_ids.len);
    const events = try probe.events();
    try testing.expect(events.len >= 1);
    try testing.expect(std.mem.indexOf(u8, events[0].line, "\"type\":\"run.started\"") != null);
    try testing.expectEqualStrings(admission.run_id.?, events[0].run_id);
    try testing.expectEqual(@as(u64, 1), events[0].sequence);
    _ = try probe.waitWritten("\"content\":\"fix it\"");
}

test "an allowed ask reaches the child with the tool's own input, and the run completes on the stream" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submit("fix it", &refusal);

    var seen = std.ArrayList(contract.Event).empty;
    const asked = try probe.pumpUntil("user.input.requested", &seen);
    try testing.expectEqual(contract.Activity.waiting, probe.handle.?.activity());
    try probe.answer(asked, "allow", &refusal);
    const resolved = try probe.events();
    try testing.expect(std.mem.indexOf(u8, resolved[0].line, "\"type\":\"user.input.resolved\"") != null);

    const completed = try probe.pumpUntil("run.completed", &seen);
    try testing.expect(std.mem.indexOf(u8, completed.line, "answered allow") != null);
    try testing.expectEqual(contract.Activity.idle, probe.handle.?.activity());

    _ = try probe.waitWritten("{\"response\":{\"request_id\":\"ask-1\",\"response\":{\"behavior\":\"allow\",\"updatedInput\":{\"command\":\"touch /tmp/x\"}},\"subtype\":\"success\"},\"type\":\"control_response\"}");
}

test "a new session holds live work through its gated first turn and none once it settles" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    try testing.expect(!probe.handle.?.holdsNoLiveWork());
    _ = try probe.submit("fix it", &refusal);

    var seen = std.ArrayList(contract.Event).empty;
    const asked = try probe.pumpUntil("user.input.requested", &seen);
    try testing.expect(!probe.handle.?.holdsNoLiveWork());
    try probe.answer(asked, "allow", &refusal);
    _ = try probe.pumpUntil("run.completed", &seen);
    try testing.expect(probe.handle.?.holdsNoLiveWork());
}

test "a tool input nested past 256 levels reaches the call, the prompt and the child whole" {
    const input = comptime "{\"command\":\"touch /tmp/x\",\"nested\":" ++ (repeat("[", 300)) ++ "1" ++ (repeat("]", 300)) ++ "}";
    var probe: Probe = undefined;
    try probe.init(comptime (fake_prelude ++ fakeGatedTurnWithInput("toolu_1", "ask-1", input) ++ fake_idle));
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submit("fix it", &refusal);

    var seen = std.ArrayList(contract.Event).empty;
    const asked = try probe.pumpUntil("user.input.requested", &seen);
    const scratch = probe.arena.allocator();
    var requested: ?std.json.Value = null;
    for (seen.items) |event| {
        const parsed = try std.json.parseFromSliceLeaky(std.json.Value, scratch, event.line, .{});
        if (std.mem.eql(u8, parsed.object.get("type").?.string, "action.call.requested")) requested = parsed;
    }
    const arguments = requested.?.object.get("payload").?.object.get("arguments_json").?;
    try testing.expectEqualStrings(input, try json_encode.valueAlloc(scratch, arguments));

    const prompt = (try std.json.parseFromSliceLeaky(std.json.Value, scratch, asked.line, .{})).object.get("payload").?.object.get("questions").?.array.items[0].object.get("prompt").?.string;
    try testing.expectEqualStrings("Bash " ++ input, prompt);

    try probe.answer(asked, "allow", &refusal);
    _ = try probe.waitWritten("\"updatedInput\":" ++ input ++ "}");
    _ = try probe.pumpUntil("run.completed", &seen);
}

test "a denied ask reaches the child as the operator's refusal" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submit("fix it", &refusal);

    var seen = std.ArrayList(contract.Event).empty;
    try probe.answer(try probe.pumpUntil("user.input.requested", &seen), "deny", &refusal);
    const completed = try probe.pumpUntil("run.completed", &seen);
    try testing.expect(std.mem.indexOf(u8, completed.line, "answered deny") != null);
    _ = try probe.waitWritten("{\"response\":{\"request_id\":\"ask-1\",\"response\":{\"behavior\":\"deny\",\"message\":\"Denied by the operator\"},\"subtype\":\"success\"},\"type\":\"control_response\"}");
}

test "a resolution that misnames its gate, run, session, responder, requester or answer is refused before anything is written" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submit("fix it", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    const asked = try probe.pumpUntil("user.input.requested", &seen);
    const parsed = try std.json.parseFromSliceLeaky(std.json.Value, probe.arena.allocator(), asked.line, .{});
    const payload = parsed.object.get("payload").?.object;
    const interaction = payload.get("interaction_id").?.string;
    const run_id = payload.get("run_id").?.string;

    var allow = [_]oxap_types.InputAnswer{.{ .question_id = "decision", .selected_option_ids = &.{"allow"} }};
    var maybe = [_]oxap_types.InputAnswer{.{ .question_id = "decision", .selected_option_ids = &.{"maybe"} }};
    var typed = [_]oxap_types.InputAnswer{.{ .question_id = "decision", .text = "allow" }};
    var twice = [_]oxap_types.InputAnswer{ .{ .question_id = "decision", .selected_option_ids = &.{"allow"} }, .{ .question_id = "decision", .selected_option_ids = &.{"allow"} } };
    const Case = struct { request: oxap_types.UserInputResolveRequest, failure: contract.Failure };
    const cases = [_]Case{
        .{ .request = .{ .interaction_id = "interaction-0", .requested_by = endpoint_id, .responded_by = "user", .session_id = "s1", .run_id = run_id, .answers = &allow }, .failure = error.InteractionNotFound },
        .{ .request = .{ .interaction_id = interaction, .requested_by = endpoint_id, .responded_by = "user", .session_id = "s1", .run_id = "run-0", .answers = &allow }, .failure = error.InvalidResolution },
        .{ .request = .{ .interaction_id = interaction, .requested_by = endpoint_id, .responded_by = "user", .session_id = "s0", .run_id = run_id, .answers = &allow }, .failure = error.InvalidResolution },
        .{ .request = .{ .interaction_id = interaction, .requested_by = endpoint_id, .responded_by = "someone", .session_id = "s1", .run_id = run_id, .answers = &allow }, .failure = error.InvalidResolution },
        .{ .request = .{ .interaction_id = interaction, .requested_by = "other.endpoint", .responded_by = "user", .session_id = "s1", .run_id = run_id, .answers = &allow }, .failure = error.InvalidResolution },
        .{ .request = .{ .interaction_id = interaction, .requested_by = endpoint_id, .responded_by = "user", .session_id = "s1", .run_id = run_id, .answers = &maybe }, .failure = error.InvalidResolution },
        .{ .request = .{ .interaction_id = interaction, .requested_by = endpoint_id, .responded_by = "user", .session_id = "s1", .run_id = run_id, .answers = &typed }, .failure = error.InvalidResolution },
        .{ .request = .{ .interaction_id = interaction, .requested_by = endpoint_id, .responded_by = "user", .session_id = "s1", .run_id = run_id, .answers = &twice }, .failure = error.InvalidResolution },
    };
    for (cases) |case| {
        try testing.expectError(case.failure, probe.handle.?.resolve(probe.arena.allocator(), .{ .input = &case.request }, &refusal));
    }
    const permission = oxap_types.PermissionResolveRequest{ .interaction_id = interaction, .requested_by = endpoint_id, .responded_by = "user", .session_id = "s1", .run_id = run_id, .granted = true };
    try testing.expectError(error.InteractionNotFound, probe.handle.?.resolve(probe.arena.allocator(), .{ .permission = &permission }, &refusal));

    const written = try probe.fake.written(probe.arena.allocator());
    try testing.expect(std.mem.indexOf(u8, written, "control_response") == null);
    try testing.expectEqual(contract.Activity.waiting, probe.handle.?.activity());
}

test "a cancel interrupts the child and is acknowledged once the child receipts it" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_interrupted_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    const admission = try probe.submit("start", &refusal);

    try testing.expectError(error.RunNotFound, probe.handle.?.cancel(probe.arena.allocator(), "run-0", &refusal));
    const acknowledged = try probe.handle.?.cancel(probe.arena.allocator(), admission.run_id.?, &refusal);
    try testing.expect(acknowledged.accepted);
    try testing.expectEqual(oxap_types.RunStatus.cancelling, acknowledged.status);
    const written = try probe.fake.written(probe.arena.allocator());
    try testing.expect(std.mem.indexOf(u8, written, "{\"request\":{\"subtype\":\"interrupt\"},\"request_id\":\"req_2_") != null);

    var seen = std.ArrayList(contract.Event).empty;
    const cancelled = try probe.pumpUntil("run.cancelled", &seen);
    try testing.expect(std.mem.indexOf(u8, cancelled.line, "aborted_streaming") != null);
    try testing.expectError(error.RunNotFound, probe.handle.?.cancel(probe.arena.allocator(), admission.run_id.?, &refusal));
}

test "a cancel the child never receipts is refused once its bound passes, and the run stays live" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++
        \\take; printf '{"type":"stream_event","event":{"type":"message_start"},"session_id":"n","uuid":"e1","user_message_uuid":"%s"}\n' "$(field uuid)"
        \\
    ++ fake_idle);
    defer probe.deinit();
    probe.adapter.config.control_timeout_ns = 150 * std.time.ns_per_ms;
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    const admission = try probe.submit("start", &refusal);

    try testing.expectError(error.BackendFailed, probe.handle.?.cancel(probe.arena.allocator(), admission.run_id.?, &refusal));
    try testing.expectEqualStrings("the claude child did not answer interrupt within 150 ms", refusal.message);
    try testing.expectEqual(contract.Activity.running, probe.handle.?.activity());
    _ = try probe.waitWritten("\"subtype\":\"interrupt\"");
}

test "a child that dies before echoing the turn refuses the admission and closes the session" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ "take; exit 1\n");
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);

    try testing.expectError(error.BackendFailed, probe.submit("go", &refusal));
    try testing.expectEqualStrings("the claude child ended the turn before acknowledging it", refusal.message);
    try testing.expectEqual(@as(usize, 0), (try probe.events()).len);
    try testing.expectError(error.SessionClosed, probe.handle.?.state(probe.arena.allocator(), &refusal));
    try testing.expectError(error.SessionClosed, probe.submit("again", &refusal));
}

test "a turn the child never acknowledges is refused once its bound passes, and the child is reaped" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ "take; exec sleep 30\n");
    defer probe.deinit();
    probe.adapter.config.admission_timeout_ns = 150 * std.time.ns_per_ms;
    probe.adapter.config.backend.exit_grace_ns = 50 * std.time.ns_per_ms;
    var refusal = contract.Refusal{};
    const opened = try probe.open(&refusal);

    try testing.expectError(error.BackendFailed, probe.submit("go", &refusal));
    try testing.expectEqualStrings("the claude child did not acknowledge the turn in time", refusal.message);
    const live: *Session = @ptrCast(@alignCast(opened.ptr));
    try testing.expect(live.engine.closed);
    try testing.expectError(error.SessionClosed, probe.submit("again", &refusal));
}

test "a second submission while a run is live is refused run_active" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submit("one", &refusal);
    try testing.expectError(error.RunActive, probe.submit("two", &refusal));
}

test "a submission the child cannot take as one user turn is refused invalid_submission" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    const arena = probe.arena.allocator();

    var two = [_]oxap_types.Message{ .{ .role = .user, .content = .{ .text = "a" } }, .{ .role = .user, .content = .{ .text = "b" } } };
    const doubled = oxap_types.MessageSubmitRequest{ .session_id = "s1", .messages = &two, .delivery = .auto };
    try testing.expectError(error.InvalidSubmission, probe.handle.?.submit(arena, &doubled, "", &refusal));

    var assistant = [_]oxap_types.Message{.{ .role = .assistant, .content = .{ .text = "a" } }};
    const spoken = oxap_types.MessageSubmitRequest{ .session_id = "s1", .messages = &assistant, .delivery = .auto };
    try testing.expectError(error.InvalidSubmission, probe.handle.?.submit(arena, &spoken, "", &refusal));

    var reasoning = [_]oxap_types.ContentPart{.{ .reasoning = .{ .text = "hm" } }};
    var mixed = [_]oxap_types.Message{.{ .role = .user, .content = .{ .parts = &reasoning } }};
    const thought = oxap_types.MessageSubmitRequest{ .session_id = "s1", .messages = &mixed, .delivery = .auto };
    try testing.expectError(error.InvalidSubmission, probe.handle.?.submit(arena, &thought, "", &refusal));

    var one = [_]oxap_types.Message{.{ .role = .user, .content = .{ .text = "a" } }};
    const queued = oxap_types.MessageSubmitRequest{ .session_id = "s1", .messages = &one, .delivery = .queue };
    try testing.expectError(error.InvalidSubmission, probe.handle.?.submit(arena, &queued, "", &refusal));

    const written = try probe.fake.written(arena);
    try testing.expect(std.mem.indexOf(u8, written, "\"type\":\"user\"") == null);
}

test "text parts are joined with newlines into the one turn the child reads" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ "take; printf '{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"n\",\"result\":\"ok\",\"user_message_uuid\":\"%s\",\"uuid\":\"r\"}\\n' \"$(field uuid)\"\n" ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);

    var parts = [_]oxap_types.ContentPart{ .{ .text = "first" }, .{ .text = "second" } };
    var messages = [_]oxap_types.Message{.{ .role = .user, .content = .{ .parts = &parts } }};
    const request = oxap_types.MessageSubmitRequest{ .session_id = "s1", .messages = &messages, .delivery = .auto };
    _ = try probe.handle.?.submit(probe.arena.allocator(), &request, "", &refusal);
    _ = try probe.waitWritten("\"content\":\"first\\nsecond\"");
}

test "an ask the child raises outside any run is refused back to the child and ends the session" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++
        \\printf '{"type":"control_request","request_id":"stray-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{},"tool_use_id":"t"}}\n'
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);

    const written = try probe.waitWritten("stray-1");
    try testing.expect(std.mem.indexOf(u8, written, "{\"response\":{\"error\":\"claude adapter: permission ask outside an owned run\",\"request_id\":\"stray-1\",\"subtype\":\"error\"},\"type\":\"control_response\"}") != null);
    try testing.expectError(error.SessionClosed, probe.handle.?.state(probe.arena.allocator(), &refusal));
}

test "an ask its run settles around is refused back to the child rather than left waiting" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++
        \\take; uuid=$(field uuid)
        \\printf '{"type":"stream_event","event":{"type":"message_start"},"session_id":"n","uuid":"e1","user_message_uuid":"%s"}\n' "$uuid"
        \\printf '{"type":"control_request","request_id":"ask-9","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{},"tool_use_id":"t9"}}\n'
        \\printf '{"type":"result","subtype":"success","session_id":"n","result":"moved on","user_message_uuid":"%s","uuid":"r9"}\n' "$uuid"
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submit("go", &refusal);

    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.pumpUntil("run.completed", &seen);
    const written = try probe.waitWritten("ask-9");
    try testing.expect(std.mem.indexOf(u8, written, "{\"response\":{\"error\":\"claude adapter: run settled while the permission ask was open\",\"request_id\":\"ask-9\",\"subtype\":\"error\"},\"type\":\"control_response\"}") != null);
    const live: *Session = @ptrCast(@alignCast(probe.handle.?.ptr));
    try testing.expectEqual(@as(usize, 0), live.asks.items.len);
}

test "the tool catalog needs the degraded opt-in and lists the latest init once one has arrived" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    const lister = probe.handle.?.vtable.tools.?;

    const bare = oxap_types.ToolsListRequest{ .session_id = "s1" };
    try testing.expectError(error.CapabilityDegraded, lister(probe.handle.?.ptr, probe.arena.allocator(), &bare, &refusal));
    try testing.expectEqualStrings(contract.feature_tools_list, refusal.feature);

    const consented = oxap_types.ToolsListRequest{ .session_id = "s1", .allow_degraded_features = &.{contract.feature_tools_list} };
    const before = try lister(probe.handle.?.ptr, probe.arena.allocator(), &consented, &refusal);
    try testing.expectEqual(@as(usize, 0), before.response.tools.len);
    try testing.expectEqual(@as(usize, 1), before.response.sources.len);
    try testing.expectEqualStrings(native_source, before.response.sources[0].id);
    try testing.expectEqualStrings(capability_revision, before.revision);

    _ = try probe.submit("fix it", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.pumpUntil("user.input.requested", &seen);
    const after = try lister(probe.handle.?.ptr, probe.arena.allocator(), &consented, &refusal);
    try testing.expectEqual(@as(usize, 3), after.response.tools.len);
    try testing.expectEqualStrings("Bash", after.response.tools[0].name);
    try testing.expectEqualStrings(native_source, after.response.tools[0].source.?);
    try testing.expectEqualStrings("mcp__files__read", after.response.tools[2].name);
    try testing.expectEqualStrings("mcp:files", after.response.tools[2].source.?);
    try testing.expectEqual(oxap_types.SupportLevel.unavailable, after.response.tools[2].features[0].level);
    try testing.expectEqual(@as(usize, 2), after.response.sources.len);
    try testing.expectEqualStrings("mcp:files", after.response.sources[1].id);
    try testing.expectEqualStrings("mcp", after.response.sources[1].protocol.?);
}

test "state reports the live run, the model and native session the latest init named, and the last sequence as its cursor" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);

    const idle = try probe.handle.?.state(probe.arena.allocator(), &refusal);
    try testing.expectEqual(oxap_types.SessionStatus.idle, idle.status);
    try testing.expect(idle.active_run_id == null);
    try testing.expect(idle.current_model_id == null);
    try testing.expect(validSessionUUID(probe.handle.?.nativeId()));
    try testing.expect(std.mem.indexOf(u8, idle.metadata_json.?, probe.handle.?.nativeId()) != null);
    try testing.expect(idle.transcript_cursor == null);

    const admission = try probe.submit("fix it", &refusal);
    const running = try probe.handle.?.state(probe.arena.allocator(), &refusal);
    try testing.expectEqual(oxap_types.SessionStatus.running, running.status);
    try testing.expectEqualStrings(admission.run_id.?, running.active_run_id.?);
    try testing.expectEqualStrings("claude-fake", running.current_model_id.?);
    try testing.expectEqualStrings("{\"claude_native_session_id\":\"native-1\"}", running.metadata_json.?);

    var seen = std.ArrayList(contract.Event).empty;
    const waiting = try probe.pumpUntil("run.status.updated", &seen);
    const waited = try probe.handle.?.state(probe.arena.allocator(), &refusal);
    try testing.expectEqual(oxap_types.SessionStatus.waiting_for_input, waited.status);
    try testing.expectEqualStrings(try std.fmt.allocPrint(probe.arena.allocator(), "{d}", .{waiting.sequence}), waited.transcript_cursor.?);
}

test "each event is drained once, a settled session's arena is compacted, and the next run counts from one" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_gated_turn ++ fake_second_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    const live: *Session = @ptrCast(@alignCast(probe.handle.?.ptr));
    live.engine.compact_above = 0;

    var seen = std.ArrayList(contract.Event).empty;
    const first = try probe.submit("one", &refusal);
    try probe.answer(try probe.pumpUntil("user.input.requested", &seen), "allow", &refusal);
    _ = try probe.pumpUntil("run.completed", &seen);
    try testing.expectEqual(@as(usize, 0), (try probe.events()).len);
    try testing.expectEqual(@as(usize, 0), live.engine.reducer.envelopes.items.len);
    try testing.expectEqual(@as(usize, 0), live.engine.retained);
    _ = try probe.handle.?.pump(std.time.ns_per_ms);
    try testing.expect(live.engine.retained > 0);
    try testing.expectEqual(live.engine.retained, live.reducer_arena.queryCapacity());

    const second = try probe.submit("two", &refusal);
    try probe.answer(try probe.pumpUntil("user.input.requested", &seen), "allow", &refusal);
    const completed = try probe.pumpUntil("run.completed", &seen);
    try testing.expectEqualStrings(second.run_id.?, completed.run_id);
    try testing.expect(!std.mem.eql(u8, first.run_id.?, second.run_id.?));

    for ([_][]const u8{ first.run_id.?, second.run_id.? }) |run_id| {
        var expected: u64 = 1;
        for (seen.items) |event| {
            if (!std.mem.eql(u8, event.run_id, run_id)) continue;
            try testing.expectEqual(expected, event.sequence);
            expected += 1;
        }
        try testing.expect(expected > 4);
    }
}

fn drainProbe(allocator: std.mem.Allocator, emitted: []const std.json.Value) !void {
    var out = std.ArrayList(contract.Event).empty;
    defer {
        for (out.items) |event| {
            allocator.free(event.line);
            allocator.free(event.run_id);
        }
        out.deinit(allocator);
    }
    try appendEvents(allocator, emitted[0..1], &out);
    try appendEvents(allocator, emitted[1..], &out);
    if (out.items.len != emitted.len) return error.EventsLost;
}

test "draining hands every event over whole, and frees what it built when any allocation fails" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const emitted = try std.json.parseFromSliceLeaky([]std.json.Value, arena.allocator(),
        \\[{"type":"run.started","run_id":"run-1","sequence":1,"payload":{"status":"running"}},
        \\ {"type":"content.delta","run_id":"run-1","sequence":2,"payload":{"part":{"type":"text","text":"hi"}}}]
    , .{});
    try testing.checkAllAllocationFailures(testing.allocator, drainProbe, .{emitted});

    var out = std.ArrayList(contract.Event).empty;
    try appendEvents(arena.allocator(), emitted, &out);
    try testing.expectEqualStrings("{\"type\":\"content.delta\",\"run_id\":\"run-1\",\"sequence\":2,\"payload\":{\"part\":{\"type\":\"text\",\"text\":\"hi\"}}}", out.items[1].line);
    try testing.expectEqualStrings("run-1", out.items[1].run_id);
    try testing.expectEqual(@as(u64, 2), out.items[1].sequence);
}

fn constructProbe(allocator: std.mem.Allocator, config: Config) !void {
    var owner = Adapter.init(allocator, config);
    var arena = std.heap.ArenaAllocator.init(allocator);
    defer arena.deinit();
    var refusal = contract.Refusal{};
    const provided = [_]oxap_types.ToolDefinition{.{ .name = "echo", .description = "echo it", .input_schema_json = "{\"type\":\"object\"}", .execution_owner = "user", .source = native_source }};
    const built = try Session.construct(&owner, arena.allocator(), .{ .session_id = "s1", .participant = "user" }, &provided, &refusal);
    built.destroy();
}

test "building a session and its child leaks nothing, and fails only for want of memory, when any allocation fails" {
    var fake = try FakeClaude.init(testing.allocator, fake_prelude ++ fake_idle);
    defer fake.deinit(testing.allocator);
    var config = fake.config();
    config.backend.exit_grace_ns = 500 * std.time.ns_per_ms;

    var counting = std.testing.FailingAllocator.init(testing.allocator, .{});
    try constructProbe(counting.allocator(), config);
    try testing.expect(counting.alloc_index > 0);
    for (0..counting.alloc_index) |index| {
        var failing = std.testing.FailingAllocator.init(testing.allocator, .{ .fail_index = index });
        constructProbe(failing.allocator(), config) catch |err| try testing.expectEqual(error.OutOfMemory, err);
        try testing.expect(failing.has_induced_failure);
        try testing.expectEqual(failing.allocated_bytes, failing.freed_bytes);
    }
}

fn fakeHookedTurn(comptime callback: []const u8) []const u8 {
    return "take; uuid=$(field uuid)\n" ++
        "printf '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"native-1\",\"tools\":[\"Bash\"],\"mcp_servers\":[],\"model\":\"claude-fake\",\"uuid\":\"i1\"}\\n'\n" ++
        "printf '{\"type\":\"stream_event\",\"event\":{\"type\":\"message_start\"},\"session_id\":\"native-1\",\"parent_tool_use_id\":null,\"uuid\":\"e1\",\"user_message_uuid\":\"%s\"}\\n' \"$uuid\"\n" ++
        "printf '{\"type\":\"assistant\",\"message\":{\"id\":\"msg_1\",\"model\":\"claude-fake\",\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_h\",\"name\":\"Bash\",\"input\":{}}]},\"parent_tool_use_id\":null,\"session_id\":\"native-1\",\"uuid\":\"a1\"}\\n'\n" ++
        "printf '{\"type\":\"control_request\",\"request_id\":\"hook-1\",\"request\":{\"subtype\":\"hook_callback\",\"callback_id\":\"" ++ callback ++ "\",\"tool_use_id\":\"toolu_h\",\"input\":{\"hook_event_name\":\"PreToolUse\",\"tool_name\":\"Bash\",\"tool_use_id\":\"toolu_h\"}}}\\n'\n" ++
        "take; case \"$line\" in *'\"permissionDecision\":\"deny\"'*) refused=true ;; *) refused=false ;; esac\n" ++
        "printf '{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"tool_use_id\":\"toolu_h\",\"type\":\"tool_result\",\"content\":\"hook said %s\",\"is_error\":%s}]},\"parent_tool_use_id\":null,\"session_id\":\"native-1\",\"uuid\":\"u1\"}\\n' \"$refused\" \"$refused\"\n" ++
        "printf '{\"type\":\"result\",\"subtype\":\"success\",\"duration_ms\":12,\"is_error\":false,\"num_turns\":1,\"session_id\":\"native-1\",\"stop_reason\":\"end_turn\",\"usage\":{\"input_tokens\":7,\"output_tokens\":5},\"terminal_reason\":\"completed\",\"result\":\"ok\",\"user_message_uuid\":\"%s\",\"queued_turn_count\":0,\"uuid\":\"r1\"}\\n' \"$uuid\"\n";
}

const fake_hooked_turn = fakeHookedTurn("oxap_tool_selection");
const fake_stray_hook_turn = fakeHookedTurn("someone_else");

test "a PreToolUse hook for a tool the run's tool_choice excludes is denied and the call settles refused_by_policy" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_hooked_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submitChoosing("go", "{\"disallowed\":[\"Bash\"]}", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    const failed = try probe.pumpUntil("action.call.failed", &seen);
    try testing.expect(std.mem.indexOf(u8, failed.line, "\"code\":\"refused_by_policy\"") != null);
    try testing.expect(std.mem.indexOf(u8, failed.line, "hook said true") != null);
    _ = try probe.pumpUntil("run.completed", &seen);
    _ = try probe.waitWritten("{\"response\":{\"request_id\":\"hook-1\",\"response\":{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"deny\",\"permissionDecisionReason\":\"Bash is excluded by this run's tool_choice\"}},\"subtype\":\"success\"},\"type\":\"control_response\"}");
}

test "a PreToolUse hook for a permitted tool continues and the call completes" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_hooked_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submitChoosing("go", "{\"allowed\":[\"Bash\"]}", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.pumpUntil("action.call.completed", &seen);
    _ = try probe.waitWritten("{\"response\":{\"request_id\":\"hook-1\",\"response\":{},\"subtype\":\"success\"},\"type\":\"control_response\"}");
}

test "a hook callback the adapter did not register is refused and ends the run as external activity" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_stray_hook_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submit("go", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    const failed = try probe.pumpUntil("run.failed", &seen);
    try testing.expect(std.mem.indexOf(u8, failed.line, "hook callback \\\"someone_else\\\"") != null);
    _ = try probe.waitWritten("\"error\":\"claude adapter: unregistered hook callback\"");
}

test "a permission ask for an excluded tool is denied without opening a gate" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_gated_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submitChoosing("go", "{\"allowed\":[\"Read\"]}", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.pumpUntil("run.completed", &seen);
    for (seen.items) |event| try testing.expect(std.mem.indexOf(u8, event.line, "\"user.input.requested\"") == null);
    _ = try probe.waitWritten("\"behavior\":\"deny\",\"message\":\"Bash is excluded by this run's tool_choice\"");
}

test "a tool_choice that is not the typed policy is refused under run.tool_selection" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    try testing.expectError(error.UnsupportedFeature, probe.submitChoosing("go", "{\"allowed\":[\"Bash\"],\"disallowed\":[]}", &refusal));
    try testing.expectEqualStrings("run.tool_selection", refusal.feature);
}

test "a live update applies its flags between runs and clears an auto policy back to the CLI's own" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++
        \\take; printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$(field request_id)"
        \\take; printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$(field request_id)"
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.open(&refusal);
    const updater = opened.vtable.update_settings.?;
    const first = try updater(opened.ptr, probe.arena.allocator(), &.{ .session_id = "s1", .reasoning_level = "high", .compaction_policy_json = "{\"kind\":\"tokens\",\"tokens\":120000}" }, &refusal);
    try testing.expectEqualStrings("high", first.response.reasoning_level.?);
    try testing.expectEqualStrings("high", first.state.reasoning_level.?);
    try testing.expectEqualStrings("{\"kind\":\"tokens\",\"tokens\":120000}", first.state.compaction_policy_json.?);
    const second = try updater(opened.ptr, probe.arena.allocator(), &.{ .session_id = "s1", .compaction_policy_json = "{\"kind\":\"auto\"}" }, &refusal);
    try testing.expectEqualStrings("{\"kind\":\"tokens\",\"tokens\":120000}", second.response.previous_compaction_policy_json.?);
    try testing.expectEqualStrings("high", second.state.reasoning_level.?);
    const written = try probe.fake.written(probe.arena.allocator());
    try testing.expect(std.mem.indexOf(u8, written, "{\"request\":{\"settings\":{\"autoCompactEnabled\":true,\"autoCompactWindow\":120000,\"effortLevel\":\"high\"},\"subtype\":\"apply_flag_settings\"}") != null);
    try testing.expect(std.mem.indexOf(u8, written, "{\"request\":{\"settings\":{\"autoCompactEnabled\":null,\"autoCompactWindow\":null},\"subtype\":\"apply_flag_settings\"}") != null);
}

test "a live update is refused for what the CLI cannot take, before anything is written" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.open(&refusal);
    const before = try probe.fake.written(probe.arena.allocator());
    const updater = opened.vtable.update_settings.?;
    try testing.expectError(error.UnsupportedFeature, updater(opened.ptr, probe.arena.allocator(), &.{ .session_id = "s1", .reasoning_level = "off" }, &refusal));
    try testing.expectEqualStrings("reasoning_level", refusal.field);
    refusal = .{};
    try testing.expectError(error.UnsupportedFeature, updater(opened.ptr, probe.arena.allocator(), &.{ .session_id = "s1", .compaction_policy_json = "{\"kind\":\"share\",\"share_percent\":50}" }, &refusal));
    try testing.expectEqualStrings("compaction_policy", refusal.field);
    try testing.expectEqualStrings(before, try probe.fake.written(probe.arena.allocator()));
}

const reopen_reason = "Claude Code restored the conversation; model, effort and compaction settings belong to the loader, not the stored session";

fn validSessionUUID(id: []const u8) bool {
    if (id.len != 36) return false;
    for (id, 0..) |char, index| {
        if (index == 8 or index == 13 or index == 18 or index == 23) {
            if (char != '-') return false;
        } else if (!std.ascii.isHex(char)) return false;
    }
    return true;
}

test "a reopen resumes the bound conversation, reads its loader settings from the native corpus, and holds no live work" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const kept = arena.allocator();
    const path = try std.fs.path.join(kept, &.{ harness_pins.claude_code_corpus, "session-reopen", "native.jsonl" });
    const text = try std.Io.Dir.cwd().readFileAlloc(testing.io, path, kept, .limited(1024 * 1024));
    var lines = std.mem.splitScalar(u8, text, '\n');
    var settings: ?std.json.Value = null;
    while (lines.next()) |line| {
        if (line.len == 0) continue;
        const frame = try std.json.parseFromSliceLeaky(std.json.Value, kept, line, .{});
        const raw = frame.object.get("raw").?.object;
        if (!std.mem.eql(u8, raw.get("type").?.string, "control_response")) continue;
        const response = raw.get("response").?.object.get("response").?;
        if (response.object.get("applied") != null) settings = response;
    }
    const encoded = try std.json.Stringify.valueAlloc(kept, settings.?, .{});
    const body = try std.fmt.allocPrint(kept,
        \\take; printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{s}}}}}\n' "$(field request_id)"
        \\
    , .{encoded});
    const script = try std.mem.concat(kept, u8, &.{ fake_prelude, body, fake_idle });
    var probe: Probe = undefined;
    try probe.init(script);
    defer probe.deinit();
    var refusal: contract.Refusal = .{};
    const id = "9d992266-63b1-4a69-8000-3aaf8b854e5c";
    const opened = try probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .reopen = true, .native_session_id = id }, &refusal);
    probe.handle = opened;
    const state = try opened.state(probe.arena.allocator(), &refusal);
    try testing.expect(state.recovered);
    try testing.expectEqualStrings(id, opened.nativeId());
    try testing.expectEqualStrings(reopen_reason, state.recovery_reason.?);
    try testing.expectEqualStrings("claude-sonnet-4-5", state.current_model_id.?);
    try testing.expectEqualStrings("{\"kind\":\"auto\"}", state.compaction_policy_json.?);
    try testing.expectEqual(oxap_types.SessionStatus.idle, state.status);
    try testing.expectEqual(@as(?[]const u8, null), state.active_run_id);
    try testing.expectEqual(@as(usize, 0), state.active_runs.len);
    try testing.expect(std.mem.indexOf(u8, state.metadata_json.?, id) != null);
    const written = try probe.fake.written(probe.arena.allocator());
    try testing.expect(std.mem.indexOf(u8, written, "get_settings") != null);
    try testing.expect(opened.holdsNoLiveWork());
    try testing.expect(std.mem.indexOf(u8, written, "\"type\":\"user\"") == null);
}

test "a reopen the child cannot load is an unsatisfiable typed refusal" {
    var probe: Probe = undefined;
    try probe.init("#!/bin/sh\nread -r line; exit 3\n");
    defer probe.deinit();
    var refusal: contract.Refusal = .{};
    try testing.expectError(error.UnsupportedFeature, probe.adapter.adapter().open(probe.arena.allocator(), .{ .participant = "user", .reopen = true, .native_session_id = "9d992266-63b1-4a69-8000-3aaf8b854e5c" }, &refusal));
    try testing.expectEqualStrings(contract.feature_open_reopen, refusal.feature);
    try testing.expectEqualStrings(contract.reason_unsatisfiable, refusal.reason);
    var unbound: contract.Refusal = .{};
    try testing.expectError(error.UnsupportedFeature, probe.adapter.adapter().open(probe.arena.allocator(), .{ .participant = "user", .reopen = true }, &unbound));
    try testing.expectEqualStrings(contract.feature_open_reopen, unbound.feature);
    try testing.expectEqualStrings(contract.reason_unsatisfiable, unbound.reason);
}

test "resumed settings replace configured effort and report compaction off and token windows" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    var refusal: contract.Refusal = .{};
    const opened = try probe.open(&refusal);
    const target = Session.cast(opened.ptr);
    const values = [_][]const u8{
        \\{"applied":{"model":"applied","effort":"high"},"effective":{"autoCompactEnabled":false}}
        ,
        \\{"applied":{"model":"applied","effort":null},"effective":{"autoCompactEnabled":true,"autoCompactWindow":120000}}
    };
    for (values, 0..) |json, index| {
        const value = try std.json.parseFromSliceLeaky(std.json.Value, probe.arena.allocator(), json, .{});
        try target.reportSettings(value);
        const state = try opened.state(probe.arena.allocator(), &refusal);
        try testing.expectEqualStrings("applied", state.current_model_id.?);
        if (index == 0) {
            try testing.expectEqualStrings("high", state.reasoning_level.?);
            try testing.expectEqualStrings("{\"kind\":\"off\"}", state.compaction_policy_json.?);
        } else {
            try testing.expectEqual(@as(?[]const u8, null), state.reasoning_level);
            try testing.expectEqualStrings("{\"kind\":\"tokens\",\"tokens\":120000}", state.compaction_policy_json.?);
        }
    }
}

fn hasSessionSelector(args: []const []const u8) bool {
    for (args) |arg| {
        const key = arg[0 .. std.mem.indexOfScalar(u8, arg, '=') orelse arg.len];
        for ([_][]const u8{ "--", "--resume", "-r", "--continue", "-c", "--fork-session", "--session-id" }) |selector| {
            if (std.mem.eql(u8, key, selector)) return true;
        }
    }
    return false;
}

test "a create exposes its native binding before the first turn" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    var refusal: contract.Refusal = .{};
    const opened = try probe.open(&refusal);
    try testing.expect(validSessionUUID(opened.nativeId()));
    const state = try opened.state(probe.arena.allocator(), &refusal);
    try testing.expect(std.mem.indexOf(u8, state.metadata_json.?, opened.nativeId()) != null);
    try testing.expect(!state.recovered);
}

test {
    _ = permission_hook;
    _ = native_list;
    _ = native_read;
}

const provided_tools_json =
    \\[{"name":"echo","description":"echo it","input_schema":{"type":"object","properties":{"text":{"type":"string"}}},"execution_owner":"user","source":"claude-code-native"}]
;

test "provided tools name their server at initialize, are pre-allowed, and the server answers the CLI's MCP initialize, ping, tools/list and anything else" {
    var probe: Probe = undefined;
    try probe.init(
        \\#!/bin/sh
        \\exec 3>>"$(dirname "$0")/stdin.log"
        \\printf '%s\n' "$*" > "$(dirname "$0")/argv.log"
        \\take() { IFS= read -r line || exit 0; printf '%s\n' "$line" >&3; }
        \\field() { printf '%s' "$line" | sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p"; }
        \\take; init=$(field request_id)
        \\printf '{"type":"control_request","request_id":"m1","request":{"subtype":"mcp_message","server_name":"oxap","message":{"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{}},"jsonrpc":"2.0","id":0}}}\n'
        \\take
        \\printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{}}}\n' "$init"
        \\printf '{"type":"control_request","request_id":"m2","request":{"subtype":"mcp_message","server_name":"oxap","message":{"jsonrpc":"2.0","method":"notifications/initialized"}}}\n'
        \\printf '{"type":"control_request","request_id":"m3","request":{"subtype":"mcp_message","server_name":"oxap","message":{"method":"tools/list","jsonrpc":"2.0","id":1}}}\n'
        \\printf '{"type":"control_request","request_id":"m4","request":{"subtype":"mcp_message","server_name":"oxap","message":{"method":"resources/list","jsonrpc":"2.0","id":2}}}\n'
        \\printf '{"type":"control_request","request_id":"m6","request":{"subtype":"mcp_message","server_name":"oxap","message":{"method":"ping","jsonrpc":"2.0","id":4}}}\n'
        \\printf '{"type":"control_request","request_id":"m5","request":{"subtype":"mcp_message","server_name":"other","message":{"method":"tools/list","jsonrpc":"2.0","id":3}}}\n'
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .tools_json = provided_tools_json }, &refusal);
    probe.handle = opened;
    const written = try probe.waitWritten("\"request_id\":\"m5\"");
    try testing.expect(std.mem.indexOf(u8, written, "\"sdkMcpServers\":[\"oxap\"],\"subtype\":\"initialize\"") != null);
    try testing.expect(std.mem.indexOf(u8, written, "{\"response\":{\"request_id\":\"m1\",\"response\":{\"mcp_response\":{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{\"protocolVersion\":\"2025-11-25\",\"capabilities\":{\"tools\":{}},\"serverInfo\":{\"name\":\"oxap\",\"version\":\"0.1\"}}}},\"subtype\":\"success\"},\"type\":\"control_response\"}") != null);
    try testing.expect(std.mem.indexOf(u8, written, "{\"response\":{\"request_id\":\"m2\",\"response\":{},\"subtype\":\"success\"},\"type\":\"control_response\"}") != null);
    try testing.expect(std.mem.indexOf(u8, written, "{\"response\":{\"request_id\":\"m3\",\"response\":{\"mcp_response\":{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"tools\":[{\"name\":\"echo\",\"description\":\"echo it\",\"inputSchema\":{\"type\":\"object\",\"properties\":{\"text\":{\"type\":\"string\"}}}}]}}},\"subtype\":\"success\"},\"type\":\"control_response\"}") != null);
    try testing.expect(std.mem.indexOf(u8, written, "{\"response\":{\"request_id\":\"m4\",\"response\":{\"mcp_response\":{\"jsonrpc\":\"2.0\",\"id\":2,\"error\":{\"code\":-32601,\"message\":\"method not found\"}}},\"subtype\":\"success\"},\"type\":\"control_response\"}") != null);
    try testing.expect(std.mem.indexOf(u8, written, "\"request_id\":\"m5\",\"subtype\":\"error\"") != null);
    try testing.expect(std.mem.indexOf(u8, written, "{\"response\":{\"request_id\":\"m6\",\"response\":{\"mcp_response\":{\"jsonrpc\":\"2.0\",\"id\":4,\"result\":{}}},\"subtype\":\"success\"},\"type\":\"control_response\"}") != null);
    const argv = try probe.fake.tmp.dir.readFileAlloc(testing.io, "argv.log", probe.arena.allocator(), .limited(65536));
    try testing.expect(std.mem.indexOf(u8, argv, "--allowedTools mcp__oxap__echo") != null);
}

test "a provided tool's content parts reach the model as blocks, and a picture the CLI cannot take as a note" {
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const cases = [_]struct { result: []const u8, want: []const u8 }{
        .{ .result = "[{\"type\":\"text\",\"text\":\"a chart\"},{\"type\":\"image\",\"image\":{\"data\":\"aGk=\",\"media_type\":\"image/png\"}}]", .want = "[{\"type\":\"text\",\"text\":\"a chart\"},{\"type\":\"image\",\"data\":\"aGk=\",\"mimeType\":\"image/png\"}]" },
        .{ .result = "[{\"type\":\"image\",\"image\":{\"url\":\"https://example.invalid/a.png\"}}]", .want = "[{\"type\":\"text\",\"text\":\"[image left out: image input requires inline base64 data]\"}]" },
        .{ .result = "[{\"type\":\"image\",\"image\":{\"data\":\"aGk=\",\"media_type\":\"image/png\",\"alt\":1}}]", .want = "[{\"type\":\"text\",\"text\":\"[{\\\"type\\\":\\\"image\\\"," },
        .{ .result = "[{\"type\":\"image\",\"image\":{\"data\":\"aGk=\",\"media_type\":\"image/png\",\"url\":\"\"}}]", .want = "[{\"type\":\"text\",\"text\":\"[{\\\"type\\\":\\\"image\\\"," },
        .{ .result = "[1,2]", .want = "[{\"type\":\"text\",\"text\":\"[1,2]\"}]" },
    };
    for (cases) |case| {
        const stated = try std.json.parseFromSliceLeaky(std.json.Value, arena, case.result, .{});
        const got = try toolResult(arena, .result, stated);
        try testing.expect(std.mem.startsWith(u8, got, try std.mem.concat(arena, u8, &.{ "{\"content\":", case.want })));
    }
}

fn contentOf(arena: std.mem.Allocator, parts: []const oxap_types.ContentPart, refusal: *contract.Refusal) contract.Failure![]const u8 {
    const messages = try arena.dupe(oxap_types.Message, &.{.{ .role = .user, .content = .{ .parts = try arena.dupe(oxap_types.ContentPart, parts) } }});
    return submissionContent(arena, &.{ .session_id = "s1", .messages = messages, .delivery = .auto }, refusal);
}

test "a submission with a picture becomes content blocks in order, and one without stays a string" {
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var refusal = contract.Refusal{};
    try testing.expectEqual(oxap_types.SupportLevel.native, descriptor.level(image_feature));
    const plain = try contentOf(arena, &.{ .{ .text = "a" }, .{ .text = "b" } }, &refusal);
    try testing.expectEqualStrings("\"a\\nb\"", plain);
    const pictured = try contentOf(arena, &.{ .{ .text = "what \"is\" this" }, .{ .image = .{ .data = "aGk=", .media_type = "image/png" } }, .{ .text = "?" } }, &refusal);
    try testing.expectEqualStrings("[{\"text\":\"what \\\"is\\\" this\",\"type\":\"text\"},{\"source\":{\"data\":\"aGk=\",\"media_type\":\"image/png\",\"type\":\"base64\"},\"type\":\"image\"},{\"text\":\"?\",\"type\":\"text\"}]", pictured);
}

test "a submission refuses a picture that is linked, of another type, not base64 or over the limits" {
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const large = repeat("A", 4 << 20);
    const cases = [_]struct { parts: []const oxap_types.ContentPart, says: []const u8 }{
        .{ .parts = &.{.{ .image = .{ .url = "https://example.invalid/a.png", .media_type = "image/png" } }}, .says = "inline base64" },
        .{ .parts = &.{.{ .image = .{ .data = "aGk=", .media_type = "image/tiff" } }}, .says = "media_type" },
        .{ .parts = &.{.{ .image = .{ .data = "a*k=", .media_type = "image/png" } }}, .says = "valid standard base64" },
        .{ .parts = &.{.{ .image = .{ .data = large ++ large, .media_type = "image/png" } }}, .says = "5 MiB" },
        .{ .parts = &.{ .{ .image = .{ .data = large, .media_type = "image/png" } }, .{ .image = .{ .data = large, .media_type = "image/png" } } }, .says = "6 MiB" },
    };
    for (cases) |case| {
        var refusal = contract.Refusal{};
        try testing.expectError(error.InvalidSubmission, contentOf(arena, case.parts, &refusal));
        try testing.expect(std.mem.indexOf(u8, refusal.message, case.says) != null);
    }
}

test "providing tools is advertised with the limits an open enforces" {
    for (descriptor.features) |feature| {
        if (!std.mem.eql(u8, feature.key, contract.feature_tools_provide)) continue;
        try testing.expectEqual(oxap_types.SupportLevel.native, feature.level);
        try testing.expectEqualStrings("{\"max_tools\":64,\"name_pattern\":\"" ++ provided_name_pattern ++ "\",\"schema_dialect\":\"https://json-schema.org/draft/2020-12/schema\"}", feature.limits_json.?);
        return;
    }
    return error.TestUnexpectedResult;
}

test "an open refuses a provided tool another participant owns, under another source, with an unfit name or schema, twice, or under an MCP name, naming it, and lists the ones it takes before the first turn" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    const cases = [_]struct { tools: []const u8, tool: []const u8 }{
        .{ .tools = "[{\"name\":\"echo\",\"execution_owner\":\"someone\",\"source\":\"claude-code-native\"}]", .tool = "echo" },
        .{ .tools = "[{\"name\":\"echo\",\"execution_owner\":\"user\",\"source\":\"elsewhere\"}]", .tool = "echo" },
        .{ .tools = "[{\"name\":\"a.b\",\"execution_owner\":\"user\",\"source\":\"claude-code-native\"}]", .tool = "a.b" },
        .{ .tools = "[{\"name\":\"" ++ repeat("x", 54) ++ "\",\"execution_owner\":\"user\",\"source\":\"claude-code-native\"}]", .tool = repeat("x", 54) },
        .{ .tools = "[{\"name\":\"echo\",\"execution_owner\":\"user\",\"source\":\"claude-code-native\",\"input_schema\":{\"$schema\":\"http://json-schema.org/draft-07/schema#\"}}]", .tool = "echo" },
        .{ .tools = "[{\"name\":\"echo\",\"execution_owner\":\"user\",\"source\":\"claude-code-native\"},{\"name\":\"echo\",\"execution_owner\":\"user\",\"source\":\"claude-code-native\"}]", .tool = "echo" },
        .{ .tools = "[{\"name\":\"mcp__files__read\",\"execution_owner\":\"user\",\"source\":\"claude-code-native\"}]", .tool = "mcp__files__read" },
    };
    for (cases) |case| {
        var refusal = contract.Refusal{};
        try testing.expectError(error.UnsupportedFeature, probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .tools_json = case.tools }, &refusal));
        try testing.expectEqualStrings(contract.feature_tools_provide, refusal.feature);
        try testing.expectEqualStrings(contract.reason_unsatisfiable, refusal.reason);
        try testing.expectEqualStrings(case.tool, refusal.tool);
    }
    const fitting = "[{\"name\":\"Bash\",\"execution_owner\":\"user\",\"source\":\"claude-code-native\"},{\"name\":\"" ++ repeat("x", 53) ++ "\",\"execution_owner\":\"user\",\"source\":\"claude-code-native\"}]";
    var refusal = contract.Refusal{};
    probe.handle = try probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .tools_json = fitting }, &refusal);
    const before_turn = oxap_types.ToolsListRequest{ .session_id = "s1", .allow_degraded_features = &.{contract.feature_tools_list} };
    const lister = probe.handle.?.vtable.tools.?;
    const listed = try lister(probe.handle.?.ptr, probe.arena.allocator(), &before_turn, &refusal);
    try testing.expectEqual(@as(usize, 2), listed.response.tools.len);
    try testing.expectEqualStrings("Bash", listed.response.tools[0].name);
    try testing.expectEqualStrings("user", listed.response.tools[0].execution_owner);
    const endpoint_wide = oxap_types.ToolsListRequest{ .allow_degraded_features = &.{contract.feature_tools_list} };
    const own = try lister(probe.handle.?.ptr, probe.arena.allocator(), &endpoint_wide, &refusal);
    try testing.expectEqual(@as(usize, 0), own.response.tools.len);
}

fn fakeProvidedTurn(comptime pause: []const u8) []const u8 {
    return "take; uuid=$(field uuid)\n" ++
        "printf '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"native-1\",\"tools\":[\"Bash\",\"mcp__oxap__echo\"],\"mcp_servers\":[{\"name\":\"oxap\",\"status\":\"connected\",\"source\":\"sdk\"}],\"model\":\"claude-fake\",\"uuid\":\"i1\"}\\n'\n" ++
        "printf '{\"type\":\"stream_event\",\"event\":{\"type\":\"message_start\"},\"session_id\":\"native-1\",\"parent_tool_use_id\":null,\"uuid\":\"e1\",\"user_message_uuid\":\"%s\"}\\n' \"$uuid\"\n" ++
        "printf '{\"type\":\"assistant\",\"message\":{\"id\":\"msg_1\",\"model\":\"claude-fake\",\"content\":[{\"type\":\"tool_use\",\"id\":\"toolu_p\",\"name\":\"mcp__oxap__echo\",\"input\":{\"text\":\"hi\"}}]},\"parent_tool_use_id\":null,\"session_id\":\"native-1\",\"uuid\":\"a1\"}\\n'\n" ++
        pause ++
        "printf '{\"type\":\"control_request\",\"request_id\":\"call-1\",\"request\":{\"subtype\":\"mcp_message\",\"server_name\":\"oxap\",\"message\":{\"method\":\"tools/call\",\"params\":{\"name\":\"echo\",\"arguments\":{\"text\":\"hi\"},\"_meta\":{\"claudecode/toolUseId\":\"toolu_p\",\"progressToken\":2}},\"jsonrpc\":\"2.0\",\"id\":7}}}\\n'\n" ++
        "take\n" ++
        "printf '{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"tool_use_id\":\"toolu_p\",\"type\":\"tool_result\",\"content\":[{\"type\":\"text\",\"text\":\"hi back\"}]}]},\"parent_tool_use_id\":null,\"session_id\":\"native-1\",\"uuid\":\"u1\"}\\n'\n" ++
        "printf '{\"type\":\"result\",\"subtype\":\"success\",\"duration_ms\":12,\"is_error\":false,\"num_turns\":1,\"session_id\":\"native-1\",\"stop_reason\":\"end_turn\",\"usage\":{\"input_tokens\":7,\"output_tokens\":5},\"terminal_reason\":\"completed\",\"result\":\"done\",\"user_message_uuid\":\"%s\",\"queued_turn_count\":0,\"uuid\":\"r1\"}\\n' \"$uuid\"\n";
}

const fake_provided_turn = fakeProvidedTurn("");
const fake_provided_late_call = fakeProvidedTurn("sleep 1\n");

fn resolveProvided(probe: *Probe, event: contract.Event, request: oxap_types.CallResolveRequest, refusal: *contract.Refusal) !oxap_types.CallResolveResponse {
    _ = event;
    const live = probe.handle.?;
    return live.vtable.resolve_call.?(live.ptr, probe.arena.allocator(), "resolve-1", &request, refusal);
}

fn providedAnswer(probe: *Probe, event: contract.Event) !oxap_types.CallResolveRequest {
    const parsed = try std.json.parseFromSliceLeaky(std.json.Value, probe.arena.allocator(), event.line, .{});
    const payload = parsed.object.get("payload").?.object;
    return .{
        .interaction_id = payload.get("interaction_id").?.string,
        .session_id = payload.get("session_id").?.string,
        .run_id = payload.get("run_id").?.string,
        .tool_call_id = payload.get("tool_call_id").?.string,
        .requested_by = payload.get("requested_by").?.string,
        .responded_by = payload.get("responded_by").?.string,
    };
}

const provided_reply = "{\"response\":{\"request_id\":\"call-1\",\"response\":{\"mcp_response\":{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"hi back\"}],\"isError\":false}}},\"subtype\":\"success\"},\"type\":\"control_response\"}";

test "a provided tool's call reaches the opener as an interaction, and its resolution answers the CLI's held tools/call" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_provided_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    probe.handle = try probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .tools_json = provided_tools_json }, &refusal);
    _ = try probe.submit("use echo", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    const requested = try probe.pumpUntil("action.call.requested", &seen);
    try testing.expect(std.mem.indexOf(u8, requested.line, "\"execution_owner\":\"user\"") != null);
    try testing.expect(std.mem.indexOf(u8, requested.line, "\"name\":\"echo\"") != null);
    try testing.expect(std.mem.indexOf(u8, requested.line, "\"interaction_id\":\"") != null);
    var request = try providedAnswer(&probe, requested);
    request.result_json = "\"hi back\"";
    const accepted = try resolveProvided(&probe, requested, request, &refusal);
    try testing.expect(accepted.accepted);
    _ = try probe.waitWritten(provided_reply);
    _ = try probe.pumpUntil("run.completed", &seen);
    var completed: usize = 0;
    for (seen.items) |event| {
        if (std.mem.indexOf(u8, event.line, "\"type\":\"action.call.completed\"") != null) completed += 1;
    }
    try testing.expectEqual(@as(usize, 1), completed);
    const again = try resolveProvided(&probe, requested, request, &refusal);
    try testing.expect(!again.accepted);
    try testing.expectEqualStrings("already_resolved", again.reason.?);
}

test "an accepted error resolution settles the call with every detail it carried" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_provided_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    probe.handle = try probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .tools_json = provided_tools_json }, &refusal);
    _ = try probe.submit("use echo", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    const requested = try probe.pumpUntil("action.call.requested", &seen);
    var request = try providedAnswer(&probe, requested);
    const details = [_]oxap_types.DetailEntry{.{ .key = "path", .value = "x" }};
    request.err = .{ .code = "tool_failed", .message = "failed", .details = &details };
    try testing.expect((try resolveProvided(&probe, requested, request, &refusal)).accepted);
    const failed = try probe.pumpUntil("action.call.failed", &seen);
    try testing.expect(std.mem.indexOf(u8, failed.line, "\"error\":{\"code\":\"tool_failed\",\"message\":\"failed\",\"details\":{\"path\":\"x\"}}") != null);
}

test "a resolution that comes before the CLI's tools/call answers it when it arrives" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_provided_late_call ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    probe.handle = try probe.adapter.adapter().open(probe.arena.allocator(), .{ .session_id = "s1", .participant = "user", .tools_json = provided_tools_json }, &refusal);
    _ = try probe.submit("use echo", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    const requested = try probe.pumpUntil("action.call.requested", &seen);
    var request = try providedAnswer(&probe, requested);
    request.result_json = "\"hi back\"";
    try testing.expect((try resolveProvided(&probe, requested, request, &refusal)).accepted);
    const before = try probe.fake.written(probe.arena.allocator());
    try testing.expect(std.mem.indexOf(u8, before, "\"request_id\":\"call-1\"") == null);
    _ = try probe.waitWritten(provided_reply);
    _ = try probe.pumpUntil("run.completed", &seen);
}
