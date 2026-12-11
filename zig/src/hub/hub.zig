const repeat = @import("repeat").repeat;
const std = @import("std");
const builtin = @import("builtin");
const oxap_types = @import("oxap_types");
pub const config = @import("config");
pub const session_tool_sources = @import("session_tool_sources.zig");
const contract = @import("contract");
const memory = @import("memory");
const compat = @import("compat");
const process = @import("process");
const oxap_envelope = @import("oxap_envelope");
pub const binding = @import("binding.zig");
pub const run_store = @import("run_store.zig");
const ready = @import("ready.zig");

pub const default_stream_queue = 64;
pub const default_journal_capacity = 256;
pub const default_hold_ns = 30 * std.time.ns_per_s;
pub const default_shutdown_ns = 10 * std.time.ns_per_s;
pub const close_attempts = 3;
pub const close_retry_wait_ns = 100 * std.time.ns_per_ms;
pub const default_participant = "user";
pub const pass_sessions: usize = 64;
pub const pass_budget_ns: u64 = 4 * std.time.ns_per_ms;

pub const Failure = error{
    UnknownAdapter,
    AdapterExists,
    UnknownSession,
    SessionExists,
    DirectoryMismatch,
    ScopeMismatch,
    NoRunToResume,
    StaleCapabilities,
    UnresolvableAttachment,
    InvalidCursor,
    SubscriptionFull,
    AdapterDescriptorUnbound,
    CatalogMisScoped,
    CatalogUnlabelled,
    ConfigRefused,
    RunStoreUnreadable,
    UnknownWithdrawal,
} || contract.Failure;

pub const OpenRefusal = struct {
    reason: contract.Refusal = .{},
    expected_revision: []const u8 = "",
    current_revision: []const u8 = "",
};

pub const Options = struct {
    max_subscriptions: usize = 0,
    stream_queue: usize = default_stream_queue,
    journal_capacity: usize = default_journal_capacity,
    hold_ns: u64 = default_hold_ns,
    shutdown_ns: u64 = default_shutdown_ns,
    tool_sources: []const contract.ConfiguredSource = &.{},
    session_tool_source_dir: ?std.Io.Dir = null,
    bindings: ?binding.Bindings = null,
    runs: ?run_store.Runs = null,
    park_after_ns: u64 = 0,
};

pub const Ending = enum {
    open,
    overflow,
    stream_failed,
    session_closed,
    expired,
};

const Pending = struct {
    line: []u8,
    run_id: []u8,
    sequence: u64,
    terminal: bool,

    fn deinit(self: Pending, allocator: std.mem.Allocator) void {
        allocator.free(self.line);
        allocator.free(self.run_id);
    }
};

pub const Delivery = struct {
    line: []const u8,
    run_id: []const u8,
    sequence: u64,
};

pub const SubscribeOptions = struct {
    run_id: []const u8 = "",
    after: ?u64 = null,
};

pub const OpenRequest = struct {
    message_json: ?[]const u8 = null,
    session_id: []const u8 = "",
    participant: []const u8 = default_participant,
    metadata: ?std.json.Value = null,
    capability_revision: ?[]const u8 = null,
    subscribe: bool = false,
    reopen: bool = false,
    withdraw_held: []const []const u8 = &.{},
    allow_degraded_features: []const []const u8 = &.{},
    tools_json: ?[]const u8 = null,
    tool_sources_json: ?[]const u8 = null,
    reasoning_level: ?[]const u8 = null,
    compaction_policy_json: ?[]const u8 = null,
    tool_choice_json: ?[]const u8 = null,
    skill_choice_json: ?[]const u8 = null,
    adopt_native_id: []const u8 = "",
    directory: []const u8 = "",

    fn payload(self: OpenRequest) oxap_types.SessionOpenRequest {
        return .{
            .session_id = if (self.session_id.len > 0) self.session_id else null,
            .subscribe = self.subscribe,
            .reopen = self.reopen,
            .tools_json = self.tools_json,
            .tool_sources_json = self.tool_sources_json,
            .allow_degraded_features = self.allow_degraded_features,
            .reasoning_level = self.reasoning_level,
            .compaction_policy_json = self.compaction_policy_json,
            .tool_choice_json = self.tool_choice_json,
            .skill_choice_json = self.skill_choice_json,
        };
    }

    fn contractRequest(self: OpenRequest, native_session_id: []const u8, bound_model_id: []const u8, adopted: bool) contract.OpenRequest {
        return .{
            .session_id = self.session_id,
            .participant = self.participant,
            .message_json = self.message_json,
            .metadata = self.metadata,
            .allow_degraded_features = self.allow_degraded_features,
            .tools_json = self.tools_json,
            .tool_sources_json = self.tool_sources_json,
            .reopen = self.reopen,
            .native_session_id = native_session_id,
            .bound_model_id = bound_model_id,
            .adopted = adopted,
            .reasoning_level = self.reasoning_level,
            .compaction_policy_json = self.compaction_policy_json,
            .tool_choice_json = self.tool_choice_json,
            .skill_choice_json = self.skill_choice_json,
        };
    }
};

fn opensWith(descriptor: contract.Descriptor, key: []const u8) bool {
    return descriptor.level(key) != .unavailable and descriptor.disclosesMode(key, contract.mode_session_open);
}

const Bound = struct {
    session_id: []const u8,
    adapter_name: []const u8,
    native_id: []const u8,
    version: []const u8 = "",
    model: []const u8 = "",
    directory: []const u8 = "",
    reasoning_level: []const u8 = "",
    compaction_policy: []const u8 = "",
    adopted: bool = false,
    sources: binding.Sources = .{},
    source_arena: ?std.heap.ArenaAllocator = null,

    fn deinit(self: *Bound, allocator: std.mem.Allocator) void {
        allocator.free(self.session_id);
        allocator.free(self.adapter_name);
        allocator.free(self.native_id);
        allocator.free(self.version);
        allocator.free(self.model);
        allocator.free(self.directory);
        allocator.free(self.reasoning_level);
        allocator.free(self.compaction_policy);
        if (self.source_arena) |*arena| arena.deinit();
        self.* = undefined;
    }
};

pub const Opened = struct {
    session_id: []const u8,
    state: oxap_types.SessionState,
    revision: []const u8,
    subscription: ?*Subscription = null,
    interrupted: []const []const u8 = &.{},
    left_open: []const run_store.Open = &.{},
    withdraw: []const []const u8 = &.{},
};

pub const Catalog = struct {
    models: oxap_types.ModelsResponse,
    revision: []const u8,
};

pub const ToolSet = struct {
    tools: oxap_types.ToolsListResponse,
    revision: []const u8,
};

pub const Status = struct {
    session_id: []const u8,
    adapter: []const u8,
    status: oxap_types.SessionStatus,
    active_run_id: []const u8,
    active_runs: []const oxap_types.ActiveRun,
    created_at_ms: i64,
};

pub const WorkStatus = enum { queued, running, needs_you, done, failed, stopped };

pub const Work = struct {
    session_id: []const u8,
    adapter: []const u8,
    directory: []const u8,
    status: WorkStatus,
    run_id: []const u8 = "",
    last_reply: []const u8 = "",
    pending_interaction: []const u8 = "",
    title: []const u8 = "",
    link: []const u8 = "",
    updated_at_ms: i64,
};

pub const Native = struct {
    adapter: []const u8,
    session: contract.NativeSession,
};

pub const NativeFailure = struct {
    adapter: []const u8,
    message: []const u8,
};

pub const Natives = struct {
    sessions: []const Native,
    failures: []const NativeFailure,
};

pub const native_list_limit: usize = 50;

pub const NativeTarget = struct {
    name: []const u8,
    adapter: contract.Adapter,
    directory: []const u8,
    limit: usize = native_list_limit,
    search: []const u8 = "",
};

pub const NativeQuery = struct {
    adapters: []const []const u8 = &.{},
    directory: []const u8 = "",
    limit: usize = native_list_limit,
    search: []const u8 = "",
};

pub const NativeListing = struct {
    name: []const u8,
    sessions: []const contract.NativeSession = &.{},
    failure: ?[]const u8 = null,
};

pub fn listTargets(arena: std.mem.Allocator, targets: []const NativeTarget) std.mem.Allocator.Error![]const NativeListing {
    const listed = try arena.alloc(NativeListing, targets.len);
    for (targets, listed) |target, *slot| {
        var refusal = contract.Refusal{};
        const asked = if (target.search.len > 0)
            target.adapter.nativeSearch(arena, .{ .directory = target.directory, .limit = target.limit, .term = target.search }, &refusal)
        else
            target.adapter.nativeList(arena, .{ .directory = target.directory, .limit = target.limit }, &refusal);
        const answered = asked orelse {
            slot.* = .{ .name = target.name };
            continue;
        };
        slot.* = if (answered) |sessions| .{ .name = target.name, .sessions = sessions } else |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => .{ .name = target.name, .failure = if (refusal.message.len > 0) try arena.dupe(u8, refusal.message) else @errorName(err) },
        };
    }
    return listed;
}

pub const last_reply_limit: usize = 4096;
pub const turn_text_limit: usize = 64 * 1024;
pub const turns_kept: usize = 512;

pub const TurnRole = enum { user, assistant };

pub const Turn = struct {
    role: TurnRole,
    text: []u8,
    run_id: []u8,
    outcome: []const u8,
    at_ms: i64,
};

pub const NativeRef = struct {
    adapter: []const u8,
    native_id: []const u8,
    directory: []const u8 = "",
};

pub const Transcript = struct {
    first_index: u64,
    turns: []const Turn,
};

pub const Listed = struct {
    name: []const u8,
    revision: []const u8 = "",
    capabilities: ?contract.Descriptor = null,
    message: []const u8 = "",
    failed: bool = false,
};

pub const Builder = struct {
    context: *anyopaque,
    make: *const fn (context: *anyopaque, arena: std.mem.Allocator, entry: config.AdapterEntry) contract.Failure!contract.Adapter,
};

pub const Sweep = struct {
    sessions: usize = 0,
    closed: usize = 0,
    refused: usize = 0,
    refused_attempts: usize = 0,
    unattempted: usize = 0,

    pub fn clean(self: Sweep) bool {
        return self.refused == 0 and self.unattempted == 0;
    }
};

const Settled = struct {
    attempts: usize = 0,
    closed: bool = false,
};

const pollable = builtin.os.tag != .windows;

pub fn expiredAt(expires_ns: u64, at_ns: u64) bool {
    return expires_ns <= at_ns;
}

pub fn pollMillis(wait_ns: u64) i32 {
    const whole = wait_ns / std.time.ns_per_ms;
    const rounded = whole + @intFromBool(wait_ns % std.time.ns_per_ms != 0);
    return @intCast(@min(rounded, std.math.maxInt(i32)));
}

pub const Hold = struct {
    expires_ns: u64,

    pub fn expired(self: Hold, at_ns: u64) bool {
        return expiredAt(self.expires_ns, at_ns);
    }
};

pub const Subscription = struct {
    hub: *Hub,
    session_id: []u8,
    run_id: []u8 = &.{},
    joined_after: u64 = 0,
    joined: bool = false,
    joined_run: []u8 = &.{},
    attached_run: []u8 = &.{},
    gap: ?contract.Gap = null,
    replay: std.ArrayList(Pending) = .empty,
    replay_at: usize = 0,
    queue: std.ArrayList(Pending) = .empty,
    queue_at: usize = 0,
    highest: u64 = 0,
    ending: Ending = .open,
    overflow_run: []u8 = &.{},
    overflow_sequence: u64 = 0,
    held: bool = false,
    expires_ns: u64 = 0,
    detached: bool = false,
    first_run: usize = 0,
    registry_index: usize = 0,
    reclaim_next: ?*Subscription = null,
    reclaim_queued: bool = false,

    pub fn next(self: *Subscription) ?Delivery {
        const allocator = self.hub.allocator;
        self.trim(allocator);
        self.queueReclaim();
        if (self.ending == .expired) return null;
        if (self.replay.items.len > 0) {
            const event = self.replay.items[0];
            self.replay_at = 1;
            self.advance(event);
            return .{ .line = event.line, .run_id = event.run_id, .sequence = event.sequence };
        }
        if (self.queue.items.len > 0) {
            const event = self.queue.items[0];
            self.queue_at = 1;
            self.advance(event);
            return .{ .line = event.line, .run_id = event.run_id, .sequence = event.sequence };
        }
        return null;
    }

    fn trim(self: *Subscription, allocator: std.mem.Allocator) void {
        while (self.replay_at > 0) {
            self.replay.orderedRemove(0).deinit(allocator);
            self.replay_at -= 1;
        }
        while (self.queue_at > 0) {
            self.queue.orderedRemove(0).deinit(allocator);
            self.queue_at -= 1;
        }
    }

    fn advance(self: *Subscription, event: Pending) void {
        if (event.run_id.len == 0) return;
        if (!std.mem.eql(u8, self.run_id, event.run_id)) {
            const owned = self.hub.allocator.dupe(u8, event.run_id) catch {
                self.ending = .stream_failed;
                self.replay_at = self.replay.items.len;
                self.queue_at = self.queue.items.len;
                return;
            };
            if (self.run_id.len > 0) self.hub.allocator.free(self.run_id);
            self.run_id = owned;
            self.highest = 0;
        }
        if (event.sequence > self.highest) self.highest = event.sequence;
        if (self.ending == .overflow and std.mem.eql(u8, self.overflow_run, event.run_id)) {
            self.overflow_sequence = event.sequence;
        }
    }

    pub fn close(self: *Subscription) void {
        if (self.detached) return;
        self.detached = true;
        self.hub.detach(self);
        self.forgetEvents(self.hub.allocator);
        self.queueReclaim();
    }

    fn queueReclaim(self: *Subscription) void {
        if (self.reclaim_queued or !Hub.spent(self)) return;
        self.reclaim_next = self.hub.reclaim_head;
        self.hub.reclaim_head = self;
        self.reclaim_queued = true;
    }

    fn forgetEvents(self: *Subscription, allocator: std.mem.Allocator) void {
        for (self.replay.items) |event| event.deinit(allocator);
        self.replay.clearRetainingCapacity();
        self.replay_at = 0;
        for (self.queue.items) |event| event.deinit(allocator);
        self.queue.clearRetainingCapacity();
        self.queue_at = 0;
    }

    fn release(self: *Subscription, allocator: std.mem.Allocator) void {
        self.forgetEvents(allocator);
        self.replay.deinit(allocator);
        self.queue.deinit(allocator);
        if (self.overflow_run.len > 0) allocator.free(self.overflow_run);
        if (self.run_id.len > 0) allocator.free(self.run_id);
        if (self.joined_run.len > 0) allocator.free(self.joined_run);
        if (self.attached_run.len > 0) allocator.free(self.attached_run);
        allocator.free(self.session_id);
        self.* = undefined;
    }
};

const Cursor = struct {
    run_id: []u8,
    latest: u64 = 0,
    terminal: u64 = 0,
};

const Journaled = struct {
    line: []u8,
    run_id: []const u8,
    sequence: u64,
};

const Registered = struct {
    name: []u8,
    adapter: contract.Adapter,
    revision: []const u8 = "",
    directory: []u8 = &.{},
    template: ?Template = null,
    journal_capacity: ?usize = null,
};

const Template = struct {
    entry: config.AdapterEntry,
    builder: Builder,
    arena: std.mem.Allocator,
};

const Held = struct {
    subscription: *Subscription,
    expires_ns: u64,
};

fn earlierHold(_: void, left: Held, right: Held) std.math.Order {
    return std.math.order(left.expires_ns, right.expires_ns);
}

const OpenedWith = struct {
    arena: std.heap.ArenaAllocator,
    participant: []const u8,
    metadata_json: ?[]const u8,
    tools_json: ?[]const u8,
    private_tool_sources: []const contract.ConfiguredSource,
    allow_degraded_features: []const []const u8,

    fn init(allocator: std.mem.Allocator, request: OpenRequest, sources: []const contract.ConfiguredSource) !OpenedWith {
        var arena = std.heap.ArenaAllocator.init(allocator);
        errdefer arena.deinit();
        const keep = arena.allocator();
        const features = try keep.alloc([]const u8, request.allow_degraded_features.len);
        for (request.allow_degraded_features, features) |feature, *kept| kept.* = try keep.dupe(u8, feature);
        const participant = try keep.dupe(u8, request.participant);
        const metadata_json = if (request.metadata) |value| try std.json.Stringify.valueAlloc(keep, value, .{}) else null;
        const tools_json = if (request.tools_json) |value| try keep.dupe(u8, value) else null;
        const private_tool_sources = try keep.alloc(contract.ConfiguredSource, sources.len);
        for (sources, private_tool_sources) |source, *copy| {
            const headers = try keep.alloc(std.http.Header, source.headers.len);
            for (source.headers, headers) |header, *kept| {
                const name = try keep.dupe(u8, header.name);
                const value = try keep.dupe(u8, header.value);
                kept.* = .{ .name = name, .value = value };
            }
            const id = try keep.dupe(u8, source.id);
            const kind = try keep.dupe(u8, source.kind);
            const display_name = try keep.dupe(u8, source.display_name);
            const protocol = try keep.dupe(u8, source.protocol);
            const endpoint = try keep.dupe(u8, source.endpoint);
            copy.* = .{ .id = id, .kind = kind, .display_name = display_name, .protocol = protocol, .endpoint = endpoint, .headers = headers, .approve_tools = source.approve_tools };
        }
        return .{ .arena = arena, .participant = participant, .metadata_json = metadata_json, .tools_json = tools_json, .private_tool_sources = private_tool_sources, .allow_degraded_features = features };
    }
};

const ParkedState = struct {
    arena: std.heap.ArenaAllocator,
    tool_attribution: ?contract.ToolAttribution,
    state: oxap_types.SessionState,
};

const LastOutcome = struct {
    arena: std.heap.ArenaAllocator,
    status: WorkStatus,
    run_id: []const u8,
    last_reply: []const u8,
};

fn keepOptional(allocator: std.mem.Allocator, value: ?[]const u8) !?[]const u8 {
    return if (value) |text| try allocator.dupe(u8, text) else null;
}

fn keepState(allocator: std.mem.Allocator, state: oxap_types.SessionState) !oxap_types.SessionState {
    var kept = state;
    kept.session_id = try allocator.dupe(u8, state.session_id);
    kept.active_run_id = null;
    kept.active_runs = &.{};
    kept.tasks_json = try keepOptional(allocator, state.tasks_json);
    kept.current_model_id = try keepOptional(allocator, state.current_model_id);
    kept.transcript_cursor = try keepOptional(allocator, state.transcript_cursor);
    kept.metadata_json = try keepOptional(allocator, state.metadata_json);
    kept.recovery_reason = try keepOptional(allocator, state.recovery_reason);
    kept.reasoning_level = try keepOptional(allocator, state.reasoning_level);
    kept.compaction_policy_json = try keepOptional(allocator, state.compaction_policy_json);
    kept.tool_choice_json = try keepOptional(allocator, state.tool_choice_json);
    kept.skill_choice_json = try keepOptional(allocator, state.skill_choice_json);
    kept.as_of = null;
    kept.interrupted_run_ids = &.{};
    kept.redelivered_runs = &.{};
    const sources = try allocator.alloc(oxap_types.ToolSourceDescriptor, state.sources.len);
    for (state.sources, sources) |source, *copy| {
        const id = try allocator.dupe(u8, source.id);
        const kind = try allocator.dupe(u8, source.kind);
        const display_name = try keepOptional(allocator, source.display_name);
        const protocol = try keepOptional(allocator, source.protocol);
        const endpoint = try keepOptional(allocator, source.endpoint);
        copy.* = .{ .id = id, .kind = kind, .display_name = display_name, .protocol = protocol, .endpoint = endpoint };
    }
    kept.sources = sources;
    return kept;
}

const HeldRun = struct {
    session_id: []u8,
    run_id: []u8,
};

const Entry = struct {
    adapter_name: []u8,
    session_id: []u8,
    session: contract.Session,
    session_closed: bool = false,
    state_sequence: u64 = 0,
    parked: bool = false,
    reopenable: bool = false,
    opened: ?OpenedWith = null,
    parked_state: ?ParkedState = null,
    parked_runs: usize = 0,
    active_ns: u64 = 0,
    park_check_ns: u64 = 0,
    last_outcome: ?LastOutcome = null,
    created_at_ms: i64,
    run_id: []u8,
    journal_capacity: usize,
    journal: std.ArrayList(Journaled) = .empty,
    cursors: std.ArrayList(Cursor) = .empty,
    subscribers: std.ArrayList(*Subscription) = .empty,
    turns: std.ArrayList(Turn) = .empty,
    turns_dropped: u64 = 0,
    title: []u8 = &.{},
    directory: []u8 = &.{},
    ready_token: ?*ready.Token = null,
    fallback_index: ?usize = null,

    fn observe(self: *Entry, enabled: bool) void {
        const token = self.ready_token orelse return;
        _ = self.session.setReady(if (enabled) .{ .ctx = token, .notify = ready.Token.notify } else null);
    }

    fn releaseReady(self: *Entry, allocator: std.mem.Allocator) void {
        const token = self.ready_token orelse return;
        if (!self.session_closed) self.observe(false);
        token.queue.remove(token);
        allocator.destroy(token);
        self.ready_token = null;
    }

    fn deinit(self: *Entry, allocator: std.mem.Allocator) void {
        self.releaseReady(allocator);
        if (self.opened) |*kept| kept.arena.deinit();
        if (self.parked_state) |*kept| kept.arena.deinit();
        if (self.last_outcome) |*kept| kept.arena.deinit();
        if (self.directory.len > 0) allocator.free(self.directory);
        for (self.turns.items) |turn| {
            allocator.free(turn.text);
            allocator.free(turn.run_id);
        }
        self.turns.deinit(allocator);
        if (self.title.len > 0) allocator.free(self.title);
        for (self.cursors.items) |cursor| allocator.free(cursor.run_id);
        self.cursors.deinit(allocator);
        for (self.journal.items) |kept| allocator.free(kept.line);
        self.journal.deinit(allocator);
        self.subscribers.deinit(allocator);
        if (!self.session_closed) self.session.teardown();
        allocator.free(self.adapter_name);
        allocator.free(self.session_id);
        allocator.free(self.run_id);
        self.* = undefined;
    }
};

