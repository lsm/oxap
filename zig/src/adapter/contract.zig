const std = @import("std");
const oxap_types = @import("oxap_types");
const wire = oxap_types;

pub const transcript_page = @import("transcript_page.zig");

pub const TaggedIds = struct {
    tag: [8]u8,
    next: std.atomic.Value(u64) = .init(0),

    pub fn init(entropy: [4]u8) TaggedIds {
        return .{ .tag = std.fmt.bytesToHex(entropy, .lower) };
    }

    pub fn mint(self: *TaggedIds, allocator: std.mem.Allocator, kind: []const u8) std.mem.Allocator.Error![]u8 {
        const n = self.next.fetchAdd(1, .seq_cst) + 1;
        return std.fmt.allocPrint(allocator, "{s}-{s}-{d}", .{ kind, &self.tag, n });
    }
};

test "tagged ids carry the tag drawn at start and one counter across kinds" {
    var ids = TaggedIds.init(.{ 0x0a, 0x1b, 0x2c, 0x3d });
    var scratch = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer scratch.deinit();
    try std.testing.expectEqualStrings("run-0a1b2c3d-1", try ids.mint(scratch.allocator(), "run"));
    try std.testing.expectEqualStrings("session-0a1b2c3d-2", try ids.mint(scratch.allocator(), "session"));
    var other = TaggedIds.init(.{ 0x0a, 0x1b, 0x2c, 0x3e });
    try std.testing.expectEqualStrings("run-0a1b2c3e-1", try other.mint(scratch.allocator(), "run"));
}

pub const Failure = error{
    Unavailable,
    SessionClosed,
    UnknownSession,
    RunActive,
    InvalidSubmission,
    InvalidRequest,
    RunNotFound,
    RunTerminal,
    ReplayCursorFuture,
    InvalidCursor,
    InteractionNotFound,
    InvalidResolution,
    UnsupportedFeature,
    CapabilityDegraded,
    ModelNotFound,
    ToolCatalogUnavailable,
    InvalidSteerTarget,
    BackendFailed,
} || std.mem.Allocator.Error;

pub const reason_unadvertised = "unadvertised";
pub const reason_unsatisfiable = "unsatisfiable";

pub const feature_models_list = "models.list";
pub const feature_model_switch = "session.model.switch";
pub const feature_session_compact = "session.compact";
pub const feature_task_cancel = "session.task.cancel";
pub const feature_task_output = "session.task.output";
pub const feature_transcript_load = "transcript.load";
pub const feature_tools_list = "action.tools.list";
pub const feature_skills_list = "skills.list";
pub const feature_skill_selection = "run.skill_selection";
pub const feature_session_tool_selection = "session.tool_selection";
pub const feature_session_skill_selection = "session.skill_selection";
pub const feature_tools_provide = "action.tools.provide";
pub const feature_tool_sources_attach = "action.tool_sources.attach";
pub const feature_open_subscribe = "session.open.subscribe";
pub const feature_open_reopen = "session.open.reopen";
pub const feature_session_reasoning = "session.reasoning";
pub const feature_compaction_policy = "session.compaction.policy";
pub const mode_session_open = "session_open";
pub const mode_session_live = "session_live";
pub const feature_submit = "session.message.submit";

pub const Refusal = struct {
    feature: []const u8 = "",
    reason: []const u8 = "",
    field: []const u8 = "",
    tool: []const u8 = "",
    source: []const u8 = "",
    detail: []const u8 = "",
    model_id: []const u8 = "",
    backend: []const u8 = "",
    message: []const u8 = "",

    pub fn unsupported(self: *Refusal, feature: []const u8, reason: []const u8) Failure {
        self.* = .{ .feature = feature, .reason = reason };
        return error.UnsupportedFeature;
    }

    pub fn unsupportedField(self: *Refusal, feature: []const u8, reason: []const u8, field: []const u8) Failure {
        self.* = .{ .feature = feature, .reason = reason, .field = field };
        return error.UnsupportedFeature;
    }

    pub fn degraded(self: *Refusal, feature: []const u8) Failure {
        self.* = .{ .feature = feature };
        return error.CapabilityDegraded;
    }

    pub fn missingModel(self: *Refusal, model_id: []const u8) Failure {
        self.* = .{ .model_id = model_id };
        return error.ModelNotFound;
    }

    pub fn fail(self: *Refusal, failure: Failure, message: []const u8) Failure {
        self.* = .{ .message = message };
        return failure;
    }
};

pub const Feature = struct {
    key: []const u8,
    level: oxap_types.SupportLevel,
    reason: ?[]const u8 = null,
    scope: ?[]const u8 = null,
    modes: []const []const u8 = &.{},
    constraints_json: ?[]const u8 = null,
    limits_json: ?[]const u8 = null,
};

pub const Descriptor = struct {
    endpoint: oxap_types.Endpoint,
    capability_revision: []const u8,
    features: []const Feature,
    private_tool_sources: bool = false,
    tools: []const oxap_types.ToolDefinition = &.{},
    sources: []const oxap_types.ToolSourceDescriptor = &.{},
    limits: ?oxap_types.Limits = null,

    pub fn level(self: Descriptor, key: []const u8) oxap_types.SupportLevel {
        for (self.features) |feature| {
            if (std.mem.eql(u8, feature.key, key)) return feature.level;
        }
        return .unavailable;
    }

    pub fn disclosesMode(self: Descriptor, key: []const u8, mode: []const u8) bool {
        for (self.features) |feature| {
            if (!std.mem.eql(u8, feature.key, key)) continue;
            for (feature.modes) |disclosed| {
                if (std.mem.eql(u8, disclosed, mode)) return true;
            }
        }
        return false;
    }
};

pub const ConfiguredSource = struct {
    id: []const u8,
    kind: []const u8,
    display_name: []const u8 = "",
    protocol: []const u8 = "",
    endpoint: []const u8 = "",
    command: []const u8 = "",
    args: []const []const u8 = &.{},
    environment: []const []const u8 = &.{},
    headers: []const std.http.Header = &.{},
    approve_tools: bool = false,
};

pub const ToolAttribution = std.StringHashMapUnmanaged([]const u8);

pub fn copyToolAttribution(arena: std.mem.Allocator, attribution: ?ToolAttribution) !?ToolAttribution {
    const tools = attribution orelse return null;
    var copy: ToolAttribution = .empty;
    try copy.ensureTotalCapacity(arena, tools.count());
    var entries = tools.iterator();
    while (entries.next()) |entry| {
        const name = try arena.dupe(u8, entry.key_ptr.*);
        const source = try arena.dupe(u8, entry.value_ptr.*);
        copy.putAssumeCapacity(name, source);
    }
    return copy;
}