pub const Hub = struct {
    allocator: std.mem.Allocator,
    clock: *const fn () u64,
    max_subscriptions: usize,
    stream_queue: usize,
    journal_capacity: usize,
    hold_ns: u64,
    park_after_ns: u64,
    shutdown_ns: u64,
    tool_sources: []const contract.ConfiguredSource,
    session_tool_source_dir: ?std.Io.Dir,
    adapters: std.ArrayList(Registered) = .empty,
    placed: std.ArrayList(Registered) = .empty,
    entries: std.ArrayList(Entry) = .empty,
    subscriptions: std.ArrayList(*Subscription) = .empty,
    holds: std.PriorityQueue(Held, void, earlierHold) = .empty,
    reclaim_head: ?*Subscription = null,
    bound: std.ArrayList(Bound) = .empty,
    bindings: ?binding.Bindings = null,
    runs: ?run_store.Runs = null,
    held_runs: std.ArrayList(HeldRun) = .empty,
    shutting_down: bool = false,
    fallbacks: std.ArrayList(usize) = .empty,
    next_fallback: usize = 0,
    pass_remaining: usize = 0,
    ready_queue: ?*ready.Queue = null,
    wake_token: ?*ready.Token = null,

    pub fn init(allocator: std.mem.Allocator, now: *const fn () u64, options: Options) Hub {
        return .{
            .allocator = allocator,
            .clock = now,
            .max_subscriptions = options.max_subscriptions,
            .stream_queue = options.stream_queue,
            .journal_capacity = options.journal_capacity,
            .hold_ns = options.hold_ns,
            .park_after_ns = options.park_after_ns,
            .shutdown_ns = options.shutdown_ns,
            .tool_sources = options.tool_sources,
            .session_tool_source_dir = options.session_tool_source_dir,
            .bindings = options.bindings,
            .runs = options.runs,
        };
    }

    pub fn deinit(self: *Hub) void {
        self.holds.deinit(self.allocator);
        for (self.bound.items) |*record| record.deinit(self.allocator);
        self.bound.deinit(self.allocator);
        for (self.subscriptions.items) |subscription| {
            subscription.release(self.allocator);
            self.allocator.destroy(subscription);
        }
        self.subscriptions.deinit(self.allocator);
        for (self.entries.items) |*entry| entry.deinit(self.allocator);
        self.entries.deinit(self.allocator);
        self.fallbacks.deinit(self.allocator);
        for (self.held_runs.items) |held| {
            self.allocator.free(held.session_id);
            self.allocator.free(held.run_id);
        }
        self.held_runs.deinit(self.allocator);
        if (self.wake_token) |token| {
            token.queue.remove(token);
            self.allocator.destroy(token);
        }
        if (self.ready_queue) |queue| {
            queue.deinit();
            self.allocator.destroy(queue);
        }
        for (self.adapters.items) |*registered| {
            self.allocator.free(registered.name);
            if (registered.directory.len > 0) self.allocator.free(registered.directory);
            registered.* = undefined;
        }
        self.adapters.deinit(self.allocator);
        for (self.placed.items) |*registered| {
            self.allocator.free(registered.name);
            self.allocator.free(registered.directory);
            registered.* = undefined;
        }
        self.placed.deinit(self.allocator);
        self.* = undefined;
    }

    pub fn register(self: *Hub, name: []const u8, adapter: contract.Adapter) !void {
        if (self.find(name) != null) return error.AdapterExists;
        var refusal = contract.Refusal{};
        const descriptor = try adapter.probe(&refusal);
        if (descriptor.capability_revision.len == 0) return error.AdapterDescriptorUnbound;
        const owned = try self.allocator.dupe(u8, name);
        errdefer self.allocator.free(owned);
        try self.adapters.ensureUnusedCapacity(self.allocator, 1);
        self.adapters.appendAssumeCapacity(.{ .name = owned, .adapter = adapter, .revision = descriptor.capability_revision });
    }

    pub fn load(self: *Hub, arena: std.mem.Allocator, file: config.File, builder: Builder, diagnostic: *config.Diagnostic) !void {
        for (file.adapters) |entry| {
            if (entry.journal_capacity) |capacity| {
                if (capacity < 0) {
                    diagnostic.message = std.fmt.allocPrint(arena, "config: adapter \"{s}\": \"journal_capacity\" must not be negative", .{entry.name}) catch "config: an adapter names a negative \"journal_capacity\"";
                    return error.ConfigRefused;
                }
            }
            const adapter = try builder.make(builder.context, arena, entry);
            try self.register(entry.name, adapter);
            const registered = self.find(entry.name).?;
            if (entry.journal_capacity) |capacity| {
                if (capacity > 0) registered.journal_capacity = @intCast(capacity);
            }
            if (entry.working_directory) |directory| {
                if (directory.len > 0) registered.directory = try self.allocator.dupe(u8, directory);
            }
            if (entry.any_directory) registered.template = .{ .entry = entry, .builder = builder, .arena = arena };
        }
    }

    pub fn listing(self: *Hub, arena: std.mem.Allocator) ![]Listed {
        var listed = std.ArrayList(Listed).empty;
        errdefer listed.deinit(arena);
        defer std.mem.sort(Listed, listed.items, {}, byName);
        for (self.adapters.items) |*registered| {
            const owned = try arena.dupe(u8, registered.name);
            errdefer arena.free(owned);
            try listed.append(arena, .{ .name = owned, .revision = registered.revision });
            const last = &listed.items[listed.items.len - 1];
            var refusal = contract.Refusal{};
            if (registered.adapter.probe(&refusal)) |descriptor| {
                if (descriptor.capability_revision.len == 0) {
                    last.failed = true;
                    last.message = "adapter descriptor carries no capability revision";
                    continue;
                }
                registered.revision = descriptor.capability_revision;
                last.capabilities = descriptor;
                last.revision = descriptor.capability_revision;
            } else |err| {
                if (err == error.OutOfMemory) return err;
                last.failed = true;
                last.message = if (refusal.message.len > 0) refusal.message else "the adapter could not be probed";
            }
        }
        return listed.items;
    }

    pub fn names(self: *Hub, arena: std.mem.Allocator) ![]const []const u8 {
        var listed = std.ArrayList([]const u8).empty;
        errdefer listed.deinit(arena);
        defer std.mem.sort([]const u8, listed.items, {}, byText);
        for (self.adapters.items) |*registered| try listed.append(arena, registered.name);
        return listed.items;
    }

    pub fn probe(self: *Hub, name: []const u8) Failure!contract.Descriptor {
        const registered = self.find(name) orelse return error.UnknownAdapter;
        var refusal = contract.Refusal{};
        const descriptor = try registered.adapter.probe(&refusal);
        if (descriptor.capability_revision.len == 0) return error.AdapterDescriptorUnbound;
        return descriptor;
    }

    pub fn revision(self: *Hub, name: []const u8) Failure![]const u8 {
        const registered = self.find(name) orelse return error.UnknownAdapter;
        if (registered.revision.len == 0) return error.AdapterDescriptorUnbound;
        return registered.revision;
    }

    fn byName(_: void, left: Listed, right: Listed) bool {
        return std.mem.lessThan(u8, left.name, right.name);
    }

    fn byText(_: void, left: []const u8, right: []const u8) bool {
        return std.mem.lessThan(u8, left, right);
    }

    pub fn work(self: *Hub, arena: std.mem.Allocator, session_id: []const u8) Failure!Work {
        const entry = self.findSession(session_id) orelse return error.UnknownSession;
        if (try self.workOf(arena, entry)) |found| return found;
        self.releaseSession(entry);
        return error.SessionClosed;
    }

    pub fn works(self: *Hub, arena: std.mem.Allocator) Failure![]Work {
        var listed = std.ArrayList(Work).empty;
        var releasing = std.ArrayList([]const u8).empty;
        for (self.entries.items) |*entry| {
            if (try self.workOf(arena, entry)) |found| {
                try listed.append(arena, found);
            } else {
                try releasing.append(arena, try arena.dupe(u8, entry.session_id));
            }
        }
        for (releasing.items) |session_id| {
            if (self.findSession(session_id)) |entry| self.releaseSession(entry);
        }
        std.mem.sort(Work, listed.items, {}, byRecentWork);
        return listed.toOwnedSlice(arena);
    }

    fn byRecentWork(_: void, left: Work, right: Work) bool {
        if (left.updated_at_ms != right.updated_at_ms) return left.updated_at_ms > right.updated_at_ms;
        return std.mem.lessThan(u8, left.session_id, right.session_id);
    }

    fn workOf(self: *Hub, arena: std.mem.Allocator, entry: *Entry) Failure!?Work {
        if (entry.session_closed and !entry.parked) return null;
        var refusal = contract.Refusal{};
        const current = if (entry.parked_state) |kept| kept.state else entry.session.state(arena, &refusal) catch |err| switch (err) {
            error.SessionClosed => return null,
            error.OutOfMemory => return error.OutOfMemory,
            else => oxap_types.SessionState{ .session_id = entry.session_id, .status = .@"error" },
        };
        var found = Work{
            .session_id = entry.session_id,
            .adapter = entry.adapter_name,
            .directory = entry.directory,
            .status = .done,
            .run_id = current.active_run_id orelse "",
            .title = entry.title,
            .link = try self.linkOf(arena, entry),
            .updated_at_ms = current.updated_at_ms orelse entry.created_at_ms,
        };
        for (current.active_runs) |run| {
            if (run.pending_interactions.len > 0) found.pending_interaction = run.pending_interactions[0];
        }
        var journal_waiting = false;
        if (current.status == .running and found.pending_interaction.len == 0) {
            if (try journalPending(arena, entry, found.run_id)) |pending| {
                journal_waiting = true;
                found.pending_interaction = pending;
            }
        }
        switch (current.status) {
            .closed => return null,
            .queued => found.status = .queued,
            .waiting_for_input => found.status = .needs_you,
            .running => found.status = if (journal_waiting or found.pending_interaction.len > 0) .needs_you else .running,
            .@"error" => found.status = .failed,
            .idle => try latestOutcome(arena, entry, &found),
        }
        return found;
    }

    fn linkOf(self: *Hub, arena: std.mem.Allocator, entry: *const Entry) std.mem.Allocator.Error![]const u8 {
        const record = self.findBound(entry.session_id) orelse return "";
        const registered = self.find(entry.adapter_name) orelse return "";
        return registered.adapter.nativeLink(arena, record.native_id);
    }

    fn journalPending(arena: std.mem.Allocator, entry: *const Entry, run_id: []const u8) !?[]const u8 {
        if (run_id.len == 0) return null;
        var index = entry.journal.items.len;
        while (index > 0) {
            index -= 1;
            const kept = entry.journal.items[index];
            if (!std.mem.eql(u8, kept.run_id, run_id)) continue;
            const parsed = std.json.parseFromSliceLeaky(std.json.Value, arena, kept.line, .{}) catch |err| switch (err) {
                error.OutOfMemory => return error.OutOfMemory,
                else => continue,
            };
            if (parsed != .object) continue;
            const kind = parsed.object.get("type") orelse continue;
            if (kind != .string or !std.mem.eql(u8, kind.string, "run.status.updated")) continue;
            const payload = parsed.object.get("payload") orelse return null;
            if (payload != .object) return null;
            const status = payload.object.get("status") orelse return null;
            if (status != .string or !std.mem.eql(u8, status.string, "waiting_for_input")) return null;
            const pending = payload.object.get("pending_user_input_id") orelse return "";
            return if (pending == .string) pending.string else "";
        }
        return null;
    }

    fn latestOutcome(arena: std.mem.Allocator, entry: *const Entry, found: *Work) !void {
        var index = entry.journal.items.len;
        while (index > 0) {
            index -= 1;
            const kept = entry.journal.items[index];
            const parsed = std.json.parseFromSliceLeaky(std.json.Value, arena, kept.line, .{}) catch |err| switch (err) {
                error.OutOfMemory => return error.OutOfMemory,
                else => continue,
            };
            if (parsed != .object) continue;
            const kind = parsed.object.get("type") orelse continue;
            if (kind != .string) continue;
            const status: WorkStatus = if (std.mem.eql(u8, kind.string, "run.completed"))
                .done
            else if (std.mem.eql(u8, kind.string, "run.failed"))
                .failed
            else if (std.mem.eql(u8, kind.string, "run.cancelled"))
                .stopped
            else
                continue;
            found.status = status;
            found.run_id = kept.run_id;
            if (status == .done) found.last_reply = try replyText(arena, parsed.object.get("payload"));
            return;
        }
        const kept = entry.last_outcome orelse return;
        found.status = kept.status;
        found.run_id = kept.run_id;
        found.last_reply = kept.last_reply;
    }

    fn keepOutcome(self: *Hub, arena: std.mem.Allocator, entry: *const Entry) !?LastOutcome {
        var last = Work{ .session_id = "", .adapter = "", .directory = "", .status = .done, .updated_at_ms = 0 };
        try latestOutcome(arena, entry, &last);
        if (last.run_id.len == 0) return null;
        var holding = std.heap.ArenaAllocator.init(self.allocator);
        errdefer holding.deinit();
        const run_id = try holding.allocator().dupe(u8, last.run_id);
        const last_reply = try holding.allocator().dupe(u8, last.last_reply);
        return .{ .arena = holding, .status = last.status, .run_id = run_id, .last_reply = last_reply };
    }

    pub fn textCut(text: []const u8) usize {
        return cutAt(text, turn_text_limit);
    }

    fn replyCut(text: []const u8) usize {
        return cutAt(text, last_reply_limit);
    }

    fn cutAt(text: []const u8, limit: usize) usize {
        if (text.len <= limit) return text.len;
        var cut = limit;
        while (cut > 0 and text[cut] & 0xC0 == 0x80) cut -= 1;
        return cut;
    }

    fn replyText(arena: std.mem.Allocator, payload: ?std.json.Value) ![]const u8 {
        const text = try fullReplyText(arena, payload);
        return text[0..replyCut(text)];
    }

    fn fullReplyText(arena: std.mem.Allocator, payload: ?std.json.Value) ![]const u8 {
        const body = payload orelse return "";
        if (body != .object) return "";
        const response = body.object.get("final_response") orelse return "";
        if (response != .object) return "";
        const content = response.object.get("content") orelse return "";
        var text: []const u8 = "";
        switch (content) {
            .string => |plain| text = plain,
            .array => |parts| {
                var joined: std.ArrayList(u8) = .empty;
                for (parts.items) |part| {
                    if (part != .object) continue;
                    const piece = part.object.get("text") orelse continue;
                    if (piece == .string) try joined.appendSlice(arena, piece.string);
                }
                text = joined.items;
            },
            else => return "",
        }
        return text;
    }

    fn bySessionId(_: void, left: Status, right: Status) bool {
        return std.mem.lessThan(u8, left.session_id, right.session_id);
    }

    pub fn sessionCount(self: *const Hub) usize {
        return self.entries.items.len;
    }

    pub fn open(self: *Hub, arena: std.mem.Allocator, adapter_name: []const u8, request: OpenRequest) Failure!Opened {
        return self.openReporting(arena, adapter_name, request, null);
    }

    pub fn openReporting(self: *Hub, arena: std.mem.Allocator, adapter_name: []const u8, request: OpenRequest, reported: ?*OpenRefusal) Failure!Opened {
        const registered = self.find(adapter_name) orelse return error.UnknownAdapter;
        if (registered.revision.len == 0) return error.AdapterDescriptorUnbound;
        var local: OpenRefusal = .{};
        const refused = reported orelse &local;
        const descriptor = try registered.adapter.probe(&refused.reason);
        if (request.subscribe or request.reopen or request.reasoning_level != null or request.compaction_policy_json != null or request.tool_choice_json != null or request.skill_choice_json != null or contract.carriesEntries(request.tool_sources_json)) {
            if (request.capability_revision) |wanted| {
                if (wanted.len > 0 and !std.mem.eql(u8, wanted, registered.revision)) {
                    refused.expected_revision = registered.revision;
                    refused.current_revision = wanted;
                    return error.StaleCapabilities;
                }
            }
        }
        try contract.refuseUnadvertisedOpenElections(descriptor, &request.payload(), &refused.reason);
        var adapter_request = request.contractRequest("", "", false);
        if (!descriptor.private_tool_sources) {
            try contract.refuseCredentialReferences(arena, request.tool_sources_json, &refused.reason);
            try registered.adapter.admit(arena, adapter_request, &refused.reason);
        }
        const session_exists = request.session_id.len > 0 and self.findSession(request.session_id) != null;
        if (session_exists and !descriptor.private_tool_sources) return error.SessionExists;
        var native_session_id: []const u8 = "";
        var bound_model_id: []const u8 = "";
        var adopted_native = false;
        var directory = request.directory;
        var bound_sources: binding.Sources = .{};
        var bound_level: ?[]const u8 = null;
        var bound_policy: ?[]const u8 = null;
        if (request.reopen and request.adopt_native_id.len > 0) {
            native_session_id = request.adopt_native_id;
            adopted_native = true;
        } else if (request.reopen) {
            if (self.findBound(request.session_id)) |record| {
                if (!std.mem.eql(u8, record.adapter_name, adapter_name)) return error.UnknownSession;
                native_session_id = try arena.dupe(u8, record.native_id);
                bound_model_id = record.model;
                bound_sources = record.sources;
                if (record.reasoning_level.len > 0) bound_level = try arena.dupe(u8, record.reasoning_level);
                if (record.compaction_policy.len > 0) bound_policy = try arena.dupe(u8, record.compaction_policy);
                adopted_native = record.adopted;
                if (request.directory.len > 0 and !std.mem.eql(u8, request.directory, record.directory)) return error.DirectoryMismatch;
                directory = try arena.dupe(u8, record.directory);
            } else {
                const store = self.bindings orelse return error.UnknownSession;
                const stored = store.latest(arena, request.session_id) catch |err| {
                    if (err == error.OutOfMemory) return error.OutOfMemory;
                    return refused.reason.fail(error.BackendFailed, "the binding store holds a record that was not written whole");
                } orelse {
                    if (store.lastFailure()) |failure| return refused.reason.fail(error.BackendFailed, try std.fmt.allocPrint(arena, "no binding is recorded for this session, and the binding store last failed to record one: {s}", .{@errorName(failure)}));
                    return error.UnknownSession;
                };
                if (!std.mem.eql(u8, stored.record.adapter, adapter_name)) return error.UnknownSession;
                native_session_id = stored.record.native_session_id;
                bound_model_id = stored.record.model;
                bound_sources = .{ .ids = stored.record.tool_source_ids, .credential_ids = stored.record.credential_tool_source_ids };
                if (stored.record.reasoning_level.len > 0) bound_level = stored.record.reasoning_level;
                if (stored.record.compaction_policy) |policy| bound_policy = try std.json.Stringify.valueAlloc(arena, policy, .{ .emit_null_optional_fields = false });
                adopted_native = stored.record.adopted;
                if (request.directory.len > 0 and !std.mem.eql(u8, request.directory, stored.record.directory)) return error.DirectoryMismatch;
                directory = stored.record.directory;
            }
        }
        var prepared: ?session_tool_sources.Prepared = null;
        if (descriptor.private_tool_sources) {
            adapter_request.tool_sources_json = null;
            if (request.tool_sources_json != null or bound_sources.ids.len > 0) {
                const dir = self.session_tool_source_dir orelse return error.UnresolvableAttachment;
                const attachments = try session_tool_sources.prepare(
                    arena,
                    dir,
                    self.tool_sources,
                    request.session_id,
                    if (request.reopen) bound_sources else null,
                    request.tool_sources_json orelse "[]",
                    &refused.reason,
                );
                adapter_request.private_tool_sources = attachments.sources;
                prepared = attachments;
            }
            try registered.adapter.admit(arena, adapter_request, &refused.reason);
        } else if (bound_sources.credential_ids.len > 0) {
            return session_tool_sources.refuse(&refused.reason, bound_sources.credential_ids[0]);
        }
        if (session_exists) return error.SessionExists;
        const left_open = try self.leftOpen(arena, request);
        const withdraw = try withdrawals(arena, left_open, request.withdraw_held, &refused.reason);
        if (withdraw.len > 0 and registered.adapter.vtable.owns_queued_prompts) return withdrawal(arena, &refused.reason, request.withdraw_held[0]);
        const placed = try self.placedIn(registered, directory);
        if (request.reopen and directory.len > 0 and !std.mem.eql(u8, directory, placed.directory)) return error.DirectoryMismatch;
        adapter_request.native_session_id = native_session_id;
        adapter_request.bound_model_id = bound_model_id;
        adapter_request.adopted = adopted_native;
        if (adapter_request.reasoning_level == null and opensWith(descriptor, contract.feature_session_reasoning)) adapter_request.reasoning_level = bound_level;
        if (adapter_request.compaction_policy_json == null and opensWith(descriptor, contract.feature_compaction_policy)) adapter_request.compaction_policy_json = bound_policy;
        if (prepared) |attachments| try attachments.claim(&refused.reason);
        var session = placed.adapter.open(arena, adapter_request, &refused.reason) catch |err| {
            if (request.reopen and err == error.UnknownSession) return refused.reason.unsupported(contract.feature_open_reopen, contract.reason_unsatisfiable);
            return err;
        };
        var adopted = false;
        errdefer if (!adopted) session.teardown();
        if (self.findSession(session.id()) != null) return error.SessionExists;
        const opened_state = try session.state(arena, &refused.reason);
        var record = try self.boundFor(adapter_name, placed.directory, session, descriptor.endpoint.version orelse "", opened_state.current_model_id orelse "", opened_state.reasoning_level orelse adapter_request.reasoning_level orelse "", opened_state.compaction_policy_json orelse adapter_request.compaction_policy_json orelse "");
        record.adopted = adopted_native;
        var kept = false;
        errdefer if (!kept) record.deinit(self.allocator);
        if (prepared) |attachments| {
            if (attachments.sources.len > 0) {
                record.source_arena = std.heap.ArenaAllocator.init(self.allocator);
                record.sources = try attachments.bindingSources(record.source_arena.?.allocator());
            }
        }
        const entry = try self.adopt(adapter_name, session, @intCast(self.clock() / std.time.ns_per_ms), registered.journal_capacity orelse self.journal_capacity);
        adopted = true;
        errdefer self.removeSession(entry);
        if (placed.directory.len > 0) entry.directory = try self.allocator.dupe(u8, placed.directory);
        entry.reopenable = reopenable(descriptor, request);
        if (entry.reopenable) entry.opened = try OpenedWith.init(self.allocator, request, adapter_request.private_tool_sources);
        self.keepBound(record);
        kept = true;
        self.recordBinding(if (request.reopen) .reopened else .opened, entry.session_id, opened_state.updated_at_ms orelse @intCast(self.clock() / std.time.ns_per_ms));
        const interrupted = try interruptedRuns(arena, left_open);
        var opened = Opened{ .session_id = entry.session_id, .state = try withInterrupted(arena, opened_state, interrupted), .revision = registered.revision, .interrupted = interrupted, .left_open = left_open, .withdraw = withdraw };
        if (request.subscribe) {
            opened.subscription = self.subscribe(arena, opened.session_id, .{}) catch |err| {
                self.recordBinding(.closed, entry.session_id, @intCast(self.clock() / std.time.ns_per_ms));
                return err;
            };
        }
        return opened;
    }

    fn reopenable(descriptor: contract.Descriptor, request: OpenRequest) bool {
        if (!descriptor.private_tool_sources and contract.carriesEntries(request.tool_sources_json)) return false;
        return descriptor.level(contract.feature_open_reopen) != .unavailable;
    }

    pub fn park(self: *Hub, arena: std.mem.Allocator, session_id: []const u8) Failure!bool {
        const entry = self.findSession(session_id) orelse return error.UnknownSession;
        if (entry.parked) return true;
        if (!entry.reopenable or self.heldFor(entry) != null) return false;
        if (!entry.session.holdsNoLiveWork() or entry.session.retainsTasks()) return false;
        var refusal = contract.Refusal{};
        const reported = entry.session.state(arena, &refusal) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return false,
        };
        if (reported.status != .idle or reported.active_run_id != null or reported.active_runs.len > 0) return false;
        _ = try self.deliver(entry, arena);
        var holding = std.heap.ArenaAllocator.init(self.allocator);
        errdefer holding.deinit();
        const stored = try keepState(holding.allocator(), reported);
        const attribution = if (entry.session.vtable.tool_attribution) |read| read(entry.session.ptr) else null;
        const tool_attribution = try contract.copyToolAttribution(holding.allocator(), attribution);
        var outcome = try self.keepOutcome(arena, entry);
        errdefer if (outcome) |*kept| kept.arena.deinit();
        entry.observe(false);
        entry.session.close() catch |err| switch (err) {
            error.OutOfMemory => {
                entry.observe(true);
                return error.OutOfMemory;
            },
            else => {
                entry.observe(true);
                if (outcome) |*kept| kept.arena.deinit();
                holding.deinit();
                return false;
            },
        };
        entry.parked_state = .{ .arena = holding, .state = stored, .tool_attribution = tool_attribution };
        if (entry.last_outcome) |*kept| kept.arena.deinit();
        entry.last_outcome = outcome;
        entry.parked_runs = entry.cursors.items.len;
        entry.session_closed = true;
        entry.parked = true;
        self.removeFallback(entry);
        entry.releaseReady(self.allocator);
        for (entry.journal.items) |kept| self.allocator.free(kept.line);
        entry.journal.clearRetainingCapacity();
        return true;
    }

    fn awake(self: *Hub, arena: std.mem.Allocator, session_id: []const u8) Failure!*Entry {
        const entry = self.findSession(session_id) orelse return error.UnknownSession;
        entry.active_ns = self.clock();
        if (!entry.parked) {
            if (entry.ready_token) |token| token.queue.push(token);
            return entry;
        }
        const record = self.findBound(session_id) orelse return error.UnknownSession;
        const registered = self.find(entry.adapter_name) orelse return error.UnknownAdapter;
        const placed = try self.placedIn(registered, record.directory);
        const opened = entry.opened orelse return error.UnknownSession;
        const metadata: ?std.json.Value = if (opened.metadata_json) |text|
            std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{}) catch return error.OutOfMemory
        else
            null;
        const stored = if (entry.parked_state) |kept| kept.state else oxap_types.SessionState{ .session_id = entry.session_id, .status = .idle };
        const reasoning_level = try keepOptional(arena, stored.reasoning_level);
        const compaction_policy = try keepOptional(arena, stored.compaction_policy_json);
        var refusal = contract.Refusal{};
        entry.session = try placed.adapter.open(arena, .{
            .session_id = entry.session_id,
            .participant = opened.participant,
            .metadata = metadata,
            .allow_degraded_features = opened.allow_degraded_features,
            .tools_json = opened.tools_json,
            .private_tool_sources = opened.private_tool_sources,
            .tool_attribution = if (entry.parked_state) |kept| kept.tool_attribution else null,
            .reopen = true,
            .native_session_id = record.native_id,
            .bound_model_id = record.model,
            .adopted = record.adopted,
            .reasoning_level = reasoning_level orelse if (record.reasoning_level.len > 0) record.reasoning_level else null,
            .compaction_policy_json = compaction_policy orelse if (record.compaction_policy.len > 0) record.compaction_policy else null,
            .tool_choice_json = stored.tool_choice_json,
            .skill_choice_json = stored.skill_choice_json,
        }, &refusal);
        errdefer entry.session.teardown();
        try self.watch(entry);
        entry.session_closed = false;
        entry.parked = false;
        if (entry.parked_state) |*kept| kept.arena.deinit();
        entry.parked_state = null;
        return entry;
    }

    pub fn discardSession(self: *Hub, session_id: []const u8) void {
        const entry = self.findSession(session_id) orelse return;
        self.releaseSession(entry);
    }

    pub fn knows(self: *Hub, session_id: []const u8) bool {
        return self.findSession(session_id) != null;
    }

    pub fn submit(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8) Failure!oxap_types.MessageSubmitResponse {
        var refusal = contract.Refusal{};
        return self.submitReporting(arena, session_id, request, envelope_id, &refusal);
    }

    pub fn submitReporting(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *contract.Refusal) Failure!oxap_types.MessageSubmitResponse {
        return self.submitReplacing(arena, session_id, request, envelope_id, refusal, null);
    }

    fn submitReplacing(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *contract.Refusal, replaces: ?[]const u8) Failure!oxap_types.MessageSubmitResponse {
        const entry = try self.awake(arena, session_id);
        if (!std.mem.eql(u8, request.session_id, session_id)) return error.ScopeMismatch;
        if (request.skill_choice_json != null) {
            const key = contract.feature_skill_selection;
            switch ((try self.probe(entry.adapter_name)).level(key)) {
                .unavailable => return refusal.unsupported(key, contract.reason_unadvertised),
                .degraded => if (!request.allowsDegraded(key)) return refusal.degraded(key),
                .native, .emulated => {},
            }
            if (request.delivery == .steer) return refusal.unsupported(key, contract.reason_unsatisfiable);
        }
        const prompt = if (self.runs == null) null else oxap_envelope.serializePayloadAlloc(.{ .message_submit_request = request.* }, arena) catch |err| return if (err == error.OutOfMemory) error.OutOfMemory else error.InvalidSubmission;
        const admission = entry.session.submit(arena, request, envelope_id, refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
        try self.recordTurn(entry, .user, try userText(self.allocator, request), admission.run_id orelse "", "");
        self.recordAdmitted(entry, admission, prompt, replaces) catch {
            const noted = try self.admitted(entry, admission);
            var ignored = contract.Refusal{};
            _ = entry.session.cancel(arena, noted.run_id.?, &ignored) catch {};
            return error.Unavailable;
        };
        return self.admitted(entry, admission);
    }

    fn userText(allocator: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest) ![]u8 {
        var joined: std.ArrayList(u8) = .empty;
        errdefer joined.deinit(allocator);
        for (request.messages) |message| {
            if (message.role != .user) continue;
            switch (message.content) {
                .text => |text| {
                    if (joined.items.len > 0) try joined.append(allocator, '\n');
                    try joined.appendSlice(allocator, text);
                },
                .parts => |parts| for (parts) |part| switch (part) {
                    .text => |text| {
                        if (joined.items.len > 0) try joined.append(allocator, '\n');
                        try joined.appendSlice(allocator, text);
                    },
                    else => {},
                },
            }
        }
        return joined.toOwnedSlice(allocator);
    }

    fn recordTurn(self: *Hub, entry: *Entry, role: TurnRole, owned_text: []u8, run_id: []const u8, outcome: []const u8) !void {
        errdefer self.allocator.free(owned_text);
        const kept_run = try self.allocator.dupe(u8, run_id);
        errdefer self.allocator.free(kept_run);
        try entry.turns.ensureUnusedCapacity(self.allocator, 1);
        if (entry.turns.items.len == turns_kept) {
            const oldest = entry.turns.orderedRemove(0);
            self.allocator.free(oldest.text);
            self.allocator.free(oldest.run_id);
            entry.turns_dropped += 1;
        }
        const text = if (owned_text.len > turn_text_limit) blk: {
            const cut = cutAt(owned_text, turn_text_limit);
            const shorter = try self.allocator.dupe(u8, owned_text[0..cut]);
            self.allocator.free(owned_text);
            break :blk shorter;
        } else owned_text;
        entry.turns.appendAssumeCapacity(.{ .role = role, .text = text, .run_id = kept_run, .outcome = outcome, .at_ms = @intCast(self.clock() / std.time.ns_per_ms) });
    }

    pub fn transcript(self: *Hub, session_id: []const u8, after: ?u64, limit: usize) Failure!Transcript {
        const entry = self.findSession(session_id) orelse return error.UnknownSession;
        const start_index: u64 = if (after) |given| std.math.add(u64, given, 1) catch return .{ .first_index = entry.turns_dropped + entry.turns.items.len, .turns = &.{} } else entry.turns_dropped;
        const from: usize = if (start_index <= entry.turns_dropped) 0 else @intCast(@min(start_index - entry.turns_dropped, entry.turns.items.len));
        const to = @min(entry.turns.items.len, from + limit);
        return .{ .first_index = entry.turns_dropped + from, .turns = entry.turns.items[from..to] };
    }

    pub fn nativeTargets(self: *Hub, arena: std.mem.Allocator, query: NativeQuery) std.mem.Allocator.Error![]const NativeTarget {
        var targets = std.ArrayList(NativeTarget).empty;
        for (self.adapters.items) |registered| {
            if (query.search.len == 0 and registered.adapter.vtable.native_list == null) continue;
            if (query.adapters.len > 0 and !declared(query.adapters, registered.name)) continue;
            const name = try arena.dupe(u8, registered.name);
            const place = if (query.directory.len > 0 and registered.template != null) query.directory else registered.directory;
            const directory = try arena.dupe(u8, place);
            const search = try arena.dupe(u8, query.search);
            try targets.append(arena, .{ .name = name, .adapter = registered.adapter, .directory = directory, .limit = query.limit, .search = search });
        }
        return targets.items;
    }

    pub fn keepNatives(self: *Hub, arena: std.mem.Allocator, listed: []const NativeListing, known: []const []const u8, searching: bool) std.mem.Allocator.Error!Natives {
        var found_sessions = std.ArrayList(Native).empty;
        var failures = std.ArrayList(NativeFailure).empty;
        for (listed) |each| {
            if (each.failure) |message| {
                try failures.append(arena, .{ .adapter = each.name, .message = message });
                continue;
            }
            for (each.sessions) |found| {
                if (!searching and (self.boundNative(each.name, found.native_id) or declared(known, found.native_id))) continue;
                try found_sessions.append(arena, .{ .adapter = each.name, .session = found });
            }
        }
        return .{ .sessions = found_sessions.items, .failures = failures.items };
    }

    pub const ReadTarget = struct {
        adapter: contract.Adapter,
        request: contract.NativeReadRequest,
    };

    pub fn readTarget(self: *Hub, arena: std.mem.Allocator, ref: NativeRef, max_turns: usize) std.mem.Allocator.Error!?ReadTarget {
        if (ref.native_id.len == 0) return null;
        const registered = self.find(ref.adapter) orelse return null;
        if (registered.adapter.vtable.native_read == null) return null;
        const directory = if (ref.directory.len > 0) ref.directory else registered.directory;
        const native_id = try arena.dupe(u8, ref.native_id);
        const kept_directory = try arena.dupe(u8, directory);
        return .{ .adapter = registered.adapter, .request = .{ .native_id = native_id, .directory = kept_directory, .max_turns = max_turns } };
    }

    pub fn sessionForNative(self: *Hub, adapter: []const u8, native_id: []const u8) ?[]const u8 {
        for (self.bound.items) |record| {
            if (std.mem.eql(u8, record.adapter_name, adapter) and std.mem.eql(u8, record.native_id, native_id) and self.findSession(record.session_id) != null) return record.session_id;
        }
        return null;
    }

    fn boundNative(self: *const Hub, adapter: []const u8, native_id: []const u8) bool {
        for (self.bound.items) |record| {
            if (std.mem.eql(u8, record.adapter_name, adapter) and std.mem.eql(u8, record.native_id, native_id)) return true;
        }
        return false;
    }

    fn declared(known: []const []const u8, native_id: []const u8) bool {
        for (known) |candidate| {
            if (std.mem.eql(u8, candidate, native_id)) return true;
        }
        return false;
    }

    pub fn nativeRunning(self: *Hub, arena: std.mem.Allocator, adapter_name: []const u8, native_id: []const u8, refusal: *contract.Refusal) Failure!bool {
        const registered = self.find(adapter_name) orelse return error.UnknownAdapter;
        const answered = registered.adapter.nativeList(arena, .{ .directory = registered.directory, .limit = native_list_limit }, refusal) orelse return false;
        const listed = answered catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => {
                if (refusal.message.len == 0) refusal.message = @errorName(err);
                return error.BackendFailed;
            },
        };
        for (listed) |found| {
            if (std.mem.eql(u8, found.native_id, native_id)) return found.running;
        }
        return false;
    }

    pub const TranscriptTarget = struct {
        adapter: contract.Adapter,
        request: contract.TranscriptRequest,
    };

    pub fn transcriptTarget(self: *Hub, arena: std.mem.Allocator, ref: NativeRef, cursor: ?[]const u8, limit: usize) std.mem.Allocator.Error!?TranscriptTarget {
        if (ref.native_id.len == 0) return null;
        const registered = self.find(ref.adapter) orelse return null;
        if (registered.adapter.vtable.transcript_load == null) return null;
        const directory = if (ref.directory.len > 0) ref.directory else registered.directory;
        const kept_cursor: ?[]const u8 = if (cursor) |given| try arena.dupe(u8, given) else null;
        return .{ .adapter = registered.adapter, .request = .{ .native_id = try arena.dupe(u8, ref.native_id), .directory = try arena.dupe(u8, directory), .cursor = kept_cursor, .limit = limit } };
    }

    pub fn heldNative(self: *Hub, session_id: []const u8) ?NativeRef {
        const record = self.findBound(session_id) orelse return null;
        return .{ .adapter = record.adapter_name, .native_id = record.native_id, .directory = record.directory };
    }

    pub fn nativeTranscript(self: *Hub, arena: std.mem.Allocator, ref: NativeRef, max_turns: usize, refusal: *contract.Refusal) ?Failure![]const contract.NativeTurn {
        const registered = self.find(ref.adapter) orelse return null;
        return registered.adapter.nativeRead(arena, .{ .native_id = ref.native_id, .directory = if (ref.directory.len > 0) ref.directory else registered.directory, .max_turns = max_turns }, refusal);
    }

    pub const WorkReach = struct {
        name: []const u8,
        directory: []const u8,
        any_directory: bool,
        native_list: bool,
        native_read: bool,
        native_search: bool,
        descriptor: ?contract.Descriptor,
        message: []const u8 = "",
    };

    pub fn workReach(self: *Hub, arena: std.mem.Allocator) ![]const WorkReach {
        var reached = std.ArrayList(WorkReach).empty;
        for (self.adapters.items) |*registered| {
            var refusal = contract.Refusal{};
            var descriptor = registered.adapter.probe(&refusal) catch |err| switch (err) {
                error.OutOfMemory => return error.OutOfMemory,
                else => null,
            };
            if (descriptor != null and descriptor.?.capability_revision.len == 0) {
                descriptor = null;
                refusal.message = "adapter descriptor carries no capability revision";
            }
            try reached.append(arena, .{
                .name = registered.name,
                .directory = registered.directory,
                .any_directory = registered.template != null,
                .native_list = registered.adapter.vtable.native_list != null,
                .native_read = registered.adapter.vtable.native_read != null,
                .native_search = registered.adapter.vtable.native_search != null,
                .descriptor = descriptor,
                .message = if (descriptor == null) (if (refusal.message.len > 0) refusal.message else "the adapter could not be probed") else "",
            });
        }
        std.mem.sort(WorkReach, reached.items, {}, struct {
            fn less(_: void, left: WorkReach, right: WorkReach) bool {
                return std.mem.lessThan(u8, left.name, right.name);
            }
        }.less);
        return reached.items;
    }

    pub fn servesAnyDirectory(self: *Hub, name: []const u8) bool {
        const registered = self.find(name) orelse return false;
        return registered.template != null;
    }

    fn placedIn(self: *Hub, base: *Registered, directory: []const u8) Failure!*Registered {
        if (directory.len == 0 or std.mem.eql(u8, directory, base.directory)) return base;
        for (self.placed.items) |*candidate| {
            if (std.mem.eql(u8, candidate.name, base.name) and std.mem.eql(u8, candidate.directory, directory)) return candidate;
        }
        const template = base.template orelse return base;
        var entry = template.entry;
        entry.working_directory = try template.arena.dupe(u8, directory);
        const adapter = try template.builder.make(template.builder.context, template.arena, entry);
        var refusal = contract.Refusal{};
        const descriptor = try adapter.probe(&refusal);
        if (descriptor.capability_revision.len == 0) return error.AdapterDescriptorUnbound;
        const owned_name = try self.allocator.dupe(u8, base.name);
        errdefer self.allocator.free(owned_name);
        const owned_directory = try self.allocator.dupe(u8, directory);
        errdefer self.allocator.free(owned_directory);
        try self.placed.append(self.allocator, .{ .name = owned_name, .adapter = adapter, .revision = descriptor.capability_revision, .directory = owned_directory });
        return &self.placed.items[self.placed.items.len - 1];
    }

    pub fn adapterDirectory(self: *Hub, name: []const u8) ?[]const u8 {
        const registered = self.find(name) orelse return null;
        return registered.directory;
    }

    pub fn setTitle(self: *Hub, session_id: []const u8, title: []const u8) !void {
        const entry = self.findSession(session_id) orelse return;
        const kept = try self.allocator.dupe(u8, title);
        if (entry.title.len > 0) self.allocator.free(entry.title);
        entry.title = kept;
    }

    pub fn compactReporting(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, request: *const oxap_types.SessionCompactRequest, envelope_id: []const u8, refusal: *contract.Refusal) Failure!oxap_types.MessageSubmitResponse {
        const entry = try self.awake(arena, session_id);
        if (!std.mem.eql(u8, request.session_id, session_id)) return error.ScopeMismatch;
        const compactor = entry.session.vtable.compact orelse return refusal.unsupported(contract.feature_session_compact, contract.reason_unadvertised);
        const admission = compactor(entry.session.ptr, arena, request, envelope_id, refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
        return self.admitted(entry, admission);
    }

    fn admitted(self: *Hub, entry: *Entry, admission: oxap_types.MessageSubmitResponse) Failure!oxap_types.MessageSubmitResponse {
        if (admission.run_id) |run_id| {
            self.noteRun(entry, run_id, admission.admission == .started) catch |err| {
                self.endSubscriptions(entry, .stream_failed);
                return err;
            };
        }
        return admission;
    }

    pub fn resolve(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, resolution: contract.Resolution) Failure!void {
        const entry = try self.awake(arena, session_id);
        switch (resolution) {
            .input => |request| if (!std.mem.eql(u8, request.session_id, session_id)) return error.ScopeMismatch,
            .permission => |request| if (!std.mem.eql(u8, request.session_id, session_id)) return error.ScopeMismatch,
        }
        var refusal = contract.Refusal{};
        entry.session.resolve(arena, resolution, &refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
    }

    pub fn resolveCall(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, request_id: []const u8, request: *const oxap_types.CallResolveRequest) Failure!oxap_types.CallResolveResponse {
        var refusal = contract.Refusal{};
        return self.resolveCallReporting(arena, session_id, request_id, request, &refusal);
    }

    pub fn resolveCallReporting(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, request_id: []const u8, request: *const oxap_types.CallResolveRequest, refusal: *contract.Refusal) Failure!oxap_types.CallResolveResponse {
        const entry = try self.awake(arena, session_id);
        if (!std.mem.eql(u8, request.session_id, session_id)) return error.ScopeMismatch;
        const resolver = entry.session.vtable.resolve_call orelse return refusal.unsupported(contract.feature_tools_provide, contract.reason_unadvertised);
        return resolver(entry.session.ptr, arena, request_id, request, refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
    }

    pub fn cancel(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, run_id: []const u8) Failure!oxap_types.RunCancelResponse {
        const entry = try self.awake(arena, session_id);
        var refusal = contract.Refusal{};
        return entry.session.cancel(arena, run_id, &refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
    }

    pub fn taskOutput(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, task_id: []const u8, from: ?u64, refusal: *contract.Refusal) Failure!oxap_types.TaskOutputResponse {
        const entry = try self.awake(arena, session_id);
        const output = entry.session.vtable.task_output orelse return refusal.unsupported(contract.feature_task_output, contract.reason_unadvertised);
        return output(entry.session.ptr, arena, task_id, from, refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
    }

    pub fn cancelTask(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, task_id: []const u8, refusal: *contract.Refusal) Failure!oxap_types.TaskCancelResponse {
        const entry = try self.awake(arena, session_id);
        const cancel_task = entry.session.vtable.cancel_task orelse return refusal.unsupported(contract.feature_task_cancel, contract.reason_unadvertised);
        return cancel_task(entry.session.ptr, task_id, refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
    }

    pub fn updateSettings(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, request: *const oxap_types.SessionSettingsUpdateRequest, refusal: *contract.Refusal) Failure!oxap_types.SessionSettingsUpdateResponse {
        const entry = try self.awake(arena, session_id);
        if (!std.mem.eql(u8, request.session_id, session_id)) return error.ScopeMismatch;
        if (request.reasoning_level == null and request.compaction_policy_json == null) return error.InvalidSubmission;
        const updater = entry.session.vtable.update_settings orelse {
            if (request.reasoning_level != null) return refusal.unsupportedField(contract.feature_session_reasoning, contract.reason_unadvertised, "reasoning_level");
            return refusal.unsupportedField(contract.feature_compaction_policy, contract.reason_unadvertised, "compaction_policy");
        };
        const updated = updater(entry.session.ptr, arena, request, refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
        const bound = self.findBound(session_id).?;
        const level = if (request.reasoning_level) |asked| try self.allocator.dupe(u8, updated.state.reasoning_level orelse asked) else null;
        errdefer if (level) |owned| self.allocator.free(owned);
        const policy = if (request.compaction_policy_json) |asked| try self.allocator.dupe(u8, updated.state.compaction_policy_json orelse asked) else null;
        errdefer if (policy) |owned| self.allocator.free(owned);
        var next = bound.*;
        if (level) |owned| next.reasoning_level = owned;
        if (policy) |owned| next.compaction_policy = owned;
        const recorded = self.appendBound(.opened, next, updated.state.updated_at_ms orelse @intCast(self.clock() / std.time.ns_per_ms));
        if (recorded) |_| {} else |err| {
            const previous = updated.response;
            const restore = oxap_types.SessionSettingsUpdateRequest{
                .session_id = request.session_id,
                .reasoning_level = if (level != null) previous.previous_reasoning_level else null,
                .compaction_policy_json = if (policy != null) previous.previous_compaction_policy_json else null,
            };
            const restorable = (level == null or restore.reasoning_level != null) and (policy == null or restore.compaction_policy_json != null);
            var ignored = contract.Refusal{};
            const undone = restorable and if (updater(entry.session.ptr, arena, &restore, &ignored)) |_| true else |_| false;
            const outcome = if (undone) "so the update was undone" else "and the update could not be undone, so the session runs under it until it closes but a reopen does not";
            return refusal.fail(error.BackendFailed, try std.fmt.allocPrint(arena, "the settings could not be recorded for a reopen, {s}: {s}", .{ outcome, @errorName(err) }));
        }
        if (level != null) self.allocator.free(bound.reasoning_level);
        if (policy != null) self.allocator.free(bound.compaction_policy);
        bound.* = next;
        return updated.response;
    }

    pub fn switchModel(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, request: *const oxap_types.SessionModelSwitchRequest, refusal: *contract.Refusal) Failure!oxap_types.SessionModelSwitchResponse {
        const entry = try self.awake(arena, session_id);
        const switcher = entry.session.vtable.switch_model orelse return refusal.unsupported(contract.feature_model_switch, contract.reason_unadvertised);
        const switched = switcher(entry.session.ptr, arena, request, refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
        const bound = self.findBound(session_id).?;
        const model = switched.response.model_id;
        if (!std.mem.eql(u8, bound.model, model)) {
            const owned_model = try self.allocator.dupe(u8, model);
            self.allocator.free(bound.model);
            bound.model = owned_model;
            self.recordBinding(.opened, session_id, switched.state.updated_at_ms orelse @intCast(self.clock() / std.time.ns_per_ms));
        }
        return switched.response;
    }

    pub fn state(self: *Hub, arena: std.mem.Allocator, session_id: []const u8) Failure!oxap_types.SessionState {
        const entry = self.findSession(session_id) orelse return error.UnknownSession;
        if (entry.parked_state) |kept| return keepState(arena, kept.state);
        var refusal = contract.Refusal{};
        const reported = entry.session.state(arena, &refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.UnknownSession;
            },
            else => |failure| return failure,
        };
        if (reported.status == .closed) {
            self.releaseSession(entry);
        }
        return reported;
    }

    pub fn models(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, request: *const oxap_types.ModelsRequest) Failure!Catalog {
        const entry = try self.awake(arena, session_id);
        if (request.session_id.len > 0 and !std.mem.eql(u8, request.session_id, session_id)) return error.ScopeMismatch;
        const lister = entry.session.vtable.models orelse return error.UnsupportedFeature;
        var refusal = contract.Refusal{};
        const served = lister(entry.session.ptr, arena, request, &refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
        if (!std.mem.eql(u8, served.response.session_id, session_id)) return error.CatalogMisScoped;
        if (served.revision.len == 0) return error.CatalogUnlabelled;
        return .{ .models = served.response, .revision = served.revision };
    }

    pub fn tools(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, request: *const oxap_types.ToolsListRequest) Failure!ToolSet {
        const entry = try self.awake(arena, session_id);
        if (request.session_id) |named| {
            if (!std.mem.eql(u8, named, session_id)) return error.ScopeMismatch;
        }
        const lister = entry.session.vtable.tools orelse return error.ToolCatalogUnavailable;
        var refusal = contract.Refusal{};
        const catalog = lister(entry.session.ptr, arena, request, &refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
        if (catalog.response.session_id) |named| {
            if (!std.mem.eql(u8, named, session_id)) return error.CatalogMisScoped;
        }
        if (catalog.revision.len == 0) return error.CatalogUnlabelled;
        return .{ .tools = catalog.response, .revision = catalog.revision };
    }

    pub fn skills(self: *Hub, arena: std.mem.Allocator, request: *const oxap_types.SkillsListRequest) Failure!contract.SkillSet {
        const entry = try self.awake(arena, request.session_id);
        const lister = entry.session.vtable.skills orelse return error.UnsupportedFeature;
        const key = contract.feature_skills_list;
        switch ((try self.probe(entry.adapter_name)).level(key)) {
            .unavailable => return error.UnsupportedFeature,
            .degraded => if (!request.allowsDegraded(key)) return error.CapabilityDegraded,
            .native, .emulated => {},
        }
        var refusal = contract.Refusal{};
        const catalog = lister(entry.session.ptr, arena, request, &refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.SessionClosed;
            },
            else => |failure| return failure,
        };
        if (!std.mem.eql(u8, catalog.response.session_id, request.session_id)) return error.CatalogMisScoped;
        if (catalog.revision.len == 0) return error.CatalogUnlabelled;
        return catalog;
    }

    pub fn sessions(self: *Hub, arena: std.mem.Allocator) ![]Status {
        var listed = std.ArrayList(Status).empty;
        errdefer listed.deinit(arena);
        defer std.mem.sort(Status, listed.items, {}, bySessionId);
        var releasing = std.ArrayList([]const u8).empty;
        defer releasing.deinit(arena);
        for (self.entries.items) |*entry| {
            if (entry.parked) {
                try listed.append(arena, .{
                    .session_id = entry.session_id,
                    .adapter = entry.adapter_name,
                    .status = .idle,
                    .active_run_id = "",
                    .active_runs = &.{},
                    .created_at_ms = entry.created_at_ms,
                });
                continue;
            }
            var refusal = contract.Refusal{};
            const listed_state = entry.session.state(arena, &refusal) catch |err| switch (err) {
                error.SessionClosed => {
                    try releasing.append(arena, entry.session_id);
                    continue;
                },
                else => oxap_types.SessionState{
                    .session_id = entry.session_id,
                    .status = .@"error",
                },
            };
            if (listed_state.status == .closed) {
                try releasing.append(arena, entry.session_id);
                continue;
            }
            try listed.append(arena, .{
                .session_id = entry.session_id,
                .adapter = entry.adapter_name,
                .status = listed_state.status,
                .active_run_id = listed_state.active_run_id orelse "",
                .active_runs = listed_state.active_runs,
                .created_at_ms = entry.created_at_ms,
            });
        }
        for (releasing.items) |session_id| {
            const entry = self.findSession(session_id) orelse continue;
            self.releaseSession(entry);
        }
        return listed.items;
    }

    pub fn close(self: *Hub, arena: std.mem.Allocator, session_id: []const u8) Failure!void {
        const entry = self.findSession(session_id) orelse return error.UnknownSession;
        if (entry.parked) return self.releaseSession(entry);
        var refusal = contract.Refusal{};
        const reported = entry.session.state(arena, &refusal) catch |err| switch (err) {
            error.SessionClosed => {
                self.releaseSession(entry);
                return error.UnknownSession;
            },
            else => |failure| return failure,
        };
        if (reported.active_run_id != null or reported.active_runs.len > 0) return error.RunActive;
        entry.observe(false);
        if (entry.session.vtable.prepare_close != null) {
            entry.session.prepareClose(false) catch |err| {
                entry.observe(true);
                return err;
            };
            _ = self.deliver(entry, arena) catch |err| {
                entry.observe(true);
                return err;
            };
        }
        if (entry.session.close()) |_| {
            entry.session_closed = true;
        } else |err| {
            if (err == error.OutOfMemory) {
                entry.observe(true);
                return error.OutOfMemory;
            }
        }
        self.releaseSession(entry);
    }

    pub fn subscribe(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, options: SubscribeOptions) Failure!*Subscription {
        _ = arena;
        const entry = self.findSession(session_id) orelse return error.UnknownSession;
        const named_run = try self.allocator.dupe(u8, options.run_id);
        defer self.allocator.free(named_run);
        if (options.after == null and named_run.len > 0) return error.InvalidCursor;
        if (self.heldFor(entry)) |held| {
            if (options.after == null) {
                if (held.detached or held.ending == .expired or expiredAt(held.expires_ns, self.clock())) {
                    _ = self.dropHold(held);
                    self.release(held, .expired);
                } else {
                    _ = self.dropHold(held);
                    held.held = false;
                    return held;
                }
            } else {
                _ = self.dropHold(held);
                self.release(held, .expired);
            }
        }
        if (self.max_subscriptions > 0 and entry.subscribers.items.len >= self.max_subscriptions) return error.SubscriptionFull;
        const subscription = try self.allocator.create(Subscription);
        errdefer self.allocator.destroy(subscription);
        subscription.* = .{ .hub = self, .session_id = try self.allocator.dupe(u8, session_id) };
        errdefer subscription.release(self.allocator);
        if (options.after) |after| {
            try self.replay(entry, subscription, after, named_run);
        } else {
            const joined = self.journaled(entry, entry.run_id);
            subscription.joined = joined > 0;
            subscription.joined_after = joined;
            if (joined > 0) subscription.joined_run = try self.allocator.dupe(u8, entry.run_id);
            if (entry.run_id.len > 0) subscription.attached_run = try self.allocator.dupe(u8, entry.run_id);
        }
        subscription.registry_index = self.subscriptions.items.len;
        try self.subscriptions.append(self.allocator, subscription);
        errdefer _ = self.subscriptions.pop();
        if (subscription.ending == .open) {
            try entry.subscribers.append(self.allocator, subscription);
            errdefer _ = entry.subscribers.pop();
        }
        return subscription;
    }

    pub fn hold(self: *Hub, arena: std.mem.Allocator, session_id: []const u8) Failure!Hold {
        const subscription = try self.subscribe(arena, session_id, .{});
        errdefer self.discard(subscription, .expired);
        const expires = self.clock() + self.hold_ns;
        try self.holds.push(self.allocator, .{ .subscription = subscription, .expires_ns = expires });
        subscription.held = true;
        subscription.expires_ns = expires;
        return .{ .expires_ns = expires };
    }

    pub fn holdSubscription(self: *Hub, subscription: *Subscription) std.mem.Allocator.Error!Hold {
        const expires = self.clock() + self.hold_ns;
        try self.holds.push(self.allocator, .{ .subscription = subscription, .expires_ns = expires });
        subscription.held = true;
        subscription.expires_ns = expires;
        return .{ .expires_ns = expires };
    }

    pub fn expireHolds(self: *Hub) void {
        const now = self.clock();
        var expired: usize = 0;
        while (self.holds.peek()) |held| {
            if (expired == pass_sessions or !expiredAt(held.expires_ns, now)) break;
            expired += 1;
            _ = self.holds.pop();
            self.release(held.subscription, .expired);
        }
    }

    pub fn waitBudget(self: *const Hub, limit_ns: u64) u64 {
        if (self.hasPendingPass() or self.reclaim_head != null) return 0;
        const now = self.clock();
        var budget = limit_ns;
        if (self.holds.peek()) |next| budget = @min(budget, next.expires_ns -| now);
        if (self.park_after_ns > 0) {
            for (self.entries.items) |*entry| {
                if (!self.eligibleForIdlePark(entry)) continue;
                const deadline = @max(entry.active_ns, entry.park_check_ns) +| self.park_after_ns;
                budget = @min(budget, deadline -| now);
            }
        }
        return budget;
    }

    pub fn needsPolling(self: *const Hub) bool {
        return self.fallbacks.items.len > 0;
    }

    fn handleOf(entry: *const Entry) ?std.Io.File.Handle {
        if (entry.parked) return null;
        const slot = entry.session.vtable.readable orelse return null;
        return slot(entry.session.ptr);
    }

    pub fn readableHandles(self: *Hub, arena: std.mem.Allocator) std.mem.Allocator.Error![]std.Io.File.Handle {
        var handles: std.ArrayList(std.Io.File.Handle) = .empty;
        if (self.ready_queue) |queue| {
            if (queue.handle()) |handle| try handles.append(arena, handle);
        }
        for (self.fallbacks.items) |index| {
            const handle = handleOf(&self.entries.items[index]) orelse continue;
            try handles.append(arena, handle);
        }
        return handles.items;
    }

    fn awaitAny(self: *Hub, arena: std.mem.Allocator, wait_ns: u64) !bool {
        if (comptime !pollable) return self.awaitCompletion(wait_ns);
        var watched = std.ArrayList(std.posix.pollfd).empty;
        for (try self.readableHandles(arena)) |handle| {
            try watched.append(arena, .{ .fd = handle, .events = std.posix.POLL.IN, .revents = 0 });
        }
        if (watched.items.len == 0) return false;
        const budget = pollMillis(self.waitBudget(wait_ns));
        const awoken = std.posix.poll(watched.items, budget) catch 0;
        return awoken > 0;
    }

    fn awaitCompletion(self: *Hub, wait_ns: u64) bool {
        for (self.fallbacks.items) |index| {
            if (handleOf(&self.entries.items[index]) != null) return compat.time.sleepUntilCompletion(wait_ns);
        }
        return false;
    }

    pub fn hasPendingPass(self: *const Hub) bool {
        if (self.pass_remaining > 0) return true;
        return if (self.ready_queue) |queue| queue.pending() else false;
    }

    fn deliver(self: *Hub, entry: *Entry, arena: std.mem.Allocator) !bool {
        var events = std.ArrayList(contract.Event).empty;
        entry.session.drain(arena, &events) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => {
                self.failStream(entry, entry.session.streamFailure());
                return false;
            },
        };
        if (events.items.len > 0) entry.active_ns = self.clock();
        for (events.items) |event| {
            if (event.run_id.len == 0) {
                if (entry.session.vtable.drain_mixed == null) {
                    self.failStream(entry, entry.session.streamFailure());
                    return false;
                }
                const sequence = entry.state_sequence + 1;
                const line = contract.sequenceSessionEvent(arena, event.line, entry.session_id, sequence) catch |err| switch (err) {
                    error.OutOfMemory => return error.OutOfMemory,
                    else => {
                        self.failStream(entry, entry.session.streamFailure());
                        return false;
                    },
                };
                entry.state_sequence = sequence;
                var index: usize = 0;
                while (index < entry.subscribers.items.len) {
                    const subscription = entry.subscribers.items[index];
                    if (subscription.ending != .open) {
                        _ = entry.subscribers.orderedRemove(index);
                        continue;
                    }
                    if (subscription.queue.items.len >= self.stream_queue) {
                        try self.markOverflow(entry, subscription, subscription.run_id, subscription.highest);
                        _ = entry.subscribers.orderedRemove(index);
                        continue;
                    }
                    const copy = try self.allocator.dupe(u8, line);
                    errdefer self.allocator.free(copy);
                    const run = try self.allocator.dupe(u8, "");
                    errdefer self.allocator.free(run);
                    try subscription.queue.append(self.allocator, .{ .line = copy, .run_id = run, .sequence = 0, .terminal = false });
                    index += 1;
                }
                continue;
            }
            const settled = terminal(self.allocator, event.line) catch |err| {
                if (err != error.OutOfMemory) return err;
                self.endSubscriptions(entry, .stream_failed);
                return err;
            };
            self.recordRunEvent(entry, event, settled);
            self.remember(entry, event, settled) catch |err| {
                self.endSubscriptions(entry, .stream_failed);
                return err;
            };
            self.fanOut(entry, event, settled) catch |err| {
                self.endSubscriptions(entry, .stream_failed);
                return err;
            };
        }
        return events.items.len > 0;
    }

    fn drivePass(self: *Hub, arena: std.mem.Allocator, wait_ns: u64) !bool {
        const count = self.fallbacks.items.len;
        if (self.pass_remaining == 0) self.pass_remaining = count;
        const started = self.clock();
        const share = wait_ns / @max(count, 1);
        var moved = false;
        var prefer_ready = true;
        var visits: usize = 0;
        while (visits < pass_sessions) : (visits += 1) {
            var notified: ?*ready.Token = null;
            if (prefer_ready) {
                if (self.ready_queue) |queue| notified = queue.pop();
            }
            var selected: ?usize = if (notified) |token| token.index else null;
            if (selected == null and self.pass_remaining > 0) {
                self.next_fallback %= self.fallbacks.items.len;
                selected = self.fallbacks.items[self.next_fallback];
                self.next_fallback = (self.next_fallback + 1) % self.fallbacks.items.len;
                self.pass_remaining -= 1;
            }
            if (selected == null and !prefer_ready) {
                if (self.ready_queue) |queue| notified = queue.pop();
                if (notified) |token| selected = token.index;
            }
            const index = selected orelse break;
            const entry = &self.entries.items[index];
            prefer_ready = !prefer_ready;
            if (!entry.parked) {
                errdefer if (entry.ready_token) |token| token.queue.push(token);
                const wait = if (notified != null or handleOf(entry) != null) 0 else share;
                const pumped = entry.session.pump(wait) catch |err| switch (err) {
                    error.OutOfMemory => return error.OutOfMemory,
                    else => failed: {
                        self.failStream(entry, entry.session.streamFailure());
                        break :failed false;
                    },
                };
                const delivered = try self.deliver(entry, arena);
                moved = moved or pumped or delivered;
                try self.refreshFallback(entry, index);
                if (entry.ready_token) |token| {
                    if (pumped or delivered) token.queue.push(token);
                }
            }
            if (self.clock() -| started >= pass_budget_ns) break;
        }
        return moved;
    }

    pub fn pump(self: *Hub, allocator: std.mem.Allocator, wait_ns: u64) !void {
        self.expireHolds();
        self.reclaim();
        var scratch = std.heap.ArenaAllocator.init(allocator);
        defer scratch.deinit();
        const moved = try self.drivePass(scratch.allocator(), wait_ns);
        if (!moved and !self.hasPendingPass() and wait_ns > 0) {
            if (try self.awaitAny(scratch.allocator(), wait_ns)) {
                _ = try self.drivePass(scratch.allocator(), 0);
            }
        }
        self.expireHolds();
        try self.parkIdle(scratch.allocator());
    }

    fn parkIdle(self: *Hub, arena: std.mem.Allocator) !void {
        if (self.park_after_ns == 0) return;
        const now = self.clock();
        for (self.entries.items) |*entry| {
            if (!self.eligibleForIdlePark(entry)) continue;
            if (now -| @max(entry.active_ns, entry.park_check_ns) < self.park_after_ns) continue;
            const parked = self.park(arena, entry.session_id) catch |err| switch (err) {
                error.OutOfMemory => return error.OutOfMemory,
                else => false,
            };
            if (!parked) entry.park_check_ns = now;
        }
    }

    fn eligibleForIdlePark(self: *const Hub, entry: *const Entry) bool {
        return !entry.parked and entry.reopenable and self.heldFor(entry) == null and
            entry.session.holdsNoLiveWork() and !entry.session.retainsTasks() and entry.session.activity() == .idle;
    }

    pub fn closeSessions(self: *Hub) Sweep {
        self.shutting_down = true;
        var summary = Sweep{};
        const deadline = self.clock() + self.shutdown_ns;
        while (self.entries.items.len > 0) {
            const now = self.clock();
            if (now >= deadline) {
                summary.unattempted = self.entries.items.len;
                break;
            }
            const share = (deadline - now) / @as(u64, @intCast(self.entries.items.len));
            var scratch = std.heap.ArenaAllocator.init(self.allocator);
            defer scratch.deinit();
            const outcome = self.settle(&self.entries.items[0], scratch.allocator(), now + share);
            summary.closed += @intFromBool(outcome.closed);
            if (outcome.closed) {
                summary.refused += 0;
            } else {
                summary.refused += 1;
                summary.refused_attempts += outcome.attempts;
            }
        }
        summary.sessions = summary.closed + summary.refused + summary.unattempted;
        return summary;
    }

    fn settle(self: *Hub, entry: *Entry, arena: std.mem.Allocator, until_ns: u64) Settled {
        var outcome = Settled{};
        if (entry.parked) {
            outcome.closed = true;
            self.releaseSession(entry);
            return outcome;
        }
        entry.observe(false);
        var attempt: usize = 0;
        while (attempt < close_attempts) : (attempt += 1) {
            outcome.attempts += 1;
            self.stopRuns(entry, arena);
            var prepared = true;
            if (entry.session.vtable.prepare_close != null) {
                entry.session.prepareClose(false) catch |err| {
                    if (err == error.OutOfMemory) break;
                    prepared = false;
                };
                if (prepared) {
                    _ = self.deliver(entry, arena) catch {
                        self.endSubscriptions(entry, .stream_failed);
                        break;
                    };
                }
            }
            if (prepared) {
                if (entry.session.close()) |_| {
                    entry.session_closed = true;
                    outcome.closed = true;
                    break;
                } else |err| {
                    if (err == error.OutOfMemory) break;
                }
            }
            const now = self.clock();
            if (now >= until_ns) break;
            const wait = @min(close_retry_wait_ns, until_ns - now);
            _ = entry.session.pump(wait) catch {};
        }
        if (!outcome.closed and entry.session.vtable.prepare_close != null) {
            if (entry.session.prepareClose(true)) |_| {
                _ = self.deliver(entry, arena) catch {
                    self.endSubscriptions(entry, .stream_failed);
                };
            } else |_| {
                self.endSubscriptions(entry, .stream_failed);
            }
        }
        self.releaseSession(entry);
        return outcome;
    }

    fn stopRuns(self: *Hub, entry: *Entry, arena: std.mem.Allocator) void {
        _ = self;
        var refusal = contract.Refusal{};
        const reported = entry.session.state(arena, &refusal) catch return;
        for (reported.active_runs) |active| {
            if (active.run_id.len == 0) continue;
            _ = entry.session.cancel(arena, active.run_id, &refusal) catch {};
        }
        if (reported.active_run_id) |named| {
            if (named.len == 0) {} else if (!namedIn(reported.active_runs, named)) {
                _ = entry.session.cancel(arena, named, &refusal) catch {};
            }
        }
    }

    fn discard(self: *Hub, subscription: *Subscription, ending: Ending) void {
        subscription.ending = ending;
        subscription.held = false;
        self.detach(subscription);
        self.unregisterSubscription(subscription);
        subscription.release(self.allocator);
        self.allocator.destroy(subscription);
    }

    fn release(self: *Hub, subscription: *Subscription, ending: Ending) void {
        subscription.ending = ending;
        subscription.held = false;
        subscription.detached = true;
        self.detach(subscription);
        subscription.forgetEvents(self.allocator);
        subscription.queueReclaim();
    }

    fn unregisterSubscription(self: *Hub, subscription: *Subscription) void {
        const index = subscription.registry_index;
        const removed = self.subscriptions.swapRemove(index);
        std.debug.assert(removed == subscription);
        if (index < self.subscriptions.items.len) self.subscriptions.items[index].registry_index = index;
    }

    pub fn reclaim(self: *Hub) void {
        var reclaimed: usize = 0;
        while (self.reclaim_head) |subscription| {
            if (reclaimed == pass_sessions) break;
            reclaimed += 1;
            self.reclaim_head = subscription.reclaim_next;
            subscription.reclaim_next = null;
            subscription.reclaim_queued = false;
            if (!spent(subscription)) continue;
            self.unregisterSubscription(subscription);
            subscription.release(self.allocator);
            self.allocator.destroy(subscription);
        }
    }

    fn spent(subscription: *const Subscription) bool {
        if (!subscription.detached) return false;
        if (subscription.held) return false;
        return subscription.replay.items.len == 0 and subscription.queue.items.len == 0;
    }

    pub fn toolSource(self: *const Hub, id: []const u8) ?contract.ConfiguredSource {
        for (self.tool_sources) |source| {
            if (std.mem.eql(u8, source.id, id)) return source;
        }
        return null;
    }

    fn namedIn(runs: []const oxap_types.ActiveRun, run_id: []const u8) bool {
        for (runs) |active| {
            if (std.mem.eql(u8, active.run_id, run_id)) return true;
        }
        return false;
    }

    fn find(self: *Hub, name: []const u8) ?*Registered {
        for (self.adapters.items) |*registered| {
            if (std.mem.eql(u8, registered.name, name)) return registered;
        }
        return null;
    }

    fn findSession(self: *Hub, session_id: []const u8) ?*Entry {
        if (session_id.len == 0) return null;
        for (self.entries.items) |*candidate| {
            if (std.mem.eql(u8, candidate.session_id, session_id)) return candidate;
        }
        return null;
    }

    fn ordinal(entry: *const Entry, run_id: []const u8) i64 {
        for (entry.cursors.items, 0..) |cursor, index| {
            if (std.mem.eql(u8, cursor.run_id, run_id)) return @intCast(index);
        }
        return -1;
    }

    fn noteRun(self: *Hub, entry: *Entry, run_id: []const u8, current: bool) !void {
        var fresh = false;
        _ = try self.cursorFor(entry, run_id, &fresh);
        if (!current) return;
        const owned = try self.allocator.dupe(u8, run_id);
        self.allocator.free(entry.run_id);
        entry.run_id = owned;
    }

    fn settledAt(self: *Hub, entry: *const Entry, run_id: []const u8) u64 {
        _ = self;
        for (entry.cursors.items) |cursor| {
            if (std.mem.eql(u8, cursor.run_id, run_id)) return cursor.terminal;
        }
        return 0;
    }

    fn knownRun(self: *Hub, entry: *const Entry, run_id: []const u8) bool {
        _ = self;
        for (entry.cursors.items) |cursor| {
            if (std.mem.eql(u8, cursor.run_id, run_id)) return true;
        }
        return false;
    }

    fn journaled(self: *Hub, entry: *const Entry, run_id: []const u8) u64 {
        _ = self;
        if (run_id.len == 0) return 0;
        for (entry.cursors.items) |cursor| {
            if (std.mem.eql(u8, cursor.run_id, run_id)) return cursor.latest;
        }
        return 0;
    }

    fn recordOutcome(self: *Hub, entry: *Entry, event: contract.Event) !void {
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const parsed = std.json.parseFromSliceLeaky(std.json.Value, scratch.allocator(), event.line, .{}) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return,
        };
        if (parsed != .object) return;
        const kind = parsed.object.get("type") orelse return;
        if (kind != .string) return;
        const outcome: []const u8 = if (std.mem.eql(u8, kind.string, "run.completed"))
            "completed"
        else if (std.mem.eql(u8, kind.string, "run.failed"))
            "failed"
        else if (std.mem.eql(u8, kind.string, "run.cancelled"))
            "cancelled"
        else
            return;
        const reply = try fullReplyText(scratch.allocator(), parsed.object.get("payload"));
        try self.recordTurn(entry, .assistant, try self.allocator.dupe(u8, reply), event.run_id, outcome);
    }

    fn terminal(allocator: std.mem.Allocator, line: []const u8) !bool {
        var parsed = std.json.parseFromSlice(std.json.Value, allocator, line, .{}) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return false,
        };
        defer parsed.deinit();
        if (parsed.value != .object) return false;
        const kind = parsed.value.object.get("type") orelse return false;
        if (kind != .string) return false;
        return std.mem.eql(u8, kind.string, "run.completed") or
            std.mem.eql(u8, kind.string, "run.failed") or
            std.mem.eql(u8, kind.string, "run.cancelled");
    }

    fn remember(self: *Hub, entry: *Entry, event: contract.Event, settled: bool) !void {
        var fresh = false;
        const index = try self.cursorFor(entry, event.run_id, &fresh);
        if (!settled and
            !std.mem.eql(u8, entry.run_id, event.run_id) and
            ordinal(entry, event.run_id) > ordinal(entry, entry.run_id))
        {
            try self.noteRun(entry, event.run_id, true);
        }
        entry.cursors.items[index].latest = @max(entry.cursors.items[index].latest, event.sequence);
        if (settled) {
            entry.cursors.items[index].terminal = event.sequence;
            try self.recordOutcome(entry, event);
        }
        if (entry.journal_capacity == 0) return;
        const line = try self.allocator.dupe(u8, event.line);
        errdefer self.allocator.free(line);
        try entry.journal.ensureUnusedCapacity(self.allocator, 1);
        if (entry.journal.items.len == entry.journal_capacity) self.allocator.free(entry.journal.orderedRemove(0).line);
        entry.journal.appendAssumeCapacity(.{ .line = line, .run_id = entry.cursors.items[index].run_id, .sequence = event.sequence });
    }

    fn cursorFor(self: *Hub, entry: *Entry, run_id: []const u8, fresh: *bool) !usize {
        fresh.* = false;
        for (entry.cursors.items, 0..) |cursor, index| {
            if (std.mem.eql(u8, cursor.run_id, run_id)) return index;
        }
        const owned = try self.allocator.dupe(u8, run_id);
        errdefer self.allocator.free(owned);
        try entry.cursors.ensureUnusedCapacity(self.allocator, 1);
        entry.cursors.appendAssumeCapacity(.{ .run_id = owned });
        fresh.* = true;
        return entry.cursors.items.len - 1;
    }

    fn spentFor(self: *Hub, entry: *const Entry, run_id: []const u8) bool {
        if (run_id.len == 0) return false;
        if (std.mem.eql(u8, run_id, entry.run_id)) return false;
        return self.settledAt(entry, run_id) != 0;
    }

    fn lossRun(self: *Hub, entry: *const Entry, subscription: *const Subscription, dropped: []const u8) []const u8 {
        var newest = dropped;
        var newest_ordinal = ordinal(entry, dropped);
        var live = !self.spentFor(entry, dropped);
        var index: usize = 0;
        while (index < subscription.queue.items.len) : (index += 1) {
            self.considerLoss(entry, &newest, &newest_ordinal, &live, subscription.queue.items[index].run_id);
        }
        self.considerLoss(entry, &newest, &newest_ordinal, &live, subscription.run_id);
        self.considerLoss(entry, &newest, &newest_ordinal, &live, entry.run_id);
        return newest;
    }

    fn considerLoss(
        self: *Hub,
        entry: *const Entry,
        newest: *[]const u8,
        newest_ordinal: *i64,
        live: *bool,
        run_id: []const u8,
    ) void {
        if (run_id.len == 0) return;
        if (std.mem.eql(u8, run_id, newest.*)) return;
        const run_live = !self.spentFor(entry, run_id);
        if (live.* and !run_live) return;
        if (!live.* and run_live) {
            newest.* = run_id;
            newest_ordinal.* = ordinal(entry, run_id);
            live.* = true;
            return;
        }
        if (ordinal(entry, run_id) <= newest_ordinal.*) return;
        newest.* = run_id;
        newest_ordinal.* = ordinal(entry, run_id);
    }

    fn fanOut(self: *Hub, entry: *Entry, event: contract.Event, settled: bool) !void {
        var fresh = false;
        const cursor_index = try self.cursorFor(entry, event.run_id, &fresh);
        const owned_run = entry.cursors.items[cursor_index].run_id;
        var index: usize = 0;
        while (index < entry.subscribers.items.len) {
            const subscription = entry.subscribers.items[index];
            if (subscription.ending != .open) {
                _ = entry.subscribers.orderedRemove(index);
                continue;
            }
            if (cursor_index < subscription.first_run) {
                index += 1;
                continue;
            }
            if (subscription.queue.items.len >= self.stream_queue) {
                try self.markOverflow(entry, subscription, owned_run, subscription.highest);
                _ = entry.subscribers.orderedRemove(index);
                continue;
            }
            const copy = try self.allocator.dupe(u8, event.line);
            errdefer self.allocator.free(copy);
            const run_copy = try self.allocator.dupe(u8, owned_run);
            errdefer self.allocator.free(run_copy);
            try subscription.queue.ensureUnusedCapacity(self.allocator, 1);
            subscription.queue.appendAssumeCapacity(.{ .line = copy, .run_id = run_copy, .sequence = event.sequence, .terminal = settled });
            index += 1;
        }
    }

    fn seedOverflow(self: *Hub, subscription: *Subscription, run_id: []const u8, sequence: u64) !void {
        const owned = try self.allocator.dupe(u8, run_id);
        if (subscription.overflow_run.len > 0) self.allocator.free(subscription.overflow_run);
        subscription.overflow_run = owned;
        subscription.overflow_sequence = sequence;
        subscription.ending = .overflow;
    }

    fn markOverflow(
        self: *Hub,
        entry: *const Entry,
        subscription: *Subscription,
        dropped: []const u8,
        current_sequence: u64,
    ) !void {
        const lost = self.lossRun(entry, subscription, dropped);
        const sequence = if (std.mem.eql(u8, lost, subscription.run_id)) current_sequence else 0;
        return self.seedOverflow(subscription, lost, sequence);
    }

    fn findBound(self: *Hub, session_id: []const u8) ?*Bound {
        for (self.bound.items) |*record| {
            if (std.mem.eql(u8, record.session_id, session_id)) return record;
        }
        return null;
    }

    fn boundFor(self: *Hub, adapter_name: []const u8, directory: []const u8, session: contract.Session, version: []const u8, model: []const u8, reasoning_level: []const u8, compaction_policy: []const u8) !Bound {
        try self.bound.ensureUnusedCapacity(self.allocator, 1);
        const session_id = try self.allocator.dupe(u8, session.id());
        errdefer self.allocator.free(session_id);
        const owned_adapter = try self.allocator.dupe(u8, adapter_name);
        errdefer self.allocator.free(owned_adapter);
        const native_id = try self.allocator.dupe(u8, session.nativeId());
        errdefer self.allocator.free(native_id);
        const owned_version = try self.allocator.dupe(u8, version);
        errdefer self.allocator.free(owned_version);
        const owned_model = try self.allocator.dupe(u8, model);
        errdefer self.allocator.free(owned_model);
        const owned_directory = try self.allocator.dupe(u8, directory);
        errdefer self.allocator.free(owned_directory);
        const owned_level = try self.allocator.dupe(u8, reasoning_level);
        errdefer self.allocator.free(owned_level);
        const owned_policy = try self.allocator.dupe(u8, compaction_policy);
        return .{ .session_id = session_id, .adapter_name = owned_adapter, .native_id = native_id, .version = owned_version, .model = owned_model, .directory = owned_directory, .reasoning_level = owned_level, .compaction_policy = owned_policy };
    }

    fn recordRun(self: *Hub, entry: *const Entry, action: run_store.Action, run_id: []const u8, request: ?[]const u8) !void {
        const runs = self.runs orelse return;
        try runs.append(.{ .action = action, .time_ms = @intCast(self.clock() / std.time.ns_per_ms), .session_id = entry.session_id, .run_id = run_id, .request = request });
    }

    fn recordAdmitted(self: *Hub, entry: *const Entry, admission: oxap_types.MessageSubmitResponse, prompt: ?[]const u8, replaces: ?[]const u8) !void {
        const runs = self.runs orelse return;
        if (admission.admission == .steered) return;
        const run_id = admission.run_id orelse return;
        const kept = if (admission.admission == .queued or replaces != null) prompt else null;
        try runs.append(.{ .action = .admitted, .time_ms = @intCast(self.clock() / std.time.ns_per_ms), .session_id = entry.session_id, .run_id = run_id, .request = kept, .replaces = replaces });
    }

    fn isHeld(self: *const Hub, session_id: []const u8, run_id: []const u8) bool {
        for (self.held_runs.items) |held| {
            if (std.mem.eql(u8, held.session_id, session_id) and std.mem.eql(u8, held.run_id, run_id)) return true;
        }
        return false;
    }

    pub fn holdsQueued(self: *const Hub) bool {
        return self.runs != null;
    }

    pub fn holdQueued(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, run_id: []const u8) Failure!oxap_types.RunCancelResponse {
        const added = !self.isHeld(session_id, run_id);
        if (added) {
            const owned_session = try self.allocator.dupe(u8, session_id);
            errdefer self.allocator.free(owned_session);
            const owned_run = try self.allocator.dupe(u8, run_id);
            errdefer self.allocator.free(owned_run);
            try self.held_runs.append(self.allocator, .{ .session_id = owned_session, .run_id = owned_run });
        }
        return self.cancel(arena, session_id, run_id) catch |err| {
            if (added) {
                const dropped = self.held_runs.pop().?;
                self.allocator.free(dropped.session_id);
                self.allocator.free(dropped.run_id);
            }
            return err;
        };
    }

    fn heldBack(self: *Hub, entry: *const Entry, run_id: []const u8) bool {
        return self.shutting_down or self.isHeld(entry.session_id, run_id);
    }

    fn recordRunEvent(self: *Hub, entry: *const Entry, event: contract.Event, settled: bool) void {
        if (self.runs == null) return;
        if (settled) {
            if (self.heldBack(entry, event.run_id)) return;
            return self.recordRun(entry, .settled, event.run_id, null) catch {};
        }
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const head = std.json.parseFromSliceLeaky(struct { type: []const u8 = "" }, scratch.allocator(), event.line, .{ .ignore_unknown_fields = true }) catch return;
        if (std.mem.eql(u8, head.type, "run.started")) self.recordRun(entry, .started, event.run_id, null) catch {};
    }

    fn leftOpen(self: *Hub, arena: std.mem.Allocator, request: OpenRequest) Failure![]const run_store.Open {
        if (!request.reopen) return &.{};
        const runs = self.runs orelse return &.{};
        return runs.openRuns(arena, request.session_id) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            return error.RunStoreUnreadable;
        };
    }

    fn interruptedRuns(arena: std.mem.Allocator, left_open: []const run_store.Open) ![]const []const u8 {
        var interrupted: std.ArrayList([]const u8) = .empty;
        for (left_open) |run| {
            if (run.started) try interrupted.append(arena, run.run_id);
        }
        return interrupted.items;
    }

    fn withInterrupted(arena: std.mem.Allocator, opened: oxap_types.SessionState, interrupted: []const []const u8) !oxap_types.SessionState {
        if (interrupted.len == 0) return opened;
        var settled = opened;
        settled.recovered = true;
        settled.interrupted_run_ids = try std.mem.concat(arena, []const u8, &.{ opened.interrupted_run_ids, interrupted });
        return settled;
    }

    pub fn settleInterrupted(self: *Hub, session_id: []const u8, interrupted: []const []const u8) !void {
        if (interrupted.len == 0) return;
        const entry = self.findSession(session_id) orelse return error.UnknownSession;
        for (interrupted) |run_id| try self.recordRun(entry, .settled, run_id, null);
    }

    fn heldPrompt(run: run_store.Open) bool {
        return !run.started and run.request != null;
    }

    fn withdrawal(arena: std.mem.Allocator, refusal: *contract.Refusal, named: []const u8) Failure {
        refusal.* = .{ .message = try std.fmt.allocPrint(arena, "withdraw_held names \"{s}\", which carries no prompt this hub would re-deliver", .{named}) };
        return error.UnknownWithdrawal;
    }

    fn withdrawals(arena: std.mem.Allocator, left_open: []const run_store.Open, named: []const []const u8, refusal: *contract.Refusal) Failure![]const []const u8 {
        const withdraw = try arena.alloc([]const u8, named.len);
        for (named, withdraw) |id, *carrier| {
            const run = for (left_open) |run| {
                if (heldPrompt(run) and (std.mem.eql(u8, run.run_id, id) or std.mem.eql(u8, run.root, id))) break run;
            } else return withdrawal(arena, refusal, id);
            carrier.* = run.run_id;
        }
        return withdraw;
    }

    pub fn redeliver(self: *Hub, arena: std.mem.Allocator, session_id: []const u8, left_open: []const run_store.Open, withdraw: []const []const u8, reported: oxap_types.SessionState) Failure!oxap_types.SessionState {
        const entry = self.findSession(session_id) orelse return error.UnknownSession;
        var redelivered: std.ArrayList(oxap_types.RedeliveredRun) = .empty;
        var carriers: std.ArrayList(oxap_types.ActiveRun) = .empty;
        try carriers.appendSlice(arena, reported.active_runs);
        var queued: u64 = 0;
        for (left_open) |run| {
            if (!heldPrompt(run)) continue;
            const prompt = run.request.?;
            if (entry.session.ownsQueuedPrompts()) {
                self.recordRun(entry, .settled, run.run_id, null) catch {};
                continue;
            }
            const withdrawn = for (withdraw) |id| {
                if (std.mem.eql(u8, id, run.run_id)) break true;
            } else false;
            if (withdrawn) {
                self.recordRun(entry, .settled, run.run_id, null) catch continue;
                try redelivered.append(arena, .{ .previous_run_id = run.run_id, .root_run_id = run.root, .withdrawn = true });
                continue;
            }
            var request = readPrompt(arena, prompt) catch |err| {
                if (err == error.OutOfMemory) return error.OutOfMemory;
                continue;
            };
            request.session_id = session_id;
            var refusal = contract.Refusal{};
            const admission = self.submitReplacing(arena, session_id, &request, "", &refusal, run.run_id) catch |err| {
                if (err == error.OutOfMemory) return error.OutOfMemory;
                continue;
            };
            const run_id = admission.run_id orelse continue;
            queued += 1;
            try carriers.append(arena, .{ .run_id = run_id, .status = .queued, .relationship = "primary", .queue_position = queued });
            try redelivered.append(arena, .{ .previous_run_id = run.run_id, .run_id = run_id, .root_run_id = run.root });
        }
        if (redelivered.items.len == 0) return reported;
        var carried = reported;
        carried.recovered = true;
        carried.active_runs = carriers.items;
        carried.redelivered_runs = try std.mem.concat(arena, oxap_types.RedeliveredRun, &.{ reported.redelivered_runs, redelivered.items });
        if (queued > 0) carried.status = .queued;
        return carried;
    }

    fn readPrompt(arena: std.mem.Allocator, prompt: []const u8) !oxap_types.MessageSubmitRequest {
        const parsed = try std.json.parseFromSliceLeaky(std.json.Value, arena, prompt, .{});
        if (parsed != .object) return error.InvalidSubmission;
        return oxap_envelope.deserializeSubmitRequest(parsed.object, arena);
    }

    fn recordBinding(self: *Hub, action: binding.Action, session_id: []const u8, time_ms: i64) void {
        const bound = self.findBound(session_id) orelse return;
        self.appendBound(action, bound.*, time_ms) catch {};
    }

    fn appendBound(self: *Hub, action: binding.Action, bound: Bound, time_ms: i64) !void {
        const store = self.bindings orelse return;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const policy: ?binding.CompactionPolicy = if (bound.compaction_policy.len == 0) null else std.json.parseFromSliceLeaky(binding.CompactionPolicy, scratch.allocator(), bound.compaction_policy, .{ .ignore_unknown_fields = true }) catch null;
        return store.append(.{ .action = action, .time_ms = time_ms, .record = .{
            .session_id = bound.session_id,
            .adapter = bound.adapter_name,
            .harness_version = bound.version,
            .native_session_id = bound.native_id,
            .directory = bound.directory,
            .model = bound.model,
            .reasoning_level = bound.reasoning_level,
            .compaction_policy = policy,
            .tool_source_ids = bound.sources.ids,
            .credential_tool_source_ids = bound.sources.credential_ids,
            .adopted = bound.adopted,
        } });
    }

    fn keepBound(self: *Hub, record: Bound) void {
        if (self.findBound(record.session_id)) |existing| {
            existing.deinit(self.allocator);
            existing.* = record;
            return;
        }
        self.bound.appendAssumeCapacity(record);
    }

    fn adopt(self: *Hub, adapter_name: []const u8, session: contract.Session, created_at_ms: i64, journal_capacity: usize) !*Entry {
        const owned_name = try self.allocator.dupe(u8, adapter_name);
        errdefer self.allocator.free(owned_name);
        const owned_id = try self.allocator.dupe(u8, session.id());
        errdefer self.allocator.free(owned_id);
        const owned_run = try self.allocator.dupe(u8, "");
        errdefer self.allocator.free(owned_run);
        try self.entries.ensureUnusedCapacity(self.allocator, 1);
        self.entries.appendAssumeCapacity(.{
            .adapter_name = owned_name,
            .session_id = owned_id,
            .session = session,
            .created_at_ms = created_at_ms,
            .run_id = owned_run,
            .journal_capacity = journal_capacity,
            .active_ns = self.clock(),
        });
        errdefer _ = self.entries.pop();
        const entry = &self.entries.items[self.entries.items.len - 1];
        try self.watch(entry);
        return entry;
    }

    fn watch(self: *Hub, entry: *Entry) Failure!void {
        const index = for (self.entries.items, 0..) |*candidate, index| {
            if (candidate == entry) break index;
        } else unreachable;
        if (entry.session.vtable.set_ready == null) return self.refreshFallback(entry, index);
        const queue = try self.readyQueue();
        const token = try self.allocator.create(ready.Token);
        errdefer self.allocator.destroy(token);
        token.* = .{ .queue = queue, .index = index };
        entry.ready_token = token;
        errdefer entry.ready_token = null;
        try self.refreshFallback(entry, index);
        entry.observe(true);
    }

    fn readyQueue(self: *Hub) Failure!*ready.Queue {
        if (self.ready_queue == null) {
            const queue = try self.allocator.create(ready.Queue);
            errdefer self.allocator.destroy(queue);
            queue.* = ready.Queue.init(if (builtin.is_test) testing.io else std.Io.Threaded.global_single_threaded.io()) catch return error.BackendFailed;
            self.ready_queue = queue;
        }
        return self.ready_queue.?;
    }

    pub fn wakeSignal(self: *Hub) Failure!contract.Session.Ready {
        if (self.wake_token == null) {
            const queue = try self.readyQueue();
            const token = try self.allocator.create(ready.Token);
            token.* = .{ .queue = queue, .index = null };
            self.wake_token = token;
        }
        return .{ .ctx = self.wake_token.?, .notify = ready.Token.notify };
    }

    fn refreshFallback(self: *Hub, entry: *Entry, index: usize) std.mem.Allocator.Error!void {
        const needed = entry.ready_token == null or entry.session.vtable.readable != null or !entry.session.holdsNoLiveWork();
        if (!needed) return self.removeFallback(entry);
        if (entry.fallback_index != null) return;
        try self.fallbacks.append(self.allocator, index);
        entry.fallback_index = self.fallbacks.items.len - 1;
    }

    fn removeFallback(self: *Hub, entry: *Entry) void {
        const index = entry.fallback_index orelse return;
        _ = self.fallbacks.orderedRemove(index);
        for (self.fallbacks.items[index..], index..) |remaining, at| {
            self.entries.items[remaining].fallback_index = at;
        }
        entry.fallback_index = null;
        if (index < self.next_fallback) self.next_fallback -= 1;
        self.pass_remaining = @min(self.pass_remaining, self.fallbacks.items.len);
    }

    fn removeSession(self: *Hub, entry: *Entry) void {
        for (self.entries.items, 0..) |*candidate, index| {
            if (candidate.session_id.ptr != entry.session_id.ptr) continue;
            self.removeFallback(candidate);
            var removed = self.entries.orderedRemove(index);
            removed.deinit(self.allocator);
            for (self.fallbacks.items) |*at| {
                if (at.* > index) at.* -= 1;
            }
            for (self.entries.items[index..], index..) |*remaining, at| {
                if (remaining.ready_token) |token| token.index = at;
            }
            return;
        }
        entry.deinit(self.allocator);
    }

    fn failStream(self: *Hub, entry: *Entry, cause: ?contract.StreamFailure) void {
        const failed = cause orelse return self.endSubscriptions(entry, .stream_failed);
        if (!failed.overflow and std.mem.eql(u8, failed.run_id, entry.run_id)) return self.endSubscriptions(entry, .stream_failed);
        var index: usize = 0;
        while (index < entry.subscribers.items.len) {
            const subscription = entry.subscribers.items[index];
            if (!exposedTo(entry, subscription, failed.run_id)) {
                index += 1;
                continue;
            }
            _ = entry.subscribers.orderedRemove(index);
            if (!failed.overflow) {
                subscription.ending = .stream_failed;
                continue;
            }
            const reached = if (std.mem.eql(u8, subscription.run_id, failed.run_id)) subscription.highest else 0;
            self.seedOverflow(subscription, failed.run_id, reached) catch {
                subscription.ending = .stream_failed;
            };
        }
    }

    fn exposedTo(entry: *const Entry, subscription: *const Subscription, run_id: []const u8) bool {
        const serial = ordinal(entry, run_id);
        const pending = pendingFor(subscription, run_id);
        if (subscription.run_id.len == 0) {
            if (std.mem.eql(u8, subscription.attached_run, run_id)) return true;
            if (subscription.attached_run.len == 0) return pending;
            return pending and serial >= ordinal(entry, subscription.attached_run);
        }
        if (serial < 0) return false;
        const acknowledged = ordinal(entry, subscription.run_id);
        return serial == acknowledged or (serial > acknowledged and pending);
    }

    fn pendingFor(subscription: *const Subscription, run_id: []const u8) bool {
        for (subscription.replay.items[subscription.replay_at..]) |event| {
            if (std.mem.eql(u8, event.run_id, run_id)) return true;
        }
        for (subscription.queue.items[subscription.queue_at..]) |event| {
            if (std.mem.eql(u8, event.run_id, run_id)) return true;
        }
        return false;
    }

    fn endSubscriptions(self: *Hub, entry: *Entry, ending: Ending) void {
        _ = self;
        for (entry.subscribers.items) |subscription| subscription.ending = ending;
        entry.subscribers.clearRetainingCapacity();
    }

    fn releaseSession(self: *Hub, entry: *Entry) void {
        if (!self.shutting_down) self.recordBinding(.closed, entry.session_id, @intCast(self.clock() / std.time.ns_per_ms));
        self.endSubscriptions(entry, .session_closed);
        var index: usize = 0;
        while (index < self.holds.items.len) {
            const held = self.holds.items[index];
            if (!std.mem.eql(u8, held.subscription.session_id, entry.session_id)) {
                index += 1;
                continue;
            }
            _ = self.holds.popIndex(index);
            self.release(held.subscription, .session_closed);
            index = 0;
        }
        self.removeSession(entry);
    }

    pub fn leave(self: *Hub, subscription: *Subscription) void {
        self.detach(subscription);
    }

    fn detach(self: *Hub, subscription: *Subscription) void {
        const entry = self.findSession(subscription.session_id) orelse return;
        for (entry.subscribers.items, 0..) |existing, index| {
            if (existing == subscription) {
                _ = entry.subscribers.orderedRemove(index);
                return;
            }
        }
    }

    fn heldFor(self: *const Hub, entry: *const Entry) ?*Subscription {
        for (self.holds.items) |held| {
            if (std.mem.eql(u8, held.subscription.session_id, entry.session_id)) return held.subscription;
        }
        return null;
    }

    fn dropHold(self: *Hub, subscription: *Subscription) bool {
        for (self.holds.items, 0..) |held, index| {
            if (held.subscription == subscription) {
                _ = self.holds.popIndex(index);
                return true;
            }
        }
        return false;
    }

    fn replay(self: *Hub, entry: *Entry, subscription: *Subscription, after: u64, run_id: []const u8) Failure!void {
        const named = if (run_id.len > 0) run_id else entry.run_id;
        if (named.len == 0) return error.NoRunToResume;
        if (!self.knownRun(entry, named)) return error.RunNotFound;
        const latest = self.journaled(entry, named);
        if (after > latest) return error.ReplayCursorFuture;
        const oldest = oldestKept(entry, named);
        const before_park: usize = @intCast(ordinal(entry, named));
        if (before_park < entry.parked_runs or (after < latest and (oldest == 0 or after + 1 < oldest))) {
            subscription.gap = .{ .requested_after = after, .oldest_available = oldest, .latest_available = latest };
            subscription.ending = .expired;
            return;
        }
        const first_run: usize = @intCast(ordinal(entry, named));
        for (entry.cursors.items[first_run + 1 ..]) |cursor| {
            const kept = oldestKept(entry, cursor.run_id);
            if (cursor.latest == 0 or kept == 1) continue;
            subscription.gap = .{ .requested_after = 0, .oldest_available = kept, .latest_available = cursor.latest };
            subscription.ending = .expired;
            return;
        }
        const owned = try self.allocator.dupe(u8, named);
        if (subscription.run_id.len > 0) self.allocator.free(subscription.run_id);
        subscription.run_id = owned;
        subscription.highest = after;
        subscription.first_run = first_run;
        if (!try self.replayRun(entry, subscription, named, after)) return;
        var index = first_run + 1;
        while (index < entry.cursors.items.len) : (index += 1) {
            if (!try self.replayRun(entry, subscription, entry.cursors.items[index].run_id, 0)) return;
        }
    }

    fn oldestKept(entry: *const Entry, run_id: []const u8) u64 {
        for (entry.journal.items) |kept| {
            if (std.mem.eql(u8, kept.run_id, run_id)) return kept.sequence;
        }
        return 0;
    }

    fn replayRun(self: *Hub, entry: *const Entry, subscription: *Subscription, run_id: []const u8, after: u64) !bool {
        for (entry.journal.items) |kept| {
            if (!std.mem.eql(u8, kept.run_id, run_id)) continue;
            if (kept.sequence <= after) continue;
            if (subscription.replay.items.len >= self.stream_queue) {
                if (subscription.replay.getLastOrNull()) |reached| {
                    try self.seedOverflow(subscription, reached.run_id, reached.sequence);
                } else {
                    try self.seedOverflow(subscription, run_id, after);
                }
                return false;
            }
            const copy = try self.allocator.dupe(u8, kept.line);
            errdefer self.allocator.free(copy);
            const run_copy = try self.allocator.dupe(u8, kept.run_id);
            errdefer self.allocator.free(run_copy);
            try subscription.replay.append(self.allocator, .{
                .line = copy,
                .run_id = run_copy,
                .sequence = kept.sequence,
                .terminal = try terminal(self.allocator, kept.line),
            });
        }
        return true;
    }
};

const testing = std.testing;

const SignallingMemory = struct {
    inner: *memory.Adapter,
    sessions: std.ArrayList(*Session) = .empty,
    live_work: bool = false,

    const Session = struct {
        inner: contract.Session,
        name: []u8,
        observer: ?contract.Session.Ready = null,
        closed: bool = false,
        refuse_close: bool = false,
        live_work: bool = false,
        close_event: bool = false,
        event_ready: bool = false,
        fail_prepare: bool = false,
        refuse_graceful_prepare: bool = false,

        const vtable = contract.Session.VTable{
            .id = id,
            .native_id = id,
            .state = state,
            .submit = submit,
            .resolve = resolve,
            .cancel = cancel,
            .pump = pump,
            .drain = drain,
            .drain_mixed = drain,
            .activity = activity,
            .close = close,
            .prepare_close = prepareClose,
            .live_work = liveWork,
            .set_ready = setReady,
        };

        fn cast(ptr: *anyopaque) *Session {
            return @ptrCast(@alignCast(ptr));
        }

        fn id(ptr: *anyopaque) []const u8 {
            return cast(ptr).name;
        }

        fn state(ptr: *anyopaque, arena: std.mem.Allocator, refusal: *contract.Refusal) contract.Failure!oxap_types.SessionState {
            return cast(ptr).inner.state(arena, refusal);
        }

        fn submit(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
            const self = cast(ptr);
            const result = try self.inner.submit(arena, request, envelope_id, refusal);
            self.signal();
            return result;
        }

        fn resolve(ptr: *anyopaque, arena: std.mem.Allocator, resolution: contract.Resolution, refusal: *contract.Refusal) contract.Failure!void {
            const self = cast(ptr);
            try self.inner.resolve(arena, resolution, refusal);
            self.signal();
        }

        fn cancel(ptr: *anyopaque, arena: std.mem.Allocator, run_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.RunCancelResponse {
            const self = cast(ptr);
            const result = try self.inner.cancel(arena, run_id, refusal);
            self.signal();
            return result;
        }

        fn pump(ptr: *anyopaque, wait_ns: u64) contract.Failure!bool {
            const self = cast(ptr);
            const moved = try self.inner.pump(wait_ns);
            if (moved) self.signal();
            return moved;
        }

        fn drain(ptr: *anyopaque, allocator: std.mem.Allocator, out: *std.ArrayList(contract.Event)) contract.Failure!void {
            const self = cast(ptr);
            try self.inner.drain(allocator, out);
            if (!self.event_ready) return;
            const line = try std.fmt.allocPrint(allocator, "{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"type\":\"session.task.ended\",\"id\":\"close-event\",\"session_id\":\"{s}\",\"payload\":{{\"task_id\":\"job\",\"status\":\"cancelled\",\"cause\":\"session_closed\"}}}}", .{self.name});
            errdefer allocator.free(line);
            const run_id = try allocator.dupe(u8, "");
            errdefer allocator.free(run_id);
            try out.append(allocator, .{ .line = line, .run_id = run_id, .sequence = 0 });
            self.event_ready = false;
        }

        fn prepareClose(ptr: *anyopaque, force: bool) contract.Failure!void {
            const self = cast(ptr);
            if (self.fail_prepare) return error.BackendFailed;
            if (!force and self.refuse_graceful_prepare) return error.RunActive;
            self.event_ready = self.close_event;
            self.close_event = false;
        }

        fn activity(ptr: *anyopaque) contract.Activity {
            return cast(ptr).inner.activity();
        }

        fn close(ptr: *anyopaque, force: bool) contract.Failure!void {
            const self = cast(ptr);
            if (self.observer != null) return error.BackendFailed;
            if (self.closed) return;
            if (self.refuse_close) {
                self.refuse_close = false;
                return error.BackendFailed;
            }
            try self.inner.vtable.close(self.inner.ptr, force);
            self.closed = true;
        }

        fn liveWork(ptr: *anyopaque) bool {
            return cast(ptr).live_work;
        }

        fn setReady(ptr: *anyopaque, observer: ?contract.Session.Ready) void {
            const self = cast(ptr);
            self.observer = observer;
            self.signal();
        }

        fn signal(self: *Session) void {
            if (self.observer) |observer| observer.notify(observer.ctx);
        }

        fn repeatedlySignal(self: *Session) void {
            for (0..1000) |_| self.signal();
        }
    };

    fn deinit(self: *SignallingMemory) void {
        for (self.sessions.items) |session| {
            if (!session.closed) session.inner.teardown();
            testing.allocator.free(session.name);
            testing.allocator.destroy(session);
        }
        self.sessions.deinit(testing.allocator);
        self.* = undefined;
    }

    fn adapter(self: *SignallingMemory) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = open } };
    }

    fn probe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
        const self: *SignallingMemory = @ptrCast(@alignCast(ptr));
        var descriptor = try self.inner.adapter().probe(refusal);
        descriptor.features = &.{
            .{ .key = contract.feature_submit, .level = .native },
            .{ .key = contract.feature_open_reopen, .level = .native },
            .{ .key = "session.open.subscribe", .level = .native },
            .{ .key = "run.cancel", .level = .native },
        };
        return descriptor;
    }

    fn open(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
        const self: *SignallingMemory = @ptrCast(@alignCast(ptr));
        const inner = try self.inner.adapter().open(arena, request, refusal);
        errdefer inner.teardown();
        const session = try testing.allocator.create(Session);
        errdefer testing.allocator.destroy(session);
        const name = try testing.allocator.dupe(u8, inner.id());
        errdefer testing.allocator.free(name);
        try self.sessions.append(testing.allocator, session);
        session.* = .{ .inner = inner, .name = name, .live_work = self.live_work };
        return .{ .ptr = session, .vtable = &Session.vtable };
    }
};

test "notified sessions share one readable wake, coalesce, and survive a queued neighbor closing" {
    if (comptime !pollable) return error.SkipZigTest;
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const first = try hub.open(arena, "signalling", .{ .session_id = "ready-first", .subscribe = true });
    const middle = try hub.open(arena, "signalling", .{ .session_id = "ready-middle", .subscribe = true });
    const last = try hub.open(arena, "signalling", .{ .session_id = "ready-last", .subscribe = true });
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    const handles = try hub.readableHandles(arena);
    try testing.expectEqual(@as(usize, 1), handles.len);
    var watched = [_]std.posix.pollfd{.{ .fd = handles[0], .events = std.posix.POLL.IN, .revents = 0 }};
    try testing.expectEqual(@as(usize, 0), try std.posix.poll(&watched, 0));
    adapter.sessions.items[0].signal();
    adapter.sessions.items[1].signal();
    const worker = try std.Thread.spawn(.{}, SignallingMemory.Session.repeatedlySignal, .{adapter.sessions.items[2]});
    worker.join();
    try testing.expectEqual(@as(usize, 1), try std.posix.poll(&watched, 0));
    try hub.close(arena, middle.session_id);
    try hub.close(arena, first.session_id);
    const request = try submitFor(arena, last.session_id);
    const admitted = try hub.submit(arena, last.session_id, &request, "ready-submit");
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    const event = last.subscription.?.next().?;
    try testing.expectEqualStrings(admitted.run_id.?, event.run_id);
    try testing.expect(std.mem.indexOf(u8, event.line, "ready-last") != null);
    _ = try hub.cancel(arena, last.session_id, admitted.run_id.?);
    try hub.close(arena, last.session_id);
    for (adapter.sessions.items) |session| session.signal();
    try testing.expect(!hub.hasPendingPass());
    try testing.expectEqual(@as(usize, 0), try std.posix.poll(&watched, 0));
}