pub const OpenRequest = struct {
    message_json: ?[]const u8 = null,
    tool_attribution: ?ToolAttribution = null,
    session_id: []const u8 = "",
    participant: []const u8,
    metadata: ?std.json.Value = null,
    allow_degraded_features: []const []const u8 = &.{},
    tools_json: ?[]const u8 = null,
    tool_sources_json: ?[]const u8 = null,
    private_tool_sources: []const ConfiguredSource = &.{},
    reopen: bool = false,
    native_session_id: []const u8 = "",
    bound_model_id: []const u8 = "",
    adopted: bool = false,
    reasoning_level: ?[]const u8 = null,
    compaction_policy_json: ?[]const u8 = null,
    tool_choice_json: ?[]const u8 = null,
    skill_choice_json: ?[]const u8 = null,
};

pub const Catalog = struct {
    revision: []const u8,
    response: wire.ModelsResponse,
};

pub const ToolSet = struct {
    revision: []const u8,
    response: wire.ToolsListResponse,
};

pub fn servedFeatures(arena: std.mem.Allocator, features: []const Feature, include_skills: bool) ![]wire.Feature {
    const declared = try arena.alloc(wire.Feature, features.len);
    var count: usize = 0;
    for (features) |feature| {
        if (!include_skills and (std.mem.eql(u8, feature.key, feature_skills_list) or std.mem.eql(u8, feature.key, feature_skill_selection))) continue;
        declared[count] = .{
            .key = feature.key,
            .level = feature.level,
            .scope = feature.scope,
            .reason = feature.reason,
            .modes = feature.modes,
            .constraints_json = feature.constraints_json,
            .limits_json = feature.limits_json,
        };
        count += 1;
    }
    return declared[0..count];
}

pub const SkillSet = struct {
    revision: []const u8,
    response: wire.SkillsListResponse,
};

pub const Resolution = union(enum) {
    input: *const oxap_types.UserInputResolveRequest,
    permission: *const oxap_types.PermissionResolveRequest,
};

pub const Event = struct {
    line: []const u8,
    run_id: []const u8,
    sequence: u64,
};

pub fn sequenceSessionEvent(allocator: std.mem.Allocator, line: []const u8, session_id: []const u8, sequence: u64) Failure![]const u8 {
    var parsed = std.json.parseFromSlice(std.json.Value, allocator, line, .{ .parse_numbers = false }) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => return error.BackendFailed,
    };
    defer parsed.deinit();
    if (parsed.value != .object or parsed.value.object.contains("run_id")) return error.BackendFailed;
    const scope = parsed.value.object.get("session_id") orelse return error.BackendFailed;
    if (scope != .string or !std.mem.eql(u8, scope.string, session_id)) return error.BackendFailed;
    for ([_][]const u8{ "protocol", "version", "profile", "type", "id" }) |key| {
        const value = parsed.value.object.get(key) orelse return error.BackendFailed;
        if (value != .string or value.string.len == 0) return error.BackendFailed;
    }
    for ([_]struct { key: []const u8, value: []const u8 }{
        .{ .key = "protocol", .value = oxap_types.PROTOCOL },
        .{ .key = "version", .value = oxap_types.VERSION },
        .{ .key = "profile", .value = oxap_types.PROFILE },
    }) |field| {
        if (!std.mem.eql(u8, parsed.value.object.get(field.key).?.string, field.value)) return error.BackendFailed;
    }
    const payload = parsed.value.object.get("payload") orelse return error.BackendFailed;
    if (payload != .object) return error.BackendFailed;
    const sequence_text = try std.fmt.allocPrint(parsed.arena.allocator(), "{d}", .{sequence});
    try parsed.value.object.put(parsed.arena.allocator(), "sequence", .{ .number_string = sequence_text });
    return std.json.Stringify.valueAlloc(allocator, parsed.value, .{}) catch return error.OutOfMemory;
}

pub const Activity = enum { idle, running, waiting };

pub const Replay = union(enum) {
    events: []const Event,
    gap: Gap,
};

pub const Gap = struct {
    requested_after: u64,
    oldest_available: u64,
    latest_available: u64,
};

pub const Switched = struct {
    response: oxap_types.SessionModelSwitchResponse,
    state: oxap_types.SessionState,
};

pub const Updated = struct {
    response: oxap_types.SessionSettingsUpdateResponse,
    state: oxap_types.SessionState,
};

pub const StreamFailure = struct {
    run_id: []const u8,
    overflow: bool = false,
};