test "idle notifying sessions leave no unfinished fallback pass" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    for (0..150) |index| {
        const id = try std.fmt.allocPrint(arena, "idle-ready-{d}", .{index});
        _ = try hub.open(arena, "signalling", .{ .session_id = id });
    }
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(false, hub.hasPendingPass());
}

test "mixed fallback sessions survive removal and observed live work can become idle" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    try hub.register("memory", inner.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const first = try hub.open(arena, "memory", .{ .session_id = "fallback-first" });
    const observed = try hub.open(arena, "signalling", .{ .session_id = "live-ready", .subscribe = true });
    const middle = try hub.open(arena, "memory", .{ .session_id = "fallback-middle" });
    const last = try hub.open(arena, "memory", .{ .session_id = "fallback-last", .subscribe = true });
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    const session = adapter.sessions.items[0];
    session.live_work = true;
    session.signal();
    try hub.pump(testing.allocator, 0);
    try hub.close(arena, middle.session_id);
    try hub.close(arena, first.session_id);
    var refusal = contract.Refusal{};
    const observed_request = try submitFor(arena, observed.session_id);
    const observed_run = try session.inner.submit(arena, &observed_request, "unnotified-live-work", &refusal);
    const last_request = try submitFor(arena, last.session_id);
    const last_run = try hub.submit(arena, last.session_id, &last_request, "remaining-fallback");
    try hub.pump(testing.allocator, 0);
    try testing.expectEqualStrings(observed_run.run_id.?, observed.subscription.?.next().?.run_id);
    try testing.expectEqualStrings(last_run.run_id.?, last.subscription.?.next().?.run_id);
    _ = try hub.cancel(arena, last.session_id, last_run.run_id.?);
    try hub.close(arena, last.session_id);
    _ = try hub.cancel(arena, observed.session_id, observed_run.run_id.?);
    session.live_work = false;
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(false, hub.hasPendingPass());
    try testing.expect(try hub.park(arena, observed.session_id));
    const reopened = try hub.submit(arena, observed.session_id, &observed_request, "reopened-ready");
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    var found = false;
    while (observed.subscription.?.next()) |event| {
        found = found or std.mem.eql(u8, event.run_id, reopened.run_id.?);
    }
    try testing.expectEqual(true, found);
    _ = try hub.cancel(arena, observed.session_id, reopened.run_id.?);
    try hub.close(arena, observed.session_id);
}

test "an owner wake survives the last observed session closing and drains without entries" {
    if (comptime !pollable) return error.SkipZigTest;
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    const wake = try hub.wakeSignal();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const opened = try hub.open(scratch.allocator(), "signalling", .{ .session_id = "last-ready" });
    const handles = try hub.readableHandles(scratch.allocator());
    wake.notify(wake.ctx);
    try hub.close(scratch.allocator(), opened.session_id);
    var watched = [_]std.posix.pollfd{.{ .fd = handles[0], .events = std.posix.POLL.IN, .revents = 0 }};
    try testing.expectEqual(@as(usize, 1), try std.posix.poll(&watched, 0));
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(false, hub.hasPendingPass());
    try testing.expectEqual(@as(usize, 0), try std.posix.poll(&watched, 0));
}

test "automatic parking retries a refused close at the next idle deadline" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    const interval = std.time.ns_per_s;
    var hub = Hub.init(testing.allocator, testClock, .{ .park_after_ns = interval });
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const opened = try hub.open(scratch.allocator(), "signalling", .{ .session_id = "retry-park" });
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(u64, interval), hub.waitBudget(std.math.maxInt(u64)));
    adapter.sessions.items[0].refuse_close = true;
    tick(interval);
    try hub.pump(testing.allocator, 0);
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(u64, interval), hub.waitBudget(std.math.maxInt(u64)));
    tick(interval);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(std.math.maxInt(u64), hub.waitBudget(std.math.maxInt(u64)));
    const request = try submitFor(scratch.allocator(), opened.session_id);
    const admitted = try hub.submit(scratch.allocator(), opened.session_id, &request, "after-timer-park");
    _ = try hub.cancel(scratch.allocator(), opened.session_id, admitted.run_id.?);
    try hub.close(scratch.allocator(), opened.session_id);
}

fn failedOpenLeavesNoSession(allocator: std.mem.Allocator) !void {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner, .live_work = true };
    defer adapter.deinit();
    var hub = Hub.init(allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    _ = hub.open(scratch.allocator(), "signalling", .{ .session_id = "failed-open" }) catch |err| {
        try testing.expectEqual(false, hub.knows("failed-open"));
        for (adapter.sessions.items) |session| session.signal();
        try testing.expectEqual(false, hub.hasPendingPass());
        return err;
    };
}

test "a failed observed open leaves no visible session or callback behind" {
    try testing.checkAllAllocationFailures(testing.allocator, failedOpenLeavesNoSession, .{});
}

test "observed sessions resume after a refused park and keep a pending terminal through parking" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "signalling", .{ .session_id = "park-ready", .subscribe = true });
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    adapter.sessions.items[0].refuse_close = true;
    try testing.expect(!try hub.park(arena, opened.session_id));
    try testing.expect(hub.hasPendingPass());
    const request = try submitFor(arena, opened.session_id);
    const first = try hub.submit(arena, opened.session_id, &request, "before-park");
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, opened.session_id, first.run_id.?);
    try testing.expect(try hub.park(arena, opened.session_id));
    var cancelled = false;
    while (opened.subscription.?.next()) |event| {
        cancelled = cancelled or std.mem.indexOf(u8, event.line, "run.cancelled") != null;
    }
    try testing.expectEqual(true, cancelled);
    const next = try hub.submit(arena, opened.session_id, &request, "after-park");
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    try testing.expectEqualStrings(next.run_id.?, opened.subscription.?.next().?.run_id);
    _ = try hub.cancel(arena, opened.session_id, next.run_id.?);
    while (hub.hasPendingPass()) try hub.pump(testing.allocator, 0);
    try hub.close(arena, opened.session_id);
    for (adapter.sessions.items) |session| session.signal();
    try testing.expect(!hub.hasPendingPass());
}

var now_ns: u64 = 1_000_000_000;

fn testClock() u64 {
    return now_ns;
}

fn tick(by: u64) void {
    now_ns += by;
}

fn submitFor(arena: std.mem.Allocator, session_id: []const u8) !oxap_types.MessageSubmitRequest {
    const messages = try arena.dupe(oxap_types.Message, &.{.{ .role = .user, .content = .{ .text = "run" } }});
    return .{ .session_id = session_id, .messages = messages, .delivery = .auto };
}

test "a hub registers an adapter, names it, and refuses an unknown one" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try testing.expectError(error.UnknownAdapter, hub.probe("nobody"));
    try testing.expectError(error.UnknownAdapter, hub.revision("nobody"));
    try hub.register("memory", adapter.adapter());
    try testing.expectError(error.AdapterExists, hub.register("memory", adapter.adapter()));
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const named = try hub.names(scratch.allocator());
    try testing.expectEqual(@as(usize, 1), named.len);
    try testing.expectEqualStrings("memory", named[0]);
    try testing.expectEqualStrings(memory.capability_revision, try hub.revision("memory"));
}

test "a hub opens many sessions, each with its own journal" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const alpha = try hub.open(arena, "memory", .{ .session_id = "alpha" });
    try testing.expectEqualStrings("alpha", alpha.session_id);
    try testing.expectEqualStrings(memory.capability_revision, alpha.revision);
    const beta = try hub.open(arena, "memory", .{ .session_id = "beta" });
    try testing.expectEqualStrings("beta", beta.session_id);
    try testing.expectEqual(@as(usize, 2), hub.sessionCount());
    try testing.expectError(error.SessionExists, hub.open(arena, "memory", .{ .session_id = "alpha" }));
    try testing.expectError(error.UnknownAdapter, hub.open(arena, "absent", .{}));

    const listed = try hub.sessions(arena);
    try testing.expectEqual(@as(usize, 2), listed.len);
    try testing.expectEqual(oxap_types.SessionStatus.idle, listed[0].status);
    try testing.expectEqualStrings("alpha", listed[0].session_id);
    try testing.expectEqualStrings("beta", listed[1].session_id);
    try testing.expectEqualStrings("memory", listed[0].adapter);

    const request = try submitFor(arena, "alpha");
    _ = try hub.submit(arena, "alpha", &request, "");
    try hub.pump(testing.allocator, 0);
    const replayed = try hub.subscribe(arena, "alpha", .{ .run_id = "run-1", .after = 1 });
    var drained: usize = 0;
    while (replayed.next()) |_| drained += 1;
    try testing.expect(drained > 0);

    const beta_state = try hub.state(arena, "beta");
    try testing.expectEqualStrings("beta", beta_state.session_id);
}

test "an open electing what the adapter does not advertise is refused for that, ahead of a taken name" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    _ = try hub.open(arena, "memory", .{ .session_id = "alpha" });
    var refusal: OpenRefusal = .{};
    try testing.expectError(error.UnsupportedFeature, hub.openReporting(arena, "memory", .{ .session_id = "alpha", .reasoning_level = "high" }, &refusal));
    try testing.expectEqualStrings(contract.feature_session_reasoning, refusal.reason.feature);
    try testing.expectError(error.SessionExists, hub.open(arena, "memory", .{ .session_id = "alpha" }));
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());
    refusal = .{};
    try testing.expectError(error.UnsupportedFeature, hub.openReporting(arena, "memory", .{ .session_id = "alpha", .compaction_policy_json = "{\"kind\":\"sometimes\"}" }, &refusal));
    try testing.expectEqualStrings(contract.feature_compaction_policy, refusal.reason.feature);
}

const Admitting = struct {
    inner: contract.Adapter,
    refusing: bool = false,
    private_tool_sources: bool = false,
    admitted: usize = 0,
    opened: usize = 0,

    fn adapter(self: *Admitting) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = admittingProbe, .open = admittingOpen, .admit = admittingAdmit } };
    }
};

fn admittingProbe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
    const self: *Admitting = @ptrCast(@alignCast(ptr));
    var descriptor = try self.inner.probe(refusal);
    descriptor.private_tool_sources = self.private_tool_sources;
    return descriptor;
}

fn admittingOpen(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
    const self: *Admitting = @ptrCast(@alignCast(ptr));
    self.opened += 1;
    return self.inner.open(arena, request, refusal);
}

fn admittingAdmit(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!void {
    _ = arena;
    _ = request;
    const self: *Admitting = @ptrCast(@alignCast(ptr));
    self.admitted += 1;
    if (self.refusing) return refusal.unsupported(contract.feature_compaction_policy, contract.reason_unsatisfiable);
}

test "an adapter's admission refusal outranks a taken name, and nothing it refuses is opened" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var admitting = Admitting{ .inner = inner.adapter() };
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("admitting", admitting.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    _ = try hub.open(arena, "admitting", .{ .session_id = "alpha" });
    try testing.expectEqual(@as(usize, 2), admitting.admitted);
    try testing.expectEqual(@as(usize, 1), admitting.opened);

    admitting.refusing = true;
    var refusal: OpenRefusal = .{};
    try testing.expectError(error.UnsupportedFeature, hub.openReporting(arena, "admitting", .{ .session_id = "alpha" }, &refusal));
    try testing.expectEqualStrings(contract.feature_compaction_policy, refusal.reason.feature);
    try testing.expectError(error.UnsupportedFeature, hub.open(arena, "admitting", .{ .session_id = "beta" }));
    try testing.expectEqual(@as(usize, 4), admitting.admitted);
    try testing.expectEqual(@as(usize, 1), admitting.opened);

    admitting.refusing = false;
    try testing.expectError(error.SessionExists, hub.open(arena, "admitting", .{ .session_id = "alpha" }));
    try testing.expectEqual(@as(usize, 1), admitting.opened);
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());
}

test "an adapter that accepts private sources can refuse admission ahead of a taken name" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var admitting = Admitting{ .inner = inner.adapter(), .private_tool_sources = true };
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("admitting", admitting.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    _ = try hub.open(arena, "admitting", .{ .session_id = "alpha" });
    admitting.refusing = true;
    var refusal: OpenRefusal = .{};
    try testing.expectError(error.UnsupportedFeature, hub.openReporting(arena, "admitting", .{ .session_id = "alpha" }, &refusal));
    try testing.expectEqualStrings(contract.feature_compaction_policy, refusal.reason.feature);
    try testing.expectEqual(@as(usize, 1), admitting.opened);
}

test "an adapter-assigned session id that is already taken is refused, not adopted twice" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const minted = try hub.open(arena, "memory", .{});
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());
    try testing.expectError(error.SessionExists, hub.open(arena, "memory", .{ .session_id = minted.session_id }));
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());

    const listed = try hub.sessions(arena);
    try testing.expectEqual(@as(usize, 1), listed.len);
    try testing.expectEqualStrings(minted.session_id, listed[0].session_id);
    try testing.expectEqualStrings(minted.session_id, (try hub.state(arena, minted.session_id)).session_id);
}

test "a cursor may name an admitted run whose events have not arrived yet" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 64, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "undrained" });
    const request = try submitFor(arena, "undrained");
    const admitted = try hub.submit(arena, "undrained", &request, "");
    try testing.expectEqual(oxap_types.Admission.started, admitted.admission);

    const joined = try hub.subscribe(arena, opened.session_id, .{ .run_id = admitted.run_id.?, .after = 0 });
    try testing.expectEqualStrings(admitted.run_id.?, joined.run_id);
    try testing.expectEqual(Ending.open, joined.ending);
    try testing.expect(joined.next() == null);
    try hub.pump(testing.allocator, 0);
    try testing.expect(joined.next() != null);
}

fn twoRunFixture(flaky: *Flaky, hub: *Hub, arena: std.mem.Allocator) !struct { reading_newer: *Subscription, behind: *Subscription } {
    const opened = try hub.open(arena, "flaky", .{ .session_id = "scoped" });
    const reading_newer = try hub.subscribe(arena, opened.session_id, .{});
    const behind = try hub.subscribe(arena, opened.session_id, .{});
    flaky.script[0] = .{ .run = "run-a", .sequence = 1, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"content.delta\",\"id\":\"a1\"}" };
    flaky.script[1] = .{ .run = "run-b", .sequence = 1, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"content.delta\",\"id\":\"b1\"}" };
    flaky.script_len = 2;
    try hub.pump(testing.allocator, 0);
    _ = reading_newer.next().?;
    _ = reading_newer.next().?;
    try testing.expectEqualStrings("run-b", reading_newer.run_id);
    flaky.fail_drain = true;
    return .{ .reading_newer = reading_newer, .behind = behind };
}

test "session events follow a subscription without changing or replaying its run cursor" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "flaky", .{ .session_id = "s" });
    const subscription = try hub.subscribe(arena, "s", .{});
    flaky.script[0] = .{ .run = "r", .sequence = 1, .line = "{\"type\":\"run.started\",\"run_id\":\"r\"}" };
    flaky.script[1] = .{ .run = "", .sequence = 0, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"id\":\"e\",\"type\":\"session.task.started\",\"session_id\":\"s\",\"payload\":{}}" };
    flaky.script[2] = .{ .run = "r", .sequence = 2, .line = "{\"type\":\"content.delta\",\"run_id\":\"r\"}" };
    flaky.script_len = 3;
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(u64, 1), subscription.next().?.sequence);
    const session_event = subscription.next().?;
    try testing.expectEqual(@as(u64, 0), session_event.sequence);
    try testing.expect(std.mem.indexOf(u8, session_event.line, "\"sequence\":1") != null);
    try testing.expectEqualStrings("r", subscription.run_id);
    try testing.expectEqual(@as(u64, 1), subscription.highest);
    try testing.expectEqual(@as(u64, 2), subscription.next().?.sequence);
    const replay = try hub.subscribe(arena, "s", .{ .run_id = "r", .after = 0 });
    try testing.expectEqual(@as(u64, 1), replay.next().?.sequence);
    try testing.expectEqual(@as(u64, 2), replay.next().?.sequence);
    try testing.expect(replay.next() == null);
}

test "an adapter's stream overflow on one run ends only the subscriptions exposed to that run" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();

    const fixture = try twoRunFixture(&flaky, &hub, scratch.allocator());
    flaky.failed_run = "run-a";
    flaky.failed_overflow = true;
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.open, fixture.reading_newer.ending);
    try testing.expectEqual(Ending.overflow, fixture.behind.ending);
    try testing.expectEqualStrings("run-a", fixture.behind.overflow_run);
    try testing.expectEqual(@as(u64, 0), fixture.behind.overflow_sequence);
    try testing.expect(fixture.behind.next() != null);
    try testing.expect(fixture.behind.next() != null);
    try testing.expect(fixture.behind.next() == null);
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());
}

test "a stream failure on an older run spares a subscription reading a newer one, and one on the current run ends them all" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();

    const fixture = try twoRunFixture(&flaky, &hub, scratch.allocator());
    flaky.failed_run = "run-a";
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.open, fixture.reading_newer.ending);
    try testing.expectEqual(Ending.stream_failed, fixture.behind.ending);

    flaky.failed_run = "run-b";
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.stream_failed, fixture.reading_newer.ending);
}

test "a backend that cannot make progress ends its stream, and the session stays open" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_pump = true };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "flaky", .{ .session_id = "deadchild" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.stream_failed, subscription.ending);
    try testing.expectEqual(@as(usize, 0), flaky.closes);
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());
    const still = try hub.state(arena, "deadchild");
    try testing.expectEqualStrings("deadchild", still.session_id);

    try hub.close(arena, "deadchild");
    try testing.expectEqual(@as(usize, 1), flaky.closes);
    try testing.expectError(error.UnknownSession, hub.state(arena, "deadchild"));
}

test "the current run follows the events, so an unqualified cursor reaches a promoted run" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "promoted" });
    const first = try submitFor(arena, "promoted");
    const started = try hub.submit(arena, "promoted", &first, "");
    try hub.pump(testing.allocator, 0);

    var queued = first;
    queued.delivery = .queue;
    const waiting = try hub.submit(arena, "promoted", &queued, "");
    try testing.expectEqual(oxap_types.Admission.queued, waiting.admission);
    try hub.pump(testing.allocator, 0);

    _ = try hub.cancel(arena, "promoted", started.run_id.?);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqualStrings(waiting.run_id.?, hub.entries.items[0].run_id);

    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = "", .after = 0 });
    try testing.expectEqualStrings(waiting.run_id.?, resumed.run_id);
    const first_event = resumed.next().?;
    try testing.expectEqualStrings(waiting.run_id.?, first_event.run_id);
    try testing.expectEqual(@as(u64, 1), first_event.sequence);
}

test "a subscriber that falls behind is ended with a cursor on the run that overflowed" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 4, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "slow" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    const first = try submitFor(arena, "slow");
    _ = try hub.submit(arena, "slow", &first, "");
    try hub.pump(testing.allocator, 0);
    const read = subscription.next().?;
    const last_read = read.sequence;
    try testing.expectEqualStrings("run-1", subscription.run_id);

    _ = try hub.cancel(arena, "slow", "run-1");
    const second = try submitFor(arena, "slow");
    const admitted = try hub.submit(arena, "slow", &second, "");
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.overflow, subscription.ending);
    try testing.expectEqualStrings(admitted.run_id.?, subscription.overflow_run);
    try testing.expectEqual(@as(u64, 0), subscription.overflow_sequence);
    try testing.expect(last_read > 0);
    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = subscription.overflow_run, .after = subscription.overflow_sequence });
    try testing.expect(resumed.next() != null);
}

test "a replay that outgrows the mailbox names the replayed run, not the session's current one" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 2, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "replayed" });
    const first = try submitFor(arena, "replayed");
    const settled = try hub.submit(arena, "replayed", &first, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "replayed", settled.run_id.?);
    try hub.pump(testing.allocator, 0);

    const second = try submitFor(arena, "replayed");
    const current = try hub.submit(arena, "replayed", &second, "");
    try hub.pump(testing.allocator, 0);
    try testing.expectEqualStrings(current.run_id.?, hub.entries.items[0].run_id);

    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = settled.run_id.?, .after = 0 });
    try testing.expectEqual(Ending.overflow, resumed.ending);
    try testing.expectEqualStrings(settled.run_id.?, resumed.overflow_run);
    try testing.expectEqual(@as(u64, 2), resumed.overflow_sequence);

    const again = try hub.subscribe(arena, opened.session_id, .{ .run_id = resumed.overflow_run, .after = resumed.overflow_sequence });
    try testing.expectEqualStrings(settled.run_id.?, again.overflow_run);
    const first_again = again.next().?;
    try testing.expectEqualStrings(settled.run_id.?, first_again.run_id);
    try testing.expectEqual(@as(u64, 3), first_again.sequence);
}

test "the overflow cursor is where the client stopped after draining, not where the queue filled" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 4, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "tail" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    const first = try submitFor(arena, "tail");
    const admitted = try hub.submit(arena, "tail", &first, "");
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.open, subscription.ending);

    var delivered: u64 = 0;
    var seen: usize = 0;
    while (subscription.next()) |event| {
        delivered = event.sequence;
        seen += 1;
        if (seen == 2) {
            _ = try hub.cancel(arena, "tail", admitted.run_id.?);
            try hub.pump(testing.allocator, 0);
        }
    }
    try testing.expectEqual(Ending.overflow, subscription.ending);
    try testing.expectEqualStrings(admitted.run_id.?, subscription.overflow_run);
    try testing.expectEqual(delivered, subscription.overflow_sequence);
    try testing.expect(subscription.overflow_sequence > 2);

    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = subscription.overflow_run, .after = subscription.overflow_sequence });
    try testing.expectEqual(Ending.open, resumed.ending);
    const tail = resumed.next().?;
    try testing.expectEqual(subscription.overflow_sequence + 1, tail.sequence);
}

test "a loss on a settled run names the live current run, which is what Go's candidate set reaches" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 4, .journal_capacity = 64 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "flaky", .{ .session_id = "current" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    try testing.expectEqual(Ending.open, subscription.ending);

    flaky.script[0] = .{ .run = "run-a", .sequence = 1, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"content.delta\",\"id\":\"a1\"}" };
    flaky.script[1] = .{ .run = "run-a", .sequence = 2, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"run.completed\",\"id\":\"a2\"}" };
    flaky.script_len = 2;
    try hub.pump(testing.allocator, 0);
    try testing.expectEqualStrings("run-a", hub.entries.items[0].run_id);
    try testing.expectEqual(Ending.open, subscription.ending);

    flaky.script[0] = .{ .run = "run-b", .sequence = 1, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"content.delta\",\"id\":\"b1\"}" };
    flaky.script[1] = .{ .run = "run-b", .sequence = 2, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"content.delta\",\"id\":\"b2\"}" };
    flaky.script[2] = .{ .run = "run-a", .sequence = 3, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"content.delta\",\"id\":\"a3\"}" };
    flaky.script_len = 3;
    try hub.pump(testing.allocator, 0);

    try testing.expectEqual(Ending.overflow, subscription.ending);
    try testing.expectEqualStrings("run-b", hub.entries.items[0].run_id);
    try testing.expectEqualStrings("run-b", subscription.overflow_run);
}

test "a loss on a newer run names the newer run rather than the one being read" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "newer" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    const first = try submitFor(arena, "newer");
    const first_run = (try hub.submit(arena, "newer", &first, "")).run_id.?;
    try hub.pump(testing.allocator, 0);
    const read = subscription.next().?;
    try testing.expect(read.sequence > 0);
    try testing.expectEqualStrings(first_run, subscription.run_id);

    _ = try hub.cancel(arena, "newer", first_run);
    const second = try submitFor(arena, "newer");
    const second_run = (try hub.submit(arena, "newer", &second, "")).run_id.?;
    try hub.pump(testing.allocator, 0);
    try testing.expect(runNumber(first_run) < runNumber(second_run));
    try testing.expectEqual(Ending.overflow, subscription.ending);
    try testing.expectEqualStrings(second_run, subscription.overflow_run);
    try testing.expectEqual(@as(u64, 0), subscription.overflow_sequence);
    try testing.expectEqualStrings(first_run, subscription.run_id);
}

fn runNumber(run_id: []const u8) usize {
    if (!std.mem.startsWith(u8, run_id, "run-")) return 0;
    return std.fmt.parseInt(usize, run_id["run-".len..], 10) catch 0;
}

test "an overflowed hold is adopted so the adopter learns the cursor it lost" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 2, .journal_capacity = 256, .hold_ns = 50 * std.time.ns_per_ms });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "starved" });
    const held = try hub.hold(arena, opened.session_id);
    try testing.expect(!held.expired(testClock()));
    const request = try submitFor(arena, "starved");
    _ = try hub.submit(arena, "starved", &request, "");
    try hub.pump(testing.allocator, 0);

    const adopted = try hub.subscribe(arena, opened.session_id, .{});
    try testing.expectEqual(Ending.overflow, adopted.ending);
    try testing.expectEqual(@as(usize, 1), hub.subscriptions.items.len);
}

test "a finished subscription is reclaimed, so a long-lived hub's memory is bounded" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 4, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "memory", .{ .session_id = "churn" });

    const kept = try hub.subscribe(arena, opened.session_id, .{});
    const read = try hub.subscribe(arena, opened.session_id, .{});
    try testing.expectEqual(@as(usize, 2), hub.subscriptions.items.len);

    kept.close();
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 1), hub.subscriptions.items.len);
    try testing.expectEqual(read, hub.subscriptions.items[0]);
}

test "a subscription that closes with events queued leaves the hub with nothing outstanding" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "gone" });
    const leaving = try hub.subscribe(arena, opened.session_id, .{});
    const staying = try hub.subscribe(arena, opened.session_id, .{});
    const request = try submitFor(arena, "gone");
    _ = try hub.submit(arena, "gone", &request, "");
    try hub.pump(testing.allocator, 0);
    try testing.expect(leaving.queue.items.len > 0);

    leaving.close();
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 1), hub.subscriptions.items.len);
    try testing.expectEqual(staying, hub.subscriptions.items[0]);
}

test "a resumed subscription stays open past the terminal it replays" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "replayed-terminal" });
    const request = try submitFor(arena, "replayed-terminal");
    _ = try hub.submit(arena, "replayed-terminal", &request, "");
    var queued = request;
    queued.delivery = .queue;
    const waiting = try hub.submit(arena, "replayed-terminal", &queued, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "replayed-terminal", waiting.run_id.?);
    try hub.pump(testing.allocator, 0);

    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = waiting.run_id.?, .after = 0 });
    try testing.expectEqual(Ending.open, resumed.ending);
    var delivered: usize = 0;
    while (resumed.next()) |_| delivered += 1;
    try testing.expectEqual(@as(usize, 1), delivered);
    try testing.expectEqual(Ending.open, resumed.ending);
}

test "a nested type member in a tool result is not mistaken for an envelope type" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 64 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "flaky", .{ .session_id = "nested" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    flaky.emit_line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"action.call.completed\",\"id\":\"e1\",\"payload\":{\"result\":{\"type\":\"run.cancelled\"}}}";
    try hub.pump(testing.allocator, 0);
    const nested = subscription.next().?;
    try testing.expect(std.mem.indexOf(u8, nested.line, "action.call.completed") != null);
    try testing.expectEqual(Ending.open, subscription.ending);
    try testing.expect(subscription.next() == null);

    flaky.emit_line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"run.completed\",\"id\":\"e2\"}";
    try hub.pump(testing.allocator, 0);
    _ = subscription.next().?;
    try testing.expectEqual(Ending.open, subscription.ending);
}

test "a stream carries on past a run's terminal into a later run" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 32, .journal_capacity = 32 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "flaky", .{ .session_id = "spanning-runs" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    flaky.script[0] = .{ .run = "run-a", .sequence = 2, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"run.completed\",\"id\":\"a2\"}" };
    flaky.script[1] = .{ .run = "run-b", .sequence = 9, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"run.cancelled\",\"id\":\"b9\"}" };
    flaky.script_len = 2;
    try hub.pump(testing.allocator, 0);

    const first = subscription.next().?;
    try testing.expectEqualStrings("run-a", first.run_id);
    try testing.expectEqual(Ending.open, subscription.ending);
    const second = subscription.next().?;
    try testing.expectEqualStrings("run-b", second.run_id);
    try testing.expectEqual(@as(u64, 9), second.sequence);
    try testing.expectEqualStrings("run-b", subscription.run_id);
}

test "a run's terminal envelope never becomes the session's current run" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 64, .journal_capacity = 64 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    _ = try hub.open(arena, "memory", .{ .session_id = "terminal-run" });
    const first = try submitFor(arena, "terminal-run");
    const started = try hub.submit(arena, "terminal-run", &first, "");
    var queued = first;
    queued.delivery = .queue;
    const waiting = try hub.submit(arena, "terminal-run", &queued, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "terminal-run", waiting.run_id.?);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqualStrings(started.run_id.?, hub.entries.items[0].run_id);
}

test "the registry lists and names its adapters in sorted order" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("zulu", adapter.adapter());
    try hub.register("alpha", adapter.adapter());
    try hub.register("mike", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const named = try hub.names(arena);
    try testing.expectEqual(@as(usize, 3), named.len);
    try testing.expectEqualStrings("alpha", named[0]);
    try testing.expectEqualStrings("mike", named[1]);
    try testing.expectEqualStrings("zulu", named[2]);

    const listed = try hub.listing(arena);
    try testing.expectEqual(@as(usize, 3), listed.len);
    try testing.expectEqualStrings("alpha", listed[0].name);
    try testing.expectEqualStrings("mike", listed[1].name);
    try testing.expectEqualStrings("zulu", listed[2].name);
}

test "a replay larger than the mailbox seeds a cursor instead of growing without bound" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 3, .journal_capacity = 64 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "wide-replay" });
    const request = try submitFor(arena, "wide-replay");
    _ = try hub.submit(arena, "wide-replay", &request, "");
    try hub.pump(testing.allocator, 0);

    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = "run-1", .after = 0 });
    try testing.expectEqual(Ending.overflow, resumed.ending);
    try testing.expectEqualStrings("run-1", resumed.overflow_run);
    try testing.expectEqual(@as(usize, 3), resumed.replay.items.len);
    try testing.expectEqual(@as(u64, 3), resumed.overflow_sequence);
    var seen: usize = 0;
    while (resumed.next()) |_| seen += 1;
    try testing.expectEqual(@as(usize, 3), seen);

    const again = try hub.subscribe(arena, opened.session_id, .{ .run_id = "run-1", .after = resumed.overflow_sequence });
    try testing.expect(again.next() != null);
    try testing.expectEqual(Ending.open, again.ending);
}

test "a registry document's journal capacity is read per adapter, and its zero keeps the default" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    var diagnostic = config.Diagnostic{};
    try hub.load(arena, config.File{ .adapters = &.{
        .{ .name = "big", .kind = "memory", .journal_capacity = 12 },
        .{ .name = "small", .kind = "memory", .journal_capacity = 2 },
        .{ .name = "unset", .kind = "memory" },
        .{ .name = "zeroed", .kind = "memory", .journal_capacity = 0 },
    } }, .{ .context = &adapter, .make = scripted }, &diagnostic);
    try testing.expectEqual(@as(?usize, 12), hub.find("big").?.journal_capacity);
    try testing.expectEqual(@as(?usize, 2), hub.find("small").?.journal_capacity);
    try testing.expectEqual(@as(?usize, null), hub.find("unset").?.journal_capacity);
    try testing.expectEqual(@as(?usize, null), hub.find("zeroed").?.journal_capacity);
    try testing.expectEqual(@as(usize, default_journal_capacity), hub.journal_capacity);

    var refused = Hub.init(testing.allocator, testClock, .{});
    defer refused.deinit();
    try testing.expectError(error.ConfigRefused, refused.load(arena, config.File{ .adapters = &.{.{ .name = "memory", .kind = "memory", .journal_capacity = -1 }} }, .{ .context = &adapter, .make = scripted }, &diagnostic));
    try testing.expectEqualStrings("config: adapter \"memory\": \"journal_capacity\" must not be negative", diagnostic.message);
    try testing.expectEqual(@as(usize, 0), refused.sessionCount());
}

test "each session's journal is bounded by its own adapter's capacity, and one that names none takes the hub's" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .journal_capacity = 3 });
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    var diagnostic = config.Diagnostic{};
    try hub.load(arena, config.File{ .adapters = &.{
        .{ .name = "big", .kind = "memory", .journal_capacity = 64 },
        .{ .name = "small", .kind = "memory", .journal_capacity = 2 },
        .{ .name = "unset", .kind = "memory" },
    } }, .{ .context = &adapter, .make = scripted }, &diagnostic);
    for ([_][]const u8{ "big", "small", "unset" }) |name| {
        _ = try hub.open(arena, name, .{ .session_id = name });
        const request = try submitFor(arena, name);
        _ = try hub.submit(arena, name, &request, "");
    }
    for (0..8) |_| try hub.pump(testing.allocator, 0);
    const big = hub.findSession("big").?;
    const small = hub.findSession("small").?;
    const unset = hub.findSession("unset").?;
    try testing.expectEqual(@as(usize, 64), big.journal_capacity);
    try testing.expectEqual(@as(usize, 2), small.journal_capacity);
    try testing.expectEqual(@as(usize, 3), unset.journal_capacity);
    try testing.expect(big.journal.items.len > 3);
    try testing.expectEqual(@as(usize, 2), small.journal.items.len);
    try testing.expectEqual(@as(usize, 3), unset.journal.items.len);
}

test "a hub built with no journal capacity keeps nothing" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .journal_capacity = 0 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "memory", .{ .session_id = "unremembered" });
    const request = try submitFor(arena, "unremembered");
    _ = try hub.submit(arena, "unremembered", &request, "");
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 0), hub.entries.items[0].journal.items.len);
    const live = try hub.subscribe(arena, opened.session_id, .{});
    try testing.expectEqual(Ending.open, live.ending);
}

fn scripted(context: *anyopaque, arena: std.mem.Allocator, entry: config.AdapterEntry) contract.Failure!contract.Adapter {
    _ = arena;
    _ = entry;
    const adapter: *memory.Adapter = @ptrCast(@alignCast(context));
    return adapter.adapter();
}

const PlacingBuilder = struct {
    inner: *memory.Adapter,
    built: [8][]const u8 = undefined,
    count: usize = 0,

    fn make(context: *anyopaque, arena: std.mem.Allocator, entry: config.AdapterEntry) contract.Failure!contract.Adapter {
        _ = arena;
        const self: *PlacingBuilder = @ptrCast(@alignCast(context));
        self.built[self.count] = entry.working_directory orelse "";
        self.count += 1;
        return self.inner.adapter();
    }
};

test "an any_directory entry opens a session in the directory asked for, through one adapter built per directory, and reopens it there" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var placing = PlacingBuilder{ .inner = &inner };
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    var diagnostic = config.Diagnostic{};
    try hub.load(arena, config.File{ .adapters = &.{
        .{ .name = "worker", .kind = "memory", .working_directory = "/base", .any_directory = true },
        .{ .name = "fixed", .kind = "memory", .working_directory = "/fixed" },
    } }, .{ .context = &placing, .make = PlacingBuilder.make }, &diagnostic);
    try testing.expectEqual(@as(usize, 2), placing.count);
    try testing.expect(hub.servesAnyDirectory("worker"));
    try testing.expect(!hub.servesAnyDirectory("fixed"));

    const away = try arena.dupe(u8, (try hub.open(arena, "worker", .{ .directory = "/elsewhere/a" })).session_id);
    try testing.expectEqual(@as(usize, 3), placing.count);
    try testing.expectEqualStrings("/elsewhere/a", placing.built[2]);
    try testing.expectEqualStrings("/elsewhere/a", (try hub.work(arena, away)).directory);
    try testing.expectEqualStrings("/elsewhere/a", hub.findBound(away).?.directory);

    _ = try hub.open(arena, "worker", .{ .directory = "/elsewhere/a" });
    const home = try arena.dupe(u8, (try hub.open(arena, "worker", .{ .directory = "/base" })).session_id);
    try testing.expectEqual(@as(usize, 3), placing.count);
    try testing.expectEqualStrings("/base", (try hub.work(arena, home)).directory);

    try hub.close(arena, away);
    _ = try hub.open(arena, "worker", .{ .session_id = away, .reopen = true });
    try testing.expectEqual(@as(usize, 3), placing.count);
    try testing.expectEqualStrings("/elsewhere/a", (try hub.work(arena, away)).directory);

    const fixed = try arena.dupe(u8, (try hub.open(arena, "fixed", .{ .directory = "/elsewhere/b" })).session_id);
    try testing.expectEqual(@as(usize, 3), placing.count);
    try testing.expectEqualStrings("/fixed", (try hub.work(arena, fixed)).directory);
}

test "a cursor replays a later run that settled before it subscribed, then hears the next" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "across-runs" });
    const request = try submitFor(arena, "across-runs");
    const first = try hub.submit(arena, "across-runs", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "across-runs", first.run_id.?);
    try hub.pump(testing.allocator, 0);
    const reached = hub.journaled(hub.findSession("across-runs").?, first.run_id.?);
    const second = try hub.submit(arena, "across-runs", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "across-runs", second.run_id.?);
    try hub.pump(testing.allocator, 0);

    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = first.run_id.?, .after = reached });
    try testing.expectEqual(Ending.open, resumed.ending);
    var expected: u64 = 1;
    while (resumed.next()) |delivered| : (expected += 1) {
        try testing.expectEqualStrings(second.run_id.?, delivered.run_id);
        try testing.expectEqual(expected, delivered.sequence);
    }
    try testing.expect(expected > 1);

    const third = try hub.submit(arena, "across-runs", &request, "");
    try hub.pump(testing.allocator, 0);
    const next = resumed.next().?;
    try testing.expectEqualStrings(third.run_id.?, next.run_id);
    try testing.expectEqual(@as(u64, 1), next.sequence);
}

test "a cursor is a replay gap when a later run has left the journal" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 2 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "lost-run" });
    const request = try submitFor(arena, "lost-run");
    const first = try hub.submit(arena, "lost-run", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "lost-run", first.run_id.?);
    try hub.pump(testing.allocator, 0);
    const reached = hub.journaled(hub.findSession("lost-run").?, first.run_id.?);
    const second = try hub.submit(arena, "lost-run", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "lost-run", second.run_id.?);
    try hub.pump(testing.allocator, 0);
    const latest = hub.journaled(hub.findSession("lost-run").?, second.run_id.?);
    try testing.expect(latest > 2);

    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = first.run_id.?, .after = reached });
    try testing.expectEqual(Ending.expired, resumed.ending);
    try testing.expectEqual(@as(u64, 0), resumed.gap.?.requested_after);
    try testing.expectEqual(latest - 1, resumed.gap.?.oldest_available);
    try testing.expectEqual(latest, resumed.gap.?.latest_available);
    try testing.expect(resumed.next() == null);
}

test "a replay that overflows on a later run names the last event it holds" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 2, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "long-replay" });
    const request = try submitFor(arena, "long-replay");
    const first = try hub.submit(arena, "long-replay", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "long-replay", first.run_id.?);
    try hub.pump(testing.allocator, 0);
    const reached = hub.journaled(hub.findSession("long-replay").?, first.run_id.?);
    const second = try hub.submit(arena, "long-replay", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "long-replay", second.run_id.?);
    try hub.pump(testing.allocator, 0);
    try testing.expect(hub.journaled(hub.findSession("long-replay").?, second.run_id.?) > 2);

    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = first.run_id.?, .after = reached });
    try testing.expectEqual(Ending.overflow, resumed.ending);
    try testing.expectEqualStrings(second.run_id.?, resumed.overflow_run);
    try testing.expectEqual(@as(u64, 2), resumed.overflow_sequence);
}

fn parkedHub(adapter: *memory.Adapter, hub: *Hub, arena: std.mem.Allocator, id: []const u8) !void {
    try hub.register("memory", adapter.adapter());
    _ = try hub.open(arena, "memory", .{ .session_id = id });
    const request = try submitFor(arena, id);
    const run = try hub.submit(arena, id, &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, id, run.run_id.?);
    try hub.pump(testing.allocator, 0);
}

test "a parked session keeps its subscriber and wakes on the next input" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    try parkedHub(&adapter, &hub, arena, "parked");

    const watcher = try hub.subscribe(arena, "parked", .{});
    try testing.expect(try hub.park(arena, "parked"));
    try testing.expect(hub.findSession("parked").?.parked);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.open, watcher.ending);

    const listed = try hub.sessions(arena);
    try testing.expectEqual(oxap_types.SessionStatus.idle, listed[0].status);
    try testing.expect((try hub.work(arena, "parked")).status != .failed);
    try testing.expect(hub.findSession("parked").?.parked);

    const request = try submitFor(arena, "parked");
    const next = try hub.submit(arena, "parked", &request, "");
    try testing.expect(!hub.findSession("parked").?.parked);
    try hub.pump(testing.allocator, 0);
    const heard = watcher.next().?;
    try testing.expectEqualStrings(next.run_id.?, heard.run_id);
    try testing.expectEqual(@as(u64, 1), heard.sequence);
}

test "a cursor from before a park is a replay gap" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    try parkedHub(&adapter, &hub, arena, "gap");

    const run = try arena.dupe(u8, hub.findSession("gap").?.journal.items[0].run_id);
    const latest = hub.journaled(hub.findSession("gap").?, run);
    try testing.expect(try hub.park(arena, "gap"));
    for ([_]u64{ 0, latest }) |after| {
        const resumed = try hub.subscribe(arena, "gap", .{ .run_id = run, .after = after });
        try testing.expectEqual(Ending.expired, resumed.ending);
        try testing.expect(resumed.gap != null);
    }
}

test "a session with a live tool source does not park" {
    const offered = [_]contract.Feature{.{ .key = contract.feature_open_reopen, .level = .native }};
    const descriptor = contract.Descriptor{ .endpoint = .{ .id = "e" }, .capability_revision = "r", .features = &offered };
    try testing.expect(Hub.reopenable(descriptor, .{ .tools_json = "[{}]" }));
    try testing.expect(Hub.reopenable(descriptor, .{ .tool_sources_json = "[]" }));
    try testing.expect(!Hub.reopenable(descriptor, .{ .tool_sources_json = "[{\"id\":\"mcp\"}]" }));
    try testing.expect(!Hub.reopenable(flakyDescriptor(), .{}));
}

test "a session that cannot report live work never parks" {
    const Silent = struct {
        fn id(_: *anyopaque) []const u8 {
            return "silent";
        }
    };
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    var table = contract.Session.VTable{
        .id = Silent.id,
        .state = flakyState,
        .submit = flakySubmit,
        .resolve = flakyResolve,
        .cancel = flakyCancel,
        .pump = flakyPump,
        .drain = flakyDrain,
        .activity = flakyActivity,
        .close = flakyClose,
    };
    var session = contract.Session{ .ptr = &flaky, .vtable = &table };
    try testing.expect(!session.holdsNoLiveWork());
    table.live_work = flakyLiveWork;
    session = .{ .ptr = &flaky, .vtable = &table };
    try testing.expect(session.holdsNoLiveWork());
    flaky.live_job = true;
    try testing.expect(!session.holdsNoLiveWork());
}

test "holding resolved tool sources releases its arena if an allocation fails" {
    try testing.checkAllAllocationFailures(testing.allocator, struct {
        fn keepSources(allocator: std.mem.Allocator) !void {
            const sources: []const contract.ConfiguredSource = &.{.{
                .id = "tools",
                .kind = "remote",
                .protocol = "mcp",
                .endpoint = "http://localhost/mcp",
                .headers = &.{.{ .name = "X-Fixture", .value = "fixture" }},
            }};
            var opened = try OpenedWith.init(allocator, .{ .participant = "user" }, sources);
            defer opened.arena.deinit();
            try testing.expectEqualStrings("fixture", opened.private_tool_sources[0].headers[0].value);
        }
    }.keepSources, .{});
}

test "a wake reopens with the tools and metadata the session opened with" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const metadata = try std.json.parseFromSliceLeaky(std.json.Value, arena, "{\"oxap\":{\"output\":7}}", .{});
    _ = try hub.open(arena, "flaky", .{ .session_id = "kept" });
    const entry = hub.findSession("kept").?;
    entry.reopenable = true;
    entry.opened = try OpenedWith.init(testing.allocator, .{ .participant = "user", .metadata = metadata, .tools_json = "[{\"name\":\"t\"}]" }, &.{});
    try testing.expect(try hub.park(arena, "kept"));

    flaky.saw_metadata = null;
    flaky.saw_tools = null;
    _ = try hub.models(arena, "kept", &.{ .session_id = "kept" });
    try testing.expect(flaky.saw_reopen);
    try testing.expectEqualStrings("[{\"name\":\"t\"}]", flaky.saw_tools.?);
    try testing.expectEqual(@as(i64, 7), flaky.saw_metadata.?.object.get("oxap").?.object.get("output").?.integer);
}

test "a wake reopens with the settings the session had when it parked, not those it opened with" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    _ = try hub.open(arena, "flaky", .{ .session_id = "changed" });
    const entry = hub.findSession("changed").?;
    entry.reopenable = true;
    entry.opened = try OpenedWith.init(testing.allocator, .{ .participant = "user" }, &.{});
    flaky.reasoning = "high";
    flaky.policy = "{\"mode\":\"auto\"}";
    try testing.expect(try hub.park(arena, "changed"));

    _ = try hub.models(arena, "changed", &.{ .session_id = "changed" });
    try testing.expectEqualStrings("high", flaky.saw_reasoning.?);
    try testing.expectEqualStrings("{\"mode\":\"auto\"}", flaky.saw_policy.?);
}

test "work keeps a run's outcome through a park and a wake" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    try parkedHub(&adapter, &hub, arena, "outcome");

    const before = try hub.work(arena, "outcome");
    try testing.expectEqual(WorkStatus.stopped, before.status);
    const run = try arena.dupe(u8, before.run_id);
    try testing.expect(try hub.park(arena, "outcome"));
    const parked = try hub.work(arena, "outcome");
    try testing.expectEqual(WorkStatus.stopped, parked.status);
    try testing.expectEqualStrings(run, parked.run_id);

    _ = try hub.models(arena, "outcome", &.{ .session_id = "outcome" });
    try testing.expect(!hub.findSession("outcome").?.parked);
    try testing.expectEqual(WorkStatus.stopped, (try hub.work(arena, "outcome")).status);
    try testing.expect(try hub.park(arena, "outcome"));
    try testing.expectEqual(WorkStatus.stopped, (try hub.work(arena, "outcome")).status);
}

test "a session parks once it has been idle past the limit, and activity puts that off" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256, .park_after_ns = 100 });
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    try parkedHub(&adapter, &hub, arena, "idling");

    tick(60);
    try hub.pump(testing.allocator, 0);
    try testing.expect(!hub.findSession("idling").?.parked);
    _ = try hub.models(arena, "idling", &.{ .session_id = "idling" });
    tick(60);
    try hub.pump(testing.allocator, 0);
    try testing.expect(!hub.findSession("idling").?.parked);
    _ = try hub.state(arena, "idling");
    tick(60);
    try hub.pump(testing.allocator, 0);
    try testing.expect(hub.findSession("idling").?.parked);
}

test "a hold that outlasts the limit parks the session as soon as it ends" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256, .park_after_ns = 100 });
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    try parkedHub(&adapter, &hub, arena, "held");
    _ = try hub.hold(arena, "held");

    tick(120);
    try hub.pump(testing.allocator, 0);
    try testing.expect(!hub.findSession("held").?.parked);

    const held = hub.heldFor(hub.findSession("held").?).?;
    _ = hub.dropHold(held);
    hub.release(held, .expired);
    tick(1);
    try hub.pump(testing.allocator, 0);
    try testing.expect(hub.findSession("held").?.parked);
}

test "no limit means nothing parks on its own" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    try parkedHub(&adapter, &hub, arena, "staying");
    tick(std.time.ns_per_s * 3600);
    try hub.pump(testing.allocator, 0);
    try testing.expect(!hub.findSession("staying").?.parked);
}

test "a stored session state drops the interrupted runs only the open that settled them reports" {
    var reported_arena = std.heap.ArenaAllocator.init(testing.allocator);
    const reported_allocator = reported_arena.allocator();
    const cut = try reported_allocator.dupe(u8, "run-cut");
    const listed = try reported_allocator.dupe([]const u8, &.{cut});
    const reported = oxap_types.SessionState{ .session_id = "kept", .status = .idle, .recovered = true, .interrupted_run_ids = listed };
    var holding = std.heap.ArenaAllocator.init(testing.allocator);
    defer holding.deinit();
    const stored = try keepState(holding.allocator(), reported);
    reported_arena.deinit();
    try testing.expectEqual(@as(usize, 0), stored.interrupted_run_ids.len);
    try testing.expectEqualStrings("kept", stored.session_id);
}

test "state answers a parked session from what it stored and does not wake it" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    try parkedHub(&adapter, &hub, arena, "reading");

    const before = try hub.state(arena, "reading");
    try testing.expect(try hub.park(arena, "reading"));
    const after = try hub.state(arena, "reading");
    try testing.expect(hub.findSession("reading").?.parked);
    try testing.expectEqual(oxap_types.SessionStatus.idle, after.status);
    try testing.expectEqualStrings("reading", after.session_id);
    try testing.expectEqual(before.updated_at_ms, after.updated_at_ms);
}

test "parking stops the harness, and no run, live job, retained task or hold lets it" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    _ = try hub.open(arena, "flaky", .{ .session_id = "stopping" });
    try testing.expect(!try hub.park(arena, "stopping"));
    try testing.expectEqual(@as(usize, 0), flaky.closes);

    hub.findSession("stopping").?.reopenable = true;
    flaky.active_run = "run-1";
    try testing.expect(!try hub.park(arena, "stopping"));
    try testing.expectEqual(@as(usize, 0), flaky.closes);

    flaky.active_run = "";
    flaky.live_job = true;
    try testing.expect(!try hub.park(arena, "stopping"));
    try testing.expectEqual(@as(usize, 0), flaky.closes);

    flaky.live_job = false;
    flaky.retained_task = true;
    try testing.expect(!try hub.park(arena, "stopping"));
    try testing.expect(!hub.eligibleForIdlePark(hub.findSession("stopping").?));
    try testing.expectEqual(@as(usize, 0), flaky.closes);

    flaky.retained_task = false;
    _ = try hub.hold(arena, "stopping");
    try testing.expect(!try hub.park(arena, "stopping"));
    try testing.expectEqual(@as(usize, 0), flaky.closes);
    const held = hub.heldFor(hub.findSession("stopping").?).?;
    _ = hub.dropHold(held);
    hub.release(held, .expired);

    try testing.expect(try hub.park(arena, "stopping"));
    try testing.expectEqual(@as(usize, 1), flaky.closes);
}

test "a parked session closes and tears down without its harness" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    try parkedHub(&adapter, &hub, arena, "closing");
    try testing.expect(try hub.park(arena, "closing"));
    try hub.close(arena, "closing");
    try testing.expect(!hub.knows("closing"));
    _ = try hub.open(arena, "memory", .{ .session_id = "left" });
    try testing.expect(try hub.park(arena, "left"));
}

test "a cursor sitting on a settled run's terminal stays open, skips an earlier run and hears the next" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 3 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "at-terminal" });
    const request = try submitFor(arena, "at-terminal");
    const first = try hub.submit(arena, "at-terminal", &request, "");
    var queued = request;
    queued.delivery = .queue;
    const waiting = try hub.submit(arena, "at-terminal", &queued, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "at-terminal", waiting.run_id.?);
    try hub.pump(testing.allocator, 0);

    const settled = try hub.subscribe(arena, opened.session_id, .{ .run_id = waiting.run_id.?, .after = 1 });
    try testing.expectEqual(Ending.open, settled.ending);
    while (settled.next()) |_| {}

    _ = try hub.cancel(arena, "at-terminal", first.run_id.?);
    try hub.pump(testing.allocator, 0);
    try testing.expect(settled.next() == null);

    const later = try hub.submit(arena, "at-terminal", &request, "");
    try hub.pump(testing.allocator, 0);
    const next = settled.next().?;
    try testing.expectEqualStrings(later.run_id.?, next.run_id);
    try testing.expectEqual(Ending.open, settled.ending);
}

test "a queued run's id can be named by a cursor before it has emitted" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 64, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "named-queue" });
    const first = try submitFor(arena, "named-queue");
    _ = try hub.submit(arena, "named-queue", &first, "");
    var queued = first;
    queued.delivery = .queue;
    const waiting = try hub.submit(arena, "named-queue", &queued, "");
    try hub.pump(testing.allocator, 0);

    const joined = try hub.subscribe(arena, opened.session_id, .{ .run_id = waiting.run_id.?, .after = 0 });
    try testing.expectEqualStrings(waiting.run_id.?, joined.run_id);
    try testing.expect(joined.next() == null);
    _ = try hub.cancel(arena, "named-queue", waiting.run_id.?);
    try hub.pump(testing.allocator, 0);
    try testing.expect(joined.next() != null);
}

test "a descriptor that loses its revision is listed with an error, not as healthy" {
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("fading", fadingAdapter(&fading_registered));
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const listed = try hub.listing(arena);
    try testing.expectEqual(@as(usize, 1), listed.len);
    try testing.expect(listed[0].failed);
    try testing.expectEqualStrings("adapter descriptor carries no capability revision", listed[0].message);
    try testing.expect(listed[0].capabilities == null);
    try testing.expectError(error.AdapterDescriptorUnbound, hub.probe("fading"));
}

test "a queued admission does not become the session's current run" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 64, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "queued" });
    const request = try submitFor(arena, "queued");
    const first = try hub.submit(arena, "queued", &request, "");
    try testing.expectEqual(oxap_types.Admission.started, first.admission);
    try hub.pump(testing.allocator, 0);

    var queued = request;
    queued.delivery = .queue;
    const second = try hub.submit(arena, "queued", &queued, "");
    try testing.expectEqual(oxap_types.Admission.queued, second.admission);
    try hub.pump(testing.allocator, 0);

    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = "", .after = 1 });
    try testing.expectEqualStrings(first.run_id.?, resumed.run_id);
    try testing.expect(resumed.next() != null);
}

test "a subscriber that read nothing is told the run it lost, at that run's first sequence" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 2, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "silent" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    const request = try submitFor(arena, "silent");
    _ = try hub.submit(arena, "silent", &request, "");
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.overflow, subscription.ending);
    try testing.expectEqualStrings("run-1", subscription.overflow_run);
    try testing.expectEqual(@as(u64, 0), subscription.overflow_sequence);
}

test "a subscriber inside its bound receives every envelope" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "kept" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    const request = try submitFor(arena, "kept");
    _ = try hub.submit(arena, "kept", &request, "");
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.open, subscription.ending);
    var drained: usize = 0;
    while (subscription.next()) |_| drained += 1;
    try testing.expect(drained > 2);
}

test "a cursor older than the journal is a gap, never fake continuity" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 64, .journal_capacity = 3 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "gap" });
    for (0..4) |_| {
        const request = try submitFor(arena, "gap");
        const admitted = try hub.submit(arena, "gap", &request, "");
        try hub.pump(testing.allocator, 0);
        _ = try hub.cancel(arena, "gap", admitted.run_id.?);
        try hub.pump(testing.allocator, 0);
    }
    const gapped = try hub.subscribe(arena, opened.session_id, .{ .run_id = "run-1", .after = 1 });
    try testing.expect(gapped.gap != null);
    try testing.expectEqual(@as(u64, 1), gapped.gap.?.requested_after);
    try testing.expect(gapped.gap.?.latest_available > 1);
    try testing.expect(gapped.next() == null);
}

test "a cursor within the journal replays the suffix, and an unrunnable one is refused" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 64, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "cursor" });
    const request = try submitFor(arena, "cursor");
    _ = try hub.submit(arena, "cursor", &request, "");
    try hub.pump(testing.allocator, 0);

    const replayed = try hub.subscribe(arena, opened.session_id, .{ .run_id = "run-1", .after = 2 });
    const first = replayed.next().?;
    try testing.expectEqual(@as(u64, 3), first.sequence);

    try testing.expectError(error.ReplayCursorFuture, hub.subscribe(arena, opened.session_id, .{ .run_id = "run-1", .after = 9999 }));
    try testing.expectError(error.InvalidCursor, hub.subscribe(arena, opened.session_id, .{ .run_id = "run-1", .after = null }));
    try testing.expectError(error.UnknownSession, hub.subscribe(arena, "absent", .{}));
    try testing.expectError(error.RunNotFound, hub.subscribe(arena, opened.session_id, .{ .run_id = "run-77", .after = 0 }));
}

test "a session with no run to replay says so rather than parking" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "memory", .{ .session_id = "quiet" });
    try testing.expectError(error.NoRunToResume, hub.subscribe(arena, opened.session_id, .{ .run_id = "", .after = 0 }));
}

test "a subscribing open registers before its message runs, so it misses nothing" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "compound", .subscribe = true });
    const subscription = opened.subscription.?;
    const request = try submitFor(arena, "compound");
    _ = try hub.submit(arena, "compound", &request, "");
    try hub.pump(testing.allocator, 0);
    const first = subscription.next().?;
    try testing.expectEqual(@as(u64, 1), first.sequence);
    try testing.expect(std.mem.indexOf(u8, first.line, "run.started") != null);
    try testing.expectEqual(Ending.open, subscription.ending);
}

test "a held subscription is adopted by the request that follows" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "held" });
    const held = try hub.hold(arena, opened.session_id);
    try testing.expect(!held.expired(testClock()));
    const request = try submitFor(arena, "held");
    _ = try hub.submit(arena, "held", &request, "");
    try hub.pump(testing.allocator, 0);
    const adopted = try hub.subscribe(arena, opened.session_id, .{});
    try testing.expect(!adopted.held);
    try testing.expectEqual(@as(usize, 0), hub.holds.items.len);
    try testing.expectEqual(@as(usize, 1), hub.subscriptions.items.len);
    const first = adopted.next().?;
    try testing.expectEqual(@as(u64, 1), first.sequence);
}