pub const Session = struct {
    ptr: *anyopaque,
    vtable: *const VTable,

    pub const Ready = struct {
        ctx: *anyopaque,
        notify: *const fn (ctx: *anyopaque) void,
    };

    pub const VTable = struct {
        id: *const fn (ptr: *anyopaque) []const u8,
        state: *const fn (ptr: *anyopaque, arena: std.mem.Allocator, refusal: *Refusal) Failure!oxap_types.SessionState,
        submit: *const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *Refusal) Failure!oxap_types.MessageSubmitResponse,
        resolve: *const fn (ptr: *anyopaque, arena: std.mem.Allocator, resolution: Resolution, refusal: *Refusal) Failure!void,
        cancel: *const fn (ptr: *anyopaque, arena: std.mem.Allocator, run_id: []const u8, refusal: *Refusal) Failure!oxap_types.RunCancelResponse,
        cancel_task: ?*const fn (ptr: *anyopaque, task_id: []const u8, refusal: *Refusal) Failure!oxap_types.TaskCancelResponse = null,
        task_output: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, task_id: []const u8, from: ?u64, refusal: *Refusal) Failure!oxap_types.TaskOutputResponse = null,
        pump: *const fn (ptr: *anyopaque, wait_ns: u64) Failure!bool,
        drain: *const fn (ptr: *anyopaque, allocator: std.mem.Allocator, out: *std.ArrayList(Event)) Failure!void,
        drain_mixed: ?*const fn (ptr: *anyopaque, allocator: std.mem.Allocator, out: *std.ArrayList(Event)) Failure!void = null,
        activity: *const fn (ptr: *anyopaque) Activity,
        close: *const fn (ptr: *anyopaque, force: bool) Failure!void,
        prepare_close: ?*const fn (ptr: *anyopaque, force: bool) Failure!void = null,
        skills: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: *const wire.SkillsListRequest, refusal: *Refusal) Failure!SkillSet = null,
        tool_attribution: ?*const fn (ptr: *anyopaque) ?ToolAttribution = null,
        tools: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.ToolsListRequest, refusal: *Refusal) Failure!ToolSet = null,
        models: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.ModelsRequest, refusal: *Refusal) Failure!Catalog = null,
        switch_model: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.SessionModelSwitchRequest, refusal: *Refusal) Failure!Switched = null,
        update_settings: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.SessionSettingsUpdateRequest, refusal: *Refusal) Failure!Updated = null,
        compact: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.SessionCompactRequest, envelope_id: []const u8, refusal: *Refusal) Failure!oxap_types.MessageSubmitResponse = null,
        resolve_call: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request_id: []const u8, request: *const oxap_types.CallResolveRequest, refusal: *Refusal) Failure!oxap_types.CallResolveResponse = null,
        replay: ?*const fn (ptr: *anyopaque, allocator: std.mem.Allocator, run_id: []const u8, after: u64, refusal: *Refusal) Failure!Replay = null,
        readable: ?*const fn (ptr: *anyopaque) ?std.Io.File.Handle = null,
        set_ready: ?*const fn (ptr: *anyopaque, ready: ?Ready) void = null,
        native_id: ?*const fn (ptr: *anyopaque) []const u8 = null,
        stream_failure: ?*const fn (ptr: *anyopaque) ?StreamFailure = null,
        live_work: ?*const fn (ptr: *anyopaque) bool = null,
        retained_tasks: ?*const fn (ptr: *anyopaque) bool = null,
        owns_queued_prompts: bool = false,
    };

    pub fn id(self: Session) []const u8 {
        return self.vtable.id(self.ptr);
    }

    pub fn ownsQueuedPrompts(self: Session) bool {
        return self.vtable.owns_queued_prompts;
    }

    pub fn setReady(self: Session, ready: ?Ready) bool {
        const set = self.vtable.set_ready orelse return false;
        set(self.ptr, ready);
        return true;
    }

    pub fn holdsNoLiveWork(self: Session) bool {
        const reports = self.vtable.live_work orelse return false;
        return !reports(self.ptr);
    }

    pub fn retainsTasks(self: Session) bool {
        const reports = self.vtable.retained_tasks orelse return false;
        return reports(self.ptr);
    }

    pub fn nativeId(self: Session) []const u8 {
        const read = self.vtable.native_id orelse return "";
        return read(self.ptr);
    }

    pub fn streamFailure(self: Session) ?StreamFailure {
        const read = self.vtable.stream_failure orelse return null;
        return read(self.ptr);
    }

    pub fn state(self: Session, arena: std.mem.Allocator, refusal: *Refusal) Failure!oxap_types.SessionState {
        return self.vtable.state(self.ptr, arena, refusal);
    }

    pub fn submit(self: Session, arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *Refusal) Failure!oxap_types.MessageSubmitResponse {
        return self.vtable.submit(self.ptr, arena, request, envelope_id, refusal);
    }

    pub fn resolve(self: Session, arena: std.mem.Allocator, resolution: Resolution, refusal: *Refusal) Failure!void {
        return self.vtable.resolve(self.ptr, arena, resolution, refusal);
    }

    pub fn cancel(self: Session, arena: std.mem.Allocator, run_id: []const u8, refusal: *Refusal) Failure!oxap_types.RunCancelResponse {
        return self.vtable.cancel(self.ptr, arena, run_id, refusal);
    }

    pub fn pump(self: Session, wait_ns: u64) Failure!bool {
        return self.vtable.pump(self.ptr, wait_ns);
    }

    pub fn drain(self: Session, allocator: std.mem.Allocator, out: *std.ArrayList(Event)) Failure!void {
        const drain_fn = self.vtable.drain_mixed orelse self.vtable.drain;
        return drain_fn(self.ptr, allocator, out);
    }

    pub fn activity(self: Session) Activity {
        return self.vtable.activity(self.ptr);
    }

    pub fn prepareClose(self: Session, force: bool) Failure!void {
        const prepare = self.vtable.prepare_close orelse return;
        try prepare(self.ptr, force);
    }

    pub fn close(self: Session) Failure!void {
        return self.vtable.close(self.ptr, false);
    }

    pub fn teardown(self: Session) void {
        self.vtable.close(self.ptr, true) catch {};
    }
};

pub const NativeSession = struct {
    native_id: []const u8,
    title: []const u8 = "",
    directory: []const u8 = "",
    updated_at_ms: i64 = 0,
    running: bool = false,
    link: []const u8 = "",
};

pub const NativeTurn = struct {
    pub const Role = enum { user, assistant };
    role: Role,
    text: []const u8,
    at_ms: i64 = 0,
};

pub const NativeReadRequest = struct {
    native_id: []const u8,
    directory: []const u8 = "",
    max_turns: usize = std.math.maxInt(usize),
};

pub const TranscriptRequest = struct {
    native_id: []const u8,
    directory: []const u8 = "",
    cursor: ?[]const u8 = null,
    limit: usize = transcript_default_limit,
};

pub const transcript_default_limit: usize = 100;
pub const transcript_page_bytes: usize = 512 * 1024;

pub const TranscriptGap = struct {
    reason: []const u8,
    resumed_at: []const u8 = "",
};

pub const TranscriptPage = struct {
    entries: []const std.json.Value,
    next_cursor: []const u8 = "",
    complete: bool,
    gap: ?TranscriptGap = null,
};

pub const NativeListRequest = struct {
    directory: []const u8 = "",
    limit: usize = 50,
};

pub const NativeSearchRequest = struct {
    directory: []const u8 = "",
    limit: usize = 50,
    term: []const u8,
};