test "a hold nothing adopts is released when its window closes" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .hold_ns = 50 * std.time.ns_per_ms });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "abandoned" });
    const held = try hub.hold(arena, opened.session_id);
    try testing.expect(!held.expired(testClock()));
    try testing.expectEqual(@as(usize, 1), hub.holds.items.len);
    hub.expireHolds();
    try testing.expectEqual(@as(usize, 1), hub.holds.items.len);
    tick(100 * std.time.ns_per_ms);
    try testing.expect(held.expired(testClock()));
    hub.expireHolds();
    try testing.expectEqual(@as(usize, 0), hub.holds.items.len);
    try testing.expectEqual(@as(usize, 0), hub.entries.items[0].subscribers.items.len);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 0), hub.subscriptions.items.len);

    const fresh = try hub.subscribe(arena, opened.session_id, .{});
    try testing.expectEqual(Ending.open, fresh.ending);
}

test "an expired hold with events queued leaves the hub with nothing outstanding" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .hold_ns = 50 * std.time.ns_per_ms });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "queued" });
    const held = try hub.hold(arena, opened.session_id);
    const request = try submitFor(arena, "queued");
    _ = try hub.submit(arena, "queued", &request, "");
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 1), hub.holds.items.len);
    try testing.expectEqual(@as(usize, 1), hub.entries.items[0].subscribers.items.len);
    try testing.expectEqual(@as(usize, 1), hub.subscriptions.items.len);

    tick(100 * std.time.ns_per_ms);
    try testing.expect(held.expired(testClock()));
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 0), hub.holds.items.len);
    try testing.expectEqual(@as(usize, 0), hub.entries.items[0].subscribers.items.len);
    try testing.expectEqual(@as(usize, 0), hub.subscriptions.items.len);
}

test "a cursor-bearing subscription does not adopt a hold, and releases it" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .hold_ns = 50 * std.time.ns_per_ms, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "cursored" });
    _ = try hub.hold(arena, opened.session_id);
    const request = try submitFor(arena, "cursored");
    _ = try hub.submit(arena, "cursored", &request, "");
    try hub.pump(testing.allocator, 0);
    const replayed = try hub.subscribe(arena, opened.session_id, .{ .run_id = "run-1", .after = 1 });
    try testing.expectEqual(@as(usize, 0), hub.holds.items.len);
    try testing.expectEqual(@as(usize, 1), hub.entries.items[0].subscribers.items.len);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 1), hub.subscriptions.items.len);
    try testing.expectEqual(Ending.open, replayed.ending);
}

test "closing a session ends every subscription under it, and releases the session" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "closing" });
    const first = try hub.subscribe(arena, opened.session_id, .{});
    const second = try hub.subscribe(arena, opened.session_id, .{});
    try hub.close(arena, opened.session_id);
    try testing.expectEqual(Ending.session_closed, first.ending);
    try testing.expectEqual(Ending.session_closed, second.ending);
    try testing.expectError(error.UnknownSession, hub.subscribe(arena, opened.session_id, .{}));
    const request = try submitFor(arena, "closing");
    try testing.expectError(error.UnknownSession, hub.submit(arena, "closing", &request, ""));
    try testing.expectError(error.UnknownSession, hub.state(arena, "absent"));
}

test "a subscription delivers the events it had queued before it reports the session closed" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 64 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "drained" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    const request = try submitFor(arena, "drained");
    const started = try hub.submit(arena, "drained", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "drained", started.run_id.?);
    try hub.pump(testing.allocator, 0);
    const queued = subscription.queue.items.len;
    try testing.expect(queued > 0);

    try hub.close(arena, opened.session_id);
    try testing.expectEqual(Ending.session_closed, subscription.ending);
    var delivered: usize = 0;
    var last: []const u8 = "";
    while (subscription.next()) |event| {
        delivered += 1;
        last = try arena.dupe(u8, event.line);
    }
    try testing.expectEqual(queued, delivered);
    try testing.expect(try Hub.terminal(arena, last));
    try testing.expectEqual(Ending.session_closed, subscription.ending);
    subscription.close();
    try hub.pump(testing.allocator, 0);
}

test "a released session's id is free again, and its memory is gone" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 64 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "reused" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    const request = try submitFor(arena, "reused");
    const started = try hub.submit(arena, "reused", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "reused", started.run_id.?);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());
    try testing.expect(hub.entries.items[0].journal.items.len > 0);
    try testing.expect(hub.entries.items[0].cursors.items.len > 0);
    try testing.expectEqual(@as(usize, 1), hub.entries.items[0].subscribers.items.len);

    try hub.close(arena, opened.session_id);
    try testing.expectEqual(Ending.session_closed, subscription.ending);
    try testing.expectEqual(@as(usize, 0), hub.sessionCount());
    try testing.expectEqual(@as(usize, 0), hub.entries.items.len);
    try testing.expectEqual(@as(usize, 1), hub.subscriptions.items.len);

    const again = try hub.open(arena, "memory", .{ .session_id = "reused" });
    try testing.expectEqualStrings("reused", again.session_id);
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());

    subscription.close();
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 0), hub.subscriptions.items.len);
}

test "a hold its session closes under is released, so the next pump reclaims it" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "closing", .subscribe = true });
    _ = try hub.holdSubscription(opened.subscription.?);
    try testing.expectEqual(@as(usize, 1), hub.subscriptions.items.len);
    try hub.close(arena, "closing");
    try testing.expectEqual(@as(usize, 0), hub.holds.items.len);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 0), hub.subscriptions.items.len);
}

test "a released session's hold does not follow its id into the next session" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 64, .hold_ns = 10 * std.time.ns_per_s });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "twice" });
    const held = try hub.hold(arena, opened.session_id);
    try testing.expect(!held.expired(testClock()));
    try testing.expectEqual(@as(usize, 1), hub.holds.items.len);
    const kept = hub.holds.items[0].subscription;
    try testing.expect(kept.held);

    try hub.close(arena, opened.session_id);
    try testing.expectEqual(@as(usize, 0), hub.holds.items.len);
    try testing.expectEqual(Ending.session_closed, kept.ending);
    try testing.expect(!kept.held);

    const again = try hub.open(arena, "memory", .{ .session_id = "twice" });
    const fresh = try hub.subscribe(arena, again.session_id, .{});
    try testing.expectEqual(Ending.open, fresh.ending);
    try testing.expect(!fresh.held);
    try testing.expectEqual(@as(usize, 1), hub.entries.items[0].subscribers.items.len);
}

test "close hands its entry over under allocation failure" {
    try testing.checkAllAllocationFailures(testing.allocator, struct {
        fn attempt(gpa: std.mem.Allocator) !void {
            var adapter = memory.Adapter.init(gpa);
            defer adapter.deinit();
            var hub = Hub.init(gpa, testClock, .{ .stream_queue = 4, .journal_capacity = 4 });
            defer hub.deinit();
            try hub.register("memory", adapter.adapter());
            var scratch = std.heap.ArenaAllocator.init(gpa);
            defer scratch.deinit();
            const arena = scratch.allocator();

            const opened = try hub.open(arena, "memory", .{ .session_id = "failing-close" });
            _ = try hub.subscribe(arena, opened.session_id, .{});
            try hub.close(arena, opened.session_id);
            try testing.expectEqual(@as(usize, 0), hub.sessionCount());
        }
    }.attempt, .{});
}

test "a close refuses while a run is live, and a released session is unknown" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "busy" });
    const request = try submitFor(arena, "busy");
    const admitted = try hub.submit(arena, "busy", &request, "");
    try hub.pump(testing.allocator, 0);
    try testing.expectError(error.RunActive, hub.close(arena, opened.session_id));

    _ = try hub.cancel(arena, "busy", admitted.run_id.?);
    try hub.close(arena, "busy");
    try testing.expectError(error.UnknownSession, hub.state(arena, "busy"));
    try testing.expectError(error.UnknownSession, hub.close(arena, "busy"));
    try testing.expectError(error.UnknownSession, hub.close(arena, "busy"));
}

test "a subscription stays open after it is handed the run's terminal envelope" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "terminal" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    const request = try submitFor(arena, "terminal");
    _ = try hub.submit(arena, "terminal", &request, "");
    var queued = request;
    queued.delivery = .queue;
    const waiting = try hub.submit(arena, "terminal", &queued, "");
    try testing.expectEqual(oxap_types.Admission.queued, waiting.admission);
    try hub.pump(testing.allocator, 0);

    _ = try hub.cancel(arena, "terminal", waiting.run_id.?);
    try hub.pump(testing.allocator, 0);

    while (subscription.next()) |_| {}
    try testing.expectEqual(Ending.open, subscription.ending);
    try testing.expect(subscription.next() == null);
}

test "a session-scoped request may not address another session" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "memory", .{ .session_id = "scoped" });
    const elsewhere = try submitFor(arena, "elsewhere");
    try testing.expectError(error.ScopeMismatch, hub.submit(arena, opened.session_id, &elsewhere, ""));
    try testing.expectError(error.RunNotFound, hub.cancel(arena, opened.session_id, "run-9"));
}

test "a resolution may not answer a gate opened on another session" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 64, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "gatekeeper" });
    const foreign = oxap_types.PermissionResolveRequest{
        .interaction_id = "permission-2",
        .requested_by = memory.endpoint_id,
        .responded_by = "user",
        .session_id = "somebody-else",
        .run_id = "run-1",
        .granted = true,
        .choice_id = "approve",
    };
    try testing.expectError(error.ScopeMismatch, hub.resolve(arena, opened.session_id, .{ .permission = &foreign }));
    const own = oxap_types.PermissionResolveRequest{
        .interaction_id = "permission-2",
        .requested_by = memory.endpoint_id,
        .responded_by = "user",
        .session_id = opened.session_id,
        .run_id = "run-1",
        .granted = true,
        .choice_id = "approve",
    };
    try testing.expectError(error.RunNotFound, hub.resolve(arena, opened.session_id, .{ .permission = &own }));
    const foreign_input = oxap_types.UserInputResolveRequest{
        .interaction_id = "input-3",
        .requested_by = memory.endpoint_id,
        .responded_by = "user",
        .session_id = "somebody-else",
        .run_id = "run-1",
        .answers = &.{},
    };
    try testing.expectError(error.ScopeMismatch, hub.resolve(arena, opened.session_id, .{ .input = &foreign_input }));
}

test "a cursor may name the overflow a hold reported, which the discard just freed" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 2, .journal_capacity = 256, .hold_ns = 50 * std.time.ns_per_ms });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "resumer" });
    _ = try hub.hold(arena, opened.session_id);
    const request = try submitFor(arena, "resumer");
    _ = try hub.submit(arena, "resumer", &request, "");
    try hub.pump(testing.allocator, 0);

    try testing.expectEqual(@as(usize, 1), hub.holds.items.len);
    const resumed = try hub.subscribe(arena, opened.session_id, .{ .run_id = "run-1", .after = 1 });
    try testing.expectEqual(@as(usize, 0), hub.holds.items.len);
    try testing.expectEqualStrings("run-1", resumed.run_id);
    try testing.expectEqual(@as(u64, 1), resumed.highest);
    const first = resumed.next().?;
    try testing.expectEqual(@as(u64, 2), first.sequence);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 1), hub.subscriptions.items.len);
}

test "a catalog is checked before it is served, and stamped with its revision" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "memory", .{ .session_id = "catalog" });

    const models = try hub.models(arena, opened.session_id, &.{ .session_id = opened.session_id });
    try testing.expectEqualStrings(memory.capability_revision, models.revision);
    try testing.expectEqualStrings(opened.session_id, models.models.session_id);
    try testing.expect(models.models.models.len > 0);

    const tools = try hub.tools(arena, opened.session_id, &.{ .session_id = opened.session_id });
    try testing.expectEqualStrings(memory.capability_revision, tools.revision);
    try testing.expect(tools.tools.tools.len > 0);

    try testing.expectError(error.ScopeMismatch, hub.models(arena, opened.session_id, &.{ .session_id = "elsewhere" }));
    try testing.expectError(error.ScopeMismatch, hub.tools(arena, opened.session_id, &.{ .session_id = "elsewhere" }));
}

test "a subscribing open is gated on the revision the host asked for" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    try testing.expectError(error.StaleCapabilities, hub.open(arena, "memory", .{
        .session_id = "stale",
        .subscribe = true,
        .capability_revision = "reference-memory-v10",
    }));
    try testing.expect(hub.findSession("stale") == null);

    const matched = try hub.open(arena, "memory", .{
        .session_id = "matched",
        .subscribe = true,
        .capability_revision = memory.capability_revision,
    });
    try testing.expectEqualStrings(memory.capability_revision, matched.revision);

    const unstated = try hub.open(arena, "memory", .{
        .session_id = "unstated",
        .subscribe = true,
    });
    try testing.expectEqualStrings(memory.capability_revision, unstated.revision);
}

test "the revision gate fires for a subscribing, reopening or attaching open, and for no other" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const plain = try hub.open(arena, "memory", .{
        .session_id = "plain",
        .capability_revision = "reference-memory-v10",
    });
    try testing.expectEqualStrings("plain", plain.session_id);

    _ = try hub.open(arena, "memory", .{ .session_id = "taken" });
    try testing.expectError(error.StaleCapabilities, hub.open(arena, "memory", .{
        .session_id = "taken",
        .subscribe = true,
        .capability_revision = "reference-memory-v10",
    }));

    try testing.expectError(error.StaleCapabilities, hub.open(arena, "memory", .{
        .session_id = "reopening",
        .reopen = true,
        .capability_revision = "reference-memory-v10",
    }));

    try testing.expectError(error.StaleCapabilities, hub.open(arena, "memory", .{
        .session_id = "attaching",
        .tool_sources_json = "[{\"kind\":\"endpoint\",\"id\":\"e1\"}]",
        .capability_revision = "reference-memory-v10",
    }));
    try testing.expect(hub.findSession("attaching") == null);

    const spellings = [_][]const u8{ "[]", "[ ]", "[\n]", "[\r\n \t]", " [ ] " };
    var index: usize = 0;
    for (spellings) |spelling| {
        var name_buffer: [16]u8 = undefined;
        const name = try std.fmt.bufPrint(&name_buffer, "empty-{d}", .{index});
        index += 1;
        const empty = try hub.open(arena, "memory", .{
            .session_id = name,
            .tool_sources_json = spelling,
            .capability_revision = "reference-memory-v10",
        });
        try testing.expectEqualStrings(name, empty.session_id);
    }

    try testing.expectError(error.UnsupportedFeature, hub.open(arena, "memory", .{
        .session_id = "provided",
        .tools_json = "[{\"name\":\"echo\",\"description\":\"d\"}]",
        .capability_revision = "reference-memory-v10",
    }));

    for ([_][]const u8{ "[{}]", "[null]", "[0]", "true", "[\"\"]" }) |spelling| {
        var name_buffer: [16]u8 = undefined;
        const name = try std.fmt.bufPrint(&name_buffer, "short-{d}", .{index});
        index += 1;
        try testing.expectError(error.StaleCapabilities, hub.open(arena, "memory", .{
            .session_id = name,
            .tool_sources_json = spelling,
            .capability_revision = "reference-memory-v10",
        }));
    }
}

test "an open's metadata reaches the adapter" {
    var flaky = Flaky{ .allocator = testing.allocator };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    try testing.expect(flaky.saw_metadata == null);
    _ = try hub.open(arena, "flaky", .{ .session_id = "bare" });
    try testing.expect(flaky.saw_metadata == null);

    const metadata = try std.json.parseFromSlice(std.json.Value, arena, "{\"tenant\":\"acme\",\"attempt\":3}", .{});
    _ = try hub.open(arena, "flaky", .{ .session_id = "labelled", .metadata = metadata.value });
    const seen = flaky.saw_metadata.?;
    try testing.expectEqualStrings("acme", seen.object.get("tenant").?.string);
    try testing.expectEqual(@as(i64, 3), seen.object.get("attempt").?.integer);
}

test "a catalog is stamped with the revision its lister served it under" {
    var flaky = Flaky{ .allocator = testing.allocator, .lister_revision = "lister-v9" };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "flaky", .{ .session_id = "stamped" });
    const models = try hub.models(arena, opened.session_id, &.{ .session_id = opened.session_id });
    try testing.expectEqualStrings("lister-v9", models.revision);
    const tools = try hub.tools(arena, opened.session_id, &.{ .session_id = opened.session_id });
    try testing.expectEqualStrings("lister-v9", tools.revision);
    flaky.lister_revision = "";
    try testing.expectError(error.CatalogUnlabelled, hub.models(arena, opened.session_id, &.{ .session_id = opened.session_id }));
    try testing.expectError(error.CatalogUnlabelled, hub.tools(arena, opened.session_id, &.{ .session_id = opened.session_id }));
}

test "the shutdown sweep cancels a live run before it releases the session" {
    var flaky = Flaky{ .allocator = testing.allocator, .active_run = "run-1" };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    _ = try hub.open(arena, "flaky", .{ .session_id = "settled" });
    _ = try hub.open(arena, "flaky", .{ .session_id = "second" });
    try testing.expectEqual(@as(usize, 0), flaky.cancels);

    const summary = hub.closeSessions();
    try testing.expectEqual(@as(usize, 2), flaky.cancels);
    try testing.expectEqual(@as(usize, 2), flaky.closes);
    try testing.expect(summary.clean());
    try testing.expectEqual(@as(usize, 2), summary.closed);
    try testing.expectEqual(@as(usize, 0), hub.sessionCount());
    try testing.expectError(error.UnknownSession, hub.state(arena, "settled"));
    try testing.expectError(error.UnknownSession, hub.state(arena, "second"));
}

test "a shutdown leaves the history naming its sessions live, so a restarted hub lists and reopens them as left behind, not closed" {
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const cwd = try std.process.currentPathAlloc(testing.io, testing.allocator);
    defer testing.allocator.free(cwd);
    const path = try std.fs.path.join(testing.allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..], "sessions.jsonl" });
    defer testing.allocator.free(path);
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    {
        var store = try binding.Store.open(testing.allocator, path);
        defer store.deinit();
        var memory_adapter = memory.Adapter.init(testing.allocator);
        defer memory_adapter.deinit();
        var hub = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
        defer hub.deinit();
        try hub.register("memory", memory_adapter.adapter());
        _ = try hub.open(arena, "memory", .{ .session_id = "kept" });
        _ = try hub.open(arena, "memory", .{ .session_id = "dropped" });
        try hub.close(arena, "dropped");
        _ = hub.closeSessions();
    }
    var store = try binding.Store.open(testing.allocator, path);
    defer store.deinit();
    try testing.expectEqual(binding.Action.opened, (try store.latest(arena, "kept")).?.action);
    try testing.expectEqual(binding.Action.closed, (try store.latest(arena, "dropped")).?.action);
}

test "the hub records a running run and a queued prompt until each settles" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var records = run_store.Memory.init(testing.allocator);
    defer records.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = records.runs() });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "memory", .{ .session_id = "session-runs", .subscribe = true });
    const first = try submitFor(arena, opened.session_id);
    const running = (try hub.submit(arena, opened.session_id, &first, "runs-first")).run_id.?;
    for (0..8) |_| try hub.pump(testing.allocator, 0);
    var second = try submitFor(arena, opened.session_id);
    second.delivery = .queue;
    second.messages = try arena.dupe(oxap_types.Message, &.{.{ .role = .user, .content = .{ .text = "second" } }});
    const queued = (try hub.submit(arena, opened.session_id, &second, "runs-second")).run_id.?;

    const open = try records.runs().openRuns(arena, "session-runs");
    try testing.expectEqual(@as(usize, 2), open.len);
    try testing.expectEqualStrings(running, open[0].run_id);
    try testing.expect(open[0].started and open[0].request == null);
    try testing.expectEqualStrings(queued, open[1].run_id);
    try testing.expect(!open[1].started);
    const kept = try std.json.parseFromSliceLeaky(struct { delivery: []const u8, messages: []const struct { content: []const u8 } }, arena, open[1].request.?, .{ .ignore_unknown_fields = true });
    try testing.expectEqualStrings("queue", kept.delivery);
    try testing.expectEqualStrings("second", kept.messages[0].content);

    _ = try hub.cancel(arena, opened.session_id, queued);
    _ = try hub.cancel(arena, opened.session_id, running);
    for (0..8) |_| try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 0), (try records.runs().openRuns(arena, "session-runs")).len);
}

test "a shutdown leaves the runs it ends open in the run records" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    var records = run_store.Memory.init(testing.allocator);
    defer records.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = records.runs() });
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const long_session = try arena.alloc(u8, 600);
    @memset(long_session, 'h');
    const opened = try hub.open(arena, "signalling", .{ .session_id = long_session, .subscribe = true });
    const first = try submitFor(arena, opened.session_id);
    const running = try arena.dupe(u8, (try hub.submit(arena, opened.session_id, &first, "held-first")).run_id.?);
    for (0..8) |_| try hub.pump(testing.allocator, 0);
    var second = try submitFor(arena, opened.session_id);
    second.delivery = .queue;
    const queued = try arena.dupe(u8, (try hub.submit(arena, opened.session_id, &second, "held-second")).run_id.?);

    _ = try hub.holdQueued(arena, opened.session_id, queued);
    for (0..8) |_| try hub.pump(testing.allocator, 0);
    _ = hub.closeSessions();

    const open = try records.runs().openRuns(arena, long_session);
    try testing.expectEqual(@as(usize, 2), open.len);
    try testing.expectEqualStrings(running, open[0].run_id);
    try testing.expectEqualStrings(queued, open[1].run_id);
    try testing.expect(open[1].request != null);
}

const RefusingRuns = struct {
    fn runs(self: *RefusingRuns) run_store.Runs {
        return .{ .ctx = self, .vtable = &.{ .append = append, .openRuns = openRuns } };
    }

    fn append(_: *anyopaque, _: run_store.Record) anyerror!void {
        return error.NoSpaceLeft;
    }

    fn openRuns(_: *anyopaque, _: std.mem.Allocator, _: []const u8) anyerror![]run_store.Open {
        return &.{};
    }
};

test "a submit whose admission cannot be recorded is refused and its run cancelled" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var refusing = RefusingRuns{};
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = refusing.runs() });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "memory", .{ .session_id = "session-unrecorded", .subscribe = true });
    const request = try submitFor(arena, opened.session_id);
    try testing.expectError(error.Unavailable, hub.submit(arena, opened.session_id, &request, "unrecorded"));
    for (0..8) |_| try hub.pump(testing.allocator, 0);
    var cancelled = false;
    while (opened.subscription.?.next()) |event| {
        if (std.mem.indexOf(u8, event.line, "\"run.cancelled\"") != null) cancelled = true;
    }
    try testing.expect(cancelled);
}

test "a reopen settles the run a restart cut off and reports it interrupted" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var records = run_store.Memory.init(testing.allocator);
    defer records.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = records.runs() });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "session-cut" });
    try hub.close(arena, "session-cut");
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-cut", .run_id = "run-cut" });
    try records.runs().append(.{ .action = .started, .time_ms = 0, .session_id = "session-cut", .run_id = "run-cut" });
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-cut", .run_id = "run-kept", .request = "{}" });

    const reopened = try hub.open(arena, "memory", .{ .session_id = "session-cut", .reopen = true });
    try testing.expect(reopened.state.recovered);
    try testing.expectEqual(@as(usize, 1), reopened.state.interrupted_run_ids.len);
    try testing.expectEqualStrings("run-cut", reopened.state.interrupted_run_ids[0]);
    for (reopened.state.active_runs) |active| try testing.expect(!std.mem.eql(u8, active.run_id, "run-cut"));
    const line = try oxap_envelope.serializePayloadAlloc(.{ .session_open_response = reopened.state }, arena);
    try testing.expect(std.mem.indexOf(u8, line, "\"interrupted_runs\":[{\"run_id\":\"run-cut\",\"cause\":\"restart\",\"settled_by\":\"inferred\"}]") != null);
    try testing.expectEqual(@as(usize, 2), (try records.runs().openRuns(arena, "session-cut")).len);

    try hub.settleInterrupted(reopened.session_id, reopened.interrupted);
    const open = try records.runs().openRuns(arena, "session-cut");
    try testing.expectEqual(@as(usize, 1), open.len);
    try testing.expectEqualStrings("run-kept", open[0].run_id);
}

fn queuedPrompt(arena: std.mem.Allocator, session_id: []const u8) ![]const u8 {
    return oxap_envelope.serializePayloadAlloc(.{ .message_submit_request = try submitFor(arena, session_id) }, arena);
}

test "a reopen redelivers a prompt a restart left queued under a new run id" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var records = run_store.Memory.init(testing.allocator);
    defer records.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = records.runs() });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "session-q" });
    try hub.close(arena, "session-q");
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-q", .run_id = "run-cut" });
    try records.runs().append(.{ .action = .started, .time_ms = 0, .session_id = "session-q", .run_id = "run-cut" });
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-q", .run_id = "run-queued", .request = try queuedPrompt(arena, "session-q") });

    const reopened = try hub.open(arena, "memory", .{ .session_id = "session-q", .reopen = true });
    try hub.settleInterrupted(reopened.session_id, reopened.interrupted);
    const state = try hub.redeliver(arena, reopened.session_id, reopened.left_open, reopened.withdraw, reopened.state);
    try testing.expectEqual(oxap_types.SessionStatus.queued, state.status);
    try testing.expectEqual(@as(usize, 1), state.redelivered_runs.len);
    const carried = state.redelivered_runs[0];
    try testing.expectEqualStrings("run-queued", carried.previous_run_id);
    try testing.expectEqualStrings("run-queued", carried.root_run_id);
    try testing.expect(!std.mem.eql(u8, carried.run_id.?, "run-queued"));
    const active = state.active_runs[state.active_runs.len - 1];
    try testing.expectEqualStrings(carried.run_id.?, active.run_id);
    try testing.expectEqual(oxap_types.RunStatus.queued, active.status);
    try testing.expectEqual(@as(?u64, 1), active.queue_position);
    const line = try oxap_envelope.serializePayloadAlloc(.{ .session_open_response = state }, arena);
    const listed = try std.fmt.allocPrint(arena, "\"redelivered_runs\":[{{\"previous_run_id\":\"run-queued\",\"run_id\":\"{s}\",\"root_run_id\":\"run-queued\"}}]", .{carried.run_id.?});
    try testing.expect(std.mem.indexOf(u8, line, listed) != null);

    const open = try records.runs().openRuns(arena, "session-q");
    try testing.expectEqual(@as(usize, 1), open.len);
    try testing.expectEqualStrings(carried.run_id.?, open[0].run_id);
    try testing.expectEqualStrings("run-queued", open[0].root);
    try testing.expect(open[0].request != null);
}

test "a reopen that subscribes sees its redelivered run from run.started" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var records = run_store.Memory.init(testing.allocator);
    defer records.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = records.runs() });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "session-s" });
    try hub.close(arena, "session-s");
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-s", .run_id = "run-queued", .request = try queuedPrompt(arena, "session-s") });

    const reopened = try hub.open(arena, "memory", .{ .session_id = "session-s", .reopen = true, .subscribe = true });
    const state = try hub.redeliver(arena, reopened.session_id, reopened.left_open, reopened.withdraw, reopened.state);
    const carrier = state.redelivered_runs[0].run_id.?;
    try hub.pump(testing.allocator, 0);
    var first = reopened.subscription.?.next().?;
    while (!std.mem.eql(u8, first.run_id, carrier)) first = reopened.subscription.?.next().?;
    try testing.expectEqual(@as(u64, 1), first.sequence);
    try testing.expect(std.mem.indexOf(u8, first.line, "\"type\":\"run.started\"") != null);
}

const QueueOwning = struct {
    inner: contract.Adapter,
    session_vtable: contract.Session.VTable = undefined,
    opens: usize = 0,

    fn adapter(self: *QueueOwning) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = open, .owns_queued_prompts = true } };
    }

    fn probe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
        const self: *QueueOwning = @ptrCast(@alignCast(ptr));
        return self.inner.probe(refusal);
    }

    fn open(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
        const self: *QueueOwning = @ptrCast(@alignCast(ptr));
        self.opens += 1;
        var session = try self.inner.vtable.open(self.inner.ptr, arena, request, refusal);
        self.session_vtable = session.vtable.*;
        self.session_vtable.owns_queued_prompts = true;
        session.vtable = &self.session_vtable;
        return session;
    }
};

test "a reopen leaves a prompt to a harness that keeps its own queue and closes its record" {
    var memory_adapter = memory.Adapter.init(testing.allocator);
    defer memory_adapter.deinit();
    var owning = QueueOwning{ .inner = memory_adapter.adapter() };
    var records = run_store.Memory.init(testing.allocator);
    defer records.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = records.runs() });
    defer hub.deinit();
    try hub.register("memory", owning.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "session-o" });
    try hub.close(arena, "session-o");
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-o", .run_id = "run-queued", .request = try queuedPrompt(arena, "session-o") });

    const reopened = try hub.open(arena, "memory", .{ .session_id = "session-o", .reopen = true });
    const state = try hub.redeliver(arena, reopened.session_id, reopened.left_open, reopened.withdraw, reopened.state);
    try testing.expectEqual(@as(usize, 0), state.redelivered_runs.len);
    try testing.expectEqual(@as(usize, 0), state.active_runs.len);
    try testing.expectEqual(@as(usize, 0), (try records.runs().openRuns(arena, "session-o")).len);
}

test "a reopen withdraws a held prompt by its current or root id and sends the rest" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var records = run_store.Memory.init(testing.allocator);
    defer records.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = records.runs() });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "session-w" });
    try hub.close(arena, "session-w");
    const prompt = try queuedPrompt(arena, "session-w");
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-w", .run_id = "run-a", .request = prompt });
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-w", .run_id = "run-b", .request = prompt });
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-w", .run_id = "run-b2", .request = prompt, .replaces = "run-b", .root = "run-b" });
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-w", .run_id = "run-c", .request = prompt });

    const reopened = try hub.open(arena, "memory", .{ .session_id = "session-w", .reopen = true, .withdraw_held = &.{ "run-a", "run-b" } });
    const state = try hub.redeliver(arena, reopened.session_id, reopened.left_open, reopened.withdraw, reopened.state);
    try testing.expectEqual(oxap_types.SessionStatus.queued, state.status);
    try testing.expectEqual(@as(usize, 3), state.redelivered_runs.len);
    const sent = state.redelivered_runs[2].run_id.?;
    const line = try oxap_envelope.serializePayloadAlloc(.{ .session_open_response = state }, arena);
    const listed = try std.fmt.allocPrint(arena, "\"redelivered_runs\":[{{\"previous_run_id\":\"run-a\",\"root_run_id\":\"run-a\",\"withdrawn\":true}},{{\"previous_run_id\":\"run-b2\",\"root_run_id\":\"run-b\",\"withdrawn\":true}},{{\"previous_run_id\":\"run-c\",\"run_id\":\"{s}\",\"root_run_id\":\"run-c\"}}]", .{sent});
    try testing.expect(std.mem.indexOf(u8, line, listed) != null);
    const active = state.active_runs[state.active_runs.len - 1];
    try testing.expectEqualStrings(sent, active.run_id);
    try testing.expectEqual(@as(?u64, 1), active.queue_position);
    const open = try records.runs().openRuns(arena, "session-w");
    try testing.expectEqual(@as(usize, 1), open.len);
    try testing.expectEqualStrings(sent, open[0].run_id);
}

test "a reopen withdrawing an unknown run is refused before any prompt is sent" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var records = run_store.Memory.init(testing.allocator);
    defer records.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = records.runs() });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "session-u" });
    try hub.close(arena, "session-u");
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-u", .run_id = "run-cut" });
    try records.runs().append(.{ .action = .started, .time_ms = 0, .session_id = "session-u", .run_id = "run-cut" });
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-u", .run_id = "run-held", .request = try queuedPrompt(arena, "session-u") });

    var refused: OpenRefusal = .{};
    try testing.expectError(error.UnknownWithdrawal, hub.openReporting(arena, "memory", .{ .session_id = "session-u", .reopen = true, .withdraw_held = &.{"run-cut"} }, &refused));
    try testing.expect(std.mem.indexOf(u8, refused.reason.message, "\"run-cut\"") != null);
    try testing.expectEqual(@as(usize, 0), hub.sessionCount());
    const open = try records.runs().openRuns(arena, "session-u");
    try testing.expectEqual(@as(usize, 2), open.len);
    try testing.expectEqualStrings("run-held", open[1].run_id);
}

test "a reopen withdrawing from a harness that keeps its own queue is refused before the adapter opens" {
    var memory_adapter = memory.Adapter.init(testing.allocator);
    defer memory_adapter.deinit();
    var owning = QueueOwning{ .inner = memory_adapter.adapter() };
    var records = run_store.Memory.init(testing.allocator);
    defer records.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = records.runs() });
    defer hub.deinit();
    try hub.register("memory", owning.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "session-k" });
    try hub.close(arena, "session-k");
    try records.runs().append(.{ .action = .admitted, .time_ms = 0, .session_id = "session-k", .run_id = "run-held", .request = try queuedPrompt(arena, "session-k") });

    var refused: OpenRefusal = .{};
    try testing.expectError(error.UnknownWithdrawal, hub.openReporting(arena, "memory", .{ .session_id = "session-k", .reopen = true, .withdraw_held = &.{"run-held"} }, &refused));
    try testing.expect(std.mem.indexOf(u8, refused.reason.message, "\"run-held\"") != null);
    try testing.expectEqual(@as(usize, 1), owning.opens);
    try testing.expectEqual(@as(usize, 1), (try records.runs().openRuns(arena, "session-k")).len);
}

test "a withdrawal the run file cannot record is not reported withdrawn and is not sent" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var store = UnsettlableRuns{};
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = store.runs() });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "session-f" });
    try hub.close(arena, "session-f");
    store.prompt = try queuedPrompt(arena, "session-f");

    const reopened = try hub.open(arena, "memory", .{ .session_id = "session-f", .reopen = true, .withdraw_held = &.{"run-held"} });
    const state = try hub.redeliver(arena, reopened.session_id, reopened.left_open, reopened.withdraw, reopened.state);
    try testing.expectEqual(@as(usize, 0), state.redelivered_runs.len);
    try testing.expectEqual(@as(usize, 0), state.active_runs.len);
    try testing.expect(state.status != .queued);
    try testing.expectEqual(@as(usize, 0), store.admitted);
}

const UnsettlableRuns = struct {
    prompt: []const u8 = "",
    admitted: usize = 0,

    fn runs(self: *UnsettlableRuns) run_store.Runs {
        return .{ .ctx = self, .vtable = &.{ .append = append, .openRuns = openRuns } };
    }

    fn append(ptr: *anyopaque, record: run_store.Record) anyerror!void {
        const self: *UnsettlableRuns = @ptrCast(@alignCast(ptr));
        if (record.action == .settled) return error.NoSpaceLeft;
        if (record.action == .admitted) self.admitted += 1;
    }

    fn openRuns(ptr: *anyopaque, arena: std.mem.Allocator, _: []const u8) anyerror![]run_store.Open {
        const self: *UnsettlableRuns = @ptrCast(@alignCast(ptr));
        if (self.prompt.len == 0) return &.{};
        return arena.dupe(run_store.Open, &.{.{ .run_id = "run-held", .admitted_ms = 0, .started = false, .request = self.prompt, .root = "run-held" }});
    }
};

test "a settlement the run store cannot write is an error rather than a report" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var store = CutOffRuns{};
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = store.runs() });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "session-full" });
    try hub.close(arena, "session-full");
    const reopened = try hub.open(arena, "memory", .{ .session_id = "session-full", .reopen = true });
    try testing.expectEqual(@as(usize, 1), reopened.interrupted.len);
    try testing.expectError(error.NoSpaceLeft, hub.settleInterrupted(reopened.session_id, reopened.interrupted));
}

const CutOffRuns = struct {
    fn runs(self: *CutOffRuns) run_store.Runs {
        return .{ .ctx = self, .vtable = &.{ .append = append, .openRuns = openRuns } };
    }

    fn append(_: *anyopaque, _: run_store.Record) anyerror!void {
        return error.NoSpaceLeft;
    }

    fn openRuns(_: *anyopaque, arena: std.mem.Allocator, _: []const u8) anyerror![]run_store.Open {
        return arena.dupe(run_store.Open, &.{.{ .run_id = "run-cut", .admitted_ms = 0, .started = true, .request = null, .root = "run-cut" }});
    }
};

test "a reopen is refused when the run store cannot be read" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var unreadable = UnreadableRuns{};
    var hub = Hub.init(testing.allocator, testClock, .{ .runs = unreadable.runs() });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "session-unread" });
    try hub.close(arena, "session-unread");
    try testing.expectError(error.RunStoreUnreadable, hub.open(arena, "memory", .{ .session_id = "session-unread", .reopen = true }));
    try testing.expectEqual(@as(usize, 0), hub.sessionCount());
}

const UnreadableRuns = struct {
    fn runs(self: *UnreadableRuns) run_store.Runs {
        return .{ .ctx = self, .vtable = &.{ .append = append, .openRuns = openRuns } };
    }

    fn append(_: *anyopaque, _: run_store.Record) anyerror!void {}

    fn openRuns(_: *anyopaque, _: std.mem.Allocator, _: []const u8) anyerror![]run_store.Open {
        return error.TornRecord;
    }
};

test "closeSessions settles every session" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const names = try testing.allocator.alloc([]const u8, 3);
    defer {
        for (names) |name| testing.allocator.free(name);
        testing.allocator.free(names);
    }
    for (names, 0..) |*slot, index| {
        const name = try std.fmt.allocPrint(testing.allocator, "sweep-{d}", .{index});
        slot.* = name;
        _ = try hub.open(arena, "memory", .{ .session_id = name });
    }
    try testing.expectEqual(@as(usize, 3), hub.sessionCount());
    const summary = hub.closeSessions();
    try testing.expectEqual(@as(usize, 3), summary.closed);
    try testing.expectEqual(@as(usize, 0), hub.sessionCount());
    for (names) |name| try testing.expectError(error.UnknownSession, hub.state(arena, name));
    try testing.expectEqual(@as(usize, 0), (try hub.sessions(arena)).len);
}

test "the registry refuses a name twice and an unlabelled descriptor" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try testing.expectError(error.AdapterDescriptorUnbound, hub.register("bare", bareAdapter()));
    try hub.register("memory", adapter.adapter());
    try testing.expectError(error.AdapterExists, hub.register("memory", adapter.adapter()));
}

test "the listing carries every registered adapter with its revision" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const listed = try hub.listing(arena);
    try testing.expectEqual(@as(usize, 1), listed.len);
    try testing.expectEqualStrings("memory", listed[0].name);
    try testing.expectEqualStrings(memory.capability_revision, listed[0].revision);
    try testing.expect(!listed[0].failed);
    try testing.expect(listed[0].capabilities != null);
}

test "register hands off its name under allocation failure" {
    try testing.checkAllAllocationFailures(testing.allocator, struct {
        fn attempt(gpa: std.mem.Allocator) !void {
            var adapter = memory.Adapter.init(gpa);
            defer adapter.deinit();
            var hub = Hub.init(gpa, testClock, .{});
            defer hub.deinit();
            try hub.register("memory", adapter.adapter());
        }
    }.attempt, .{});
}

test "open hands off a session, its name and its run under allocation failure" {
    try testing.checkAllAllocationFailures(testing.allocator, struct {
        fn attempt(gpa: std.mem.Allocator) !void {
            var adapter = memory.Adapter.init(gpa);
            defer adapter.deinit();
            var hub = Hub.init(gpa, testClock, .{});
            defer hub.deinit();
            try hub.register("memory", adapter.adapter());
            var scratch = std.heap.ArenaAllocator.init(gpa);
            defer scratch.deinit();
            _ = try hub.open(scratch.allocator(), "memory", .{ .session_id = "owned" });
        }
    }.attempt, .{});
    try testing.checkAllAllocationFailures(testing.allocator, struct {
        fn attempt(gpa: std.mem.Allocator) !void {
            var adapter = memory.Adapter.init(gpa);
            defer adapter.deinit();
            var hub = Hub.init(gpa, testClock, .{});
            defer hub.deinit();
            try hub.register("memory", adapter.adapter());
            var scratch = std.heap.ArenaAllocator.init(gpa);
            defer scratch.deinit();
            _ = try hub.open(scratch.allocator(), "memory", .{ .session_id = "subscribing", .subscribe = true });
        }
    }.attempt, .{});
}

test "subscribe, replay and pump hand off their queues under allocation failure" {
    try testing.checkAllAllocationFailures(std.heap.smp_allocator, struct {
        fn attempt(gpa: std.mem.Allocator) !void {
            var adapter = memory.Adapter.init(gpa);
            defer adapter.deinit();
            var hub = Hub.init(gpa, testClock, .{ .stream_queue = 4, .journal_capacity = 4 });
            defer hub.deinit();
            try hub.register("memory", adapter.adapter());
            var scratch = std.heap.ArenaAllocator.init(gpa);
            defer scratch.deinit();
            const arena = scratch.allocator();
            const opened = try hub.open(arena, "memory", .{ .session_id = "fanout" });
            _ = try hub.subscribe(arena, opened.session_id, .{});
            const request = try submitFor(arena, "fanout");
            _ = try hub.submit(arena, "fanout", &request, "");
            try hub.pump(gpa, 0);
        }
    }.attempt, .{});
    try testing.checkAllAllocationFailures(std.heap.smp_allocator, struct {
        fn attempt(gpa: std.mem.Allocator) !void {
            var adapter = memory.Adapter.init(gpa);
            defer adapter.deinit();
            var hub = Hub.init(gpa, testClock, .{ .stream_queue = 4, .journal_capacity = 4 });
            defer hub.deinit();
            try hub.register("memory", adapter.adapter());
            var scratch = std.heap.ArenaAllocator.init(gpa);
            defer scratch.deinit();
            const arena = scratch.allocator();
            const opened = try hub.open(arena, "memory", .{ .session_id = "replayed" });
            const request = try submitFor(arena, "replayed");
            _ = try hub.submit(arena, "replayed", &request, "");
            try hub.pump(gpa, 0);
            _ = try hub.subscribe(arena, opened.session_id, .{ .run_id = "run-1", .after = 0 });
        }
    }.attempt, .{});
}

test "hold, listing and sessions hand off under allocation failure" {
    try testing.checkAllAllocationFailures(testing.allocator, struct {
        fn attempt(gpa: std.mem.Allocator) !void {
            var adapter = memory.Adapter.init(gpa);
            defer adapter.deinit();
            var hub = Hub.init(gpa, testClock, .{});
            defer hub.deinit();
            try hub.register("memory", adapter.adapter());
            var scratch = std.heap.ArenaAllocator.init(gpa);
            defer scratch.deinit();
            const arena = scratch.allocator();
            _ = try hub.listing(arena);
            const opened = try hub.open(arena, "memory", .{ .session_id = "held" });
            _ = try hub.hold(arena, opened.session_id);
            hub.expireHolds();
            _ = try hub.sessions(arena);
            _ = try hub.names(arena);
        }
    }.attempt, .{});
}

const Scripted = struct {
    run: []const u8,
    sequence: u64,
    line: []const u8,
};

const Flaky = struct {
    allocator: std.mem.Allocator,
    lister_revision: []const u8 = "lister-v9",
    saw_metadata: ?std.json.Value = null,
    saw_tools: ?[]const u8 = null,
    saw_reopen: bool = false,
    live_job: bool = false,
    retained_task: bool = false,
    reasoning: ?[]const u8 = null,
    policy: ?[]const u8 = null,
    saw_reasoning: ?[]const u8 = null,
    saw_policy: ?[]const u8 = null,
    keep: std.heap.ArenaAllocator = undefined,
    session: contract.Session = undefined,
    owned_id: []const u8 = "",
    closes: usize = 0,
    cancels: usize = 0,
    emit_line: ?[]const u8 = null,
    script: [8]?Scripted = .{ null, null, null, null, null, null, null, null },
    script_len: usize = 0,
    active_run: []const u8 = "",
    fail_drain: bool = true,
    fail_pump: bool = false,
    failed_run: []const u8 = "",
    failed_overflow: bool = false,
    read_end: ?std.posix.fd_t = null,
    child: ?*process.Transport = null,
    write_end: ?std.posix.fd_t = null,
    waits: [8]u64 = .{ 0, 0, 0, 0, 0, 0, 0, 0 },
    wait_len: usize = 0,
    reported: bool = true,
    features: []const contract.Feature = &.{},
    default_reasoning: ?[]const u8 = null,

    fn adapter(self: *Flaky) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = flakyFeaturesProbe, .open = flakyOpen } };
    }
};

fn flakyModels(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.ModelsRequest, refusal: *contract.Refusal) contract.Failure!contract.Catalog {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    _ = refusal;
    const models = try arena.dupe(oxap_types.ModelDescriptor, &.{.{ .id = "flaky-model", .default = true }});
    return .{ .revision = self.lister_revision, .response = .{
        .session_id = request.session_id,
        .current_model_id = "flaky-model",
        .models = models,
    } };
}

fn flakyTools(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.ToolsListRequest, refusal: *contract.Refusal) contract.Failure!contract.ToolSet {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    _ = refusal;
    _ = arena;
    return .{ .revision = self.lister_revision, .response = .{ .session_id = request.session_id } };
}

fn flakyDescriptor() contract.Descriptor {
    return .{
        .endpoint = .{ .id = "flaky", .name = "Flaky", .version = "0.1", .adapter = "script" },
        .capability_revision = "flaky-v1",
        .features = &.{},
    };
}

fn flakyProbe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
    _ = ptr;
    _ = refusal;
    return flakyDescriptor();
}

fn flakyFeaturesProbe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    _ = refusal;
    var described = flakyDescriptor();
    described.features = self.features;
    return described;
}

fn flakyUpdateSettings(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.SessionSettingsUpdateRequest, refusal: *contract.Refusal) contract.Failure!contract.Updated {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    const previous_reasoning = self.reasoning;
    const previous_policy = self.policy;
    if (request.reasoning_level) |level| self.reasoning = try self.keep.allocator().dupe(u8, level);
    if (request.compaction_policy_json) |policy| self.policy = try self.keep.allocator().dupe(u8, policy);
    return .{
        .response = .{ .session_id = request.session_id, .reasoning_level = self.reasoning, .compaction_policy_json = self.policy, .previous_reasoning_level = previous_reasoning, .previous_compaction_policy_json = previous_policy },
        .state = try flakyState(ptr, arena, refusal),
    };
}

fn flakyOpen(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    _ = arena;
    _ = refusal;
    self.saw_metadata = request.metadata;
    self.saw_tools = request.tools_json;
    self.saw_reopen = request.reopen;
    self.saw_reasoning = request.reasoning_level;
    self.saw_policy = request.compaction_policy_json;
    self.reasoning = request.reasoning_level orelse self.default_reasoning;
    self.policy = request.compaction_policy_json;
    const id = try self.keep.allocator().dupe(u8, if (request.session_id.len > 0) request.session_id else "flaky");
    self.session = .{ .ptr = self, .vtable = &.{
        .id = flakyId,
        .state = flakyState,
        .submit = flakySubmit,
        .resolve = flakyResolve,
        .cancel = flakyCancel,
        .pump = flakyPump,
        .drain = flakyDrain,
        .drain_mixed = flakyDrain,
        .activity = flakyActivity,
        .close = flakyClose,
        .readable = flakyReadable,
        .models = flakyModels,
        .tools = flakyTools,
        .stream_failure = flakyStreamFailure,
        .live_work = flakyLiveWork,
        .retained_tasks = flakyRetainedTasks,
        .update_settings = flakyUpdateSettings,
    } };
    self.owned_id = id;
    return self.session;
}

fn flakyLiveWork(ptr: *anyopaque) bool {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    return self.live_job;
}

fn flakyRetainedTasks(ptr: *anyopaque) bool {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    return self.retained_task;
}

fn flakyReadable(ptr: *anyopaque) ?std.Io.File.Handle {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    if (!self.reported) return null;
    if (self.child) |child| return child.readable();
    return self.read_end;
}

fn flakyId(ptr: *anyopaque) []const u8 {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    return self.owned_id;
}

fn flakyState(ptr: *anyopaque, arena: std.mem.Allocator, refusal: *contract.Refusal) contract.Failure!oxap_types.SessionState {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    _ = refusal;
    if (self.active_run.len == 0) return .{ .session_id = try arena.dupe(u8, self.owned_id), .status = .idle, .reasoning_level = self.reasoning, .compaction_policy_json = self.policy };
    const run = try arena.dupe(u8, self.active_run);
    const runs = try arena.alloc(oxap_types.ActiveRun, 1);
    runs[0] = .{ .run_id = run, .status = .running, .relationship = "primary" };
    return .{
        .session_id = try arena.dupe(u8, self.owned_id),
        .status = .running,
        .active_run_id = run,
        .active_runs = runs,
    };
}

fn flakySubmit(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
    _ = envelope_id;
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    _ = request;
    _ = refusal;
    return .{ .session_id = try arena.dupe(u8, self.owned_id), .accepted = true, .submission_id = try arena.dupe(u8, "s1"), .requested_delivery = .auto, .effective_delivery = .start, .admission = .started, .run_id = try arena.dupe(u8, "run-1"), .status = .running };
}

fn flakyResolve(ptr: *anyopaque, arena: std.mem.Allocator, resolution: contract.Resolution, refusal: *contract.Refusal) contract.Failure!void {
    _ = ptr;
    _ = arena;
    _ = resolution;
    _ = refusal;
}

fn flakyCancel(ptr: *anyopaque, arena: std.mem.Allocator, run_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.RunCancelResponse {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    _ = refusal;
    self.cancels += 1;
    return .{ .session_id = try arena.dupe(u8, self.owned_id), .run_id = try arena.dupe(u8, run_id), .accepted = true, .status = .cancelling };
}

fn flakyPump(ptr: *anyopaque, wait_ns: u64) contract.Failure!bool {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    if (self.wait_len < self.waits.len) {
        self.waits[self.wait_len] = wait_ns;
        self.wait_len += 1;
    }
    if (self.fail_pump) return error.BackendFailed;
    const child = self.child orelse return false;
    const arrived = if (child.poll(wait_ns)) |polled| polled != .quiet else |_| true;
    if (arrived and self.emit_line == null) {
        self.emit_line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"content.delta\",\"id\":\"a1\"}";
        self.child = null;
    }
    return arrived;
}

fn flakyDrain(ptr: *anyopaque, allocator: std.mem.Allocator, out: *std.ArrayList(contract.Event)) contract.Failure!void {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    if (self.fail_drain) return error.BackendFailed;
    if (self.script_len > 0) {
        for (self.script[0..self.script_len]) |entry_point| {
            const item = entry_point.?;
            const copied = try allocator.dupe(u8, item.line);
            const run = try allocator.dupe(u8, item.run);
            try out.append(allocator, .{ .line = copied, .run_id = run, .sequence = item.sequence });
        }
        self.script_len = 0;
        return;
    }
    const line = self.emit_line orelse return;
    self.emit_line = null;
    const copied = try allocator.dupe(u8, line);
    const run = try allocator.dupe(u8, "run-1");
    try out.append(allocator, .{ .line = copied, .run_id = run, .sequence = 1 });
}

fn flakyStreamFailure(ptr: *anyopaque) ?contract.StreamFailure {
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    if (self.failed_run.len == 0) return null;
    return .{ .run_id = self.failed_run, .overflow = self.failed_overflow };
}

fn flakyActivity(ptr: *anyopaque) contract.Activity {
    _ = ptr;
    return .idle;
}

fn flakyClose(ptr: *anyopaque, force: bool) contract.Failure!void {
    _ = force;
    const self: *Flaky = @ptrCast(@alignCast(ptr));
    self.closes += 1;
}

const Stubborn = struct {
    session_id: []const u8 = "stubborn",
    settle_after: usize = 0,
    running: bool = true,
    state_ns: u64 = 0,
    cancels: usize = 0,
    closes: usize = 0,
    refusals: usize = 0,
    torn_down: usize = 0,
    pumped_ns: u64 = 0,
    waits: [8]u64 = .{ 0, 0, 0, 0, 0, 0, 0, 0 },
    wait_len: usize = 0,

    fn adapter(self: *Stubborn) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = flakyProbe, .open = stubbornOpen } };
    }
};

fn stubbornOpen(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
    const self: *Stubborn = @ptrCast(@alignCast(ptr));
    _ = arena;
    _ = request;
    _ = refusal;
    self.running = true;
    return .{ .ptr = self, .vtable = &.{
        .id = stubbornId,
        .state = stubbornState,
        .submit = stubbornSubmit,
        .resolve = flakyResolve,
        .cancel = stubbornCancel,
        .pump = stubbornPump,
        .drain = stubbornDrain,
        .activity = stubbornActivity,
        .close = stubbornClose,
    } };
}

fn stubbornId(ptr: *anyopaque) []const u8 {
    const self: *Stubborn = @ptrCast(@alignCast(ptr));
    return self.session_id;
}

fn stubbornState(ptr: *anyopaque, arena: std.mem.Allocator, refusal: *contract.Refusal) contract.Failure!oxap_types.SessionState {
    const self: *Stubborn = @ptrCast(@alignCast(ptr));
    _ = refusal;
    if (self.state_ns > 0) tick(self.state_ns);
    const session_id = try arena.dupe(u8, self.session_id);
    if (!self.running) return .{ .session_id = session_id, .status = .idle };
    const run = try arena.dupe(u8, "run-1");
    const runs = try arena.dupe(oxap_types.ActiveRun, &.{.{ .run_id = run, .status = .running, .relationship = "primary" }});
    return .{ .session_id = session_id, .status = .running, .active_run_id = run, .active_runs = runs };
}

fn stubbornSubmit(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
    _ = envelope_id;
    const self: *Stubborn = @ptrCast(@alignCast(ptr));
    _ = request;
    _ = refusal;
    self.running = true;
    const session_id = try arena.dupe(u8, self.session_id);
    const submission_id = try arena.dupe(u8, "s1");
    const run_id = try arena.dupe(u8, "run-1");
    return .{
        .session_id = session_id,
        .accepted = true,
        .submission_id = submission_id,
        .requested_delivery = .auto,
        .effective_delivery = .start,
        .admission = .started,
        .run_id = run_id,
        .status = .running,
    };
}

fn stubbornCancel(ptr: *anyopaque, arena: std.mem.Allocator, run_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.RunCancelResponse {
    const self: *Stubborn = @ptrCast(@alignCast(ptr));
    _ = refusal;
    self.cancels += 1;
    if (self.settle_after == 0) self.running = false else self.settle_after -= 1;
    const session_id = try arena.dupe(u8, self.session_id);
    const named = try arena.dupe(u8, run_id);
    return .{ .session_id = session_id, .run_id = named, .accepted = true, .status = .cancelling };
}

fn stubbornPump(ptr: *anyopaque, wait_ns: u64) contract.Failure!bool {
    const self: *Stubborn = @ptrCast(@alignCast(ptr));
    self.pumped_ns += wait_ns;
    if (self.wait_len < self.waits.len) {
        self.waits[self.wait_len] = wait_ns;
        self.wait_len += 1;
    }
    tick(wait_ns);
    return false;
}

fn stubbornDrain(ptr: *anyopaque, allocator: std.mem.Allocator, out: *std.ArrayList(contract.Event)) contract.Failure!void {
    _ = ptr;
    _ = allocator;
    _ = out;
}

fn stubbornActivity(ptr: *anyopaque) contract.Activity {
    const self: *Stubborn = @ptrCast(@alignCast(ptr));
    return if (self.running) .running else .idle;
}

fn stubbornClose(ptr: *anyopaque, force: bool) contract.Failure!void {
    const self: *Stubborn = @ptrCast(@alignCast(ptr));
    if (!force and self.running) {
        self.refusals += 1;
        return error.RunActive;
    }
    if (force) {
        self.torn_down += 1;
        return;
    }
    self.closes += 1;
}

test "a close that refuses while a run is live is retried through a cancel until it lands" {
    var stubborn = Stubborn{ .session_id = "held", .settle_after = 1 };
    var hub = Hub.init(testing.allocator, testClock, .{ .shutdown_ns = 60 * std.time.ns_per_s });
    defer hub.deinit();
    try hub.register("stubborn", stubborn.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "stubborn", .{ .session_id = "held" });

    const summary = hub.closeSessions();
    try testing.expect(summary.clean());
    try testing.expectEqual(@as(usize, 1), summary.closed);
    try testing.expectEqual(@as(usize, 2), stubborn.cancels);
    try testing.expectEqual(@as(usize, 1), stubborn.refusals);
    try testing.expectEqual(@as(usize, 1), stubborn.closes);
    try testing.expectEqual(@as(usize, 0), stubborn.torn_down);
    try testing.expect(stubborn.waits[0] == close_retry_wait_ns);
    try testing.expectEqual(@as(usize, 0), hub.sessionCount());
    try testing.expectError(error.UnknownSession, hub.state(arena, opened.session_id));
}

test "a close that never stops refusing is given the attempts the draft names, and the session is torn down rather than left behind" {
    var stubborn = Stubborn{ .session_id = "wedged", .settle_after = std.math.maxInt(usize) };
    var hub = Hub.init(testing.allocator, testClock, .{ .shutdown_ns = 60 * std.time.ns_per_s });
    defer hub.deinit();
    try hub.register("stubborn", stubborn.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "stubborn", .{ .session_id = "wedged" });

    const summary = hub.closeSessions();
    try testing.expect(!summary.clean());
    try testing.expectEqual(@as(usize, 1), summary.refused);
    try testing.expectEqual(@as(usize, 0), summary.unattempted);
    try testing.expectEqual(@as(usize, 0), summary.closed);
    try testing.expectEqual(close_attempts, stubborn.refusals);
    try testing.expectEqual(@as(usize, 0), stubborn.closes);
    try testing.expectEqual(@as(usize, 1), stubborn.torn_down);
    try testing.expectEqual(@as(usize, 0), hub.sessionCount());
}

test "one wedged session is given a share of the window, and the session beside it is still closed" {
    var stubborn = Stubborn{ .session_id = "wedged", .settle_after = std.math.maxInt(usize) };
    var settles = memory.Adapter.init(testing.allocator);
    defer settles.deinit();
    const window = 50 * std.time.ns_per_ms;
    var hub = Hub.init(testing.allocator, testClock, .{ .shutdown_ns = window });
    defer hub.deinit();
    try hub.register("stubborn", stubborn.adapter());
    try hub.register("memory", settles.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "stubborn", .{ .session_id = "wedged" });
    _ = try hub.open(arena, "memory", .{ .session_id = "settles" });

    const summary = hub.closeSessions();
    try testing.expectEqual(@as(usize, 2), summary.sessions);
    try testing.expectEqual(@as(usize, 1), summary.closed);
    try testing.expectEqual(@as(usize, 1), summary.refused);
    try testing.expectEqual(@as(usize, 0), summary.unattempted);
    try testing.expectEqual(@as(usize, close_attempts - 1), summary.refused_attempts);
    try testing.expectEqual(@as(usize, 0), hub.sessionCount());
    try testing.expectError(error.UnknownSession, hub.state(arena, "settles"));
    try testing.expectEqual(window / 2, stubborn.pumped_ns);
    try testing.expectEqual(@as(u64, @intCast(window / 2)), stubborn.waits[0]);
    try testing.expect(stubborn.pumped_ns > 0);
}

test "the sweep waits no longer than the window it was given" {
    var stubborn = Stubborn{ .session_id = "wedged", .settle_after = std.math.maxInt(usize) };
    const window = 50 * std.time.ns_per_ms;
    var hub = Hub.init(testing.allocator, testClock, .{ .shutdown_ns = window });
    defer hub.deinit();
    try hub.register("stubborn", stubborn.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "stubborn", .{ .session_id = "wedged" });

    const summary = hub.closeSessions();
    try testing.expect(!summary.clean());
    try testing.expect(stubborn.refusals < close_attempts);
    try testing.expectEqual(window, stubborn.pumped_ns);
    try testing.expectEqual(@as(usize, 0), hub.sessionCount());
}

test "a session whose own state call overruns its share leaves the rest unattempted, and the sweep says so" {
    var overrunning = Stubborn{ .session_id = "slow", .settle_after = std.math.maxInt(usize), .state_ns = 60 * std.time.ns_per_ms };
    var settles = memory.Adapter.init(testing.allocator);
    defer settles.deinit();
    const window = 50 * std.time.ns_per_ms;
    var hub = Hub.init(testing.allocator, testClock, .{ .shutdown_ns = window });
    defer hub.deinit();
    try hub.register("slow", overrunning.adapter());
    try hub.register("memory", settles.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "slow", .{ .session_id = "slow" });
    _ = try hub.open(arena, "memory", .{ .session_id = "settles" });

    const summary = hub.closeSessions();
    try testing.expectEqual(@as(usize, 2), summary.sessions);
    try testing.expectEqual(@as(usize, 1), summary.refused);
    try testing.expectEqual(@as(usize, 0), summary.closed);
    try testing.expectEqual(@as(usize, 1), summary.unattempted);
    try testing.expectEqual(@as(usize, 2), summary.closed + summary.refused + summary.unattempted);
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());
}

test "a session whose stream fails is ended, its subscribers told, and its child kept" {
    var flaky = Flaky{ .allocator = testing.allocator };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "flaky", .{ .session_id = "doomed" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.stream_failed, subscription.ending);
    try testing.expectEqual(@as(usize, 0), flaky.closes);
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());
    const still = try hub.state(arena, "doomed");
    try testing.expectEqualStrings("doomed", still.session_id);
    try hub.close(arena, "doomed");
    try testing.expectEqual(@as(usize, 1), flaky.closes);
}

test "a session that reports a handle is waited on, and handed no wait of its own" {
    if (comptime !pollable) return error.SkipZigTest;
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    const ends = try compat.stdio.pipe();
    defer compat.stdio.close(ends[0]);
    defer compat.stdio.close(ends[1]);
    flaky.read_end = ends[0].handle;
    flaky.write_end = ends[1].handle;

    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 64 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "flaky", .{ .session_id = "readable" });
    try testing.expectEqual(@as(?std.Io.File.Handle, ends[0].handle), Hub.handleOf(&hub.entries.items[0]));
    try testing.expectEqualStrings("readable", opened.session_id);

    try hub.pump(testing.allocator, 250 * std.time.ns_per_ms);
    try testing.expectEqual(@as(usize, 1), flaky.wait_len);
    try testing.expectEqual(@as(u64, 0), flaky.waits[0]);
}

test "idle sessions add no per-session delay, however many there are" {
    if (comptime !pollable) return error.SkipZigTest;
    var idle: [6]Flaky = undefined;
    const ends = try compat.stdio.pipe();
    defer compat.stdio.close(ends[0]);
    defer compat.stdio.close(ends[1]);
    for (0..idle.len) |index| {
        idle[index] = .{ .allocator = testing.allocator, .fail_drain = false, .read_end = ends[0].handle, .write_end = ends[1].handle };
        idle[index].keep = std.heap.ArenaAllocator.init(testing.allocator);
    }
    defer for (0..idle.len) |index| idle[index].keep.deinit();

    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 64 });
    defer hub.deinit();
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    for (0..idle.len) |index| {
        const one = &idle[index];
        var name_buf: [8]u8 = undefined;
        const name = try std.fmt.bufPrint(&name_buf, "idle-{d}", .{index});
        try hub.register(name, one.adapter());
        _ = try hub.open(arena, name, .{ .session_id = name });
    }
    try testing.expectEqual(@as(usize, 6), hub.sessionCount());

    try hub.pump(testing.allocator, 40 * std.time.ns_per_ms);
    for (0..idle.len) |index| {
        const one = &idle[index];
        try testing.expectEqual(@as(usize, 1), one.wait_len);
        try testing.expectEqual(@as(u64, 0), one.waits[0]);
    }
}

test "one silent child does not hold back another session's events" {
    if (comptime !pollable) return error.SkipZigTest;
    const quiet_ends = try compat.stdio.pipe();
    defer compat.stdio.close(quiet_ends[0]);
    defer compat.stdio.close(quiet_ends[1]);
    var quiet = Flaky{ .allocator = testing.allocator, .fail_drain = false, .read_end = quiet_ends[0].handle, .write_end = quiet_ends[1].handle };
    quiet.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer quiet.keep.deinit();

    const busy_ends = try compat.stdio.pipe();
    defer compat.stdio.close(busy_ends[0]);
    defer compat.stdio.close(busy_ends[1]);
    var busy = Flaky{ .allocator = testing.allocator, .fail_drain = false, .read_end = busy_ends[0].handle, .write_end = busy_ends[1].handle };
    busy.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer busy.keep.deinit();

    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 64 });
    defer hub.deinit();
    try hub.register("quiet", quiet.adapter());
    try hub.register("busy", busy.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    _ = try hub.open(arena, "quiet", .{ .session_id = "waiting" });
    const opened = try hub.open(arena, "busy", .{ .session_id = "talking" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    busy.script[0] = .{ .run = "run-1", .sequence = 1, .line = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"type\":\"content.delta\",\"id\":\"a1\"}" };
    busy.script_len = 1;
    try compat.stdio.writeAll(busy_ends[1], "x");

    try hub.pump(testing.allocator, 40 * std.time.ns_per_ms);
    const first = subscription.next().?;
    try testing.expectEqual(@as(u64, 1), first.sequence);
    for ([_]*Flaky{ &quiet, &busy }) |one| {
        try testing.expect(one.wait_len >= 1);
        for (one.waits[0..one.wait_len]) |wait| try testing.expectEqual(@as(u64, 0), wait);
    }
}

const windows_shell = "C:\\Windows\\System32\\cmd.exe";
const windows_ping = "C:\\Windows\\System32\\PING.EXE";

fn windowsChild(script: []const u8) !*process.Transport {
    return process.Transport.open(testing.allocator, .{
        .executable = windows_shell,
        .args = &.{ "/c", script },
        .environment = &.{"SystemRoot=C:\\Windows"},
        .exit_grace_ns = 100 * std.time.ns_per_ms,
    });
}

test "on Windows one silent child does not hold back another child's output for its share of the wait" {
    if (comptime pollable) return error.SkipZigTest;
    const silent = try windowsChild(windows_ping ++ " -n 30 127.0.0.1 >nul");
    defer silent.deinit();
    const talking = try windowsChild(windows_ping ++ " -n 2 127.0.0.1 >nul & echo ready");
    defer talking.deinit();

    var quiet = Flaky{ .allocator = testing.allocator, .fail_drain = false, .child = silent };
    quiet.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer quiet.keep.deinit();
    var busy = Flaky{ .allocator = testing.allocator, .fail_drain = false, .child = talking };
    busy.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer busy.keep.deinit();

    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 64 });
    defer hub.deinit();
    try hub.register("quiet", quiet.adapter());
    try hub.register("busy", busy.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "quiet", .{ .session_id = "waiting" });
    const opened = try hub.open(arena, "busy", .{ .session_id = "talking" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});

    const started = std.Io.Clock.awake.now(testing.io);
    var delivered = false;
    while (!delivered and started.durationTo(std.Io.Clock.awake.now(testing.io)).toSeconds() < 20) {
        try hub.pump(testing.allocator, 10 * std.time.ns_per_s);
        delivered = subscription.next() != null;
    }
    const elapsed = started.durationTo(std.Io.Clock.awake.now(testing.io));
    try testing.expect(delivered);
    try testing.expect(elapsed.toMilliseconds() < 4000);
}

test "a handle-less session keeps the timed pump beside one that reports a handle" {
    if (comptime !pollable) return error.SkipZigTest;
    var waiting = Flaky{ .allocator = testing.allocator, .fail_drain = false };
    waiting.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer waiting.keep.deinit();
    const ends = try compat.stdio.pipe();
    defer compat.stdio.close(ends[0]);
    defer compat.stdio.close(ends[1]);
    waiting.read_end = ends[0].handle;
    waiting.write_end = ends[1].handle;

    var silent = Flaky{ .allocator = testing.allocator, .fail_drain = false, .reported = false };
    silent.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer silent.keep.deinit();

    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 64 });
    defer hub.deinit();
    try hub.register("waiting", waiting.adapter());
    try hub.register("silent", silent.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    _ = try hub.open(arena, "waiting", .{ .session_id = "polled" });
    _ = try hub.open(arena, "silent", .{ .session_id = "untimed" });

    try hub.pump(testing.allocator, 40 * std.time.ns_per_ms);
    try testing.expectEqual(@as(usize, 1), waiting.wait_len);
    try testing.expectEqual(@as(u64, 0), waiting.waits[0]);
    try testing.expectEqual(@as(usize, 1), silent.wait_len);
    try testing.expect(silent.waits[0] > 0);
}

test "a session that reports no handle keeps the timed pump" {
    var flaky = Flaky{ .allocator = testing.allocator, .fail_drain = false, .reported = false };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();

    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 8, .journal_capacity = 64 });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    _ = try hub.open(arena, "flaky", .{ .session_id = "timed" });
    try testing.expectEqual(@as(?std.Io.File.Handle, null), Hub.handleOf(&hub.entries.items[0]));

    try hub.pump(testing.allocator, 20 * std.time.ns_per_ms);
    try testing.expectEqual(@as(usize, 1), flaky.wait_len);
    try testing.expect(flaky.waits[0] > 0);
}

test "the subscriber count has its own bound, not the mailbox depth" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 2, .max_subscriptions = 3 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "memory", .{ .session_id = "many" });
    _ = try hub.subscribe(arena, opened.session_id, .{});
    _ = try hub.subscribe(arena, opened.session_id, .{});
    _ = try hub.subscribe(arena, opened.session_id, .{});
    try testing.expectError(error.SubscriptionFull, hub.subscribe(arena, opened.session_id, .{}));
}

test "a subscription holds its ceiling slot past a terminal until it is closed" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .max_subscriptions = 1, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "ceiling" });
    const first = try hub.subscribe(arena, opened.session_id, .{});
    const request = try submitFor(arena, "ceiling");
    const started = try hub.submit(arena, "ceiling", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "ceiling", started.run_id.?);
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 1), hub.entries.items[0].subscribers.items.len);
    try testing.expectError(error.SubscriptionFull, hub.subscribe(arena, opened.session_id, .{}));

    while (first.next()) |_| {}
    try testing.expectEqual(Ending.open, first.ending);
    try testing.expectError(error.SubscriptionFull, hub.subscribe(arena, opened.session_id, .{}));

    first.close();
    try testing.expectEqual(@as(usize, 0), hub.entries.items[0].subscribers.items.len);
    _ = try hub.subscribe(arena, opened.session_id, .{});
    try testing.expectEqual(@as(usize, 1), hub.entries.items[0].subscribers.items.len);
}

test "a subscription keeps its handle until close, and close reclaims it" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 256, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "handle" });
    const ended = try hub.subscribe(arena, opened.session_id, .{});
    const request = try submitFor(arena, "handle");
    const started = try hub.submit(arena, "handle", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "handle", started.run_id.?);
    try hub.pump(testing.allocator, 0);
    while (ended.next()) |_| {}
    try testing.expectEqual(Ending.open, ended.ending);
    try testing.expectEqual(@as(usize, 1), hub.entries.items[0].subscribers.items.len);
    try testing.expectEqual(@as(usize, 1), hub.subscriptions.items.len);

    ended.close();
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(@as(usize, 0), hub.subscriptions.items.len);
}

test "a replay that already lost events never takes a ceiling slot" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 2, .max_subscriptions = 1, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "replayed-slot" });
    const request = try submitFor(arena, "replayed-slot");
    const started = try hub.submit(arena, "replayed-slot", &request, "");
    try hub.pump(testing.allocator, 0);
    _ = try hub.cancel(arena, "replayed-slot", started.run_id.?);
    try hub.pump(testing.allocator, 0);

    const replayed = try hub.subscribe(arena, opened.session_id, .{ .run_id = started.run_id.?, .after = 0 });
    try testing.expectEqual(Ending.overflow, replayed.ending);
    try testing.expectEqual(@as(usize, 0), hub.entries.items[0].subscribers.items.len);
    _ = try hub.subscribe(arena, opened.session_id, .{});
    try testing.expectEqual(@as(usize, 1), hub.entries.items[0].subscribers.items.len);
}

test "a hub with no subscriber bound takes any number of them" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 2 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "memory", .{ .session_id = "unbounded" });
    for (0..100) |_| _ = try hub.subscribe(arena, opened.session_id, .{});
}

test "an overflow cursor survives the mailbox being drained across a run boundary" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .stream_queue = 4, .journal_capacity = 256 });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();

    const opened = try hub.open(arena, "memory", .{ .session_id = "spanning" });
    const subscription = try hub.subscribe(arena, opened.session_id, .{});
    const first = try submitFor(arena, "spanning");
    _ = try hub.submit(arena, "spanning", &first, "");
    try hub.pump(testing.allocator, 0);
    const read = subscription.next().?;
    const expected_run = try testing.allocator.dupe(u8, read.run_id);
    defer testing.allocator.free(expected_run);
    try testing.expectEqualStrings("run-1", expected_run);

    _ = try hub.cancel(arena, "spanning", "run-1");
    const second = try submitFor(arena, "spanning");
    const admitted = try hub.submit(arena, "spanning", &second, "");
    try hub.pump(testing.allocator, 0);
    try testing.expectEqual(Ending.overflow, subscription.ending);
    while (subscription.next()) |_| {}
    try testing.expectEqualStrings("run-1", expected_run);
    try testing.expectEqualStrings(admitted.run_id.?, subscription.overflow_run);
    try testing.expectEqual(@as(u64, 0), subscription.overflow_sequence);
}

const fading_descriptor = contract.Descriptor{
    .endpoint = .{ .id = "fading", .name = "Fading", .version = "0.1", .adapter = "script" },
    .capability_revision = "fading-v1",
    .features = &.{},
};

var fading_registered: bool = false;

fn fadingAdapter(state: *bool) contract.Adapter {
    return .{ .ptr = @ptrCast(@constCast(state)), .vtable = &.{ .probe = fadingProbe, .open = fadingOpen } };
}

fn fadingProbe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
    const state: *bool = @ptrCast(@alignCast(ptr));
    _ = refusal;
    defer state.* = true;
    if (state.*) return .{ .endpoint = fading_descriptor.endpoint, .capability_revision = "", .features = &.{} };
    return fading_descriptor;
}

fn fadingOpen(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
    _ = ptr;
    _ = arena;
    _ = request;
    _ = refusal;
    return error.Unavailable;
}

const bare_descriptor = contract.Descriptor{
    .endpoint = .{ .id = "bare", .name = "Bare", .version = "0.1", .adapter = "script" },
    .capability_revision = "",
    .features = &.{},
};

fn bareAdapter() contract.Adapter {
    return .{ .ptr = @ptrCast(@constCast(&bare_descriptor)), .vtable = &.{ .probe = bareProbe, .open = bareOpen } };
}