pub const Adapter = struct {
    ptr: *anyopaque,
    vtable: *const VTable,

    pub const VTable = struct {
        probe: *const fn (ptr: *anyopaque, refusal: *Refusal) Failure!Descriptor,
        open: *const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: OpenRequest, refusal: *Refusal) Failure!Session,
        admit: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: OpenRequest, refusal: *Refusal) Failure!void = null,
        native_list: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: NativeListRequest, refusal: *Refusal) Failure![]const NativeSession = null,
        native_link: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, native_id: []const u8) std.mem.Allocator.Error![]const u8 = null,
        native_read: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: NativeReadRequest, refusal: *Refusal) Failure![]const NativeTurn = null,
        native_search: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: NativeSearchRequest, refusal: *Refusal) Failure![]const NativeSession = null,
        transcript_load: ?*const fn (ptr: *anyopaque, arena: std.mem.Allocator, request: TranscriptRequest, refusal: *Refusal) Failure!TranscriptPage = null,
        owns_queued_prompts: bool = false,
    };

    pub fn transcriptLoad(self: Adapter, arena: std.mem.Allocator, request: TranscriptRequest, refusal: *Refusal) ?Failure!TranscriptPage {
        const loads = self.vtable.transcript_load orelse return null;
        return loads(self.ptr, arena, request, refusal);
    }

    pub fn nativeSearch(self: Adapter, arena: std.mem.Allocator, request: NativeSearchRequest, refusal: *Refusal) ?Failure![]const NativeSession {
        const searched = self.vtable.native_search orelse return null;
        return searched(self.ptr, arena, request, refusal);
    }

    pub fn nativeRead(self: Adapter, arena: std.mem.Allocator, request: NativeReadRequest, refusal: *Refusal) ?Failure![]const NativeTurn {
        if (request.native_id.len == 0) return null;
        const reads = self.vtable.native_read orelse return null;
        return reads(self.ptr, arena, request, refusal);
    }

    pub fn nativeLink(self: Adapter, arena: std.mem.Allocator, native_id: []const u8) std.mem.Allocator.Error![]const u8 {
        if (native_id.len == 0) return "";
        const linked = self.vtable.native_link orelse return "";
        return linked(self.ptr, arena, native_id);
    }

    pub fn nativeList(self: Adapter, arena: std.mem.Allocator, request: NativeListRequest, refusal: *Refusal) ?Failure![]const NativeSession {
        const listed = self.vtable.native_list orelse return null;
        return listed(self.ptr, arena, request, refusal);
    }

    pub fn probe(self: Adapter, refusal: *Refusal) Failure!Descriptor {
        return self.vtable.probe(self.ptr, refusal);
    }

    pub fn open(self: Adapter, arena: std.mem.Allocator, request: OpenRequest, refusal: *Refusal) Failure!Session {
        try self.admit(arena, request, refusal);
        return self.vtable.open(self.ptr, arena, request, refusal);
    }

    pub fn admit(self: Adapter, arena: std.mem.Allocator, request: OpenRequest, refusal: *Refusal) Failure!void {
        const admits = self.vtable.admit orelse return;
        return admits(self.ptr, arena, request, refusal);
    }
};

pub const Unavailable = struct {
    backend: []const u8,
    message: []const u8,

    pub fn adapter(self: *Unavailable) Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = open } };
    }

    fn refuse(ptr: *anyopaque, refusal: *Refusal) Failure {
        const self: *Unavailable = @ptrCast(@alignCast(ptr));
        refusal.* = .{ .backend = self.backend, .message = self.message };
        return error.Unavailable;
    }

    fn probe(ptr: *anyopaque, refusal: *Refusal) Failure!Descriptor {
        return refuse(ptr, refusal);
    }

    fn open(ptr: *anyopaque, arena: std.mem.Allocator, request: OpenRequest, refusal: *Refusal) Failure!Session {
        _ = arena;
        _ = request;
        return refuse(ptr, refusal);
    }
};

const RunControl = struct { key: []const u8, present: bool };

fn runControls(request: *const oxap_types.MessageSubmitRequest) [5]RunControl {
    return .{
        .{ .key = "run.instructions", .present = request.instructions != null },
        .{ .key = "run.model_selection", .present = request.model_id != null },
        .{ .key = "run.structured_output", .present = request.output_schema_json != null },
        .{ .key = "run.tool_selection", .present = request.tool_choice_json != null },
        .{ .key = feature_skill_selection, .present = request.skill_choice_json != null },
    };
}

pub fn refuseSteerControls(descriptor: Descriptor, request: *const oxap_types.MessageSubmitRequest, refusal: *Refusal) Failure!void {
    try refuseUnadvertisedControls(descriptor, request, refusal);
    for (runControls(request)) |control| {
        if (control.present) return refusal.unsupported(control.key, reason_unsatisfiable);
    }
}

pub fn refuseUnadvertisedControls(descriptor: Descriptor, request: *const oxap_types.MessageSubmitRequest, refusal: *Refusal) Failure!void {
    for (runControls(request)) |control| {
        if (!control.present) continue;
        switch (descriptor.level(control.key)) {
            .unavailable => return refusal.unsupported(control.key, reason_unadvertised),
            .degraded => if (!request.allowsDegraded(control.key)) return refusal.degraded(control.key),
            .native, .emulated => {},
        }
    }
    const mode = deliveryFeature(request.delivery) orelse return;
    switch (descriptor.level(mode)) {
        .unavailable => return refusal.unsupported(mode, reason_unadvertised),
        .degraded => if (!request.allowsDegraded(mode)) return refusal.degraded(mode),
        .native, .emulated => {},
    }
}

fn deliveryFeature(delivery: oxap_types.RequestedDelivery) ?[]const u8 {
    return switch (delivery) {
        .auto => null,
        .queue => "session.message.delivery.queue",
        .steer => "session.message.delivery.steer",
        .btw => "session.message.delivery.btw",
    };
}

pub fn carriesEntries(raw: ?[]const u8) bool {
    var bare: [8]u8 = undefined;
    var kept: usize = 0;
    for (raw orelse return false) |byte| {
        if (std.ascii.isWhitespace(byte)) continue;
        if (kept == bare.len) return true;
        bare[kept] = byte;
        kept += 1;
    }
    const text = bare[0..kept];
    if (std.mem.eql(u8, text, "[]")) return false;
    if (std.mem.eql(u8, text, "{}")) return false;
    if (std.mem.eql(u8, text, "null")) return false;
    return true;
}