fn bareProbe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
    _ = ptr;
    _ = refusal;
    return bare_descriptor;
}

fn bareOpen(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
    _ = ptr;
    _ = arena;
    _ = request;
    _ = refusal;
    return error.Unavailable;
}

test "an open adopting a native id hands the adapter that id without any binding, and holds nothing when the harness cannot load it" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var native = NativeMemory{ .inner = &inner };
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("native", native.adapter());
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    try testing.expectError(error.UnsupportedFeature, hub.open(arena_state.allocator(), "native", .{ .reopen = true, .adopt_native_id = "thread-from-elsewhere" }));
    try testing.expectEqualStrings("thread-from-elsewhere", native.handed);
    try testing.expectEqual(@as(usize, 0), hub.sessionCount());
}

test "a closed session reopens through the hub once, and a reopen of a live or unknown session is refused" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    _ = try hub.open(arena, "memory", .{ .session_id = "kept" });
    try hub.close(arena, "kept");
    const reopened = try hub.open(arena, "memory", .{ .session_id = "kept", .reopen = true });
    try testing.expect(reopened.state.recovered);
    try testing.expectError(error.SessionExists, hub.open(arena, "memory", .{ .session_id = "kept", .reopen = true }));
    try testing.expectError(error.UnknownSession, hub.open(arena, "memory", .{ .session_id = "ghost", .reopen = true }));
}

const NativeMemory = struct {
    inner: *memory.Adapter,
    handed: []const u8 = "",
    handed_adopted: bool = false,
    loads_any: bool = false,
    session_vtable: contract.Session.VTable = undefined,

    fn adapter(self: *NativeMemory) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = open } };
    }

    fn probe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
        const self: *NativeMemory = @ptrCast(@alignCast(ptr));
        return self.inner.adapter().probe(refusal);
    }

    fn open(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
        const self: *NativeMemory = @ptrCast(@alignCast(ptr));
        self.handed = try arena.dupe(u8, request.native_session_id);
        self.handed_adopted = request.adopted;
        var forwarded = request;
        if (self.loads_any) forwarded = .{ .participant = request.participant };
        const session = try self.inner.adapter().open(arena, forwarded, refusal);
        self.session_vtable = session.vtable.*;
        self.session_vtable.native_id = nativeThread;
        return .{ .ptr = session.ptr, .vtable = &self.session_vtable };
    }

    fn nativeThread(ptr: *anyopaque) []const u8 {
        _ = ptr;
        return "native-thread";
    }
};

test "a reopen hands the adapter the native id its open recorded, and only under the adapter that opened it" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var native = NativeMemory{ .inner = &inner };
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("native", native.adapter());
    try hub.register("memory", inner.adapter());
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    _ = try hub.open(arena, "native", .{ .session_id = "kept" });
    try testing.expectEqualStrings("", native.handed);
    try hub.close(arena, "kept");
    try testing.expectError(error.UnknownSession, hub.open(arena, "memory", .{ .session_id = "kept", .reopen = true }));
    _ = try hub.open(arena, "native", .{ .session_id = "kept", .reopen = true });
    try testing.expectEqualStrings("native-thread", native.handed);
}

test "a session opened by adopting a native id is reopened as adopted, from the hub's binding and after a restart from its store, and one it opened itself is not" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var native = NativeMemory{ .inner = &inner, .loads_any = true };
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const cwd = try std.process.currentPathAlloc(testing.io, testing.allocator);
    defer testing.allocator.free(cwd);
    const path = try std.fs.path.join(testing.allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..], "bindings.jsonl" });
    defer testing.allocator.free(path);
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var adopted_id: []const u8 = "";
    var own_id: []const u8 = "";
    {
        var store = try binding.Store.open(testing.allocator, path);
        defer store.deinit();
        var hub = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
        defer hub.deinit();
        try hub.register("native", native.adapter());
        adopted_id = try arena.dupe(u8, (try hub.open(arena, "native", .{ .reopen = true, .adopt_native_id = "thread-x" })).session_id);
        try testing.expect(native.handed_adopted);
        try hub.close(arena, adopted_id);
        native.handed_adopted = false;
        _ = try hub.open(arena, "native", .{ .session_id = adopted_id, .reopen = true });
        try testing.expect(native.handed_adopted);
        own_id = try arena.dupe(u8, (try hub.open(arena, "native", .{})).session_id);
        try testing.expect(!native.handed_adopted);
        try hub.close(arena, own_id);
        _ = try hub.open(arena, "native", .{ .session_id = own_id, .reopen = true });
        try testing.expect(!native.handed_adopted);
    }
    var store = try binding.Store.open(testing.allocator, path);
    defer store.deinit();
    var restarted = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
    defer restarted.deinit();
    try restarted.register("native", native.adapter());
    _ = try restarted.open(arena, "native", .{ .session_id = adopted_id, .reopen = true });
    try testing.expect(native.handed_adopted);
    try testing.expect((try store.latest(arena, adopted_id)).?.record.adopted);
    _ = try restarted.open(arena, "native", .{ .session_id = own_id, .reopen = true });
    try testing.expect(!native.handed_adopted);
}

test "a reopen that names no settings runs under those the session last held, chosen or defaulted, from the hub's binding and after a restart from its store" {
    var flaky = Flaky{ .allocator = testing.allocator, .features = &.{
        .{ .key = contract.feature_open_reopen, .level = .native },
        .{ .key = contract.feature_session_reasoning, .level = .native, .modes = &.{contract.mode_session_open} },
        .{ .key = contract.feature_compaction_policy, .level = .native, .modes = &.{contract.mode_session_open} },
    } };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const cwd = try std.process.currentPathAlloc(testing.io, testing.allocator);
    defer testing.allocator.free(cwd);
    const path = try std.fs.path.join(testing.allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..], "bindings.jsonl" });
    defer testing.allocator.free(path);
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const policy = "{\"kind\":\"tokens\",\"tokens\":4096}";
    {
        var store = try binding.Store.open(testing.allocator, path);
        defer store.deinit();
        var hub = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
        defer hub.deinit();
        try hub.register("flaky", flaky.adapter());
        _ = try hub.open(arena, "flaky", .{ .session_id = "kept", .reasoning_level = "high", .compaction_policy_json = policy });
        var refusal = contract.Refusal{};
        _ = try hub.updateSettings(arena, "kept", &.{ .session_id = "kept", .reasoning_level = "xhigh" }, &refusal);
        try hub.close(arena, "kept");
        _ = try hub.open(arena, "flaky", .{ .session_id = "kept", .reopen = true });
        try testing.expectEqualStrings("xhigh", flaky.saw_reasoning.?);
        try testing.expectEqualStrings(policy, flaky.saw_policy.?);
        try hub.close(arena, "kept");
        flaky.default_reasoning = "medium";
        _ = try hub.open(arena, "flaky", .{ .session_id = "defaulted" });
        try testing.expect(flaky.saw_reasoning == null);
        try hub.close(arena, "defaulted");
        flaky.default_reasoning = null;
    }
    flaky.saw_reasoning = null;
    flaky.saw_policy = null;
    var store = try binding.Store.open(testing.allocator, path);
    defer store.deinit();
    var restarted = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
    defer restarted.deinit();
    try restarted.register("flaky", flaky.adapter());
    _ = try restarted.open(arena, "flaky", .{ .session_id = "kept", .reopen = true });
    try testing.expectEqualStrings("xhigh", flaky.saw_reasoning.?);
    try testing.expectEqualStrings(policy, flaky.saw_policy.?);
    _ = try restarted.open(arena, "flaky", .{ .session_id = "defaulted", .reopen = true });
    try testing.expectEqualStrings("medium", flaky.saw_reasoning.?);
    _ = try restarted.open(arena, "flaky", .{ .session_id = "other", .reasoning_level = "low" });
    try testing.expectEqualStrings("low", flaky.saw_reasoning.?);
    try testing.expect(flaky.saw_policy == null);
}

const FailingBindings = struct {
    inner: binding.Bindings,
    fails: bool = false,

    fn bindings(self: *FailingBindings) binding.Bindings {
        return .{ .ctx = self, .vtable = &.{ .append = append, .latest = latest, .sessions = sessions, .lastFailure = lastFailure } };
    }

    fn append(ctx: *anyopaque, entry: binding.Entry) anyerror!void {
        const self: *FailingBindings = @ptrCast(@alignCast(ctx));
        if (self.fails) return error.NoSpaceLeft;
        return self.inner.append(entry);
    }

    fn latest(ctx: *anyopaque, arena: std.mem.Allocator, session_id: []const u8) anyerror!?binding.Entry {
        const self: *FailingBindings = @ptrCast(@alignCast(ctx));
        return self.inner.latest(arena, session_id);
    }

    fn sessions(ctx: *anyopaque, arena: std.mem.Allocator) anyerror![]binding.Entry {
        const self: *FailingBindings = @ptrCast(@alignCast(ctx));
        return self.inner.vtable.sessions(self.inner.ctx, arena);
    }

    fn lastFailure(ctx: *anyopaque) ?anyerror {
        const self: *FailingBindings = @ptrCast(@alignCast(ctx));
        return self.inner.lastFailure();
    }
};

test "a settings update the binding store cannot record is refused and undone, so a reopen still runs under the settings before it" {
    var flaky = Flaky{ .allocator = testing.allocator, .features = &.{
        .{ .key = contract.feature_open_reopen, .level = .native },
        .{ .key = contract.feature_session_reasoning, .level = .native, .modes = &.{contract.mode_session_open} },
    } };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const cwd = try std.process.currentPathAlloc(testing.io, testing.allocator);
    defer testing.allocator.free(cwd);
    const path = try std.fs.path.join(testing.allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..], "bindings.jsonl" });
    defer testing.allocator.free(path);
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var store = try binding.Store.open(testing.allocator, path);
    defer store.deinit();
    var failing = FailingBindings{ .inner = store.bindings() };
    var hub = Hub.init(testing.allocator, testClock, .{ .bindings = failing.bindings() });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    _ = try hub.open(arena, "flaky", .{ .session_id = "kept", .reasoning_level = "high" });
    failing.fails = true;
    var refusal = contract.Refusal{};
    try testing.expectError(error.BackendFailed, hub.updateSettings(arena, "kept", &.{ .session_id = "kept", .reasoning_level = "xhigh" }, &refusal));
    try testing.expect(std.mem.indexOf(u8, refusal.message, "could not be recorded") != null);
    try testing.expectEqualStrings("high", flaky.reasoning.?);
    failing.fails = false;
    try hub.close(arena, "kept");
    _ = try hub.open(arena, "flaky", .{ .session_id = "kept", .reopen = true });
    try testing.expectEqualStrings("high", flaky.saw_reasoning.?);
}

test "a settings update the binding store cannot record, with no earlier setting to go back to, is refused as not undone and the session keeps it" {
    var flaky = Flaky{ .allocator = testing.allocator, .features = &.{
        .{ .key = contract.feature_session_reasoning, .level = .native, .modes = &.{contract.mode_session_open} },
    } };
    flaky.keep = std.heap.ArenaAllocator.init(testing.allocator);
    defer flaky.keep.deinit();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const cwd = try std.process.currentPathAlloc(testing.io, testing.allocator);
    defer testing.allocator.free(cwd);
    const path = try std.fs.path.join(testing.allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..], "bindings.jsonl" });
    defer testing.allocator.free(path);
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var store = try binding.Store.open(testing.allocator, path);
    defer store.deinit();
    var failing = FailingBindings{ .inner = store.bindings() };
    var hub = Hub.init(testing.allocator, testClock, .{ .bindings = failing.bindings() });
    defer hub.deinit();
    try hub.register("flaky", flaky.adapter());
    _ = try hub.open(arena, "flaky", .{ .session_id = "unset" });
    failing.fails = true;
    var refusal = contract.Refusal{};
    try testing.expectError(error.BackendFailed, hub.updateSettings(arena, "unset", &.{ .session_id = "unset", .reasoning_level = "xhigh" }, &refusal));
    try testing.expect(std.mem.indexOf(u8, refusal.message, "could not be undone") != null);
    try testing.expectEqualStrings("xhigh", flaky.reasoning.?);
}

test "a binding recorded before a hub restart is read after it, and a torn store is not read" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var native = NativeMemory{ .inner = &inner };
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const cwd = try std.process.currentPathAlloc(testing.io, testing.allocator);
    defer testing.allocator.free(cwd);
    const path = try std.fs.path.join(testing.allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..], "bindings.jsonl" });
    defer testing.allocator.free(path);
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    {
        var store = try binding.Store.open(testing.allocator, path);
        defer store.deinit();
        var hub = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
        defer hub.deinit();
        try hub.register("native", native.adapter());
        _ = try hub.open(arena, "native", .{ .session_id = "kept" });
        try hub.close(arena, "kept");
    }
    var store = try binding.Store.open(testing.allocator, path);
    defer store.deinit();
    var restarted = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
    defer restarted.deinit();
    try restarted.register("native", native.adapter());
    try restarted.register("memory", inner.adapter());
    try testing.expectError(error.UnknownSession, restarted.open(arena, "memory", .{ .session_id = "kept", .reopen = true }));
    native.handed = "";
    const reopened = try restarted.open(arena, "native", .{ .session_id = "kept", .reopen = true });
    try testing.expectEqualStrings("native-thread", native.handed);
    try testing.expect(reopened.state.recovered);
    try testing.expectEqual(binding.Action.reopened, (try store.latest(arena, "kept")).?.action);
    try restarted.close(arena, "kept");

    const written = try compat.fs.readFileAlloc(arena, compat.fs.getCwd(), path, binding.max_store_bytes);
    try compat.fs.writeFile(compat.fs.getCwd(), path, try std.mem.concat(arena, u8, &.{ written, "00000000 {}\n" }));
    var torn = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
    defer torn.deinit();
    try torn.register("native", native.adapter());
    var refused: OpenRefusal = .{};
    try testing.expectError(error.BackendFailed, torn.openReporting(arena, "native", .{ .session_id = "kept", .reopen = true }, &refused));
    try testing.expect(std.mem.indexOf(u8, refused.reason.message, "not written whole") != null);
}

test "an open records the compaction policy it asked for" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const cwd = try std.process.currentPathAlloc(testing.io, testing.allocator);
    defer testing.allocator.free(cwd);
    const path = try std.fs.path.join(testing.allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..], "bindings.jsonl" });
    defer testing.allocator.free(path);
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var store = try binding.Store.open(testing.allocator, path);
    defer store.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
    defer hub.deinit();
    try hub.register("memory", inner.adapter());
    _ = try hub.open(arena, "memory", .{ .session_id = "set", .compaction_policy_json = "{\"kind\":\"share\",\"share_percent\":70}" });
    const entry = (try store.latest(arena, "set")).?;
    try testing.expectEqualStrings("", entry.record.reasoning_level);
    try testing.expectEqualStrings("share", entry.record.compaction_policy.?.kind);
    try testing.expectEqual(@as(?i64, 70), entry.record.compaction_policy.?.share_percent);
    try hub.close(arena, "set");
}

test "a binding the store failed to write is reported at reopen rather than read as an unknown session" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var native = NativeMemory{ .inner = &inner };
    var store = binding.Store{ .allocator = testing.allocator, .path = @constCast("/nonexistent-oxap-binding-dir/bindings.jsonl"), .staging = @constCast("/nonexistent-oxap-binding-dir/bindings.jsonl.writing") };
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    {
        var hub = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
        defer hub.deinit();
        try hub.register("native", native.adapter());
        _ = try hub.open(arena, "native", .{ .session_id = "kept" });
        try hub.close(arena, "kept");
    }
    try testing.expect(store.last_failure != null);
    var restarted = Hub.init(testing.allocator, testClock, .{ .bindings = store.bindings() });
    defer restarted.deinit();
    try restarted.register("native", native.adapter());
    var refused: OpenRefusal = .{};
    try testing.expectError(error.BackendFailed, restarted.openReporting(arena, "native", .{ .session_id = "kept", .reopen = true }, &refused));
    try testing.expect(std.mem.indexOf(u8, refused.reason.message, "last failed to record") != null);
}

test "a reopen the hub holds a record for but the adapter has lost is unsupported_feature, not unknown_session" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var native = NativeMemory{ .inner = &inner };
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("native", native.adapter());
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    _ = try hub.open(arena, "native", .{ .session_id = "kept" });
    try hub.close(arena, "kept");
    var direct = contract.Refusal{};
    const taken = try inner.adapter().open(arena, .{ .session_id = "kept", .participant = "user", .reopen = true }, &direct);
    taken.teardown();

    var refused = OpenRefusal{};
    try testing.expectError(error.UnsupportedFeature, hub.openReporting(arena, "native", .{ .session_id = "kept", .reopen = true }, &refused));
    try testing.expectEqualStrings(contract.feature_open_reopen, refused.reason.feature);
}

test "a settings update reaches the session's adapter, and one naming nothing or another session is refused before it" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", inner.adapter());
    _ = try hub.open(arena, "memory", .{ .session_id = "set" });
    var refusal = contract.Refusal{};
    try testing.expectError(error.InvalidSubmission, hub.updateSettings(arena, "set", &.{ .session_id = "set" }, &refusal));
    try testing.expectError(error.ScopeMismatch, hub.updateSettings(arena, "set", &.{ .session_id = "other", .compaction_policy_json = "{\"kind\":\"off\"}" }, &refusal));
    try testing.expectError(error.UnknownSession, hub.updateSettings(arena, "absent", &.{ .session_id = "absent", .compaction_policy_json = "{\"kind\":\"off\"}" }, &refusal));
    const updated = try hub.updateSettings(arena, "set", &.{ .session_id = "set", .compaction_policy_json = "{\"kind\":\"off\"}" }, &refusal);
    try testing.expect(std.mem.indexOf(u8, updated.compaction_policy_json.?, "off") != null);
    try hub.close(arena, "set");
}

const ClosingSettings = struct {
    inner: *memory.Adapter,
    session_vtable: contract.Session.VTable = undefined,

    fn adapter(self: *ClosingSettings) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = open } };
    }

    fn probe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
        const self: *ClosingSettings = @ptrCast(@alignCast(ptr));
        return self.inner.adapter().probe(refusal);
    }

    fn open(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
        const self: *ClosingSettings = @ptrCast(@alignCast(ptr));
        const session = try self.inner.adapter().open(arena, request, refusal);
        self.session_vtable = session.vtable.*;
        self.session_vtable.update_settings = closed;
        return .{ .ptr = session.ptr, .vtable = &self.session_vtable };
    }

    fn closed(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.SessionSettingsUpdateRequest, refusal: *contract.Refusal) contract.Failure!contract.Updated {
        _ = ptr;
        _ = arena;
        _ = request;
        _ = refusal;
        return error.SessionClosed;
    }
};

test "a settings update the adapter finds closed answers session_closed and releases the session" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var closing = ClosingSettings{ .inner = &inner };
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("closing", closing.adapter());
    _ = try hub.open(arena, "closing", .{ .session_id = "gone" });
    var refusal = contract.Refusal{};
    try testing.expectError(error.SessionClosed, hub.updateSettings(arena, "gone", &.{ .session_id = "gone", .compaction_policy_json = "{\"kind\":\"off\"}" }, &refusal));
    try testing.expect(!hub.knows("gone"));
}

const ClosingControls = struct {
    inner: *memory.Adapter,
    session_vtable: contract.Session.VTable = undefined,

    fn adapter(self: *ClosingControls) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = open } };
    }

    fn probe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
        const self: *ClosingControls = @ptrCast(@alignCast(ptr));
        return self.inner.adapter().probe(refusal);
    }

    fn open(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
        const self: *ClosingControls = @ptrCast(@alignCast(ptr));
        const session = try self.inner.adapter().open(arena, request, refusal);
        self.session_vtable = session.vtable.*;
        self.session_vtable.submit = submitClosed;
        self.session_vtable.resolve = resolveClosed;
        self.session_vtable.cancel = cancelClosed;
        return .{ .ptr = session.ptr, .vtable = &self.session_vtable };
    }

    fn submitClosed(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
        _ = .{ ptr, arena, request, envelope_id, refusal };
        return error.SessionClosed;
    }

    fn resolveClosed(ptr: *anyopaque, arena: std.mem.Allocator, resolution: contract.Resolution, refusal: *contract.Refusal) contract.Failure!void {
        _ = .{ ptr, arena, resolution, refusal };
        return error.SessionClosed;
    }

    fn cancelClosed(ptr: *anyopaque, arena: std.mem.Allocator, run_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.RunCancelResponse {
        _ = .{ ptr, arena, run_id, refusal };
        return error.SessionClosed;
    }
};

test "a control the adapter finds closed answers session_closed and releases the session, as Go does" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var closing = ClosingControls{ .inner = &inner };
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("closing", closing.adapter());
    var refusal = contract.Refusal{};

    _ = try hub.open(arena, "closing", .{ .session_id = "submitted" });
    const message = try arena.dupe(oxap_types.Message, &.{.{ .role = .user, .content = .{ .text = "hi" } }});
    try testing.expectError(error.SessionClosed, hub.submitReporting(arena, "submitted", &.{ .session_id = "submitted", .messages = message, .delivery = .auto }, "e1", &refusal));
    try testing.expect(!hub.knows("submitted"));

    _ = try hub.open(arena, "closing", .{ .session_id = "resolved" });
    try testing.expectError(error.SessionClosed, hub.resolve(arena, "resolved", .{ .permission = &.{ .session_id = "resolved", .run_id = "run-1", .interaction_id = "i1", .requested_by = "agent", .responded_by = "user", .granted = true } }));
    try testing.expect(!hub.knows("resolved"));

    _ = try hub.open(arena, "closing", .{ .session_id = "cancelled" });
    try testing.expectError(error.SessionClosed, hub.cancel(arena, "cancelled", "run-1"));
    try testing.expect(!hub.knows("cancelled"));
}

test {
    _ = binding;
    _ = run_store;
    _ = session_tool_sources;
}

test "a reply longer than the bound is cut on a character boundary" {
    const long = repeat("a", (last_reply_limit - 1)) ++ "\u{00e9}" ++ "b";
    const cut = Hub.replyCut(long);
    try std.testing.expectEqual(last_reply_limit - 1, cut);
    try std.testing.expect(std.unicode.utf8ValidateSlice(long[0..cut]));
    const short = "short";
    try std.testing.expectEqual(short.len, Hub.replyCut(short));
}

fn listedNothing(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.NativeListRequest, refusal: *contract.Refusal) contract.Failure![]const contract.NativeSession {
    _ = ptr;
    _ = arena;
    _ = request;
    _ = refusal;
    return &.{};
}

test "native targets keep only the named adapters and ask an any-directory one for the named place" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    const listing = contract.Adapter{ .ptr = adapter.adapter().ptr, .vtable = &.{ .probe = adapter.adapter().vtable.probe, .open = adapter.adapter().vtable.open, .native_list = listedNothing } };
    for ([_][]const u8{ "placed", "fixed", "skipped" }) |name| try hub.register(name, listing);
    for (hub.adapters.items) |*registered| registered.directory = try std.mem.concat(hub.allocator, u8, &.{ "/", registered.name });
    hub.adapters.items[0].template = @as(Template, undefined);
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const targets = try hub.nativeTargets(scratch.allocator(), .{ .adapters = &.{ "placed", "fixed" }, .directory = "/elsewhere", .limit = 7 });
    try testing.expectEqual(@as(usize, 2), targets.len);
    try testing.expectEqualStrings("/elsewhere", targets[0].directory);
    try testing.expectEqual(@as(usize, 7), targets[0].limit);
    try testing.expectEqualStrings("/fixed", targets[1].directory);
    const all = try hub.nativeTargets(scratch.allocator(), .{});
    try testing.expectEqual(@as(usize, 3), all.len);
    try testing.expectEqualStrings("/placed", all[0].directory);
    try testing.expectEqual(native_list_limit, all[2].limit);
}

const Witness = struct { session: usize, run: u64, sequence: u64, line: u64, terminal: bool };

const Reader = struct {
    subscription: *Subscription,
    session: usize,
    run: u64 = 0,
    sequence: u64 = 0,
    from_start: ?u64,
    joined: ?u64,
    after: u64,
    earlier: usize,
    finished: bool = false,
};

const Interleaving = struct {
    hub: *Hub,
    witnessed: std.ArrayList(Witness) = .empty,
    readers: std.ArrayList(Reader) = .empty,
    admitted: std.ArrayList(struct { session: usize, run: u64, id: []u8 }) = .empty,
    names: [3][16]u8 = undefined,
    lengths: [3]usize = @splat(0),
    generations: [3]usize = @splat(0),
    opened: usize = 0,

    fn deinit(self: *Interleaving) void {
        self.witnessed.deinit(testing.allocator);
        self.readers.deinit(testing.allocator);
        for (self.admitted.items) |known| testing.allocator.free(known.id);
        self.admitted.deinit(testing.allocator);
    }

    fn name(self: *const Interleaving, slot: usize) []const u8 {
        return self.names[slot][0..self.lengths[slot]];
    }

    fn openSlot(self: *Interleaving, arena: std.mem.Allocator, slot: usize) !void {
        self.lengths[slot] = (try std.fmt.bufPrint(&self.names[slot], "seeded-{d}", .{self.opened})).len;
        self.generations[slot] = self.opened;
        self.opened += 1;
        _ = try self.hub.open(arena, "memory", .{ .session_id = self.name(slot) });
    }

    fn active(self: *Interleaving, arena: std.mem.Allocator, slot: usize) !?[]const u8 {
        const reported = try self.hub.state(arena, self.name(slot));
        return if (reported.active_runs.len > 0) reported.active_runs[0].run_id else null;
    }

    fn submit(self: *Interleaving, arena: std.mem.Allocator, slot: usize) !void {
        const request = try submitFor(arena, self.name(slot));
        const admitted = self.hub.submit(arena, self.name(slot), &request, "") catch |err| switch (err) {
            error.RunActive => return,
            else => |failure| return failure,
        };
        try testing.expect(admitted.admission == .started or admitted.admission == .queued);
        const id = try testing.allocator.dupe(u8, admitted.run_id.?);
        errdefer testing.allocator.free(id);
        try self.admitted.append(testing.allocator, .{ .session = self.generations[slot], .run = std.hash.Wyhash.hash(0, id), .id = id });
    }

    fn cancel(self: *Interleaving, arena: std.mem.Allocator, slot: usize) !void {
        const run = (try self.active(arena, slot)) orelse return;
        _ = self.hub.cancel(arena, self.name(slot), run) catch |err| switch (err) {
            error.RunNotFound, error.RunTerminal => return,
            else => |failure| return failure,
        };
    }

    fn close(self: *Interleaving, arena: std.mem.Allocator, slot: usize) !void {
        const busy = (try self.active(arena, slot)) != null;
        self.hub.close(arena, self.name(slot)) catch |err| {
            try testing.expect(busy);
            try testing.expectEqual(error.RunActive, err);
            return;
        };
        try testing.expect(!busy);
        try self.openSlot(arena, slot);
    }

    fn subscribe(self: *Interleaving, arena: std.mem.Allocator, slot: usize, from_start: bool) !void {
        const options: SubscribeOptions = if (from_start) .{ .run_id = "", .after = 0 } else .{};
        const subscription = self.hub.subscribe(arena, self.name(slot), options) catch |err| switch (err) {
            error.NoRunToResume => return,
            else => |failure| return failure,
        };
        try self.readers.append(testing.allocator, .{
            .subscription = subscription,
            .session = self.generations[slot],
            .from_start = if (from_start) std.hash.Wyhash.hash(0, subscription.run_id) else null,
            .joined = if (subscription.joined) std.hash.Wyhash.hash(0, subscription.joined_run) else null,
            .after = subscription.joined_after,
            .earlier = self.admitted.items.len,
        });
    }

    fn witness(self: *Interleaving, session: usize, run: u64, sequence: u64, line: []const u8, ended: bool) !void {
        const printed = std.hash.Wyhash.hash(0, line);
        for (self.witnessed.items) |seen| {
            if (seen.session != session or seen.run != run) continue;
            if (seen.terminal) try testing.expect(sequence <= seen.sequence);
            if (seen.sequence != sequence) continue;
            try testing.expectEqual(seen.line, printed);
            return;
        }
        try self.witnessed.append(testing.allocator, .{ .session = session, .run = run, .sequence = sequence, .line = printed, .terminal = ended });
    }

    fn admittedBefore(self: *const Interleaving, reader: *const Reader, run: u64) bool {
        for (self.admitted.items[0..reader.earlier]) |known| {
            if (known.session == reader.session and known.run == run) return true;
        }
        return false;
    }

    fn read(self: *Interleaving) !void {
        for (self.readers.items) |*reader| {
            while (reader.subscription.next()) |delivery| {
                const run = std.hash.Wyhash.hash(0, delivery.run_id);
                if (run == reader.run) try testing.expect(!reader.finished);
                if (run != reader.run) {
                    reader.run = run;
                    reader.sequence = 0;
                    if (reader.joined == run) {
                        try testing.expectEqual(reader.after + 1, delivery.sequence);
                    } else if (reader.from_start == run or !self.admittedBefore(reader, run)) {
                        try testing.expectEqual(@as(u64, 1), delivery.sequence);
                    }
                } else {
                    try testing.expectEqual(reader.sequence + 1, delivery.sequence);
                }
                reader.sequence = delivery.sequence;
                const ended = try Hub.terminal(testing.allocator, delivery.line);
                try self.witness(reader.session, run, delivery.sequence, delivery.line, ended);
                reader.finished = ended;
            }
        }
    }

    fn step(self: *Interleaving, arena: std.mem.Allocator, random: std.Random) !void {
        const slot = random.uintLessThan(usize, self.names.len);
        switch (random.uintLessThan(u8, 7)) {
            0, 1 => try self.submit(arena, slot),
            2 => try self.cancel(arena, slot),
            3 => try self.close(arena, slot),
            4 => try self.subscribe(arena, slot, random.boolean()),
            5 => try self.hub.pump(testing.allocator, 0),
            else => try self.read(),
        }
    }

    fn settle(self: *Interleaving, arena: std.mem.Allocator) !void {
        var rounds: usize = 0;
        while (rounds < 64) : (rounds += 1) {
            var busy = false;
            for (0..self.names.len) |slot| {
                if ((try self.active(arena, slot)) != null) busy = true;
                try self.cancel(arena, slot);
            }
            try self.hub.pump(testing.allocator, 0);
            try self.read();
            if (!busy) return self.replayEveryRun(arena);
        }
        return error.RunsNeverSettled;
    }

    fn replayEveryRun(self: *Interleaving, arena: std.mem.Allocator) !void {
        for (0..self.names.len) |slot| {
            for (self.admitted.items) |known| {
                if (known.session != self.generations[slot]) continue;
                const replay = try self.hub.subscribe(arena, self.name(slot), .{ .run_id = known.id, .after = 0 });
                var expected: u64 = 1;
                var ended = false;
                while (replay.next()) |delivery| {
                    if (!std.mem.eql(u8, delivery.run_id, known.id)) {
                        try testing.expect(ended);
                        continue;
                    }
                    try testing.expect(!ended);
                    try testing.expectEqual(expected, delivery.sequence);
                    expected += 1;
                    ended = try Hub.terminal(testing.allocator, delivery.line);
                }
                try testing.expect(ended);
            }
        }
    }
};

test "a seeded interleaving of hub calls keeps every run's sequence contiguous and its terminal last" {
    for (0..64) |seed| {
        errdefer std.debug.print("interleaving seed {d}\n", .{seed});
        var prng = std.Random.DefaultPrng.init(seed);
        var adapter = memory.Adapter.init(testing.allocator);
        defer adapter.deinit();
        var hub = Hub.init(testing.allocator, testClock, .{});
        defer hub.deinit();
        try hub.register("memory", adapter.adapter());
        var driver = Interleaving{ .hub = &hub };
        defer driver.deinit();
        var scratch = std.heap.ArenaAllocator.init(testing.allocator);
        defer scratch.deinit();
        for (0..driver.names.len) |slot| try driver.openSlot(scratch.allocator(), slot);
        for (0..200) |_| {
            try driver.step(scratch.allocator(), prng.random());
            _ = scratch.reset(.retain_capacity);
        }
        try driver.settle(scratch.allocator());
        var ends: usize = 0;
        for (driver.witnessed.items) |seen| ends += @intFromBool(seen.terminal);
        try testing.expect(ends > 0);
    }
}

test "a large batch leaves time between slices and eventually delivers every session" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    var subscriptions: [80]*Subscription = undefined;
    for (&subscriptions, 0..) |*subscription, index| {
        const name = try std.fmt.allocPrint(arena, "slice-{d}", .{index});
        const opened = try hub.open(arena, "memory", .{ .session_id = name, .subscribe = true });
        subscription.* = opened.subscription.?;
        const request = try submitFor(arena, name);
        _ = try hub.submit(arena, name, &request, "");
        while (subscription.*.next()) |_| {}
    }
    try hub.pump(testing.allocator, 0);
    var first: usize = 0;
    for (subscriptions) |subscription| {
        if (subscription.next() != null) first += 1;
    }
    try testing.expect(first > 0);
    try testing.expect(first <= 64);
    var last_seen = subscriptions[79].next() != null;
    hub.discardSession("slice-0");
    try hub.pump(testing.allocator, 0);
    for (subscriptions[64..79]) |subscription| {
        try testing.expect(subscription.next() != null);
    }
    while (subscriptions[79].next()) |_| last_seen = true;
    try testing.expectEqual(true, last_seen);
    for (0..8) |_| {
        try hub.pump(testing.allocator, 0);
        while (subscriptions[79].next()) |_| last_seen = true;
    }
    try testing.expect(last_seen);
}

test "a subscription after its hold deadline starts after the expired backlog" {
    var adapter = memory.Adapter.init(testing.allocator);
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{ .hold_ns = 5 * std.time.ns_per_ms });
    defer hub.deinit();
    try hub.register("memory", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    _ = try hub.open(arena, "memory", .{ .session_id = "deadline" });
    _ = try hub.hold(arena, "deadline");
    const request = try submitFor(arena, "deadline");
    _ = try hub.submit(arena, "deadline", &request, "");
    try hub.pump(testing.allocator, 0);
    tick(6 * std.time.ns_per_ms);
    const adopted = try hub.subscribe(arena, "deadline", .{});
    try testing.expect(adopted.next() == null);
}

test "a session close delivers its prepared task endings before subscription closure" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "signalling", .{ .session_id = "task-close", .subscribe = true });
    const subscription = opened.subscription.?;
    adapter.sessions.items[0].close_event = true;
    try hub.close(arena, opened.session_id);
    const event = subscription.next().?;
    try testing.expectEqualStrings("", event.run_id);
    try testing.expect(std.mem.indexOf(u8, event.line, "session.task.ended") != null);
    try testing.expect(std.mem.indexOf(u8, event.line, "\"cause\":\"session_closed\"") != null);
    try testing.expect(std.mem.indexOf(u8, event.line, "\"sequence\":1") != null);
    try testing.expectEqual(Ending.session_closed, subscription.ending);
    try testing.expect(subscription.next() == null);
}

test "a failed close preparation keeps the session and its readiness observer" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "signalling", .{ .session_id = "keep-open", .subscribe = true });
    adapter.sessions.items[0].fail_prepare = true;
    try testing.expectError(error.BackendFailed, hub.close(arena, opened.session_id));
    try testing.expectEqual(@as(usize, 1), hub.sessionCount());
    try testing.expect(adapter.sessions.items[0].observer != null);
    try testing.expectEqual(Ending.open, opened.subscription.?.ending);
    adapter.sessions.items[0].fail_prepare = false;
    try hub.close(arena, opened.session_id);
}

test "the shutdown sweep delivers prepared task endings before closing subscriptions" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "signalling", .{ .session_id = "task-shutdown", .subscribe = true });
    adapter.sessions.items[0].close_event = true;
    const summary = hub.closeSessions();
    try testing.expectEqual(@as(usize, 1), summary.closed);
    const event = opened.subscription.?.next().?;
    try testing.expect(std.mem.indexOf(u8, event.line, "session.task.ended") != null);
    try testing.expect(std.mem.indexOf(u8, event.line, "\"cause\":\"session_closed\"") != null);
    try testing.expectEqual(Ending.session_closed, opened.subscription.?.ending);
}

test "a forced shutdown publishes task endings when graceful preparation cannot settle" {
    var inner = memory.Adapter.init(testing.allocator);
    defer inner.deinit();
    var adapter = SignallingMemory{ .inner = &inner };
    defer adapter.deinit();
    var hub = Hub.init(testing.allocator, testClock, .{});
    defer hub.deinit();
    try hub.register("signalling", adapter.adapter());
    var scratch = std.heap.ArenaAllocator.init(testing.allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    const opened = try hub.open(arena, "signalling", .{ .session_id = "forced-tasks", .subscribe = true });
    adapter.sessions.items[0].close_event = true;
    adapter.sessions.items[0].refuse_graceful_prepare = true;
    const summary = hub.closeSessions();
    try testing.expectEqual(@as(usize, 1), summary.refused);
    const event = opened.subscription.?.next().?;
    try testing.expect(std.mem.indexOf(u8, event.line, "session.task.ended") != null);
    try testing.expect(std.mem.indexOf(u8, event.line, "\"cause\":\"session_closed\"") != null);
    try testing.expectEqual(Ending.session_closed, opened.subscription.?.ending);
}