pub fn refuseUnadvertisedOpenElections(descriptor: Descriptor, request: *const oxap_types.SessionOpenRequest, refusal: *Refusal) Failure!void {
    const elections = [_]struct { key: []const u8, present: bool }{
        .{ .key = feature_tool_sources_attach, .present = carriesEntries(request.tool_sources_json) },
        .{ .key = feature_open_subscribe, .present = request.subscribe },
        .{ .key = feature_open_reopen, .present = request.reopen },
        .{ .key = feature_tools_provide, .present = carriesEntries(request.tools_json) },
    };
    for (elections) |election| {
        if (!election.present) continue;
        switch (descriptor.level(election.key)) {
            .unavailable => return refusal.unsupported(election.key, reason_unadvertised),
            .degraded => if (!request.allowsDegraded(election.key)) return refusal.degraded(election.key),
            .native, .emulated => {},
        }
    }
    const settings = [_]struct { key: []const u8, field: []const u8, present: bool }{
        .{ .key = feature_session_reasoning, .field = "reasoning_level", .present = request.reasoning_level != null },
        .{ .key = feature_compaction_policy, .field = "compaction_policy", .present = request.compaction_policy_json != null },
        .{ .key = feature_session_skill_selection, .field = "skill_choice", .present = request.skill_choice_json != null },
        .{ .key = feature_session_tool_selection, .field = "tool_choice", .present = request.tool_choice_json != null },
    };
    for (settings) |setting| {
        if (!setting.present) continue;
        const level = descriptor.level(setting.key);
        if (level == .unavailable or !descriptor.disclosesMode(setting.key, mode_session_open)) {
            return refusal.unsupportedField(setting.key, reason_unadvertised, setting.field);
        }
        if (level == .degraded and !request.allowsDegraded(setting.key)) return refusal.degraded(setting.key);
    }
}

pub fn refuseCredentialReferences(arena: std.mem.Allocator, raw: ?[]const u8, refusal: *Refusal) Failure!void {
    const input = raw orelse return;
    const list = std.json.parseFromSliceLeaky([]std.json.Value, arena, input, .{}) catch |err| {
        if (err == error.OutOfMemory) return error.OutOfMemory;
        return;
    };
    for (list) |entry| {
        if (entry != .object or !entry.object.contains("credential_ref")) continue;
        const id = entry.object.get("id") orelse .null;
        refusal.* = .{
            .feature = feature_tool_sources_attach,
            .reason = reason_unsatisfiable,
            .source = if (id == .string) id.string else "",
        };
        return error.UnsupportedFeature;
    }
}

pub fn refuseUnadvertisedLiveSettings(descriptor: Descriptor, request: *const oxap_types.SessionSettingsUpdateRequest, refusal: *Refusal) Failure!void {
    const settings = [_]struct { key: []const u8, field: []const u8, present: bool }{
        .{ .key = feature_session_reasoning, .field = "reasoning_level", .present = request.reasoning_level != null },
        .{ .key = feature_compaction_policy, .field = "compaction_policy", .present = request.compaction_policy_json != null },
    };
    for (settings) |setting| {
        if (!setting.present) continue;
        const level = descriptor.level(setting.key);
        if (level == .unavailable or !descriptor.disclosesMode(setting.key, mode_session_live)) {
            return refusal.unsupportedField(setting.key, reason_unadvertised, setting.field);
        }
        if (level == .degraded and !request.allowsDegraded(setting.key)) return refusal.degraded(setting.key);
    }
}

pub fn refuseUnadvertisedOpen(descriptor: Descriptor, request: *const oxap_types.SessionOpenRequest, refusal: *Refusal) Failure!void {
    try refuseUnadvertisedOpenElections(descriptor, request, refusal);
    if (request.message_json != null) return refusal.unsupportedField(feature_submit, reason_unsatisfiable, "message");
}

pub const ToolChoice = wire.ToolChoice;

pub fn parseToolChoice(arena: std.mem.Allocator, text: []const u8) error{ OutOfMemory, InvalidPolicy }!ToolChoice {
    const document = std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{ .allocate = .alloc_always }) catch |err| {
        if (err == error.OutOfMemory) return error.OutOfMemory;
        return error.InvalidPolicy;
    };
    if (document != .object) return error.InvalidPolicy;
    var choice = ToolChoice{};
    var carried: usize = 0;
    var it = document.object.iterator();
    while (it.next()) |entry| {
        const value = entry.value_ptr.*;
        if (value != .array) return error.InvalidPolicy;
        const listed = try arena.alloc([]const u8, value.array.items.len);
        for (value.array.items, listed) |item, *slot| {
            if (item != .string and item != .null) return error.InvalidPolicy;
            slot.* = if (item == .string) item.string else "";
        }
        if (std.mem.eql(u8, entry.key_ptr.*, "allowed")) {
            choice.allowed = listed;
        } else if (std.mem.eql(u8, entry.key_ptr.*, "disallowed")) {
            choice.disallowed = listed;
        } else return error.InvalidPolicy;
        carried += 1;
    }
    if (carried != 1) return error.InvalidPolicy;
    return choice;
}

pub fn toolChoiceDefect(arena: std.mem.Allocator, text: []const u8) error{OutOfMemory}![]const u8 {
    const generic = "tool_choice is not the typed policy";
    const document = std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{ .allocate = .alloc_always }) catch |err| {
        if (err == error.OutOfMemory) return error.OutOfMemory;
        return generic;
    };
    if (document == .null) return "tool_choice is null, which is not the typed policy";
    if (document != .object) return std.fmt.allocPrint(arena, "{s}: json: cannot unmarshal {s} into Go value of type protocol.ToolChoice", .{ generic, goKind(document) });
    var it = document.object.iterator();
    while (it.next()) |entry| {
        const key = entry.key_ptr.*;
        const known = std.mem.eql(u8, key, "allowed") or std.mem.eql(u8, key, "disallowed");
        if (!known) return std.fmt.allocPrint(arena, "{s}: json: unknown field \"{s}\"", .{ generic, key });
        const value = entry.value_ptr.*;
        if (value == .null) continue;
        if (value != .array) return std.fmt.allocPrint(arena, "{s}: json: cannot unmarshal {s} into Go struct field ToolChoice.{s} of type []string", .{ generic, goKind(value), key });
        for (value.array.items, 0..) |item, index| {
            if (item != .string and item != .null) return std.fmt.allocPrint(arena, "{s}: json: cannot unmarshal {s} into ToolChoice.{s}.{d} of type string", .{ generic, goKind(item), key, index });
        }
    }
    const allowed = document.object.get("allowed");
    const disallowed = document.object.get("disallowed");
    if (allowed == null and disallowed == null) return "tool_choice carries neither allowed nor disallowed";
    if (allowed != null and disallowed != null) return "tool_choice allowed and disallowed are mutually exclusive";
    if (allowed) |value| if (value == .null) return "tool_choice allowed is null, which is not a list of tool names";
    if (disallowed) |value| if (value == .null) return "tool_choice disallowed is null, which is not a list of tool names";
    return generic;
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

pub const QuestionKind = enum { text, single_choice, multi_choice };

pub const Question = struct {
    id: []const u8,
    kind: QuestionKind,
    required: bool = false,
    options: []const []const u8 = &.{},

    fn offers(self: Question, option: []const u8) bool {
        for (self.options) |offered| {
            if (std.mem.eql(u8, offered, option)) return true;
        }
        return false;
    }
};

pub fn validInputAnswer(question: Question, answer: oxap_types.InputAnswer) bool {
    if (!std.mem.eql(u8, answer.question_id, question.id)) return false;
    const has_text = if (answer.text) |text| text.len > 0 else false;
    if (answer.text != null and answer.selected_option_ids.len != 0) return false;
    switch (question.kind) {
        .text => if (answer.text == null or (question.required and !has_text)) return false,
        .single_choice => if (answer.selected_option_ids.len != 1) return false,
        .multi_choice => if (answer.selected_option_ids.len == 0) return false,
    }
    for (answer.selected_option_ids, 0..) |selected, index| {
        if (selected.len == 0 or !question.offers(selected)) return false;
        for (answer.selected_option_ids[0..index]) |earlier| {
            if (std.mem.eql(u8, earlier, selected)) return false;
        }
    }
    return true;
}

const testing = std.testing;

const probe_features = [_]Feature{
    .{ .key = "run.model_selection", .level = .native },
    .{ .key = "run.instructions", .level = .degraded },
    .{ .key = feature_open_subscribe, .level = .degraded },
};

const probe_descriptor = Descriptor{
    .endpoint = .{ .id = "probe.endpoint" },
    .capability_revision = "probe-v1",
    .features = &probe_features,
};

fn submitWith(model_id: ?[]const u8, instructions: ?[]const u8, output_schema: ?[]const u8, tool_choice: ?[]const u8, allowed: []const []const u8) oxap_types.MessageSubmitRequest {
    return .{
        .session_id = "s",
        .messages = &.{},
        .delivery = .auto,
        .model_id = model_id,
        .instructions = instructions,
        .output_schema_json = output_schema,
        .tool_choice_json = tool_choice,
        .allow_degraded_features = allowed,
    };
}

const Gated = struct {
    opened: usize = 0,

    fn adapter(self: *Gated) Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = gatedProbe, .open = gatedOpen, .admit = gatedAdmit } };
    }

    fn gatedProbe(ptr: *anyopaque, refusal: *Refusal) Failure!Descriptor {
        _ = ptr;
        return refusal.fail(error.BackendFailed, "not probed");
    }

    fn gatedOpen(ptr: *anyopaque, arena: std.mem.Allocator, request: OpenRequest, refusal: *Refusal) Failure!Session {
        _ = arena;
        _ = request;
        const self: *Gated = @ptrCast(@alignCast(ptr));
        self.opened += 1;
        return refusal.fail(error.BackendFailed, "opened");
    }

    fn gatedAdmit(ptr: *anyopaque, arena: std.mem.Allocator, request: OpenRequest, refusal: *Refusal) Failure!void {
        _ = ptr;
        _ = arena;
        if (request.reasoning_level != null) return refusal.unsupported(feature_session_reasoning, reason_unsatisfiable);
    }
};

test "open admits the request first, so whatever admit refuses is never opened" {
    var gated = Gated{};
    var refusal = Refusal{};
    try testing.expectError(error.UnsupportedFeature, gated.adapter().open(testing.allocator, .{ .participant = "p", .reasoning_level = "max" }, &refusal));
    try testing.expectEqualStrings(feature_session_reasoning, refusal.feature);
    try testing.expectEqual(@as(usize, 0), gated.opened);
    try testing.expectError(error.BackendFailed, gated.adapter().open(testing.allocator, .{ .participant = "p" }, &refusal));
    try testing.expectEqual(@as(usize, 1), gated.opened);
}

test "a descriptor reports a key it never listed as unavailable" {
    try testing.expectEqual(oxap_types.SupportLevel.native, probe_descriptor.level("run.model_selection"));
    try testing.expectEqual(oxap_types.SupportLevel.unavailable, probe_descriptor.level("run.tool_selection"));
}

test "an unadvertised run control is refused naming its key and the unadvertised reason" {
    var refusal = Refusal{};
    const request = submitWith(null, null, null, "{\"type\":\"auto\"}", &.{});
    try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedControls(probe_descriptor, &request, &refusal));
    try testing.expectEqualStrings("run.tool_selection", refusal.feature);
    try testing.expectEqualStrings(reason_unadvertised, refusal.reason);
}

test "a degraded run control needs the caller's consent, and an advertised one passes" {
    var refusal = Refusal{};
    const unconsented = submitWith(null, "be brief", null, null, &.{});
    try testing.expectError(error.CapabilityDegraded, refuseUnadvertisedControls(probe_descriptor, &unconsented, &refusal));
    try testing.expectEqualStrings("run.instructions", refusal.feature);

    const consented = submitWith("m", "be brief", null, null, &.{"run.instructions"});
    try refuseUnadvertisedControls(probe_descriptor, &consented, &refusal);
}

test "controls are judged in the order instructions, model, structured output, tool selection" {
    var refusal = Refusal{};
    const bare = Descriptor{ .endpoint = .{ .id = "e" }, .capability_revision = "r", .features = &.{} };
    const every = submitWith("m", "i", "{}", "{}", &.{});
    try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedControls(bare, &every, &refusal));
    try testing.expectEqualStrings("run.instructions", refusal.feature);

    const without_instructions = submitWith("m", null, "{}", "{}", &.{});
    try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedControls(bare, &without_instructions, &refusal));
    try testing.expectEqualStrings("run.model_selection", refusal.feature);

    const schema_and_choice = submitWith(null, null, "{}", "{}", &.{});
    try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedControls(bare, &schema_and_choice, &refusal));
    try testing.expectEqualStrings("run.structured_output", refusal.feature);
}

test "a non-auto delivery is judged under its own key after the run controls, and auto is never gated" {
    var refusal = Refusal{};
    const bare = Descriptor{ .endpoint = .{ .id = "e" }, .capability_revision = "r", .features = &.{} };
    const modes = [_]struct { delivery: oxap_types.RequestedDelivery, key: []const u8 }{
        .{ .delivery = .queue, .key = "session.message.delivery.queue" },
        .{ .delivery = .steer, .key = "session.message.delivery.steer" },
        .{ .delivery = .btw, .key = "session.message.delivery.btw" },
    };
    for (modes) |mode| {
        var request = submitWith(null, null, null, null, &.{});
        request.delivery = mode.delivery;
        try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedControls(bare, &request, &refusal));
        try testing.expectEqualStrings(mode.key, refusal.feature);
        try testing.expectEqualStrings(reason_unadvertised, refusal.reason);
    }

    var instructed = submitWith(null, "i", null, null, &.{});
    instructed.delivery = .queue;
    try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedControls(bare, &instructed, &refusal));
    try testing.expectEqualStrings("run.instructions", refusal.feature);

    const plain = submitWith(null, null, null, null, &.{});
    try refuseUnadvertisedControls(bare, &plain, &refusal);
}

test "a degraded delivery mode needs the caller's consent, and an advertised one passes" {
    var refusal = Refusal{};
    const offered = [_]Feature{
        .{ .key = "session.message.delivery.queue", .level = .degraded },
        .{ .key = "session.message.delivery.steer", .level = .native },
    };
    const descriptor = Descriptor{ .endpoint = .{ .id = "e" }, .capability_revision = "r", .features = &offered };

    var unconsented = submitWith(null, null, null, null, &.{});
    unconsented.delivery = .queue;
    try testing.expectError(error.CapabilityDegraded, refuseUnadvertisedControls(descriptor, &unconsented, &refusal));
    try testing.expectEqualStrings("session.message.delivery.queue", refusal.feature);

    var consented = submitWith(null, null, null, null, &.{"session.message.delivery.queue"});
    consented.delivery = .queue;
    try refuseUnadvertisedControls(descriptor, &consented, &refusal);

    var steered = submitWith(null, null, null, null, &.{});
    steered.delivery = .steer;
    try refuseUnadvertisedControls(descriptor, &steered, &refusal);
}

test "an open is refused for each election its descriptor does not carry" {
    var refusal = Refusal{};
    const bare = Descriptor{ .endpoint = .{ .id = "e" }, .capability_revision = "r", .features = &.{} };

    const plain = oxap_types.SessionOpenRequest{ .session_id = "s" };
    try refuseUnadvertisedOpen(bare, &plain, &refusal);

    const attaching = oxap_types.SessionOpenRequest{ .tool_sources_json = "[{\"id\":\"x\"}]" };
    try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedOpen(bare, &attaching, &refusal));
    try testing.expectEqualStrings(feature_tool_sources_attach, refusal.feature);
    try testing.expectEqualStrings(reason_unadvertised, refusal.reason);

    const providing = oxap_types.SessionOpenRequest{ .tools_json = "[{\"name\":\"t\"}]" };
    try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedOpen(bare, &providing, &refusal));
    try testing.expectEqualStrings(feature_tools_provide, refusal.feature);

    const subscribing = oxap_types.SessionOpenRequest{ .subscribe = true };
    try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedOpen(bare, &subscribing, &refusal));
    try testing.expectEqualStrings(feature_open_subscribe, refusal.feature);

    const compound = oxap_types.SessionOpenRequest{ .message_json = "{}" };
    try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedOpen(bare, &compound, &refusal));
    try testing.expectEqualStrings(feature_submit, refusal.feature);
    try testing.expectEqualStrings(reason_unsatisfiable, refusal.reason);
    try testing.expectEqualStrings("message", refusal.field);
}

test "a degraded subscription at open needs the caller's consent" {
    var refusal = Refusal{};
    const unconsented = oxap_types.SessionOpenRequest{ .subscribe = true };
    try testing.expectError(error.CapabilityDegraded, refuseUnadvertisedOpen(probe_descriptor, &unconsented, &refusal));
    try testing.expectEqualStrings(feature_open_subscribe, refusal.feature);

    const consented = oxap_types.SessionOpenRequest{ .subscribe = true, .allow_degraded_features = &.{feature_open_subscribe} };
    try refuseUnadvertisedOpen(probe_descriptor, &consented, &refusal);
}

test "a session setting at open needs its feature to take it at open, and a degraded one the caller's consent" {
    var refusal = Refusal{};
    const live_only = [_]Feature{.{ .key = feature_session_reasoning, .level = .native, .modes = &.{"session_live"} }};
    const asks_level = oxap_types.SessionOpenRequest{ .reasoning_level = "high" };
    try testing.expectError(error.UnsupportedFeature, refuseUnadvertisedOpenElections(.{ .endpoint = .{ .id = "e" }, .capability_revision = "r", .features = &live_only }, &asks_level, &refusal));
    try testing.expectEqualStrings(feature_session_reasoning, refusal.feature);
    try testing.expectEqualStrings("reasoning_level", refusal.field);

    const at_open = [_]Feature{
        .{ .key = feature_session_reasoning, .level = .native, .modes = &.{mode_session_open} },
        .{ .key = feature_compaction_policy, .level = .degraded, .modes = &.{mode_session_open} },
    };
    const descriptor = Descriptor{ .endpoint = .{ .id = "e" }, .capability_revision = "r", .features = &at_open };
    try refuseUnadvertisedOpenElections(descriptor, &asks_level, &refusal);
    const asks_policy = oxap_types.SessionOpenRequest{ .compaction_policy_json = "{\"kind\":\"off\"}" };
    try testing.expectError(error.CapabilityDegraded, refuseUnadvertisedOpenElections(descriptor, &asks_policy, &refusal));
    const consents = oxap_types.SessionOpenRequest{ .compaction_policy_json = "{\"kind\":\"off\"}", .allow_degraded_features = &.{feature_compaction_policy} };
    try refuseUnadvertisedOpenElections(descriptor, &consents, &refusal);
}

test "an unavailable backend refuses both probe and open, naming itself" {
    var unavailable = Unavailable{ .backend = "hermes", .message = "the hermes backend is not in this build" };
    const adapter = unavailable.adapter();
    var refusal = Refusal{};
    try testing.expectError(error.Unavailable, adapter.probe(&refusal));
    try testing.expectEqualStrings("hermes", refusal.backend);
    refusal = .{};
    try testing.expectError(error.Unavailable, adapter.open(testing.allocator, .{ .participant = "user" }, &refusal));
    try testing.expectEqualStrings("the hermes backend is not in this build", refusal.message);
}

test "an input answer is valid only in the shape its question asks for" {
    const text = Question{ .id = "note", .kind = .text, .required = true };
    const single = Question{ .id = "pick", .kind = .single_choice, .options = &.{ "a", "b" } };
    const multi = Question{ .id = "many", .kind = .multi_choice, .options = &.{ "x", "y" } };
    const cases = [_]struct { question: Question, answer: oxap_types.InputAnswer, valid: bool }{
        .{ .question = text, .answer = .{ .question_id = "note", .text = "hello" }, .valid = true },
        .{ .question = text, .answer = .{ .question_id = "note" }, .valid = false },
        .{ .question = text, .answer = .{ .question_id = "note", .text = "" }, .valid = false },
        .{ .question = text, .answer = .{ .question_id = "note", .text = "hello", .selected_option_ids = &.{"a"} }, .valid = false },
        .{ .question = text, .answer = .{ .question_id = "other", .text = "hello" }, .valid = false },
        .{ .question = single, .answer = .{ .question_id = "pick", .selected_option_ids = &.{"a"} }, .valid = true },
        .{ .question = single, .answer = .{ .question_id = "pick" }, .valid = false },
        .{ .question = single, .answer = .{ .question_id = "pick", .selected_option_ids = &.{ "a", "b" } }, .valid = false },
        .{ .question = single, .answer = .{ .question_id = "pick", .selected_option_ids = &.{"c"} }, .valid = false },
        .{ .question = single, .answer = .{ .question_id = "pick", .selected_option_ids = &.{""} }, .valid = false },
        .{ .question = single, .answer = .{ .question_id = "pick", .text = "a" }, .valid = false },
        .{ .question = single, .answer = .{ .question_id = "pick", .text = "", .selected_option_ids = &.{"a"} }, .valid = false },
        .{ .question = multi, .answer = .{ .question_id = "many", .selected_option_ids = &.{"x"} }, .valid = true },
        .{ .question = multi, .answer = .{ .question_id = "many", .selected_option_ids = &.{ "x", "y" } }, .valid = true },
        .{ .question = multi, .answer = .{ .question_id = "many" }, .valid = false },
        .{ .question = multi, .answer = .{ .question_id = "many", .selected_option_ids = &.{ "x", "x" } }, .valid = false },
        .{ .question = multi, .answer = .{ .question_id = "many", .selected_option_ids = &.{ "x", "z" } }, .valid = false },
    };
    for (cases) |case| {
        try testing.expectEqual(case.valid, validInputAnswer(case.question, case.answer));
    }
}

test "an optional text answer may carry empty text under Decision 0056" {
    const question = Question{ .id = "note", .kind = .text };
    try testing.expect(validInputAnswer(question, .{ .question_id = "note", .text = "" }));
    try testing.expect(validInputAnswer(question, .{ .question_id = "note", .text = "é漢😀" }));
    try testing.expect(!validInputAnswer(question, .{ .question_id = "note" }));
    try testing.expect(!validInputAnswer(question, .{ .question_id = "note", .text = "", .selected_option_ids = &.{"a"} }));
}

test "a malformed tool_choice is worded as goxap's decoder words it, first defect in document order" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const cases = [_]struct { text: []const u8, want: []const u8 }{
        .{ .text = "5", .want = "tool_choice is not the typed policy: json: cannot unmarshal number into Go value of type protocol.ToolChoice" },
        .{ .text = "[]", .want = "tool_choice is not the typed policy: json: cannot unmarshal array into Go value of type protocol.ToolChoice" },
        .{ .text = "{\"allowed\":\"x\"}", .want = "tool_choice is not the typed policy: json: cannot unmarshal string into Go struct field ToolChoice.allowed of type []string" },
        .{ .text = "{\"allowed\":[true]}", .want = "tool_choice is not the typed policy: json: cannot unmarshal bool into ToolChoice.allowed.0 of type string" },
        .{ .text = "{\"disallowed\":[\"a\",{}]}", .want = "tool_choice is not the typed policy: json: cannot unmarshal object into ToolChoice.disallowed.1 of type string" },
        .{ .text = "{\"x\":1,\"allowed\":5}", .want = "tool_choice is not the typed policy: json: unknown field \"x\"" },
        .{ .text = "{\"allowed\":5,\"x\":1}", .want = "tool_choice is not the typed policy: json: cannot unmarshal number into Go struct field ToolChoice.allowed of type []string" },
        .{ .text = "null", .want = "tool_choice is null, which is not the typed policy" },
        .{ .text = "{}", .want = "tool_choice carries neither allowed nor disallowed" },
        .{ .text = "{\"allowed\":[],\"disallowed\":[]}", .want = "tool_choice allowed and disallowed are mutually exclusive" },
        .{ .text = "{\"disallowed\":null}", .want = "tool_choice disallowed is null, which is not a list of tool names" },
    };
    for (cases) |case| try testing.expectEqualStrings(case.want, try toolChoiceDefect(arena.allocator(), case.text));
    const nulled = try parseToolChoice(arena.allocator(), "{\"allowed\":[null]}");
    try testing.expectEqualStrings("", nulled.allowed.?[0]);
}

fn checkSessionEventAllocation(allocator: std.mem.Allocator) !void {
    const line = try sequenceSessionEvent(allocator, "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"id\":\"e\",\"type\":\"session.task.started\",\"session_id\":\"s\",\"payload\":{}}", "s", 3);
    defer allocator.free(line);
    try std.testing.expect(std.mem.indexOf(u8, line, "\"sequence\":3") != null);
}

test "session event sequencing checks scope and releases failed allocations" {
    try std.testing.checkAllAllocationFailures(std.testing.allocator, checkSessionEventAllocation, .{});
    const exact = try sequenceSessionEvent(std.testing.allocator, "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"id\":\"e\",\"type\":\"session.task.started\",\"session_id\":\"s\",\"payload\":{\"number\":18446744073709551615,\"fraction\":1.234567890123456789}}", "s", 1);
    defer std.testing.allocator.free(exact);
    try std.testing.expect(std.mem.indexOf(u8, exact, "18446744073709551615") != null);
    try std.testing.expect(std.mem.indexOf(u8, exact, "1.234567890123456789") != null);
    const maxed = try sequenceSessionEvent(std.testing.allocator, "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"id\":\"e\",\"type\":\"session.task.started\",\"session_id\":\"s\",\"payload\":{}}", "s", std.math.maxInt(u64));
    defer std.testing.allocator.free(maxed);
    try std.testing.expect(std.mem.indexOf(u8, maxed, "\"sequence\":18446744073709551615") != null);
    try std.testing.expectError(error.BackendFailed, sequenceSessionEvent(std.testing.allocator, "{\"session_id\":\"other\"}", "s", 1));
    try std.testing.expectError(error.BackendFailed, sequenceSessionEvent(std.testing.allocator, "{\"session_id\":\"s\",\"run_id\":\"r\"}", "s", 1));
}
