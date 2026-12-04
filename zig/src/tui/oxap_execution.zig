const std = @import("std");
const oxap_types = @import("oxap_types");
const compat = @import("compat");
const ai_types = @import("ai_types");
const json_encode = @import("json_encode");
const model_ref = @import("model_ref");
const session_runtime = @import("session_runtime");
const session_events = @import("session_events");
const CompactionEnd = @TypeOf(@as(session_events.SessionEvent, undefined).compaction_end);
const CompactionOutcome = @FieldType(CompactionEnd, "outcome");
const adapter_endpoint = @import("adapter_endpoint");
const adapter_contract = @import("adapter_contract");
const oxap_adapter = @import("oxap_adapter");
const hub_link = @import("hub_link");
const OwnedSlice = @import("owned_slice").OwnedSlice;

const SessionEvent = session_events.SessionEvent;

const protocol_name = oxap_types.PROTOCOL;
const protocol_version = oxap_types.VERSION;
const profile = oxap_types.PROFILE;
const participant = "oxap.tui";
const idle_sleep_ns = 2 * std.time.ns_per_ms;
const startup_attempts = 2000;
pub const in_process_frame_limit: usize = 64 << 20;
pub const Served = adapter_contract.Adapter;
pub const away_api = "opencode-server";

pub const Away = struct {
    ctx: *anyopaque,
    open: *const fn (ctx: *anyopaque, model: ai_types.Model) anyerror!Served,
};

pub const Tap = struct {
    ctx: *anyopaque,
    line: *const fn (ctx: *anyopaque, line: []const u8) void,
};

pub const OxapExecution = struct {
    allocator: std.mem.Allocator,
    tap: ?Tap = null,
    adapter: ?*oxap_adapter.Adapter = null,
    endpoint: ?adapter_endpoint.Endpoint = null,
    home: ?adapter_endpoint.Endpoint = null,
    away: ?Away = null,
    away_model: []u8 = &.{},
    settings: ?session_runtime.RemoteSettings = null,
    hub: ?*hub_link.HubLink = null,
    sink: ?session_runtime.EventSink = null,
    revision: []u8 = &.{},
    session_id: []u8 = &.{},
    run_id: []u8 = &.{},
    submitted: []u8 = &.{},
    ids: u64 = 0,
    inbound: std.ArrayList([]u8) = .empty,
    inbound_mutex: std.atomic.Mutex = .unlocked,
    records: std.ArrayList(SessionEvent) = .empty,
    records_mutex: std.atomic.Mutex = .unlocked,
    thread: ?std.Thread = null,
    stopping: std.atomic.Value(bool) = std.atomic.Value(bool).init(false),
    turn_open: std.atomic.Value(bool) = std.atomic.Value(bool).init(false),
    cancel_pending: std.atomic.Value(bool) = std.atomic.Value(bool).init(false),
    in_assistant: bool = false,
    text: std.ArrayList(u8) = .empty,
    session_models: std.ArrayList([]u8) = .empty,
    tool_labels: std.ArrayList(session_runtime.ToolLabel) = .empty,
    pending_catalog: ?[]ai_types.Model = null,
    live_reasoning: bool = false,
    live_compaction: bool = false,
    has_history: std.atomic.Value(bool) = std.atomic.Value(bool).init(false),
    opened_root: []u8 = &.{},
    live_policy: bool = false,
    live_steer: bool = false,
    steers: std.ArrayList(PendingSteer) = .empty,
    steers_settled: std.atomic.Value(u64) = std.atomic.Value(u64).init(0),
    compacting: bool = false,
    compaction_result: ?CompactionEnd = null,
    sent_policy: []u8 = &.{},
    pending_permission: ?PendingPermission = null,
    queued_runs: std.ArrayList(QueuedRun) = .empty,
    output_tokens: u64 = 0,
    input_tokens: u64 = 0,
    message_reported: bool = false,
    closed_messages: usize = 0,
    awaiting_promotion: std.atomic.Value(bool) = std.atomic.Value(bool).init(false),
    cancelling: bool = false,
    shutdown_answer: ?ShutdownAnswer = null,
    shut_down: std.atomic.Value(bool) = std.atomic.Value(bool).init(false),

    const ShutdownAnswer = union(enum) {
        answered: session_runtime.Shutdown,
        refused,
    };

    const QueuedRun = struct {
        text: []u8,
        submit_id: []u8,
        run_id: []u8 = &.{},
        dropped: bool = false,

        fn deinit(self: *QueuedRun, allocator: std.mem.Allocator) void {
            allocator.free(self.text);
            allocator.free(self.submit_id);
            allocator.free(self.run_id);
            self.* = undefined;
        }
    };

    const PendingSteer = struct {
        text: []u8,
        request_id: []u8,
        admitted: bool = false,

        fn deinit(self: *PendingSteer, allocator: std.mem.Allocator) void {
            allocator.free(self.text);
            allocator.free(self.request_id);
            self.* = undefined;
        }
    };

    const PendingPermission = struct {
        interaction_id: []u8,
        tool_call_id: []u8,
        requested_by: []u8,
        responded_by: []u8,
        run_id: []u8,
        offers_approve_always: bool = false,
        offers_reject_always: bool = false,

        fn deinit(self: *PendingPermission, allocator: std.mem.Allocator) void {
            allocator.free(self.interaction_id);
            allocator.free(self.tool_call_id);
            allocator.free(self.requested_by);
            allocator.free(self.responded_by);
            allocator.free(self.run_id);
            self.* = undefined;
        }
    };

    pub fn create(allocator: std.mem.Allocator, options: session_runtime.SessionRuntimeOptions) !*OxapExecution {
        const adapter = try allocator.create(oxap_adapter.Adapter);
        errdefer allocator.destroy(adapter);
        adapter.* = oxap_adapter.Adapter.init(allocator, options);
        const self = try allocator.create(OxapExecution);
        self.* = .{ .allocator = allocator, .adapter = adapter, .endpoint = adapter_endpoint.Endpoint.init(allocator, adapter.adapter(), .{ .frame_limit = in_process_frame_limit }) };
        adapter.recorder = .{ .ctx = self, .record = record };
        return self;
    }

    fn ownLoop(self: *const OxapExecution) ?*oxap_adapter.Adapter {
        if (self.home != null) return null;
        return self.adapter;
    }

    pub fn setAway(self: *OxapExecution, away: Away) void {
        self.away = away;
    }

    pub fn setHistory(self: *OxapExecution, loader: oxap_adapter.HistoryLoader) void {
        if (self.adapter) |held| held.history = loader;
    }

    fn record(ctx: *anyopaque, session_id: []const u8, model: ?ai_types.Model, event: *const SessionEvent) void {
        _ = model;
        const self = cast(ctx);
        if (!std.mem.eql(u8, session_id, self.session_id)) return;
        self.keepRecord(event);
    }

    fn notice(self: *OxapExecution, event: SessionEvent) void {
        if (self.ownLoop() != null) self.keepRecord(&event);
        self.deliver(event);
    }

    fn keepRecord(self: *OxapExecution, event: *const SessionEvent) void {
        var cloned = event.clone(self.allocator) catch return;
        while (!self.records_mutex.tryLock()) std.atomic.spinLoopHint();
        defer self.records_mutex.unlock();
        self.records.append(self.allocator, cloned) catch cloned.deinit(self.allocator);
    }

    fn takeRecord(ctx: *anyopaque) ?SessionEvent {
        const self = cast(ctx);
        while (!self.records_mutex.tryLock()) std.atomic.spinLoopHint();
        defer self.records_mutex.unlock();
        if (self.records.items.len == 0) return null;
        return self.records.orderedRemove(0);
    }

    fn recordsSession(ctx: *anyopaque) bool {
        return cast(ctx).ownLoop() != null;
    }

    pub fn setTranscripts(self: *OxapExecution, store: oxap_adapter.TranscriptStore) void {
        if (self.adapter) |held| held.transcripts = store;
    }

    pub fn over(allocator: std.mem.Allocator, served: Served) !*OxapExecution {
        const self = try allocator.create(OxapExecution);
        self.* = .{ .allocator = allocator, .endpoint = adapter_endpoint.Endpoint.init(allocator, served, .{ .frame_limit = in_process_frame_limit }) };
        return self;
    }

    pub fn attach(allocator: std.mem.Allocator, base: []const u8, adapter_name: []const u8) !*OxapExecution {
        const link = try hub_link.HubLink.create(allocator, base, adapter_name);
        errdefer link.destroy();
        const self = try allocator.create(OxapExecution);
        self.* = .{ .allocator = allocator, .hub = link };
        return self;
    }

    fn sendLine(self: *OxapExecution, line: []const u8) !void {
        if (self.tap) |tap| tap.line(tap.ctx, line);
        if (self.hub) |link| return link.handleLine(line);
        try self.endpoint.?.handleLine(line);
    }

    fn pumpLink(self: *OxapExecution) !bool {
        if (self.hub) |link| return link.pump();
        return self.endpoint.?.pump(0);
    }

    fn popLine(self: *OxapExecution) ?[]u8 {
        const line = if (self.hub) |link| link.popOutbound() else self.endpoint.?.popOutbound();
        if (self.tap) |tap| if (line) |held| tap.line(tap.ctx, held);
        return line;
    }

    pub fn destroy(self: *OxapExecution) void {
        const allocator = self.allocator;
        self.halt();
        if (self.endpoint) |*endpoint| endpoint.deinit();
        if (self.home) |*home| home.deinit();
        allocator.free(self.away_model);
        if (self.settings) |kept| allocator.free(kept.workspace_root);
        if (self.hub) |link| {
            link.closeSession();
            link.destroy();
        }
        for (self.inbound.items) |line| allocator.free(line);
        self.inbound.deinit(allocator);
        for (self.records.items) |*held| held.deinit(allocator);
        self.records.deinit(allocator);
        self.text.deinit(allocator);
        self.forgetSessionModels();
        self.session_models.deinit(allocator);
        self.forgetToolLabels();
        self.tool_labels.deinit(allocator);
        self.forgetPermission();
        self.dropCompactionResult();
        for (self.queued_runs.items) |*queued| queued.deinit(allocator);
        self.queued_runs.deinit(allocator);
        for (self.steers.items) |*pending| pending.deinit(allocator);
        self.steers.deinit(allocator);
        allocator.free(self.revision);
        allocator.free(self.sent_policy);
        allocator.free(self.session_id);
        allocator.free(self.opened_root);
        allocator.free(self.run_id);
        if (self.pending_catalog) |held| session_runtime.deinitModels(allocator, held);
        allocator.free(self.submitted);
        if (self.adapter) |adapter| {
            adapter.deinit();
            allocator.destroy(adapter);
        }
        allocator.destroy(self);
    }

    pub fn remote(self: *OxapExecution) session_runtime.RemoteExecution {
        return .{ .ctx = self, .vtable = &vtable };
    }

    const vtable = session_runtime.RemoteExecution.VTable{
        .start = start,
        .submit = submit,
        .cancel = cancel,
        .switch_model = switchModel,
        .set_reasoning = setReasoning,
        .set_catalog = setCatalog,
        .compacts = compacts,
        .settings_live = settingsLive,
        .take_record = takeRecord,
        .records_session = recordsSession,
        .compactable = compactable,
        .compact = compact,
        .set_compaction_policy = setCompactionPolicy,
        .set_settings = setSettings,
        .decide_approval = decideApproval,
        .follow_up = followUp,
        .steer = steer,
        .clear_queued = clearQueued,
        .queued = queuedCount,
        .steers_pending = steersPending,
        .steers_settled = steersSettled,
        .tool_labels = toolLabels,
        .stop = stop,
        .shutdown = shutdown,
        .shutdown_complete = shutdownComplete,
    };

    fn cast(ctx: *anyopaque) *OxapExecution {
        return @ptrCast(@alignCast(ctx));
    }

    fn start(ctx: *anyopaque, sink: session_runtime.EventSink, given: session_runtime.RemoteSettings) anyerror!void {
        const self = cast(ctx);
        try self.keepSettings(given);
        var settings = given;
        if (given.model) |model| {
            if (std.mem.eql(u8, model.api, away_api)) {
                try self.placeAway(model);
                settings.model = null;
                settings.resume_session_id = null;
            } else self.placeHome();
        }
        const prior_open = settings.resume_session_id != null and self.session_id.len > 0;
        self.startSession(sink, settings) catch |err| {
            if (!prior_open or err == error.OxapReopenRefused or self.thread != null) return err;
            self.stopping.store(false, .release);
            self.thread = std.Thread.spawn(.{}, run, .{self}) catch return err;
            return error.OxapReopenRefused;
        };
    }

    fn startSession(self: *OxapExecution, sink: session_runtime.EventSink, settings: session_runtime.RemoteSettings) anyerror!void {
        self.sink = sink;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();

        var initialize = Map.init(a);
        try initialize.put("protocol_versions", try strings(a, &.{protocol_version}));
        try initialize.put("profiles", try strings(a, &.{profile}));
        var who = Map.init(a);
        try who.put("id", .{ .string = participant });
        try initialize.put("participant", who.value());
        var empty = Map.init(a);
        const initialized = if (self.hub != null)
            try self.exchange(a, "capabilities.request", empty.value(), false)
        else
            try self.exchange(a, "protocol.initialize.request", initialize.value(), false);
        const revision = initialized.object.get("capability_revision") orelse return error.OxapInitializeFailed;
        if (revision != .string) return error.OxapInitializeFailed;
        const kept_revision = try self.allocator.dupe(u8, revision.string);
        self.allocator.free(self.revision);
        self.revision = kept_revision;
        const described = if (self.hub != null)
            initialized
        else
            try self.exchange(a, "capabilities.request", empty.value(), false);
        self.live_reasoning = advertisesLive(described, "session.reasoning");
        self.live_compaction = advertises(described, "session.compact");
        self.live_policy = advertisesLive(described, "session.compaction.policy");
        self.live_steer = advertises(described, "session.message.delivery.steer");

        var settings_map = Map.init(a);
        try settings_map.put("thinking_level", .{ .string = @tagName(settings.thinking_level) });
        if (settings.context_window) |window| try settings_map.put("context_window", .{ .integer = window });
        try settings_map.put("output", switch (settings.output) {
            .auto => .{ .string = "auto" },
            .max => .{ .string = "max" },
            .tokens => |count| .{ .integer = count },
        });
        try settings_map.put("permission_mode", .{ .string = @tagName(settings.permission_mode) });
        if (settings.workspace_root.len > 0) try settings_map.put("workspace_root", .{ .string = settings.workspace_root });
        try settings_map.put("user_input", .{ .bool = false });
        if (self.hub != null) {
            if (settings.model) |model| try settings_map.put("model", .{ .string = try modelRef(a, model) });
        }
        var metadata = Map.init(a);
        try metadata.put(oxap_adapter.settings_key, settings_map.value());
        var open = Map.init(a);
        try open.put("metadata", metadata.value());
        var reopened_history = settings.resume_session_id != null;
        if (settings.resume_session_id) |saved| if (self.ownLoop() != null and std.mem.eql(u8, saved, self.session_id)) {
            self.stopping.store(false, .release);
            self.thread = try std.Thread.spawn(.{}, run, .{self});
            if (!std.mem.eql(u8, settings.workspace_root, self.opened_root)) return error.OxapReopenRefused;
            return;
        };
        if (settings.resume_session_id) |saved| {
            try open.put("session_id", .{ .string = saved });
            try open.put("reopen", .{ .bool = true });
            if (self.ownLoop()) |held| if (held.history) |loader| {
                const found = loader.load(loader.ctx, a, saved) catch null;
                if (found == null) {
                    if (self.session_id.len == 0) return error.OxapReopenNotSaved;
                    self.stopping.store(false, .release);
                    self.thread = try std.Thread.spawn(.{}, run, .{self});
                    return error.OxapReopenRefused;
                }
                reopened_history = found.?.len > 0;
            };
            if (self.endpoint) |*endpoint| _ = endpoint.closeSession(saved);
        }
        const left = try a.dupe(u8, self.session_id);
        const opened = self.exchange(a, "session.open.request", open.value(), true) catch |err| retry: {
            if (settings.resume_session_id != null and left.len > 0) {
                self.stopping.store(false, .release);
                self.thread = try std.Thread.spawn(.{}, run, .{self});
                return error.OxapReopenRefused;
            }
            if (err != error.OxapRequestRefused or self.hub == null or settings.model == null or settings.resume_session_id != null) return err;
            _ = settings_map.map.swapRemove("model");
            try metadata.put(oxap_adapter.settings_key, settings_map.value());
            try open.put("metadata", metadata.value());
            const reopened = try self.exchange(a, "session.open.request", open.value(), true);
            const message = try std.fmt.allocPrint(self.allocator, "the hub refused to open the session on {s}, so it runs on the hub's default model", .{try modelRef(a, settings.model.?)});
            self.notice(.{ .system_warning = .{ .message = OwnedSlice(u8).initOwned(message) } });
            break :retry reopened;
        };
        const payload = opened.object.get("payload") orelse return error.OxapOpenFailed;
        if (payload != .object) return error.OxapOpenFailed;
        const session_id = payload.object.get("session_id") orelse return error.OxapOpenFailed;
        if (session_id != .string) return error.OxapOpenFailed;
        const kept_session = try self.allocator.dupe(u8, session_id.string);
        const kept_root = try self.allocator.dupe(u8, settings.workspace_root);
        self.allocator.free(self.opened_root);
        self.opened_root = kept_root;
        self.allocator.free(self.session_id);
        self.session_id = kept_session;
        self.has_history.store(reopened_history, .release);
        if (settings.resume_session_id != null and left.len > 0 and !std.mem.eql(u8, left, kept_session)) {
            if (self.endpoint) |*endpoint| _ = endpoint.closeSession(left);
        }

        var listing = Map.init(a);
        try listing.put("session_id", .{ .string = self.session_id });
        try listing.put("allow_degraded_features", try strings(a, &.{"models.list"}));
        const listed = try self.exchange(a, "models.request", listing.value(), true);
        self.forgetSessionModels();
        if (listed.object.get("payload")) |models_payload| {
            if (models_payload == .object) {
                if (models_payload.object.get("models")) |models_value| {
                    if (models_value == .array) {
                        for (models_value.array.items) |entry| {
                            if (entry != .object) continue;
                            const id = stringOf(entry.object, "id") orelse continue;
                            const kept = try self.allocator.dupe(u8, id);
                            errdefer self.allocator.free(kept);
                            try self.session_models.append(self.allocator, kept);
                        }
                    }
                }
            }
        }

        try self.listTools(a);

        if (settings.model != null and self.ownLoop() != null) {
            const wanted = try modelRef(a, settings.model.?);
            var switch_map = Map.init(a);
            try switch_map.put("session_id", .{ .string = self.session_id });
            try switch_map.put("model_id", .{ .string = wanted });
            _ = self.exchange(a, "session.model.switch.request", switch_map.value(), true) catch |err| switch (err) {
                error.OxapRequestRefused => {
                    const message = try std.fmt.allocPrint(self.allocator, "{s} is not in the OXAP session's catalog, so the session runs on its own default model; refresh or restart oxap tui to pick it up", .{wanted});
                    self.notice(.{ .system_warning = .{ .message = OwnedSlice(u8).initOwned(message) } });
                },
                else => return err,
            };
        }
        self.stopping.store(false, .release);
        self.thread = try std.Thread.spawn(.{}, run, .{self});
    }

    fn exchange(self: *OxapExecution, a: std.mem.Allocator, kind: []const u8, payload: std.json.Value, scoped: bool) !std.json.Value {
        const id = try self.nextId(a, "start");
        const line = try self.envelope(a, kind, id, payload, scoped, null);
        try self.sendLine(line);
        var attempts: usize = 0;
        while (attempts < startup_attempts) : (attempts += 1) {
            while (self.popLine()) |answer| {
                defer self.allocator.free(answer);
                const parsed = std.json.parseFromSliceLeaky(std.json.Value, a, try a.dupe(u8, answer), .{}) catch continue;
                if (parsed != .object) continue;
                const reply_to = parsed.object.get("in_reply_to") orelse continue;
                if (reply_to != .string or !std.mem.eql(u8, reply_to.string, id)) continue;
                const answered = parsed.object.get("type") orelse continue;
                if (answered == .string and std.mem.eql(u8, answered.string, "error.response")) return error.OxapRequestRefused;
                return parsed;
            }
            _ = try self.pumpLink();
            compat.time.sleepNs(std.time.ns_per_ms);
        }
        return error.OxapRequestUnanswered;
    }

    fn submit(ctx: *anyopaque, text: []const u8) anyerror!void {
        const self = cast(ctx);
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        const payload = try self.submission(a, text, "auto");
        const kept_text = try self.allocator.dupe(u8, text);
        self.lockInbound();
        self.allocator.free(self.submitted);
        self.submitted = kept_text;
        self.allocator.free(self.run_id);
        self.run_id = &.{};
        self.cancel_pending.store(false, .release);
        self.cancelling = false;
        self.inbound_mutex.unlock();
        self.turn_open.store(true, .release);
        errdefer self.turn_open.store(false, .release);
        _ = try self.enqueue(a, "session.message.submit.request", "submit", payload, null);
    }

    fn followUp(ctx: *anyopaque, text: []const u8) anyerror!void {
        const self = cast(ctx);
        if (self.compacting) return error.CompactionInProgress;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        const payload = try self.submission(a, text, "queue");
        const id = try self.reserveId(a, "queue");
        const kept_text = try self.allocator.dupe(u8, text);
        const kept_id = self.allocator.dupe(u8, id) catch |err| {
            self.allocator.free(kept_text);
            return err;
        };
        self.lockInbound();
        if (!self.turn_open.load(.acquire) or self.cancelling) {
            self.inbound_mutex.unlock();
            self.allocator.free(kept_text);
            self.allocator.free(kept_id);
            return error.AgentAlreadyStreaming;
        }
        self.queued_runs.append(self.allocator, .{ .text = kept_text, .submit_id = kept_id }) catch |err| {
            self.inbound_mutex.unlock();
            self.allocator.free(kept_text);
            self.allocator.free(kept_id);
            return err;
        };
        self.inbound_mutex.unlock();
        self.enqueueWithId(a, "session.message.submit.request", id, payload, null) catch |err| {
            self.lockInbound();
            var dropped = self.queued_runs.pop().?;
            self.inbound_mutex.unlock();
            dropped.deinit(self.allocator);
            return err;
        };
    }

    fn steer(ctx: *anyopaque, text: []const u8) anyerror!void {
        const self = cast(ctx);
        if (!self.live_steer) return error.UnavailableOverOxap;
        if (self.compacting) return error.CompactionInProgress;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        var payload = try self.submission(a, text, "steer");
        const id = try self.reserveId(a, "steer");
        const kept_text = try self.allocator.dupe(u8, text);
        const kept_id = self.allocator.dupe(u8, id) catch |err| {
            self.allocator.free(kept_text);
            return err;
        };
        const target = self.currentRunId(a) catch |err| {
            self.allocator.free(kept_text);
            self.allocator.free(kept_id);
            return err;
        };
        if (target.len > 0) payload.object.put(a, "target_run_id", .{ .string = target }) catch |err| {
            self.allocator.free(kept_text);
            self.allocator.free(kept_id);
            return err;
        };
        self.lockInbound();
        if (!self.turn_open.load(.acquire) or self.cancelling) {
            self.inbound_mutex.unlock();
            self.allocator.free(kept_text);
            self.allocator.free(kept_id);
            return error.AgentAlreadyStreaming;
        }
        self.steers.append(self.allocator, .{ .text = kept_text, .request_id = kept_id }) catch |err| {
            self.inbound_mutex.unlock();
            self.allocator.free(kept_text);
            self.allocator.free(kept_id);
            return err;
        };
        self.inbound_mutex.unlock();
        self.enqueueWithId(a, "session.message.submit.request", id, payload, null) catch |err| {
            self.lockInbound();
            var dropped = self.steers.pop().?;
            self.inbound_mutex.unlock();
            dropped.deinit(self.allocator);
            return err;
        };
    }

    fn currentRunId(self: *OxapExecution, a: std.mem.Allocator) ![]const u8 {
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        return a.dupe(u8, self.run_id);
    }

    fn steersPending(ctx: *anyopaque) usize {
        const self = cast(ctx);
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        return self.steers.items.len;
    }

    fn steersSettled(ctx: *anyopaque) u64 {
        return cast(ctx).steers_settled.load(.acquire);
    }

    fn takeSteer(self: *OxapExecution, request_id: []const u8) ?PendingSteer {
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        for (self.steers.items, 0..) |pending, index| {
            if (!std.mem.eql(u8, pending.request_id, request_id)) continue;
            _ = self.steers_settled.fetchAdd(1, .acq_rel);
            return self.steers.orderedRemove(index);
        }
        return null;
    }

    fn clearQueued(ctx: *anyopaque) void {
        cast(ctx).dropQueued();
    }

    fn queuedCount(ctx: *anyopaque) usize {
        const self = cast(ctx);
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        var count: usize = 0;
        for (self.queued_runs.items) |queued| {
            if (!queued.dropped) count += 1;
        }
        return count;
    }

    fn dropQueued(self: *OxapExecution) void {
        var cancels: std.ArrayList([]u8) = .empty;
        defer {
            for (cancels.items) |run_id| self.allocator.free(run_id);
            cancels.deinit(self.allocator);
        }
        self.lockInbound();
        var index: usize = 0;
        while (index < self.queued_runs.items.len) {
            const queued = &self.queued_runs.items[index];
            if (queued.run_id.len == 0) {
                queued.dropped = true;
                index += 1;
                continue;
            }
            var taken = self.queued_runs.orderedRemove(index);
            if (cancels.append(self.allocator, taken.run_id)) |_| {
                taken.run_id = &.{};
            } else |_| {}
            taken.deinit(self.allocator);
        }
        self.inbound_mutex.unlock();
        for (cancels.items) |run_id| self.cancelRun(run_id) catch {};
    }

    fn cancelRun(self: *OxapExecution, run_id: []const u8) !void {
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        var payload = Map.init(a);
        try payload.put("session_id", .{ .string = self.session_id });
        try payload.put("run_id", .{ .string = run_id });
        _ = try self.enqueue(a, "run.cancel.request", "cancel", payload.value(), run_id);
    }

    fn admitQueued(self: *OxapExecution, submit_id: []const u8, run_id: []const u8) !void {
        const kept = try self.allocator.dupe(u8, run_id);
        var cancel_now = false;
        self.lockInbound();
        for (self.queued_runs.items, 0..) |*queued, index| {
            if (!std.mem.eql(u8, queued.submit_id, submit_id)) continue;
            if (queued.dropped) {
                var taken = self.queued_runs.orderedRemove(index);
                taken.deinit(self.allocator);
                cancel_now = true;
                break;
            }
            self.allocator.free(queued.run_id);
            queued.run_id = kept;
            self.inbound_mutex.unlock();
            return;
        }
        self.inbound_mutex.unlock();
        defer self.allocator.free(kept);
        if (cancel_now) try self.cancelRun(kept);
    }

    fn refuseQueued(self: *OxapExecution, submit_id: []const u8) void {
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        for (self.queued_runs.items, 0..) |queued, index| {
            if (!std.mem.eql(u8, queued.submit_id, submit_id)) continue;
            var taken = self.queued_runs.orderedRemove(index);
            taken.deinit(self.allocator);
            return;
        }
    }

    fn takePromoted(self: *OxapExecution, run_id: []const u8) ?[]u8 {
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        if (self.queued_runs.items.len == 0) return null;
        const head = &self.queued_runs.items[0];
        if (head.dropped or head.run_id.len == 0 or !std.mem.eql(u8, head.run_id, run_id)) return null;
        var taken = self.queued_runs.orderedRemove(0);
        const text = taken.text;
        taken.text = &.{};
        taken.deinit(self.allocator);
        return text;
    }

    fn holdOrClose(self: *OxapExecution) bool {
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        for (self.queued_runs.items) |queued| {
            if (!queued.dropped) return true;
        }
        self.turn_open.store(false, .release);
        return false;
    }

    fn closeTurn(self: *OxapExecution) void {
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        self.turn_open.store(false, .release);
    }

    fn isCurrentRun(self: *OxapExecution, body: std.json.ObjectMap) bool {
        const named = stringOf(body, "run_id") orelse return true;
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        return self.run_id.len == 0 or std.mem.eql(u8, named, self.run_id);
    }

    fn submission(self: *OxapExecution, a: std.mem.Allocator, text: []const u8, delivery: []const u8) !std.json.Value {
        var message = Map.init(a);
        try message.put("role", .{ .string = "user" });
        try message.put("content", .{ .string = text });
        var messages = std.json.Array.init(a);
        try messages.append(message.value());
        var payload = Map.init(a);
        try payload.put("session_id", .{ .string = self.session_id });
        try payload.put("messages", .{ .array = messages });
        try payload.put("delivery", .{ .string = delivery });
        return payload.value();
    }

    fn cancel(ctx: *anyopaque) void {
        const self = cast(ctx);
        self.lockInbound();
        self.cancelling = true;
        self.inbound_mutex.unlock();
        if (self.awaiting_promotion.load(.acquire)) {
            self.dropQueued();
            return;
        }
        self.sendCancel() catch {};
    }

    fn sendCancel(self: *OxapExecution) !void {
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        self.lockInbound();
        const run_id = a.dupe(u8, self.run_id) catch |err| {
            self.inbound_mutex.unlock();
            return err;
        };
        if (run_id.len == 0) {
            self.cancel_pending.store(true, .release);
            self.inbound_mutex.unlock();
            return;
        }
        self.inbound_mutex.unlock();
        var payload = Map.init(a);
        try payload.put("session_id", .{ .string = self.session_id });
        try payload.put("run_id", .{ .string = run_id });
        _ = try self.enqueue(a, "run.cancel.request", "cancel", payload.value(), run_id);
    }

    fn listTools(self: *OxapExecution, a: std.mem.Allocator) !void {
        self.forgetToolLabels();
        var listing = Map.init(a);
        try listing.put("session_id", .{ .string = self.session_id });
        try listing.put("allow_degraded_features", try strings(a, &.{"action.tools.list"}));
        const listed = self.exchange(a, "action.tools.list.request", listing.value(), true) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return,
        };
        const payload = listed.object.get("payload") orelse return;
        if (payload != .object) return;
        const tools = payload.object.get("tools") orelse return;
        if (tools != .array) return;
        for (tools.array.items) |entry| {
            if (entry != .object) continue;
            const name = stringOf(entry.object, "name") orelse continue;
            const annotations = entry.object.get("annotations");
            const title = if (annotations != null and annotations.? == .object) stringOf(annotations.?.object, "title") else null;
            const kept_name = try self.allocator.dupe(u8, name);
            errdefer self.allocator.free(kept_name);
            const kept_label = try self.allocator.dupe(u8, title orelse name);
            errdefer self.allocator.free(kept_label);
            try self.tool_labels.append(self.allocator, .{ .name = kept_name, .label = kept_label });
        }
    }

    fn forgetToolLabels(self: *OxapExecution) void {
        for (self.tool_labels.items) |entry| {
            self.allocator.free(entry.name);
            self.allocator.free(entry.label);
        }
        self.tool_labels.clearRetainingCapacity();
    }

    fn toolLabels(ctx: *anyopaque) []const session_runtime.ToolLabel {
        return cast(ctx).tool_labels.items;
    }

    fn forgetSessionModels(self: *OxapExecution) void {
        for (self.session_models.items) |id| self.allocator.free(id);
        self.session_models.clearRetainingCapacity();
    }

    fn sessionLists(self: *OxapExecution, ref: []const u8) bool {
        for (self.session_models.items) |id| {
            if (std.mem.eql(u8, id, ref)) return true;
        }
        return false;
    }

    fn keepSettings(self: *OxapExecution, settings: session_runtime.RemoteSettings) !void {
        const root = try self.allocator.dupe(u8, settings.workspace_root);
        if (self.settings) |kept| self.allocator.free(kept.workspace_root);
        var kept = settings;
        kept.model = null;
        kept.resume_session_id = null;
        kept.workspace_root = root;
        self.settings = kept;
    }

    fn switchModel(ctx: *anyopaque, model: ai_types.Model) anyerror!void {
        const self = cast(ctx);
        if (std.mem.eql(u8, model.api, away_api)) {
            if (self.home != null and std.mem.eql(u8, self.away_model, model.id)) return;
            const away = self.away orelse return error.ModelNotFound;
            const chosen = try self.allocator.dupe(u8, model.id);
            errdefer self.allocator.free(chosen);
            const served = try away.open(away.ctx, model);
            try self.moveSession(served, null);
            self.allocator.free(self.away_model);
            self.away_model = chosen;
            return;
        }
        if (self.home != null) {
            try self.moveSession(null, model);
            self.allocator.free(self.away_model);
            self.away_model = &.{};
            return;
        }
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        const ref = try modelRef(a, model);
        if (!self.sessionLists(ref)) return error.ModelNotFound;
        var payload = Map.init(a);
        try payload.put("session_id", .{ .string = self.session_id });
        try payload.put("model_id", .{ .string = ref });
        _ = try self.enqueue(a, "session.model.switch.request", "switch", payload.value(), null);
    }

    const Kept = struct {
        session_id: []u8,
        revision: []u8,
        session_models: std.ArrayList([]u8),
        tool_labels: std.ArrayList(session_runtime.ToolLabel),
        live: [4]bool,
        history: bool,
    };

    fn takeKept(self: *OxapExecution) Kept {
        const kept = Kept{
            .session_id = self.session_id,
            .revision = self.revision,
            .session_models = self.session_models,
            .tool_labels = self.tool_labels,
            .live = .{ self.live_reasoning, self.live_compaction, self.live_policy, self.live_steer },
            .history = self.has_history.load(.acquire),
        };
        self.session_id = &.{};
        self.revision = &.{};
        self.session_models = .empty;
        self.tool_labels = .empty;
        return kept;
    }

    fn dropKept(self: *OxapExecution, kept: *Kept) void {
        self.allocator.free(kept.session_id);
        self.allocator.free(kept.revision);
        for (kept.session_models.items) |id| self.allocator.free(id);
        kept.session_models.deinit(self.allocator);
        for (kept.tool_labels.items) |entry| {
            self.allocator.free(entry.name);
            self.allocator.free(entry.label);
        }
        kept.tool_labels.deinit(self.allocator);
    }

    fn restoreKept(self: *OxapExecution, kept: Kept) void {
        self.allocator.free(self.session_id);
        self.allocator.free(self.revision);
        self.forgetSessionModels();
        self.session_models.deinit(self.allocator);
        self.forgetToolLabels();
        self.tool_labels.deinit(self.allocator);
        self.session_id = kept.session_id;
        self.revision = kept.revision;
        self.session_models = kept.session_models;
        self.tool_labels = kept.tool_labels;
        self.live_reasoning, self.live_compaction, self.live_policy, self.live_steer = kept.live;
        self.has_history.store(kept.history, .release);
    }

    fn placeAway(self: *OxapExecution, model: ai_types.Model) !void {
        const away = self.away orelse return error.ModelNotFound;
        const chosen = try self.allocator.dupe(u8, model.id);
        errdefer self.allocator.free(chosen);
        const served = try away.open(away.ctx, model);
        self.allocator.free(self.away_model);
        self.away_model = chosen;
        self.halt();
        const replaced = self.endpoint.?;
        self.endpoint = adapter_endpoint.Endpoint.init(self.allocator, served, .{ .frame_limit = in_process_frame_limit });
        if (self.home == null) {
            self.home = replaced;
        } else {
            var gone = replaced;
            gone.deinit();
        }
    }

    fn placeHome(self: *OxapExecution) void {
        const home = self.home orelse return;
        self.allocator.free(self.away_model);
        self.away_model = &.{};
        self.halt();
        self.endpoint.?.deinit();
        self.endpoint = home;
        self.home = null;
    }

    fn moveSession(self: *OxapExecution, served: ?Served, model: ?ai_types.Model) !void {
        const sink = self.sink orelse return error.OxapNotStarted;
        var settings = self.settings orelse return error.OxapNotStarted;
        settings.model = model;
        self.halt();
        var kept = self.takeKept();
        const was_home = self.home == null;
        const left = self.endpoint.?;
        if (served) |adapter| {
            if (was_home) self.home = left;
            self.endpoint = adapter_endpoint.Endpoint.init(self.allocator, adapter, .{ .frame_limit = in_process_frame_limit });
        } else {
            self.endpoint = self.home;
            self.home = null;
        }
        self.startSession(sink, settings) catch |err| {
            if (served != null) {
                self.endpoint.?.deinit();
                if (was_home) self.home = null;
            } else {
                self.home = self.endpoint;
            }
            self.endpoint = left;
            self.restoreKept(kept);
            self.stopping.store(false, .release);
            self.thread = try std.Thread.spawn(.{}, run, .{self});
            return err;
        };
        if (was_home) {
            _ = self.home.?.closeSession(kept.session_id);
        } else {
            var gone = left;
            gone.deinit();
        }
        self.dropKept(&kept);
        self.has_history.store(false, .release);
    }

    fn setCatalog(ctx: *anyopaque, models: []const ai_types.Model) anyerror!void {
        const self = cast(ctx);
        if (self.ownLoop() == null) return;
        var own: std.ArrayList(ai_types.Model) = .empty;
        defer own.deinit(self.allocator);
        for (models) |model| {
            if (!std.mem.eql(u8, model.api, away_api)) try own.append(self.allocator, model);
        }
        const staged = try session_runtime.cloneModels(self.allocator, own.items);
        errdefer session_runtime.deinitModels(self.allocator, staged);
        var refs: std.ArrayList([]u8) = .empty;
        errdefer {
            for (refs.items) |ref| self.allocator.free(ref);
            refs.deinit(self.allocator);
        }
        for (own.items) |model| {
            const ref = modelRef(self.allocator, model) catch |err| switch (err) {
                error.OutOfMemory => return error.OutOfMemory,
                else => continue,
            };
            errdefer self.allocator.free(ref);
            try refs.append(self.allocator, ref);
        }
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        if (self.pending_catalog) |held| session_runtime.deinitModels(self.allocator, held);
        self.pending_catalog = staged;
        self.forgetSessionModels();
        self.session_models.deinit(self.allocator);
        self.session_models = refs;
    }

    fn applyPendingCatalog(self: *OxapExecution) !void {
        self.lockInbound();
        const staged = self.pending_catalog;
        self.pending_catalog = null;
        self.inbound_mutex.unlock();
        const models = staged orelse return;
        defer session_runtime.deinitModels(self.allocator, models);
        if (self.adapter) |adapter| try adapter.setCatalog(models);
    }

    fn setReasoning(ctx: *anyopaque, level: ai_types.ThinkingLevel) anyerror!void {
        const self = cast(ctx);
        if (!self.live_reasoning) return error.UnavailableOverOxap;
        if (self.turn_open.load(.acquire) or queuedCount(ctx) > 0) return error.RunInProgress;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        var payload = Map.init(a);
        try payload.put("session_id", .{ .string = self.session_id });
        try payload.put("reasoning_level", .{ .string = @tagName(level) });
        _ = try self.enqueue(a, "session.settings.update.request", "settings", payload.value(), null);
    }

    fn settingsLive(ctx: *anyopaque) bool {
        const self = cast(ctx);
        return self.live_reasoning and self.hub == null;
    }

    fn setSettings(ctx: *anyopaque, level: ai_types.ThinkingLevel, settings_json: []const u8) anyerror!void {
        const self = cast(ctx);
        if (!self.live_reasoning or self.hub != null) return error.UnavailableOverOxap;
        if (self.turn_open.load(.acquire) or queuedCount(ctx) > 0) return error.RunInProgress;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        var payload = Map.init(a);
        try payload.put("session_id", .{ .string = self.session_id });
        try payload.put("reasoning_level", .{ .string = @tagName(level) });
        const id = try self.reserveId(a, "settings");
        var map = Map.init(a);
        try map.put("protocol", .{ .string = protocol_name });
        try map.put("version", .{ .string = protocol_version });
        try map.put("profile", .{ .string = profile });
        try map.put("type", .{ .string = "session.settings.update.request" });
        try map.put("id", .{ .string = id });
        if (self.revision.len > 0) try map.put("capability_revision", .{ .string = self.revision });
        if (self.session_id.len > 0) try map.put("session_id", .{ .string = self.session_id });
        try map.put("extensions", try std.json.parseFromSliceLeaky(std.json.Value, a, settings_json, .{}));
        try map.put("payload", payload.value());
        const line = try json_encode.valueAlloc(a, map.value());
        const owned = try self.allocator.dupe(u8, line);
        errdefer self.allocator.free(owned);
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        try self.inbound.append(self.allocator, owned);
    }

    fn compacts(ctx: *anyopaque) bool {
        return cast(ctx).live_compaction;
    }

    fn compactable(ctx: *anyopaque) bool {
        return cast(ctx).has_history.load(.acquire);
    }

    fn compact(ctx: *anyopaque, focus: []const u8) anyerror!void {
        const self = cast(ctx);
        if (!self.live_compaction) return error.UnavailableOverOxap;
        if (self.turn_open.load(.acquire) or queuedCount(ctx) > 0) return error.RunInProgress;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        var payload = Map.init(a);
        try payload.put("session_id", .{ .string = self.session_id });
        if (focus.len > 0) try payload.put("focus", .{ .string = focus });
        self.lockInbound();
        self.allocator.free(self.run_id);
        self.run_id = &.{};
        self.compacting = true;
        self.dropCompactionResult();
        self.cancel_pending.store(false, .release);
        self.cancelling = false;
        self.inbound_mutex.unlock();
        self.turn_open.store(true, .release);
        errdefer {
            self.turn_open.store(false, .release);
            self.compacting = false;
        }
        _ = try self.enqueue(a, "session.compact.request", "compact", payload.value(), null);
    }

    fn setCompactionPolicy(ctx: *anyopaque, policy_json: []const u8) anyerror!void {
        const self = cast(ctx);
        if (!self.live_policy) return error.UnavailableOverOxap;
        self.lockInbound();
        const already = std.mem.eql(u8, self.sent_policy, policy_json);
        self.inbound_mutex.unlock();
        if (already) return;
        if (self.turn_open.load(.acquire) or queuedCount(ctx) > 0) return error.RunInProgress;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        var payload = Map.init(a);
        try payload.put("session_id", .{ .string = self.session_id });
        try payload.put("compaction_policy", try std.json.parseFromSliceLeaky(std.json.Value, a, policy_json, .{}));
        const kept = try self.allocator.dupe(u8, policy_json);
        errdefer self.allocator.free(kept);
        _ = try self.enqueue(a, "session.settings.update.request", "settings", payload.value(), null);
        self.lockInbound();
        self.allocator.free(self.sent_policy);
        self.sent_policy = kept;
        self.inbound_mutex.unlock();
    }

    fn settleCompaction(self: *OxapExecution, outcome: CompactionOutcome, message: []const u8) !void {
        const ended = self.compaction_result orelse CompactionEnd{ .outcome = outcome, .message = try self.ownedText(message) };
        self.compaction_result = null;
        if (ended.outcome == .completed) self.has_history.store(false, .release);
        self.compacting = false;
        self.awaiting_promotion.store(false, .release);
        self.turn_open.store(false, .release);
        self.deliver(.{ .compaction_end = ended });
    }

    fn dropCompactionResult(self: *OxapExecution) void {
        const held = self.compaction_result orelse return;
        self.compaction_result = null;
        var event: SessionEvent = .{ .compaction_end = held };
        event.deinit(self.allocator);
    }

    fn decideApproval(ctx: *anyopaque, tool_call_id: []const u8, decision: session_runtime.ToolApprovalDecision) anyerror!void {
        const self = cast(ctx);
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        self.lockInbound();
        const held = self.pending_permission orelse {
            self.inbound_mutex.unlock();
            return error.ToolApprovalNotPending;
        };
        if (!std.mem.eql(u8, held.tool_call_id, tool_call_id)) {
            self.inbound_mutex.unlock();
            return error.ToolApprovalNotPending;
        }
        var pending = held;
        self.pending_permission = null;
        self.inbound_mutex.unlock();
        defer pending.deinit(self.allocator);
        var payload = Map.init(a);
        try payload.put("interaction_id", .{ .string = pending.interaction_id });
        try payload.put("requested_by", .{ .string = pending.requested_by });
        try payload.put("responded_by", .{ .string = pending.responded_by });
        try payload.put("session_id", .{ .string = self.session_id });
        try payload.put("run_id", .{ .string = pending.run_id });
        const granted = decision == .approve or decision == .approve_always;
        const choice: []const u8 = switch (decision) {
            .approve => "approve",
            .reject => "deny",
            .approve_always => if (pending.offers_approve_always) "approve_always" else "approve",
            .reject_always => if (pending.offers_reject_always) "reject_always" else "deny",
        };
        try payload.put("granted", .{ .bool = granted });
        try payload.put("choice_id", .{ .string = choice });
        _ = try self.enqueue(a, "action.permission.resolve.request", "resolve", payload.value(), pending.run_id);
    }

    fn forgetPermission(self: *OxapExecution) void {
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        if (self.pending_permission) |*pending| pending.deinit(self.allocator);
        self.pending_permission = null;
    }

    fn holdPermission(self: *OxapExecution, body: std.json.ObjectMap) !void {
        const interaction_id = try self.allocator.dupe(u8, stringOf(body, "interaction_id") orelse "");
        errdefer self.allocator.free(interaction_id);
        const tool_call_id = try self.allocator.dupe(u8, stringOf(body, "tool_call_id") orelse "");
        errdefer self.allocator.free(tool_call_id);
        const requested_by = try self.allocator.dupe(u8, stringOf(body, "requested_by") orelse "");
        errdefer self.allocator.free(requested_by);
        const responded_by = try self.allocator.dupe(u8, stringOf(body, "responded_by") orelse "");
        errdefer self.allocator.free(responded_by);
        const run_id = try self.allocator.dupe(u8, stringOf(body, "run_id") orelse "");
        errdefer self.allocator.free(run_id);
        self.forgetPermission();
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        self.pending_permission = .{
            .interaction_id = interaction_id,
            .tool_call_id = tool_call_id,
            .requested_by = requested_by,
            .responded_by = responded_by,
            .run_id = run_id,
            .offers_approve_always = offersChoice(body, "approve_always"),
            .offers_reject_always = offersChoice(body, "reject_always"),
        };
    }

    fn offersChoice(body: std.json.ObjectMap, id: []const u8) bool {
        const choices = body.get("choices") orelse return false;
        if (choices != .array) return false;
        for (choices.array.items) |choice| {
            if (choice != .object) continue;
            const named = choice.object.get("id") orelse continue;
            if (named == .string and std.mem.eql(u8, named.string, id)) return true;
        }
        return false;
    }

    fn stop(ctx: *anyopaque) void {
        cast(ctx).halt();
    }

    fn shutdown(ctx: *anyopaque, mode: ?session_runtime.ShutdownMode) anyerror!?session_runtime.Shutdown {
        const self = cast(ctx);
        if (self.hub != null or self.endpoint == null or self.thread == null) return null;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const a = scratch.allocator();
        var payload = Map.init(a);
        if (mode) |chosen| try payload.put("mode", .{ .string = @tagName(chosen) });
        const id = try self.reserveId(a, "shutdown");
        const line = try self.allocator.dupe(u8, try self.envelope(a, "endpoint.shutdown.request", id, payload.value(), false, null));
        self.lockInbound();
        self.shutdown_answer = null;
        self.inbound.append(self.allocator, line) catch |err| {
            self.inbound_mutex.unlock();
            self.allocator.free(line);
            return err;
        };
        self.inbound_mutex.unlock();
        var attempts: usize = 0;
        while (attempts < startup_attempts) : (attempts += 1) {
            self.lockInbound();
            const answer = self.shutdown_answer;
            self.shutdown_answer = null;
            self.inbound_mutex.unlock();
            if (answer) |held| return switch (held) {
                .answered => |shutdown_state| shutdown_state,
                .refused => error.OxapRequestRefused,
            };
            compat.time.sleepNs(std.time.ns_per_ms);
        }
        return error.OxapRequestUnanswered;
    }

    fn shutdownComplete(ctx: *anyopaque) bool {
        return cast(ctx).shut_down.load(.acquire);
    }

    fn answerShutdown(self: *OxapExecution, answer: ShutdownAnswer) void {
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        self.shutdown_answer = answer;
    }

    fn halt(self: *OxapExecution) void {
        self.stopping.store(true, .release);
        if (self.thread) |thread| {
            thread.join();
            self.thread = null;
        }
    }

    fn lockInbound(self: *OxapExecution) void {
        while (!self.inbound_mutex.tryLock()) std.atomic.spinLoopHint();
    }

    fn enqueue(self: *OxapExecution, a: std.mem.Allocator, kind: []const u8, prefix: []const u8, payload: std.json.Value, run_id: ?[]const u8) ![]u8 {
        const id = try self.reserveId(a, prefix);
        try self.enqueueWithId(a, kind, id, payload, run_id);
        return id;
    }

    fn reserveId(self: *OxapExecution, a: std.mem.Allocator, prefix: []const u8) ![]u8 {
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        return self.nextId(a, prefix);
    }

    fn enqueueWithId(self: *OxapExecution, a: std.mem.Allocator, kind: []const u8, id: []const u8, payload: std.json.Value, run_id: ?[]const u8) !void {
        const line = try self.envelope(a, kind, id, payload, true, run_id);
        const owned = try self.allocator.dupe(u8, line);
        errdefer self.allocator.free(owned);
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        try self.inbound.append(self.allocator, owned);
    }

    fn nextId(self: *OxapExecution, a: std.mem.Allocator, prefix: []const u8) ![]u8 {
        self.ids += 1;
        return std.fmt.allocPrint(a, "{s}-{d}", .{ prefix, self.ids });
    }

    fn envelope(self: *OxapExecution, a: std.mem.Allocator, kind: []const u8, id: []const u8, payload: std.json.Value, scoped: bool, run_id: ?[]const u8) ![]u8 {
        var map = Map.init(a);
        try map.put("protocol", .{ .string = protocol_name });
        try map.put("version", .{ .string = protocol_version });
        try map.put("profile", .{ .string = profile });
        try map.put("type", .{ .string = kind });
        try map.put("id", .{ .string = id });
        if (self.revision.len > 0) try map.put("capability_revision", .{ .string = self.revision });
        if (scoped and self.session_id.len > 0) try map.put("session_id", .{ .string = self.session_id });
        if (run_id) |value| try map.put("run_id", .{ .string = value });
        try map.put("payload", payload);
        return json_encode.valueAlloc(a, map.value());
    }

    fn run(self: *OxapExecution) void {
        while (!self.stopping.load(.acquire)) {
            const moved = self.cycle() catch |err| moved: {
                self.notice(.{ .@"error" = .{ .message = OwnedSlice(u8).initBorrowed(@errorName(err)) } });
                if (self.turn_open.load(.acquire)) self.endTurn(.@"error");
                break :moved false;
            };
            if (!moved) compat.time.sleepNs(idle_sleep_ns);
        }
    }

    fn cycle(self: *OxapExecution) !bool {
        var moved = false;
        try self.applyPendingCatalog();
        while (self.takeInbound()) |line| {
            defer self.allocator.free(line);
            try self.applyPendingCatalog();
            try self.sendLine(line);
            moved = true;
        }
        if (try self.pumpLink()) moved = true;
        while (self.popLine()) |line| {
            defer self.allocator.free(line);
            try self.translateLine(line);
            moved = true;
        }
        if (self.hub == null) if (self.endpoint) |*endpoint| {
            if (endpoint.shutdown != null and try endpoint.shutdownComplete()) self.shut_down.store(true, .release);
        };
        return moved;
    }

    fn takeInbound(self: *OxapExecution) ?[]u8 {
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        if (self.inbound.items.len == 0) return null;
        return self.inbound.orderedRemove(0);
    }

    fn deliver(self: *OxapExecution, event: SessionEvent) void {
        const sink = self.sink orelse {
            var owned = event;
            owned.deinit(self.allocator);
            return;
        };
        sink.push(sink.ctx, event);
    }

    fn carryCallUsage(self: *OxapExecution, ended: anytype, root: std.json.ObjectMap) !void {
        const usage = oxapExtension(root, "tool_usage") orelse return;
        if (usage != .object) return;
        ended.raw_total_bytes = tokenCount(usage.object, "raw_bytes");
        ended.returned_total_bytes = tokenCount(usage.object, "returned_bytes");
        ended.estimated_returned_tokens = tokenCount(usage.object, "estimated_tokens");
        ended.artifact_count = @intCast(@min(tokenCount(usage.object, "artifacts"), std.math.maxInt(u32)));
        if (usage.object.get("artifact_refs")) |refs| if (refs == .string) {
            ended.artifact_refs = try self.ownedText(refs.string);
        };
    }

    fn toolEnd(self: *OxapExecution, body: std.json.ObjectMap, result: []const u8, failed: bool) !SessionEvent {
        var call_id = try self.ownedText(stringOf(body, "tool_call_id") orelse "");
        errdefer call_id.deinit(self.allocator);
        var name = try self.ownedText(stringOf(body, "name") orelse "");
        errdefer name.deinit(self.allocator);
        const result_json = try self.ownedText(result);
        return .{ .tool_execution_end = .{ .tool_call_id = call_id, .tool_name = name, .result_json = result_json, .is_error = failed } };
    }

    fn toolResultMessage(self: *OxapExecution, body: std.json.ObjectMap, details: []const u8, message: []const u8, failed: bool) !SessionEvent {
        var call_id = try self.ownedText(stringOf(body, "tool_call_id") orelse "");
        errdefer call_id.deinit(self.allocator);
        var name = try self.ownedText(stringOf(body, "name") orelse "");
        errdefer name.deinit(self.allocator);
        var details_json = try self.ownedText(details);
        errdefer details_json.deinit(self.allocator);
        const text = try self.ownedText(message);
        return .{ .message_end = .{ .role = .tool_result, .text = text, .tool_call_id = call_id, .tool_name = name, .details_json = details_json, .is_error = failed } };
    }

    fn ownedText(self: *OxapExecution, text: []const u8) !OwnedSlice(u8) {
        return OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, text));
    }

    fn translateLine(self: *OxapExecution, line: []const u8) !void {
        var parsed = std.json.parseFromSlice(std.json.Value, self.allocator, line, .{}) catch return;
        defer parsed.deinit();
        if (parsed.value != .object) return;
        const root = parsed.value.object;
        if (stringOf(root, "control")) |control| {
            if (!std.mem.eql(u8, control, "stream.lost")) return;
            const message = stringOf(root, "message") orelse "this run's events stopped reaching the terminal UI";
            self.notice(.{ .system_warning = .{ .message = try self.ownedText(message) } });
            if (self.turn_open.load(.acquire)) {
                self.sendCancel() catch {};
                self.dropQueued();
                try self.closeAssistant(.@"error");
                self.endTurn(.@"error");
            }
            return;
        }
        const kind = stringOf(root, "type") orelse return;
        const payload = if (root.get("payload")) |value| (if (value == .object) value.object else null) else null;
        if (std.mem.eql(u8, kind, "endpoint.shutdown.response")) {
            const body = payload orelse return self.answerShutdown(.refused);
            const outcome = std.meta.stringToEnum(session_runtime.Shutdown.Outcome, stringOf(body, "outcome") orelse "") orelse return self.answerShutdown(.refused);
            var answer = session_runtime.Shutdown{ .outcome = outcome, .lost = listedCount(body, "lost") };
            if (body.get("active_runs")) |listed| if (listed == .array) {
                answer.active_runs = listed.array.items.len;
                for (listed.array.items) |active| {
                    if (active != .object) continue;
                    if (active.object.get("pending_interactions")) |pending| if (pending == .array and pending.array.items.len > 0) {
                        answer.awaiting_input += 1;
                    };
                }
            };
            return self.answerShutdown(.{ .answered = answer });
        }
        if (std.mem.eql(u8, kind, "error.response")) {
            const reply_to = stringOf(root, "in_reply_to") orelse "";
            if (std.mem.startsWith(u8, reply_to, "shutdown-")) return self.answerShutdown(.refused);
            const message = if (payload) |body| errorMessage(body) else "the endpoint refused the request";
            if (std.mem.startsWith(u8, reply_to, "settings-")) {
                self.lockInbound();
                self.allocator.free(self.sent_policy);
                self.sent_policy = &.{};
                self.inbound_mutex.unlock();
            }
            if (std.mem.startsWith(u8, reply_to, "compact-")) {
                try self.settleCompaction(.failed, message);
            } else if (std.mem.startsWith(u8, reply_to, "submit-")) {
                self.notice(.{ .@"error" = .{ .message = try self.ownedText(message) } });
                self.closeTurn();
                self.dropQueued();
                self.endTurn(.@"error");
            } else if (std.mem.startsWith(u8, reply_to, "steer-")) {
                if (self.takeSteer(reply_to)) |taken| {
                    var pending = taken;
                    pending.deinit(self.allocator);
                }
                const note = try std.fmt.allocPrint(self.allocator, "the steer was not applied: {s}", .{message});
                self.notice(.{ .system_warning = .{ .message = OwnedSlice(u8).initOwned(note) } });
            } else if (std.mem.startsWith(u8, reply_to, "queue-")) {
                self.refuseQueued(reply_to);
                self.notice(.{ .system_warning = .{ .message = try self.ownedText(message) } });
                if (self.awaiting_promotion.load(.acquire) and !self.holdOrClose()) self.endTurn(.completed);
            } else {
                self.notice(.{ .system_warning = .{ .message = try self.ownedText(message) } });
            }
            return;
        }
        const body = payload orelse return;
        if (std.mem.eql(u8, kind, "session.message.submit.response")) {
            const reply_to = stringOf(root, "in_reply_to") orelse "";
            if (std.mem.startsWith(u8, reply_to, "steer-")) {
                self.lockInbound();
                defer self.inbound_mutex.unlock();
                for (self.steers.items) |*pending| {
                    if (std.mem.eql(u8, pending.request_id, reply_to)) pending.admitted = true;
                }
                return;
            }
            if (!std.mem.startsWith(u8, reply_to, "queue-")) return;
            try self.admitQueued(reply_to, stringOf(body, "run_id") orelse "");
            return;
        }
        if (self.compacting) {
            if (try self.translateCompaction(kind, body)) return;
        } else if (std.mem.eql(u8, kind, "run.compaction.started")) {
            self.deliver(.{ .compaction_start = .{ .in_run = true } });
            return;
        } else if (std.mem.eql(u8, kind, "run.compaction.ended")) {
            self.deliver(.{ .compaction_end = try self.compactionEnd(body, true) });
            return;
        }
        if (std.mem.eql(u8, kind, "run.started")) {
            self.has_history.store(true, .release);
            const run_id = stringOf(body, "run_id") orelse "";
            if (self.turn_open.load(.acquire)) {
                if (self.takePromoted(run_id)) |text| {
                    self.awaiting_promotion.store(false, .release);
                    defer self.allocator.free(text);
                    const kept = try self.allocator.dupe(u8, run_id);
                    self.lockInbound();
                    self.allocator.free(self.run_id);
                    self.run_id = kept;
                    self.inbound_mutex.unlock();
                    self.text.clearRetainingCapacity();
                    self.in_assistant = false;
                    self.closed_messages = 0;
                    self.deliver(.{ .message_end = .{ .role = .user, .text = try self.ownedText(text) } });
                    self.deliver(.{ .turn_start = .{} });
                    if (self.cancel_pending.swap(false, .acq_rel)) try self.sendCancel();
                    return;
                }
            }
            const kept = try self.allocator.dupe(u8, run_id);
            self.lockInbound();
            self.allocator.free(self.run_id);
            self.run_id = kept;
            self.inbound_mutex.unlock();
            self.text.clearRetainingCapacity();
            self.in_assistant = false;
            self.closed_messages = 0;
            self.deliver(.{ .agent_start = .{} });
            self.lockInbound();
            const echoed = self.submitted;
            self.submitted = &.{};
            self.inbound_mutex.unlock();
            if (echoed.len > 0) {
                defer self.allocator.free(echoed);
                self.deliver(.{ .message_end = .{ .role = .user, .text = try self.ownedText(echoed) } });
            }
            self.deliver(.{ .turn_start = .{} });
            if (self.cancel_pending.swap(false, .acq_rel)) try self.sendCancel();
            return;
        }
        if (std.mem.eql(u8, kind, "content.completed")) {
            if (!self.in_assistant) return;
            const usage = body.get("usage") orelse return;
            if (usage != .object) return;
            self.output_tokens = tokenCount(usage.object, "output_tokens");
            self.input_tokens = tokenCount(usage.object, "input_tokens");
            self.message_reported = true;
            return;
        }
        if (std.mem.eql(u8, kind, "content.delta")) {
            const part = body.get("part") orelse return;
            if (part != .object) return;
            const part_type = stringOf(part.object, "type") orelse return;
            if (std.mem.eql(u8, part_type, "text")) {
                const text = stringOf(part.object, "text") orelse return;
                self.openAssistant();
                try self.text.appendSlice(self.allocator, text);
                self.deliver(.{ .text_delta = .{ .content_index = 0, .delta = try self.ownedText(text) } });
            } else if (std.mem.eql(u8, part_type, "reasoning")) {
                const text = stringOf(part.object, "reasoning") orelse return;
                self.openAssistant();
                self.deliver(.{ .thinking_delta = .{ .content_index = 0, .delta = try self.ownedText(text) } });
            }
            return;
        }
        if (std.mem.eql(u8, kind, "run.steer.applied") or std.mem.eql(u8, kind, "run.steer.dropped")) {
            var pending = self.takeSteer(stringOf(body, "request_id") orelse "") orelse return;
            defer pending.deinit(self.allocator);
            if (std.mem.eql(u8, kind, "run.steer.dropped")) {
                if (self.cancelling) return;
                const reason = if (body.get("reason")) |value| (if (value == .object) errorMessage(value.object) else "the run ended first") else "the run ended first";
                const note = try std.fmt.allocPrint(self.allocator, "the steer was not applied: {s}", .{reason});
                self.notice(.{ .system_warning = .{ .message = OwnedSlice(u8).initOwned(note) } });
                return;
            }
            try self.closeAssistant(.stop);
            self.deliver(.{ .message_end = .{ .role = .user, .text = try self.ownedText(pending.text), .steering = true } });
            return;
        }
        if (std.mem.eql(u8, kind, "action.call.requested")) {
            try self.closeAssistant(.tool_use);
            const arguments = try jsonText(self.allocator, body.get("arguments_json"));
            defer self.allocator.free(arguments);
            var call_id = try self.ownedText(stringOf(body, "tool_call_id") orelse "");
            errdefer call_id.deinit(self.allocator);
            var name = try self.ownedText(stringOf(body, "name") orelse "");
            errdefer name.deinit(self.allocator);
            const args_json = try self.ownedText(arguments);
            self.deliver(.{ .tool_execution_start = .{ .tool_call_id = call_id, .tool_name = name, .args_json = args_json } });
            return;
        }
        if (std.mem.eql(u8, kind, "action.permission.requested")) {
            try self.closeAssistant(.tool_use);
            try self.holdPermission(body);
            const arguments = try jsonText(self.allocator, body.get("arguments_json"));
            defer self.allocator.free(arguments);
            var call_id = try self.ownedText(stringOf(body, "tool_call_id") orelse "");
            errdefer call_id.deinit(self.allocator);
            var name = try self.ownedText(stringOf(body, "title") orelse "");
            errdefer name.deinit(self.allocator);
            const args_json = try self.ownedText(arguments);
            self.deliver(.{ .tool_approval_requested = .{ .tool_call_id = call_id, .tool_name = name, .args_json = args_json } });
            return;
        }
        if (std.mem.eql(u8, kind, "action.call.completed") or std.mem.eql(u8, kind, "action.call.failed")) {
            const failed = std.mem.eql(u8, kind, "action.call.failed");
            const failure: ?std.json.ObjectMap = if (!failed) null else if (body.get("error")) |value| (if (value == .object) value.object else null) else null;
            const carried: ?std.json.Value = if (failed) null else resultText(root);
            const details: ?std.json.Value = if (failure) |held| held.get("details") else if (carried != null) body.get("result") else null;
            const message = try jsonText(self.allocator, if (failure) |held| held.get("message") else carried);
            defer self.allocator.free(message);
            const result = if (details) |held|
                try jsonText(self.allocator, held)
            else if (!failed)
                try jsonText(self.allocator, body.get("result"))
            else
                try self.allocator.dupe(u8, message);
            defer self.allocator.free(result);
            var ended = try self.toolEnd(body, result, failed);
            errdefer ended.deinit(self.allocator);
            try self.carryCallUsage(&ended.tool_execution_end, root);
            if (details == null) {
                self.deliver(ended);
                return;
            }
            const shown = try self.toolResultMessage(body, result, message, failed);
            self.deliver(ended);
            self.deliver(.{ .message_start = .{ .role = .tool_result } });
            self.deliver(shown);
            return;
        }
        if (std.mem.eql(u8, kind, "run.completed") or std.mem.eql(u8, kind, "run.failed") or std.mem.eql(u8, kind, "run.cancelled")) {
            if (!self.turn_open.load(.acquire)) return;
            if (!self.isCurrentRun(body)) {
                if (std.mem.eql(u8, kind, "run.failed")) self.notice(.{ .system_warning = .{ .message = try self.ownedText(errorMessage(body)) } });
                self.settleReserved(stringOf(body, "run_id") orelse "");
                if (self.awaiting_promotion.load(.acquire) and !self.holdOrClose()) self.endTurn(.completed);
                return;
            }
            if (!self.message_reported) self.output_tokens = if (self.closed_messages == 0) usageTokens(body) else 0;
            if (contextTokens(root)) |tokens| self.deliver(.{ .context_usage = .{ .estimated_tokens = tokens } });
        }
        if (std.mem.eql(u8, kind, "run.completed")) {
            if (!self.turn_open.load(.acquire)) return;
            const stop_reason = stopReason(stringOf(body, "stop_reason") orelse "end_turn");
            if (!self.in_assistant and self.text.items.len == 0) {
                if (body.get("final_response")) |final| {
                    if (final == .object) {
                        if (stringOf(final.object, "content")) |content| {
                            if (content.len > 0) {
                                self.openAssistant();
                                try self.text.appendSlice(self.allocator, content);
                                self.deliver(.{ .text_delta = .{ .content_index = 0, .delta = try self.ownedText(content) } });
                            }
                        }
                    }
                }
            }
            try self.closeAssistant(stop_reason);
            self.deliver(.{ .turn_end = .{ .stop_reason = stop_reason } });
            if (self.holdOrClose()) {
                self.awaiting_promotion.store(true, .release);
                return;
            }
            self.endTurn(.completed);
            return;
        }
        if (std.mem.eql(u8, kind, "run.failed")) {
            if (!self.turn_open.load(.acquire)) return;
            try self.closeAssistant(.@"error");
            const message = if (body.get("error")) |value| (if (value == .object) errorMessage(value.object) else "the run failed") else "the run failed";
            self.deliver(.{ .@"error" = .{ .message = try self.ownedText(message) } });
            self.closeTurn();
            self.dropQueued();
            self.endTurn(.@"error");
            return;
        }
        if (std.mem.eql(u8, kind, "run.cancelled")) {
            if (!self.turn_open.load(.acquire)) return;
            try self.closeAssistant(.aborted);
            self.closeTurn();
            self.dropQueued();
            self.endTurn(.cancelled);
            return;
        }
    }

    fn translateCompaction(self: *OxapExecution, kind: []const u8, body: std.json.ObjectMap) !bool {
        if (std.mem.eql(u8, kind, "run.started")) {
            const kept = try self.allocator.dupe(u8, stringOf(body, "run_id") orelse "");
            self.lockInbound();
            self.allocator.free(self.run_id);
            self.run_id = kept;
            self.inbound_mutex.unlock();
            if (self.cancel_pending.swap(false, .acq_rel)) try self.sendCancel();
            return true;
        }
        if (std.mem.eql(u8, kind, "run.compaction.started")) return true;
        if (std.mem.eql(u8, kind, "run.compaction.ended")) {
            if (self.compaction_result == null) self.compaction_result = try self.compactionEnd(body, false);
            return true;
        }
        if (std.mem.eql(u8, kind, "run.completed")) {
            try self.settleCompaction(.completed, "");
            return true;
        }
        if (std.mem.eql(u8, kind, "run.failed")) {
            try self.settleCompaction(.failed, if (body.get("error")) |value| (if (value == .object) errorMessage(value.object) else "the compaction failed") else "the compaction failed");
            return true;
        }
        if (std.mem.eql(u8, kind, "run.cancelled")) {
            try self.settleCompaction(.cancelled, "");
            return true;
        }
        return false;
    }

    fn compactionEnd(self: *OxapExecution, body: std.json.ObjectMap, in_run: bool) !CompactionEnd {
        const outcome_text = stringOf(body, "outcome") orelse "failed";
        const outcome = std.meta.stringToEnum(CompactionOutcome, outcome_text) orelse .failed;
        const summary = if (body.get("summary")) |value| (if (value == .object) stringOf(value.object, "content") orelse "" else "") else "";
        const failure = if (body.get("error")) |value| (if (value == .object) errorMessage(value.object) else "") else "";
        var text = try self.ownedText(summary);
        errdefer text.deinit(self.allocator);
        const message = try self.ownedText(failure);
        const tokens_after: u64 = if (body.get("history_tokens")) |value| (if (value == .integer and value.integer > 0) @intCast(value.integer) else 0) else 0;
        return .{ .in_run = in_run, .outcome = outcome, .text = text, .message = message, .tokens_after = tokens_after };
    }

    fn settleReserved(self: *OxapExecution, run_id: []const u8) void {
        if (run_id.len == 0) return;
        self.lockInbound();
        defer self.inbound_mutex.unlock();
        for (self.queued_runs.items, 0..) |queued, index| {
            if (!std.mem.eql(u8, queued.run_id, run_id)) continue;
            var taken = self.queued_runs.orderedRemove(index);
            taken.deinit(self.allocator);
            return;
        }
    }

    fn endTurn(self: *OxapExecution, reason: session_events.SessionEndReason) void {
        self.lockInbound();
        for (self.steers.items) |*pending| pending.deinit(self.allocator);
        _ = self.steers_settled.fetchAdd(self.steers.items.len, .acq_rel);
        self.steers.clearRetainingCapacity();
        self.inbound_mutex.unlock();
        self.compacting = false;
        self.dropCompactionResult();
        self.awaiting_promotion.store(false, .release);
        self.turn_open.store(false, .release);
        self.output_tokens = 0;
        self.input_tokens = 0;
        self.message_reported = false;
        self.closed_messages = 0;
        self.forgetPermission();
        self.deliver(.{ .agent_end = .{ .reason = reason } });
    }

    fn openAssistant(self: *OxapExecution) void {
        if (self.in_assistant) return;
        self.in_assistant = true;
        self.text.clearRetainingCapacity();
        self.deliver(.{ .message_start = .{ .role = .assistant } });
    }

    fn closeAssistant(self: *OxapExecution, stop_reason: ai_types.StopReason) !void {
        if (!self.in_assistant) return;
        self.in_assistant = false;
        const output_tokens = self.output_tokens;
        const input_tokens = self.input_tokens;
        self.output_tokens = 0;
        self.input_tokens = 0;
        self.message_reported = false;
        self.closed_messages += 1;
        self.deliver(.{ .message_end = .{ .role = .assistant, .text = try self.ownedText(self.text.items), .stop_reason = stop_reason, .output_tokens = output_tokens, .input_tokens = input_tokens } });
        self.text.clearRetainingCapacity();
    }
};

const Map = struct {
    allocator: std.mem.Allocator,
    map: std.json.ObjectMap = .empty,

    fn init(allocator: std.mem.Allocator) Map {
        return .{ .allocator = allocator };
    }

    fn put(self: *Map, key: []const u8, member: std.json.Value) !void {
        try self.map.put(self.allocator, key, member);
    }

    fn value(self: *Map) std.json.Value {
        return .{ .object = self.map };
    }
};

fn strings(a: std.mem.Allocator, items: []const []const u8) !std.json.Value {
    var array = std.json.Array.init(a);
    for (items) |item| try array.append(.{ .string = item });
    return .{ .array = array };
}

fn modelRef(a: std.mem.Allocator, model: ai_types.Model) ![]u8 {
    return model_ref.formatModelRef(a, model.provider, model.api, model.id);
}

fn advertises(described: std.json.Value, key: []const u8) bool {
    if (described != .object) return false;
    const payload = described.object.get("payload") orelse return false;
    if (payload != .object) return false;
    const features = payload.object.get("features") orelse return false;
    if (features != .object) return false;
    const feature = features.object.get(key) orelse return false;
    if (feature != .object) return false;
    const level = stringOf(feature.object, "level") orelse return false;
    return !std.mem.eql(u8, level, "unavailable");
}

fn advertisesLive(described: std.json.Value, key: []const u8) bool {
    if (described != .object) return false;
    const payload = described.object.get("payload") orelse return false;
    if (payload != .object) return false;
    const features = payload.object.get("features") orelse return false;
    if (features != .object) return false;
    const feature = features.object.get(key) orelse return false;
    if (feature != .object) return false;
    const level = stringOf(feature.object, "level") orelse return false;
    if (std.mem.eql(u8, level, "unavailable")) return false;
    const modes = feature.object.get("modes") orelse return false;
    if (modes != .array) return false;
    for (modes.array.items) |mode| {
        if (mode == .string and std.mem.eql(u8, mode.string, "session_live")) return true;
    }
    return false;
}

fn listedCount(object: std.json.ObjectMap, key: []const u8) usize {
    const value = object.get(key) orelse return 0;
    return if (value == .array) value.array.items.len else 0;
}

fn stringOf(object: std.json.ObjectMap, key: []const u8) ?[]const u8 {
    const value = object.get(key) orelse return null;
    return if (value == .string) value.string else null;
}

fn errorMessage(body: std.json.ObjectMap) []const u8 {
    if (body.get("error")) |value| {
        if (value == .object) {
            if (stringOf(value.object, "message")) |message| return message;
        }
    }
    return stringOf(body, "message") orelse "the endpoint refused the request";
}

fn usageTokens(body: std.json.ObjectMap) u64 {
    const usage = body.get("usage") orelse return 0;
    if (usage != .object) return 0;
    return tokenCount(usage.object, "output_tokens");
}

fn tokenCount(usage: std.json.ObjectMap, key: []const u8) u64 {
    const tokens = usage.get(key) orelse return 0;
    return if (tokens == .integer and tokens.integer > 0) @intCast(tokens.integer) else 0;
}

fn oxapExtension(root: std.json.ObjectMap, key: []const u8) ?std.json.Value {
    const extensions = root.get("extensions") orelse return null;
    if (extensions != .object) return null;
    const ours = extensions.object.get(oxap_adapter.settings_key) orelse return null;
    if (ours != .object) return null;
    return ours.object.get(key);
}

fn contextTokens(root: std.json.ObjectMap) ?u64 {
    const tokens = oxapExtension(root, "context_tokens") orelse return null;
    return if (tokens == .integer and tokens.integer >= 0) @intCast(tokens.integer) else null;
}

fn resultText(root: std.json.ObjectMap) ?std.json.Value {
    const text = oxapExtension(root, "result_text") orelse return null;
    return if (text == .string) text else null;
}

fn jsonText(allocator: std.mem.Allocator, value: ?std.json.Value) ![]u8 {
    const present = value orelse return allocator.dupe(u8, "");
    if (present == .string) return allocator.dupe(u8, present.string);
    return json_encode.valueAlloc(allocator, present);
}

fn stopReason(text: []const u8) ai_types.StopReason {
    if (std.mem.eql(u8, text, "max_tokens")) return .length;
    if (std.mem.eql(u8, text, "tool_use")) return .tool_use;
    if (std.mem.eql(u8, text, "content_filter")) return .content_filter;
    if (std.mem.eql(u8, text, "error")) return .@"error";
    if (std.mem.eql(u8, text, "cancelled")) return .aborted;
    return .stop;
}

const testing = std.testing;
const agent_types = @import("agent_types");
const event_stream = @import("event_stream");

const scripted_model = ai_types.Model{
    .id = "scripted-model",
    .name = "Scripted Model",
    .api = "openai-completions",
    .provider = "scripted",
    .base_url = "http://127.0.0.1:1",
    .reasoning = false,
    .input = &.{"text"},
    .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
    .context_window = 8192,
    .max_tokens = 1024,
};

const Script = struct {
    reply: []const u8 = "over the wire",
    wait_for_cancel: bool = false,
    stop_reason: ai_types.StopReason = .stop,
    tool_first: bool = false,
    calls: usize = 0,
    output_tokens: u64 = 0,
    preamble_tokens: u64 = 0,
    preamble: []const u8 = "",
    hold_first: bool = false,
    released: std.atomic.Value(bool) = std.atomic.Value(bool).init(false),
    last_thinking: ai_types.ThinkingLevel = .off,
    last_context_messages: usize = 0,
    last_model: [64]u8 = undefined,
    last_model_len: usize = 0,
    last_max_tokens: ?u32 = null,
};

fn scriptedMessage(allocator: std.mem.Allocator, text: []const u8, reason: ai_types.StopReason) !ai_types.AssistantMessage {
    const blocks = try allocator.alloc(ai_types.AssistantContent, 1);
    errdefer allocator.free(blocks);
    blocks[0] = .{ .text = .{ .text = try allocator.dupe(u8, text) } };
    return .{ .content = blocks, .api = scripted_model.api, .provider = scripted_model.provider, .model = scripted_model.id, .usage = .{}, .stop_reason = reason, .timestamp = 0 };
}

fn toolCallMessage(allocator: std.mem.Allocator, preamble: []const u8) !ai_types.AssistantMessage {
    const blocks = try allocator.alloc(ai_types.AssistantContent, if (preamble.len > 0) 2 else 1);
    errdefer allocator.free(blocks);
    const said = try allocator.dupe(u8, preamble);
    errdefer allocator.free(said);
    const id = try allocator.dupe(u8, "call-1");
    errdefer allocator.free(id);
    const name = try allocator.dupe(u8, "echo_tool");
    errdefer allocator.free(name);
    const arguments = try allocator.dupe(u8, "{}");
    blocks[blocks.len - 1] = .{ .tool_call = .{ .id = id, .name = name, .arguments_json = arguments } };
    if (preamble.len > 0) blocks[0] = .{ .text = .{ .text = said } } else allocator.free(said);
    return .{ .content = blocks, .api = scripted_model.api, .provider = scripted_model.provider, .model = scripted_model.id, .usage = .{}, .stop_reason = .tool_use, .timestamp = 0 };
}

var echo_runs = std.atomic.Value(usize).init(0);

fn echoTool(tool_call_id: []const u8, args_json: []const u8, cancel_token: ?ai_types.CancelToken, on_update_ctx: ?*anyopaque, on_update: ?agent_types.ToolUpdateCallback, allocator: std.mem.Allocator) anyerror!agent_types.AgentToolResult {
    _ = tool_call_id;
    _ = args_json;
    _ = cancel_token;
    _ = on_update_ctx;
    _ = on_update;
    _ = echo_runs.fetchAdd(1, .acq_rel);
    const content = try allocator.alloc(ai_types.UserContentPart, 1);
    errdefer allocator.free(content);
    content[0] = .{ .text = .{ .text = try allocator.dupe(u8, "echoed") } };
    return .{ .content = @FieldType(agent_types.AgentToolResult, "content").initOwned(content) };
}

const echo_tools = [_]agent_types.AgentTool{.{
    .label = "Echo",
    .name = "echo_tool",
    .description = "Echo a word back",
    .parameters_schema_json = "{\"type\":\"object\"}",
    .execute = echoTool,
}};

fn bareMessage(reason: ai_types.StopReason) ai_types.AssistantMessage {
    return .{ .content = &.{}, .api = scripted_model.api, .provider = scripted_model.provider, .model = scripted_model.id, .usage = .{}, .stop_reason = reason, .timestamp = 0 };
}

fn scriptedStream(ctx: ?*anyopaque, model: ai_types.Model, context: ai_types.Context, options: agent_types.ProtocolOptions, allocator: std.mem.Allocator) anyerror!*event_stream.AssistantMessageEventStream {
    const script: *Script = @ptrCast(@alignCast(ctx.?));
    script.last_context_messages = context.messages.len;
    script.last_model_len = @min(model.id.len, script.last_model.len);
    @memcpy(script.last_model[0..script.last_model_len], model.id[0..script.last_model_len]);
    script.last_thinking = options.thinking_level;
    script.last_max_tokens = options.max_tokens;
    script.calls += 1;
    if (script.hold_first and script.calls == 1) {
        var waits: usize = 0;
        while (!script.released.load(.acquire) and waits < 5000) : (waits += 1) {
            std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
        }
    }
    const stream = try allocator.create(event_stream.AssistantMessageEventStream);
    stream.* = event_stream.AssistantMessageEventStream.init(allocator);
    if (script.tool_first and script.calls == 1) {
        try stream.push(.{ .start = .{ .partial = bareMessage(.tool_use) } });
        if (script.preamble.len > 0) try stream.push(.{ .text_delta = .{ .content_index = 0, .delta = script.preamble, .partial = bareMessage(.tool_use) } });
        var called = try toolCallMessage(allocator, script.preamble);
        called.usage.output = script.preamble_tokens;
        try stream.push(.{ .done = .{ .reason = .tool_use, .message = called } });
        var finished = try toolCallMessage(allocator, script.preamble);
        finished.usage.output = script.preamble_tokens;
        stream.complete(finished);
        return stream;
    }
    if (script.wait_for_cancel) {
        if (options.cancel_token) |token| {
            var waits: usize = 0;
            while (!token.isCancelled() and waits < 2000) : (waits += 1) {
                std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
            }
        }
        try stream.push(.{ .done = .{ .reason = .aborted, .message = bareMessage(.aborted) } });
        stream.complete(bareMessage(.aborted));
        return stream;
    }
    const partial = bareMessage(script.stop_reason);
    try stream.push(.{ .start = .{ .partial = partial } });
    try stream.push(.{ .text_delta = .{ .content_index = 0, .delta = script.reply, .partial = partial } });
    var done = try scriptedMessage(allocator, script.reply, script.stop_reason);
    done.usage.output = script.output_tokens;
    try stream.push(.{ .done = .{ .reason = script.stop_reason, .message = done } });
    var settled = try scriptedMessage(allocator, script.reply, script.stop_reason);
    settled.usage.output = script.output_tokens;
    stream.complete(settled);
    return stream;
}

const Seen = struct {
    text: std.ArrayList(u8) = .empty,
    final_text: std.ArrayList(u8) = .empty,
    end: ?session_events.SessionEndReason = null,
    agent_starts: usize = 0,
    warnings: usize = 0,
    output_limit_warned: bool = false,
    output_tokens: u64 = 0,
    message_tokens: std.ArrayList(u64) = .empty,
    context_tokens: ?u64 = null,
    user_text: std.ArrayList(u8) = .empty,

    fn deinit(self: *Seen) void {
        self.message_tokens.deinit(testing.allocator);
        self.text.deinit(testing.allocator);
        self.final_text.deinit(testing.allocator);
        self.user_text.deinit(testing.allocator);
    }
};

fn drainTurn(runtime: *session_runtime.SessionRuntime, seen: *Seen) !void {
    var waits: usize = 0;
    while (waits < 5000) : (waits += 1) {
        while (runtime.streamEvents().poll()) |event| {
            var owned_event = event;
            defer owned_event.deinit(testing.allocator);
            switch (owned_event) {
                .agent_start => seen.agent_starts += 1,
                .system_warning => |payload| {
                    seen.warnings += 1;
                    if (std.mem.indexOf(u8, payload.message.slice(), "output token limit") != null) seen.output_limit_warned = true;
                },
                .text_delta => |payload| try seen.text.appendSlice(testing.allocator, payload.delta.slice()),
                .context_usage => |payload| seen.context_tokens = payload.estimated_tokens,
                .message_end => |payload| if (payload.role == .assistant) {
                    seen.output_tokens = payload.output_tokens;
                    try seen.message_tokens.append(testing.allocator, payload.output_tokens);
                    seen.final_text.clearRetainingCapacity();
                    try seen.final_text.appendSlice(testing.allocator, payload.text.slice());
                } else if (payload.role == .user) {
                    try seen.user_text.appendSlice(testing.allocator, payload.text.slice());
                },
                .agent_end => |payload| {
                    seen.end = payload.reason;
                    return;
                },
                else => {},
            }
        }
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    return error.TestTurnNeverEnded;
}

fn remoteRuntime(script: *Script, execution: **OxapExecution, thinking: ai_types.ThinkingLevel) !session_runtime.SessionRuntime {
    const models = [_]ai_types.Model{scripted_model};
    const engine_options = session_runtime.SessionRuntimeOptions{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    };
    execution.* = try OxapExecution.create(testing.allocator, engine_options);
    return session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &models,
        .initial_model_id = scripted_model.id,
        .thinking_level = thinking,
        .remote = execution.*.remote(),
    });
}

test "a turn submitted to a runtime over OXAP streams back as the events the terminal UI renders" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .high);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("hello");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);

    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqual(@as(usize, 1), seen.agent_starts);
    try testing.expectEqualStrings("over the wire", seen.text.items);
    try testing.expectEqualStrings("over the wire", seen.final_text.items);
    try testing.expectEqual(ai_types.ThinkingLevel.high, script.last_thinking);
    try testing.expect(runtime.isIdle());
}

test "a runtime with no model of its own refuses a turn it would run in process, and sends one to an endpoint that runs it on its own model" {
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{ .models = &.{}, .remote = execution.remote() });
    defer runtime.deinit();

    try testing.expectError(error.NoModelConfigured, runtime.submitTurn("hello"));
    const adapter = execution.adapter.?;
    execution.adapter = null;
    defer execution.adapter = adapter;
    try runtime.submitTurn("hello");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqualStrings("over the wire", seen.text.items);
}

test "a session over OXAP labels its tools with the title the endpoint lists for each" {
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const labelled = [_]agent_types.AgentTool{.{
        .label = "Echo Back",
        .name = "echo_tool",
        .description = "Echo a word back",
        .parameters_schema_json = "{\"type\":\"object\"}",
        .execute = echoTool,
    }};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
        .tools = &labelled,
    });
    defer execution.destroy();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();

    try testing.expectEqual(@as(usize, 0), runtime.toolLabels().len);
    try runtime.start();
    var label: ?[]const u8 = null;
    for (runtime.toolLabels()) |tool| {
        if (std.mem.eql(u8, tool.name, "echo_tool")) label = tool.label;
    }
    try testing.expectEqualStrings("Echo Back", label.?);
}

test "a turn over OXAP reports its output tokens and the context it filled to the status bar" {
    var script = Script{ .output_tokens = 42 };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .off);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("count");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqual(@as(u64, 42), seen.output_tokens);
    try testing.expect(seen.context_tokens != null);
    try testing.expect(seen.context_tokens.? > 0);
}

test "a run over OXAP with an earlier assistant message counts each message's output tokens from its own completion, not the run's total" {
    var script = Script{ .output_tokens = 42, .preamble_tokens = 5, .tool_first = true, .preamble = "let me check" };
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
        .tools = &echo_tools,
    });
    defer execution.destroy();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();

    try runtime.submitTurn("use the tool");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqualStrings("over the wire", seen.final_text.items);
    try testing.expectEqualSlices(u64, &.{ 5, 42 }, seen.message_tokens.items);
}

test "a reply over OXAP that stops at its output token limit warns the user as the local runtime does" {
    var script = Script{ .stop_reason = .length };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .off);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("long");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expect(seen.output_limit_warned);

    script.stop_reason = .stop;
    try runtime.submitTurn("short");
    var next = Seen{};
    defer next.deinit();
    try drainTurn(&runtime, &next);
    try testing.expectEqual(@as(usize, 0), next.warnings);
}

test "cancelling a turn over OXAP ends it cancelled and the next turn runs on the same session" {
    var script = Script{ .wait_for_cancel = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("wait");
    var waits: usize = 0;
    while (waits < 2000) : (waits += 1) {
        execution.lockInbound();
        const known = execution.run_id.len > 0;
        execution.inbound_mutex.unlock();
        if (known) break;
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    runtime.cancel();
    var cancelled = Seen{};
    defer cancelled.deinit();
    try drainTurn(&runtime, &cancelled);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .cancelled), cancelled.end);

    script.wait_for_cancel = false;
    try runtime.submitTurn("again");
    var next = Seen{};
    defer next.deinit();
    try drainTurn(&runtime, &next);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), next.end);
}

fn waitForShutdown(runtime: *session_runtime.SessionRuntime) bool {
    var waits: usize = 0;
    while (waits < 2000) : (waits += 1) {
        if (runtime.shutdownComplete()) return true;
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    return false;
}

test "a shutdown over the in-process endpoint asks while a run is active, then drains it gracefully and completes once it ends" {
    var script = Script{ .wait_for_cancel = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("wait");
    waitForRun(execution);
    try testing.expectEqual(@as(?session_runtime.Shutdown, .{ .outcome = .choose, .active_runs = 1 }), try runtime.shutdown(null));
    try testing.expect(!runtime.shutdownComplete());
    try testing.expectEqual(@as(?session_runtime.Shutdown, .{ .outcome = .draining, .active_runs = 1 }), try runtime.shutdown(.graceful));
    try testing.expect(!runtime.shutdownComplete());
    runtime.cancel();
    var cancelled = Seen{};
    defer cancelled.deinit();
    try drainTurn(&runtime, &cancelled);
    try testing.expect(waitForShutdown(&runtime));
}

test "a forced shutdown over the in-process endpoint stops at once with a run still active" {
    var script = Script{ .wait_for_cancel = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("wait");
    waitForRun(execution);
    try testing.expectEqual(@as(?session_runtime.Shutdown, .{ .outcome = .stopping, .active_runs = 1 }), try runtime.shutdown(.force));
    try testing.expect(waitForShutdown(&runtime));
    runtime.cancel();
}

test "a shutdown with nothing running over the in-process endpoint stops without asking" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("hello");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_runtime.Shutdown, .{ .outcome = .stopping }), try runtime.shutdown(null));
    try testing.expect(waitForShutdown(&runtime));
}

test "a shutdown answer counts the runs waiting on the user and the prompts it lost, and a refusal is never taken for consent" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try execution.translateLine(
        \\{"type":"endpoint.shutdown.response","in_reply_to":"shutdown-1","payload":{"outcome":"draining","active_runs":[{"session_id":"s","run_id":"r1","status":"running","pending_interactions":["i1"]},{"session_id":"s","run_id":"r2","status":"running"}],"lost":[{"session_id":"s","run_id":"r3"}]}}
    );
    try testing.expectEqual(@as(?OxapExecution.ShutdownAnswer, .{ .answered = .{ .outcome = .draining, .active_runs = 2, .awaiting_input = 1, .lost = 1 } }), execution.shutdown_answer);
    try execution.translateLine(
        \\{"type":"error.response","in_reply_to":"shutdown-2","payload":{"error":{"code":"invalid_payload","message":"mode is graceful or force"}}}
    );
    try testing.expectEqual(@as(?OxapExecution.ShutdownAnswer, .refused), execution.shutdown_answer);
}

test "a hub-attached session has no endpoint of its own to shut down, so quitting only detaches" {
    const execution = try OxapExecution.attach(testing.allocator, "http://127.0.0.1:1", "memory");
    defer execution.destroy();
    try testing.expectEqual(@as(?session_runtime.Shutdown, null), try execution.remote().vtable.shutdown(execution, null));
}

fn waitForRun(execution: *OxapExecution) void {
    var waits: usize = 0;
    while (waits < 2000) : (waits += 1) {
        execution.lockInbound();
        const known = execution.run_id.len > 0;
        execution.inbound_mutex.unlock();
        if (known) return;
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
}

fn waitForReservation(execution: *OxapExecution) void {
    var waits: usize = 0;
    while (waits < 2000) : (waits += 1) {
        execution.lockInbound();
        const admitted = execution.queued_runs.items.len > 0 and execution.queued_runs.items[0].run_id.len > 0;
        execution.inbound_mutex.unlock();
        if (admitted) return;
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
}

fn waitForSteer(execution: *OxapExecution) void {
    var waits: usize = 0;
    while (waits < 2000) : (waits += 1) {
        execution.lockInbound();
        const admitted = execution.steers.items.len > 0 and execution.steers.items[0].admitted;
        execution.inbound_mutex.unlock();
        if (admitted) return;
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
}

test "a follow-up queued during a turn over OXAP runs after it inside the same turn" {
    var script = Script{ .hold_first = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("first");
    waitForRun(execution);
    try runtime.followUp("second");
    try testing.expectEqual(@as(usize, 1), runtime.queuedCounts().follow_up);
    waitForReservation(execution);
    script.released.store(true, .release);

    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqual(@as(usize, 1), seen.agent_starts);
    try testing.expectEqual(@as(usize, 2), script.calls);
    try testing.expectEqualStrings("firstsecond", seen.user_text.items);
    try testing.expectEqualStrings("over the wireover the wire", seen.text.items);
    try testing.expectEqual(@as(usize, 0), runtime.queuedCounts().follow_up);
}

test "clearing a follow-up queued over OXAP cancels its reservation, so the turn ends after the first run" {
    var script = Script{ .hold_first = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("first");
    waitForRun(execution);
    try runtime.followUp("second");
    waitForReservation(execution);
    runtime.clearQueuedMessages();
    try testing.expectEqual(@as(usize, 0), runtime.queuedCounts().follow_up);
    script.released.store(true, .release);

    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqual(@as(usize, 1), script.calls);
    try testing.expectEqualStrings("first", seen.user_text.items);

    try runtime.submitTurn("third");
    var next = Seen{};
    defer next.deinit();
    try drainTurn(&runtime, &next);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), next.end);
    var settle: usize = 0;
    while (settle < 300 and script.calls <= 2) : (settle += 1) {
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    try testing.expectEqual(@as(usize, 2), script.calls);
}

test "a follow-up sent while no turn runs over OXAP starts one" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.start();
    try runtime.followUp("now");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqual(@as(usize, 1), script.calls);
}

test "the first message of a turn over OXAP comes back as the user's message, as the local loop reports it" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("name this session");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqualStrings("name this session", seen.user_text.items);
}

const SavedTranscript = struct {
    missing: bool = false,

    fn load(ctx: *anyopaque, arena: std.mem.Allocator, session_id: []const u8) anyerror!?[]const ai_types.Message {
        const self: *SavedTranscript = @ptrCast(@alignCast(ctx));
        if (self.missing or !std.mem.eql(u8, session_id, "saved-session")) return null;
        const messages = try arena.alloc(ai_types.Message, 1);
        messages[0] = .{ .user = .{ .content = .{ .text = try arena.dupe(u8, "earlier question") }, .timestamp = 0 } };
        return messages;
    }
};

test "reopening the open session under another workspace is refused, since the open session keeps the one it opened with" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    var saved = SavedTranscript{ .missing = true };
    execution.setHistory(.{ .ctx = &saved, .load = SavedTranscript.load });

    try runtime.start();
    const open_id = try testing.allocator.dupe(u8, execution.session_id);
    defer testing.allocator.free(open_id);
    const root = try testing.allocator.dupe(u8, runtime.workingDirectory());
    defer testing.allocator.free(root);
    try testing.expectError(error.OxapReopenRefused, runtime.reopenSaved(open_id, "/tmp/another-workspace"));
    try testing.expectEqualStrings(root, runtime.workingDirectory());
    try testing.expect(runtime.started);
    try runtime.reopenSaved(open_id, root);
    try testing.expectEqualStrings(open_id, execution.session_id);
}

test "a reopen that fails once the open session has stopped keeps a session pumping, so the next turn is not lost" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    var saved = SavedTranscript{};
    execution.setHistory(.{ .ctx = &saved, .load = SavedTranscript.load });
    try runtime.start();

    var unprintable = scripted_model;
    unprintable.provider = "";
    OxapExecution.stop(execution);
    try testing.expectError(error.OxapReopenRefused, OxapExecution.start(execution, execution.sink.?, .{
        .model = unprintable,
        .thinking_level = .low,
        .context_window = null,
        .output = .auto,
        .permission_mode = .bypass,
        .workspace_root = "",
        .resume_session_id = "saved-session",
    }));
    try testing.expect(execution.thread != null);
    try runtime.submitTurn("still answered");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
}

test "reopening the session that is already open keeps it, rather than closing it to open it again" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    var saved = SavedTranscript{ .missing = true };
    execution.setHistory(.{ .ctx = &saved, .load = SavedTranscript.load });

    try runtime.submitTurn("remember this");
    var first = Seen{};
    defer first.deinit();
    try drainTurn(&runtime, &first);
    const open_id = try testing.allocator.dupe(u8, execution.session_id);
    defer testing.allocator.free(open_id);
    try runtime.reopenSaved(open_id, null);
    try testing.expectEqualStrings(open_id, execution.session_id);
    try runtime.submitTurn("and this");
    var second = Seen{};
    defer second.deinit();
    try drainTurn(&runtime, &second);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), second.end);
    try testing.expectEqual(@as(usize, 3), script.last_context_messages);
}

test "a refused reopen before any session opened leaves the runtime unstarted, so the next turn opens one" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    var saved = SavedTranscript{ .missing = true };
    execution.setHistory(.{ .ctx = &saved, .load = SavedTranscript.load });

    try testing.expectError(error.OxapReopenNotSaved, runtime.reopenSaved("saved-session", null));
    try testing.expect(!runtime.started);
    try runtime.submitTurn("a fresh start");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
}

test "a saved session reopened over OXAP compacts before any new turn, as the transcript it loaded is history" {
    var script = Script{ .reply = "the session so far" };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    var saved = SavedTranscript{};
    execution.setHistory(.{ .ctx = &saved, .load = SavedTranscript.load });

    try runtime.start();
    try testing.expectError(error.NothingToCompact, runtime.compact(.{}));
    try runtime.reopenSaved("saved-session", null);
    try runtime.compact(.{});
    var seen = Compactions{};
    defer seen.deinit();
    try drainCompactions(&runtime, &seen, true);
    try testing.expectEqual(@as(?CompactionOutcome, .completed), seen.outcome);
}

test "a saved session reopened over OXAP carries its transcript into the next run" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    var saved = SavedTranscript{};
    execution.setHistory(.{ .ctx = &saved, .load = SavedTranscript.load });

    try runtime.start();
    try runtime.reopenSaved("saved-session", null);
    try testing.expectEqualStrings("saved-session", execution.session_id);
    try runtime.submitTurn("and now");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqual(@as(usize, 2), script.last_context_messages);
    try testing.expectError(error.OxapReopenRefused, runtime.reopenSaved("never-saved", null));
    try testing.expectEqualStrings("saved-session", execution.session_id);

    try runtime.submitTurn("still on the open session");
    var kept = Seen{};
    defer kept.deinit();
    try drainTurn(&runtime, &kept);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), kept.end);
}

test "a model a catalog refresh adds can be switched to over OXAP, and the next run uses it" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.start();
    var fresh = scripted_model;
    fresh.id = "fresh-model";
    const refreshed = [_]ai_types.Model{ scripted_model, fresh };
    try runtime.replaceModels(&refreshed, null);
    try runtime.switchModel("fresh-model");
    try runtime.submitTurn("on the new one");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqualStrings("fresh-model", script.last_model[0..script.last_model_len]);
}

test "a runtime over OXAP refuses what the protocol path cannot carry yet" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try testing.expectError(error.UnavailableOverOxap, runtime.resumeSession());
}

test "a submit the endpoint cannot frame ends the turn in an error instead of leaving it streaming" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    const oversized = try testing.allocator.alloc(u8, in_process_frame_limit + 1);
    defer testing.allocator.free(oversized);
    @memset(oversized, 'x');
    try runtime.submitTurn(oversized);
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .@"error"), seen.end);
    try testing.expect(runtime.isIdle());

    try runtime.submitTurn("after");
    var next = Seen{};
    defer next.deinit();
    try drainTurn(&runtime, &next);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), next.end);
}

test "settings changed on an open OXAP session reach the endpoint and the next run, not only the terminal's own state" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.setThinkingLevel(.high);
    try runtime.start();
    try runtime.setPermissionMode(.ask);
    try runtime.setContextWindow(4096);
    try runtime.setOutput(.{ .tokens = 512 });
    try testing.expectEqual(session_runtime.PermissionMode.ask, runtime.permissionMode());
    try testing.expectEqual(@as(?u32, 4096), runtime.contextWindowOverride());

    try runtime.submitTurn("go");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(ai_types.ThinkingLevel.high, script.last_thinking);
    try testing.expectEqual(@as(?u32, 512), script.last_max_tokens);
}

test "a setting change over OXAP is refused when the session cannot take a live settings update" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.start();
    execution.live_reasoning = false;
    try testing.expectError(error.UnavailableOverOxap, runtime.setPermissionMode(.ask));
    try testing.expectError(error.UnavailableOverOxap, runtime.setContextWindow(4096));
    try testing.expectError(error.UnavailableOverOxap, runtime.setOutput(.max));
    try testing.expectError(error.UnavailableOverOxap, runtime.setWorkspaceRoot("/elsewhere"));
    try testing.expectEqual(session_runtime.PermissionMode.bypass, runtime.permissionMode());
}

test "a thinking level changed on an open OXAP session reaches the next run through a live settings update" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.start();
    try testing.expect(execution.live_reasoning);
    try runtime.setThinkingLevel(.max);
    try testing.expectEqual(ai_types.ThinkingLevel.max, runtime.thinkingLevel());

    try runtime.submitTurn("go");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(ai_types.ThinkingLevel.max, script.last_thinking);
}

test "a thinking level change is refused over OXAP when the session advertises reasoning only at open" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.start();
    const described = try std.json.parseFromSlice(std.json.Value, testing.allocator, "{\"payload\":{\"features\":{\"session.reasoning\":{\"level\":\"native\",\"modes\":[\"session_open\"]}}}}", .{});
    defer described.deinit();
    execution.live_reasoning = advertisesLive(described.value, "session.reasoning");
    try testing.expect(!execution.live_reasoning);
    try testing.expectError(error.UnavailableOverOxap, runtime.setThinkingLevel(.max));
    try testing.expectEqual(ai_types.ThinkingLevel.low, runtime.thinkingLevel());
}

test "an open-time model the OXAP session does not list leaves the session usable on its own default" {
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    var missing = scripted_model;
    missing.id = "missing-model";
    const app_models = [_]ai_types.Model{ scripted_model, missing };
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &app_models,
        .initial_model_id = missing.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();

    try runtime.submitTurn("still works");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
}

fn askedTurn(decision: session_runtime.ToolApprovalDecision) !struct { end: ?session_events.SessionEndReason, approvals: usize, ran: usize } {
    var script = Script{ .tool_first = true };
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
        .tools = &echo_tools,
    });
    defer execution.destroy();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();
    try runtime.setPermissionMode(.ask);
    const before = echo_runs.load(.acquire);

    try runtime.submitTurn("use the tool");
    var approvals: usize = 0;
    var waits: usize = 0;
    while (waits < 5000) : (waits += 1) {
        while (runtime.streamEvents().poll()) |event| {
            var owned_event = event;
            defer owned_event.deinit(testing.allocator);
            switch (owned_event) {
                .tool_approval_requested => |payload| {
                    approvals += 1;
                    try testing.expectEqualStrings("call-1", payload.tool_call_id.slice());
                    try testing.expectEqualStrings("echo_tool", payload.tool_name.slice());
                    try runtime.decideToolApproval(payload.tool_call_id.slice(), decision);
                    try testing.expectError(error.ToolApprovalNotPending, runtime.decideToolApproval(payload.tool_call_id.slice(), decision));
                },
                .agent_end => |payload| return .{ .end = payload.reason, .approvals = approvals, .ran = echo_runs.load(.acquire) - before },
                else => {},
            }
        }
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    return error.TestTurnNeverEnded;
}

const Recorder = struct {
    mutex: std.atomic.Mutex = .unlocked,
    lines: std.ArrayList([]u8) = .empty,

    fn tap(self: *Recorder) Tap {
        return .{ .ctx = self, .line = record };
    }

    fn record(ctx: *anyopaque, line: []const u8) void {
        const self: *Recorder = @ptrCast(@alignCast(ctx));
        while (!self.mutex.tryLock()) std.atomic.spinLoopHint();
        defer self.mutex.unlock();
        const kept = testing.allocator.dupe(u8, line) catch @panic("OOM recording the wire");
        self.lines.append(testing.allocator, kept) catch @panic("OOM recording the wire");
    }

    fn deinit(self: *Recorder) void {
        for (self.lines.items) |line| testing.allocator.free(line);
        self.lines.deinit(testing.allocator);
    }

    fn validate(self: *Recorder) !void {
        var registry = try @import("jsonschema").Registry.initFromBundled(testing.allocator);
        defer registry.deinit();
        var machine = @import("semantic").Machine.init(testing.allocator);
        defer machine.deinit();
        var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
        defer arena_state.deinit();
        for (self.lines.items, 0..) |line, index| {
            const event = try std.json.parseFromSliceLeaky(std.json.Value, arena_state.allocator(), line, .{});
            var validator = @import("jsonschema").Validator.init(testing.allocator, &registry);
            defer validator.deinit();
            if (try validator.validate("envelope.schema.json", event)) |failure| {
                std.debug.print("wire {d} {s} fails {s} at {s}\n", .{ index, event.object.get("type").?.string, failure.keyword, failure.pointer });
                return error.SchemaInvalid;
            }
            try machine.apply(index, event);
        }
        try machine.close();
        for (machine.diagnostics.items) |diagnostic| std.debug.print("wire {d}: {s}\n", .{ diagnostic.index, diagnostic.code });
        try testing.expectEqual(@as(usize, 0), machine.diagnostics.items.len);
    }
};

test "a TUI session over OXAP with an approved tool call, a cancelled turn and a completed one is a trace the validator accepts" {
    var script = Script{ .tool_first = true };
    const models = [_]ai_types.Model{scripted_model};
    var recorder = Recorder{};
    defer recorder.deinit();
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
        .tools = &echo_tools,
    });
    defer execution.destroy();
    execution.tap = recorder.tap();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();
    try runtime.setPermissionMode(.ask);

    try runtime.submitTurn("use the tool");
    var approvals: usize = 0;
    var tool_end: ?session_events.SessionEndReason = null;
    var waits: usize = 0;
    while (tool_end == null and waits < 5000) : (waits += 1) {
        while (runtime.streamEvents().poll()) |event| {
            var owned_event = event;
            defer owned_event.deinit(testing.allocator);
            switch (owned_event) {
                .tool_approval_requested => |payload| {
                    approvals += 1;
                    try runtime.decideToolApproval(payload.tool_call_id.slice(), .approve);
                },
                .agent_end => |payload| tool_end = payload.reason,
                else => {},
            }
        }
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), tool_end);
    try testing.expectEqual(@as(usize, 1), approvals);

    script.wait_for_cancel = true;
    try runtime.submitTurn("wait");
    waitForRun(execution);
    runtime.cancel();
    var cancelled = Seen{};
    defer cancelled.deinit();
    try drainTurn(&runtime, &cancelled);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .cancelled), cancelled.end);

    script.wait_for_cancel = false;
    try runtime.submitTurn("again");
    var completed = Seen{};
    defer completed.deinit();
    try drainTurn(&runtime, &completed);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), completed.end);

    runtime.stop();
    execution.tap = null;
    var kinds = std.StringHashMap(void).init(testing.allocator);
    defer kinds.deinit();
    for (recorder.lines.items) |line| {
        inline for (.{ "action.permission.requested", "action.permission.resolve.request", "action.call.completed", "run.cancelled", "run.completed" }) |kind| {
            if (std.mem.indexOf(u8, line, "\"type\":\"" ++ kind ++ "\"") != null) try kinds.put(kind, {});
        }
    }
    try testing.expectEqual(@as(u32, 5), kinds.count());
    try recorder.validate();
}

test "an in-process session hands the loop's own records over, tool calls and results included, which the OXAP events cannot rebuild" {
    var script = Script{ .tool_first = true };
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
        .tools = &echo_tools,
    });
    defer execution.destroy();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();
    try testing.expect(runtime.recordsFromEndpoint());

    try runtime.submitTurn("use the tool");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);

    var tool_calls: usize = 0;
    var tool_results: usize = 0;
    var ends: usize = 0;
    while (runtime.takeEndpointRecord()) |record| {
        var owned = record;
        defer owned.deinit(testing.allocator);
        switch (owned) {
            .message_end => |payload| {
                if (payload.role == .assistant and std.mem.indexOf(u8, payload.tool_calls_json.slice(), "call-1") != null) tool_calls += 1;
                if (payload.role == .tool_result and std.mem.eql(u8, payload.tool_call_id.slice(), "call-1")) tool_results += 1;
            },
            .agent_end => ends += 1,
            else => {},
        }
    }
    try testing.expectEqual(@as(usize, 1), tool_calls);
    try testing.expectEqual(@as(usize, 1), tool_results);
    try testing.expectEqual(@as(usize, 1), ends);
}

test "a notice the execution writes itself is kept with the endpoint's records, since the loop never saw it" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try runtime.start();

    try execution.translateLine("{\"control\":\"stream.lost\",\"message\":\"the stream went away\"}");
    var kept = runtime.takeEndpointRecord() orelse return error.TestExpectedRecord;
    defer kept.deinit(testing.allocator);
    try testing.expectEqualStrings("the stream went away", kept.system_warning.message.slice());
    try testing.expect(runtime.takeEndpointRecord() == null);
}

test "a session with no in-process endpoint has no records to hand over" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try testing.expect(runtime.recordsFromEndpoint());
    const adapter = execution.adapter.?;
    execution.adapter = null;
    defer execution.adapter = adapter;
    try testing.expect(!runtime.recordsFromEndpoint());
    try testing.expect(runtime.takeEndpointRecord() == null);
}

test "in ask mode over OXAP the model's tool call waits for the user's approval and then runs" {
    const outcome = try askedTurn(.approve);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), outcome.end);
    try testing.expectEqual(@as(usize, 1), outcome.approvals);
    try testing.expectEqual(@as(usize, 1), outcome.ran);
}

test "in ask mode over OXAP a denied tool call never runs and the turn still ends" {
    const outcome = try askedTurn(.reject);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), outcome.end);
    try testing.expectEqual(@as(usize, 1), outcome.approvals);
    try testing.expectEqual(@as(usize, 0), outcome.ran);
}

test "a completed call over OXAP shows the loop's own result text, as the local loop shows it" {
    var script = Script{ .tool_first = true };
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
        .tools = &echo_tools,
    });
    defer execution.destroy();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();

    try runtime.submitTurn("use the tool");
    var ended_ok = false;
    var text_seen = false;
    var ended = false;
    var waits: usize = 0;
    while (!ended and waits < 5000) : (waits += 1) {
        while (runtime.streamEvents().poll()) |event| {
            var owned_event = event;
            defer owned_event.deinit(testing.allocator);
            switch (owned_event) {
                .tool_execution_end => |payload| ended_ok = !payload.is_error,
                .message_end => |payload| if (payload.role == .tool_result) {
                    text_seen = !payload.is_error and std.mem.eql(u8, payload.text.slice(), "echoed") and std.mem.eql(u8, payload.tool_call_id.slice(), "call-1");
                },
                .agent_end => ended = true,
                else => {},
            }
        }
        if (!ended) std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    try testing.expect(ended);
    try testing.expect(ended_ok);
    try testing.expect(text_seen);
}

test "a completed call over OXAP carries the loop's byte counts and token estimate, which the TUI shows beside the call" {
    var script = Script{ .tool_first = true };
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
        .tools = &echo_tools,
    });
    defer execution.destroy();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();

    try runtime.submitTurn("use the tool");
    var returned_bytes: u64 = 0;
    var estimated_tokens: u64 = 0;
    var ended = false;
    var waits: usize = 0;
    while (!ended and waits < 5000) : (waits += 1) {
        while (runtime.streamEvents().poll()) |event| {
            var owned_event = event;
            defer owned_event.deinit(testing.allocator);
            switch (owned_event) {
                .tool_execution_end => |payload| {
                    returned_bytes = payload.returned_total_bytes;
                    estimated_tokens = payload.estimated_returned_tokens;
                },
                .agent_end => ended = true,
                else => {},
            }
        }
        if (!ended) std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    try testing.expect(ended);
    try testing.expect(returned_bytes > 0);
    try testing.expect(estimated_tokens > 0);
}

test "another endpoint's result shaped like text and details is shown as it came, since only the oxap extension carries the text" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try runtime.start();

    try execution.translateLine("{\"type\":\"action.call.completed\",\"session_id\":\"s\",\"run_id\":\"r\",\"payload\":{\"tool_call_id\":\"c\",\"name\":\"native\",\"result\":{\"text\":\"native text\",\"details\":{\"a\":1}}}}");
    var raw = false;
    var shown = false;
    while (runtime.streamEvents().poll()) |event| {
        var owned = event;
        defer owned.deinit(testing.allocator);
        switch (owned) {
            .tool_execution_end => |payload| raw = std.mem.indexOf(u8, payload.result_json.slice(), "native text") != null,
            .message_end => |payload| if (payload.role == .tool_result) {
                shown = true;
            },
            else => {},
        }
    }
    try testing.expect(raw);
    try testing.expect(!shown);
}

fn assistantTokensFrom(runtime: *session_runtime.SessionRuntime, tokens: *std.ArrayList(u64)) !void {
    while (runtime.streamEvents().poll()) |event| {
        var owned = event;
        defer owned.deinit(testing.allocator);
        switch (owned) {
            .message_end => |payload| if (payload.role == .assistant) try tokens.append(testing.allocator, payload.output_tokens),
            else => {},
        }
    }
}

test "an endpoint that sends no content.completed leaves a run of several messages to the estimate rather than crediting its usage to the last" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try runtime.start();
    var tokens = std.ArrayList(u64).empty;
    defer tokens.deinit(testing.allocator);

    execution.turn_open.store(true, .release);
    try execution.translateLine("{\"type\":\"content.delta\",\"session_id\":\"s\",\"run_id\":\"r\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"r\",\"part\":{\"type\":\"text\",\"text\":\"let me check\"}}}");
    try execution.translateLine("{\"type\":\"action.call.requested\",\"session_id\":\"s\",\"run_id\":\"r\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"r\",\"tool_call_id\":\"c\",\"name\":\"native\",\"arguments_json\":{}}}");
    try execution.translateLine("{\"type\":\"content.delta\",\"session_id\":\"s\",\"run_id\":\"r\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"r\",\"part\":{\"type\":\"text\",\"text\":\"done\"}}}");
    try execution.translateLine("{\"type\":\"run.completed\",\"session_id\":\"s\",\"run_id\":\"r\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"r\",\"final_response\":{\"role\":\"assistant\",\"content\":\"done\"},\"stop_reason\":\"end_turn\",\"usage\":{\"output_tokens\":42}}}");
    try assistantTokensFrom(&runtime, &tokens);
    try testing.expectEqualSlices(u64, &.{ 0, 0 }, tokens.items);
}

test "an endpoint that sends no content.completed has its run's usage credited to a run of one message" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try runtime.start();
    var tokens = std.ArrayList(u64).empty;
    defer tokens.deinit(testing.allocator);

    execution.turn_open.store(true, .release);
    try execution.translateLine("{\"type\":\"content.delta\",\"session_id\":\"s\",\"run_id\":\"r2\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"r2\",\"part\":{\"type\":\"text\",\"text\":\"hi\"}}}");
    try execution.translateLine("{\"type\":\"run.completed\",\"session_id\":\"s\",\"run_id\":\"r2\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"r2\",\"final_response\":{\"role\":\"assistant\",\"content\":\"hi\"},\"stop_reason\":\"end_turn\",\"usage\":{\"output_tokens\":42}}}");
    try assistantTokensFrom(&runtime, &tokens);
    try testing.expectEqualSlices(u64, &.{42}, tokens.items);
}

fn failedCallEvents(allocator: std.mem.Allocator) !void {
    var execution = OxapExecution{ .allocator = allocator };
    const parsed = try std.json.parseFromSlice(std.json.Value, allocator, "{\"tool_call_id\":\"call-1\",\"name\":\"echo_tool\"}", .{});
    defer parsed.deinit();
    var ended = try execution.toolEnd(parsed.value.object, "{\"rejected\":true}", true);
    defer ended.deinit(allocator);
    var shown = try execution.toolResultMessage(parsed.value.object, "{\"rejected\":true}", "Tool execution rejected by user", true);
    defer shown.deinit(allocator);
}

test "a failed call's events free what they built at every allocation that fails" {
    try std.testing.checkAllAllocationFailures(std.heap.smp_allocator, failedCallEvents, .{});
}

test "a denied call over OXAP shows the loop's own result text beside its details, as the local loop shows it" {
    var script = Script{ .tool_first = true };
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
        .tools = &echo_tools,
    });
    defer execution.destroy();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();
    try runtime.setPermissionMode(.ask);

    try runtime.submitTurn("use the tool");
    var details_seen = false;
    var text_seen = false;
    var ended = false;
    var waits: usize = 0;
    while (!ended and waits < 5000) : (waits += 1) {
        while (runtime.streamEvents().poll()) |event| {
            var owned_event = event;
            defer owned_event.deinit(testing.allocator);
            switch (owned_event) {
                .tool_approval_requested => |payload| try runtime.decideToolApproval(payload.tool_call_id.slice(), .reject),
                .tool_execution_end => |payload| details_seen = payload.is_error and std.mem.eql(u8, payload.result_json.slice(), "{\"rejected\":true}"),
                .message_end => |payload| if (payload.role == .tool_result) {
                    text_seen = payload.is_error and std.mem.eql(u8, payload.text.slice(), "Tool execution rejected by user") and std.mem.eql(u8, payload.tool_call_id.slice(), "call-1");
                },
                .agent_end => ended = true,
                else => {},
            }
        }
        if (!ended) std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    try testing.expect(ended);
    try testing.expect(details_seen);
    try testing.expect(text_seen);
}

test "a switch to a model the OXAP session does not list is refused until a catalog refresh lists it" {
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    var unlisted = scripted_model;
    unlisted.id = "unlisted-model";
    const app_models = [_]ai_types.Model{ scripted_model, unlisted };
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &app_models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();
    try runtime.start();

    try testing.expectError(error.ModelNotFound, runtime.switchModel("unlisted-model"));
    try testing.expectEqualStrings(scripted_model.id, runtime.currentModel().?.id);
    try runtime.replaceModels(&.{unlisted}, null);
    try testing.expectEqualStrings("unlisted-model", runtime.currentModel().?.id);
}

const AwayStub = struct {
    memory: @import("memory_adapter").Adapter,
    second: ?*@import("memory_adapter").Adapter = null,
    opened: usize = 0,
    refuse: bool = false,
    refuse_sessions: bool = false,
    refuse_models: bool = false,

    var unlisted: adapter_contract.Session.VTable = undefined;

    fn open(ctx: *anyopaque, model: ai_types.Model) anyerror!Served {
        const self: *AwayStub = @ptrCast(@alignCast(ctx));
        if (!std.mem.eql(u8, model.api, away_api)) return error.TestUnexpectedResult;
        if (self.refuse) return error.OpenCodeUnavailable;
        self.opened += 1;
        if (self.refuse_sessions) return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = refuseSession } };
        if (self.refuse_models) return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = openUnlisted } };
        if (self.opened > 1) if (self.second) |next| return next.adapter();
        return self.memory.adapter();
    }

    fn probe(ptr: *anyopaque, refusal: *adapter_contract.Refusal) adapter_contract.Failure!adapter_contract.Descriptor {
        const self: *AwayStub = @ptrCast(@alignCast(ptr));
        const served = self.memory.adapter();
        return served.vtable.probe(served.ptr, refusal);
    }

    fn openUnlisted(ptr: *anyopaque, arena: std.mem.Allocator, request: adapter_contract.OpenRequest, refusal: *adapter_contract.Refusal) adapter_contract.Failure!adapter_contract.Session {
        const self: *AwayStub = @ptrCast(@alignCast(ptr));
        const served = self.memory.adapter();
        var opened = try served.vtable.open(served.ptr, arena, request, refusal);
        unlisted = opened.vtable.*;
        unlisted.models = null;
        opened.vtable = &unlisted;
        return opened;
    }

    fn refuseSession(ptr: *anyopaque, arena: std.mem.Allocator, request: adapter_contract.OpenRequest, refusal: *adapter_contract.Refusal) adapter_contract.Failure!adapter_contract.Session {
        _ = ptr;
        _ = arena;
        _ = request;
        return refusal.fail(error.BackendFailed, "no session today");
    }
};

const away_model = ai_types.Model{
    .id = "mimo-v2.6-flash-free",
    .name = "MiMo Flash Free",
    .api = away_api,
    .provider = "opencode",
    .base_url = "",
    .reasoning = false,
    .input = &.{"text"},
    .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
    .context_window = 200_000,
    .max_tokens = 32_000,
};

test "an OpenCode model moves the session onto OpenCode's endpoint, and a loop model brings it back on a new session" {
    var away = AwayStub{ .memory = @import("memory_adapter").Adapter.init(testing.allocator) };
    defer away.memory.deinit();
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const app_models = [_]ai_types.Model{ scripted_model, away_model };
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    execution.setAway(.{ .ctx = &away, .open = AwayStub.open });
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &app_models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();
    try runtime.start();
    const first = try testing.allocator.dupe(u8, execution.session_id);
    defer testing.allocator.free(first);

    try runtime.switchModelExact(away_model);
    try testing.expectEqual(@as(usize, 1), away.opened);
    try testing.expect(execution.home != null);
    try testing.expect(!runtime.recordsFromEndpoint());
    try testing.expectEqualStrings(away_model.id, runtime.currentModel().?.id);

    try runtime.switchModelExact(scripted_model);
    try testing.expect(execution.home == null);
    try testing.expect(runtime.recordsFromEndpoint());
    try testing.expect(!std.mem.eql(u8, first, execution.session_id));
    try runtime.submitTurn("hello");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqualStrings("over the wire", seen.final_text.items);
}

test "a second OpenCode model opens its session on the adapter opened for it, and the first one's endpoint is let go" {
    var second = @import("memory_adapter").Adapter.init(testing.allocator);
    defer second.deinit();
    var away = AwayStub{ .memory = @import("memory_adapter").Adapter.init(testing.allocator), .second = &second };
    defer away.memory.deinit();
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    var other = away_model;
    other.id = "opencode/big-pickle";
    const app_models = [_]ai_types.Model{ scripted_model, away_model, other };
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    execution.setAway(.{ .ctx = &away, .open = AwayStub.open });
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &app_models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();
    try runtime.start();

    try runtime.switchModelExact(away_model);
    try testing.expectEqual(@as(*anyopaque, @ptrCast(&away.memory)), execution.endpoint.?.adapter.ptr);
    try runtime.switchModelExact(other);
    try testing.expectEqual(@as(usize, 2), away.opened);
    try testing.expectEqual(@as(*anyopaque, @ptrCast(&second)), execution.endpoint.?.adapter.ptr);
    try testing.expect(execution.home != null);
    try testing.expectEqual(@as(usize, 1), execution.endpoint.?.entries.items.len);
}

test "picking the OpenCode model already in use keeps its session" {
    var away = AwayStub{ .memory = @import("memory_adapter").Adapter.init(testing.allocator) };
    defer away.memory.deinit();
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const app_models = [_]ai_types.Model{ scripted_model, away_model };
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    execution.setAway(.{ .ctx = &away, .open = AwayStub.open });
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &app_models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();
    try runtime.start();

    try runtime.switchModelExact(away_model);
    const moved = try testing.allocator.dupe(u8, execution.session_id);
    defer testing.allocator.free(moved);
    try runtime.switchModelExact(away_model);
    try testing.expectEqual(@as(usize, 1), away.opened);
    try testing.expectEqualStrings(moved, execution.session_id);
}

test "a saved loop session reopened on an OpenCode model opens a new OpenCode session instead" {
    var away = AwayStub{ .memory = @import("memory_adapter").Adapter.init(testing.allocator) };
    defer away.memory.deinit();
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const app_models = [_]ai_types.Model{ scripted_model, away_model };
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    execution.setAway(.{ .ctx = &away, .open = AwayStub.open });
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &app_models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();

    try runtime.switchModelExact(away_model);
    try runtime.reopenSaved("loop-session-saved", null);
    try testing.expect(execution.home != null);
    try testing.expect(!std.mem.eql(u8, "loop-session-saved", execution.session_id));
}

test "a session opened on an OpenCode model opens on OpenCode's endpoint, not the loop's" {
    var away = AwayStub{ .memory = @import("memory_adapter").Adapter.init(testing.allocator) };
    defer away.memory.deinit();
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const app_models = [_]ai_types.Model{ scripted_model, away_model };
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    execution.setAway(.{ .ctx = &away, .open = AwayStub.open });
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &app_models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();

    try runtime.switchModelExact(away_model);
    try testing.expectEqual(@as(usize, 0), away.opened);
    try runtime.start();
    try testing.expectEqual(@as(usize, 1), away.opened);
    try testing.expect(execution.home != null);
    try testing.expect(!runtime.recordsFromEndpoint());
}

test "an OpenCode model that cannot be reached leaves the session where it was" {
    try expectUnmoved(.{ .refuse = true }, error.OpenCodeUnavailable);
}

test "an OpenCode endpoint that refuses the session hands the loop's own session back, still running" {
    try expectUnmoved(.{ .refuse_sessions = true }, error.OxapRequestRefused);
}

test "an OpenCode session that opens but cannot list its models hands back the loop's session, history and all" {
    try expectUnmoved(.{ .refuse_models = true }, error.OxapRequestRefused);
}

const Refusing = struct { refuse: bool = false, refuse_sessions: bool = false, refuse_models: bool = false };

fn expectUnmoved(refusing: Refusing, expected: anyerror) !void {
    try expectUnmovedWith(refusing, expected, false);
    try expectUnmovedWith(refusing, expected, true);
}

fn expectUnmovedWith(refusing: Refusing, expected: anyerror, history: bool) !void {
    var away = AwayStub{ .memory = @import("memory_adapter").Adapter.init(testing.allocator), .refuse = refusing.refuse, .refuse_sessions = refusing.refuse_sessions, .refuse_models = refusing.refuse_models };
    defer away.memory.deinit();
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const app_models = [_]ai_types.Model{ scripted_model, away_model };
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    execution.setAway(.{ .ctx = &away, .open = AwayStub.open });
    var runtime = try session_runtime.SessionRuntime.init(testing.allocator, .{
        .models = &app_models,
        .initial_model_id = scripted_model.id,
        .remote = execution.remote(),
    });
    defer runtime.deinit();
    try runtime.start();

    const first = try testing.allocator.dupe(u8, execution.session_id);
    defer testing.allocator.free(first);
    execution.has_history.store(history, .release);

    try testing.expectError(expected, runtime.switchModelExact(away_model));
    try testing.expectEqual(history, execution.has_history.load(.acquire));
    try testing.expect(execution.home == null);
    try testing.expect(runtime.recordsFromEndpoint());
    try testing.expectEqualStrings(first, execution.session_id);
    try testing.expectEqualStrings(scripted_model.id, runtime.currentModel().?.id);
    try runtime.submitTurn("hello");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqualStrings("over the wire", seen.final_text.items);
}

test "a lost stream warns and ends the turn instead of leaving it to stream forever" {
    var script = Script{ .wait_for_cancel = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try runtime.submitTurn("wait");
    var waits: usize = 0;
    while (waits < 2000 and !execution.turn_open.load(.acquire)) : (waits += 1) {
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    try execution.translateLine("{\"control\":\"stream.lost\",\"run_id\":\"r\",\"after\":1,\"code\":\"frame_limit\",\"message\":\"lost\"}");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .@"error"), seen.end);
}

test "a cancel that lands before the run has started is held and sent once it starts" {
    var script = Script{ .wait_for_cancel = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try runtime.submitTurn("wait");
    runtime.cancel();
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .cancelled), seen.end);
}

test "a stopped execution restarts with a live pump" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try runtime.start();
    runtime.stop();
    try runtime.submitTurn("after a restart");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
}

test "a model refresh during a turn over OXAP is refused rather than switching the running session" {
    var script = Script{ .wait_for_cancel = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try runtime.submitTurn("wait");
    try testing.expect(!runtime.isIdle());
    try testing.expectError(error.AgentAlreadyStreaming, runtime.replaceModels(&.{scripted_model}, null));
    runtime.cancel();
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
}

const Captured = struct {
    ends: usize = 0,
    user_messages: usize = 0,
    warnings: usize = 0,

    fn sink(self: *Captured) session_runtime.EventSink {
        return .{ .ctx = self, .push = push };
    }

    fn push(ctx: *anyopaque, event: SessionEvent) void {
        const self: *Captured = @ptrCast(@alignCast(ctx));
        var owned = event;
        defer owned.deinit(testing.allocator);
        if (owned == .agent_end) self.ends += 1;
        if (owned == .system_warning) self.warnings += 1;
        if (owned == .message_end and owned.message_end.role == .user) self.user_messages += 1;
    }
};

test "a held turn ends when the reservation it waits on settles without ever starting" {
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    var captured = Captured{};
    execution.sink = captured.sink();
    execution.run_id = try testing.allocator.dupe(u8, "run-1");
    execution.turn_open.store(true, .release);
    try execution.queued_runs.append(testing.allocator, .{
        .text = try testing.allocator.dupe(u8, "later"),
        .submit_id = try testing.allocator.dupe(u8, "queue-1"),
        .run_id = try testing.allocator.dupe(u8, "run-2"),
    });

    try execution.translateLine("{\"type\":\"run.completed\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"run-1\",\"stop_reason\":\"end_turn\",\"final_response\":{\"role\":\"assistant\",\"content\":\"done\"}}}");
    try testing.expectEqual(@as(usize, 0), captured.ends);
    try testing.expect(execution.turn_open.load(.acquire));

    try execution.translateLine("{\"type\":\"run.cancelled\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"run-2\"}}");
    try testing.expectEqual(@as(usize, 1), captured.ends);
    try testing.expect(!execution.turn_open.load(.acquire));
    try testing.expectEqual(@as(usize, 0), execution.queued_runs.items.len);
}

test "a reserved follow-up that fails before it starts says why instead of vanishing" {
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    var captured = Captured{};
    execution.sink = captured.sink();
    execution.run_id = try testing.allocator.dupe(u8, "run-1");
    execution.turn_open.store(true, .release);
    try execution.queued_runs.append(testing.allocator, .{
        .text = try testing.allocator.dupe(u8, "later"),
        .submit_id = try testing.allocator.dupe(u8, "queue-1"),
        .run_id = try testing.allocator.dupe(u8, "run-2"),
    });

    try execution.translateLine("{\"type\":\"run.completed\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"run-1\",\"stop_reason\":\"end_turn\",\"final_response\":{\"role\":\"assistant\",\"content\":\"done\"}}}");
    try testing.expectEqual(@as(usize, 0), captured.warnings);
    try execution.translateLine("{\"type\":\"run.failed\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"run-2\",\"error\":{\"code\":\"backend_failed\",\"message\":\"the follow-up could not start\"}}}");
    try testing.expectEqual(@as(usize, 1), captured.warnings);
    try testing.expectEqual(@as(usize, 1), captured.ends);
    try testing.expect(!execution.turn_open.load(.acquire));
}

test "a follow-up is refused once the turn is cancelling or closed, rather than queued where nothing will run it" {
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    var captured = Captured{};
    execution.sink = captured.sink();
    execution.run_id = try testing.allocator.dupe(u8, "run-1");
    execution.turn_open.store(true, .release);

    OxapExecution.cancel(execution);
    try testing.expectError(error.AgentAlreadyStreaming, OxapExecution.followUp(execution, "after the abort"));
    try testing.expectEqual(@as(usize, 0), execution.queued_runs.items.len);

    execution.cancelling = false;
    try execution.translateLine("{\"type\":\"run.completed\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"run-1\",\"stop_reason\":\"end_turn\",\"final_response\":{\"role\":\"assistant\",\"content\":\"done\"}}}");
    try testing.expectEqual(@as(usize, 1), captured.ends);
    try testing.expectError(error.AgentAlreadyStreaming, OxapExecution.followUp(execution, "after the end"));
    try testing.expectEqual(@as(usize, 0), execution.queued_runs.items.len);
}

test "a follow-up on a hub-attached session is sent to the hub as a queued submit" {
    const execution = try OxapExecution.attach(testing.allocator, "http://127.0.0.1:1", "memory");
    defer execution.destroy();
    execution.turn_open.store(true, .release);
    try OxapExecution.followUp(execution, "later");
    try testing.expectEqual(@as(usize, 1), execution.queued_runs.items.len);
    try testing.expectEqual(@as(usize, 1), execution.inbound.items.len);
    const sent = execution.inbound.items[0];
    try testing.expect(std.mem.indexOf(u8, sent, "\"delivery\":\"queue\"") != null);
    try testing.expect(std.mem.indexOf(u8, sent, execution.queued_runs.items[0].submit_id) != null);
}

test "a held turn ends when the endpoint refuses the last reservation it waits on" {
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    var captured = Captured{};
    execution.sink = captured.sink();
    execution.run_id = try testing.allocator.dupe(u8, "run-1");
    execution.turn_open.store(true, .release);
    try execution.queued_runs.append(testing.allocator, .{
        .text = try testing.allocator.dupe(u8, "later"),
        .submit_id = try testing.allocator.dupe(u8, "queue-1"),
    });

    try execution.translateLine("{\"type\":\"run.completed\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"run-1\",\"stop_reason\":\"end_turn\",\"final_response\":{\"role\":\"assistant\",\"content\":\"done\"}}}");
    try testing.expectEqual(@as(usize, 0), captured.ends);
    try execution.translateLine("{\"type\":\"error.response\",\"in_reply_to\":\"queue-1\",\"payload\":{\"error\":{\"code\":\"queue_full\",\"message\":\"the queue is full\"}}}");
    try testing.expectEqual(@as(usize, 1), captured.warnings);
    try testing.expectEqual(@as(usize, 1), captured.ends);
    try testing.expect(!execution.turn_open.load(.acquire));
}

test "a reservation not yet admitted is never taken by the current run's own start" {
    var script = Script{};
    const models = [_]ai_types.Model{scripted_model};
    const execution = try OxapExecution.create(testing.allocator, .{
        .protocol = .{ .stream_fn = scriptedStream, .ctx = &script },
        .models = &models,
        .initial_model_id = scripted_model.id,
    });
    defer execution.destroy();
    var captured = Captured{};
    execution.sink = captured.sink();
    execution.turn_open.store(true, .release);
    try execution.queued_runs.append(testing.allocator, .{
        .text = try testing.allocator.dupe(u8, "later"),
        .submit_id = try testing.allocator.dupe(u8, "queue-1"),
    });

    try execution.translateLine("{\"type\":\"run.started\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"run-1\",\"status\":\"running\"}}");
    try testing.expectEqual(@as(usize, 0), captured.user_messages);
    try testing.expectEqual(@as(usize, 1), execution.queued_runs.items.len);
}

test "a thinking level change over OXAP waits for the open turn to end instead of committing early" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.start();
    execution.turn_open.store(true, .release);
    try testing.expectError(error.RunInProgress, runtime.setThinkingLevel(.max));
    try testing.expectEqual(ai_types.ThinkingLevel.low, runtime.thinkingLevel());
    execution.turn_open.store(false, .release);
    try runtime.setThinkingLevel(.max);
    try testing.expectEqual(ai_types.ThinkingLevel.max, runtime.thinkingLevel());
}

const Compactions = struct {
    in_run_started: usize = 0,
    in_run_completed: usize = 0,
    started: usize = 0,
    outcome: ?CompactionOutcome = null,
    text: std.ArrayList(u8) = .empty,
    agent_end: ?session_events.SessionEndReason = null,

    fn deinit(self: *Compactions) void {
        self.text.deinit(testing.allocator);
    }
};

fn drainCompactions(runtime: *session_runtime.SessionRuntime, seen: *Compactions, until_requested: bool) !void {
    var waits: usize = 0;
    while (waits < 5000) : (waits += 1) {
        while (runtime.streamEvents().poll()) |event| {
            var owned_event = event;
            defer owned_event.deinit(testing.allocator);
            switch (owned_event) {
                .compaction_start => |payload| if (payload.in_run) {
                    seen.in_run_started += 1;
                } else {
                    seen.started += 1;
                },
                .compaction_end => |payload| if (payload.in_run) {
                    if (payload.outcome == .completed) seen.in_run_completed += 1;
                } else {
                    seen.outcome = payload.outcome;
                    try seen.text.appendSlice(testing.allocator, payload.text.slice());
                    if (until_requested) return;
                },
                .agent_end => |payload| {
                    seen.agent_end = payload.reason;
                    if (!until_requested) return;
                },
                else => {},
            }
        }
        std.testing.io.sleep(.fromNanoseconds(std.time.ns_per_ms), .boot) catch {};
    }
    return error.TestTurnNeverEnded;
}

test "a compaction over OXAP runs the endpoint's compaction and ends on its summary" {
    var script = Script{ .reply = "the session so far" };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("remember the parser");
    var turn = Seen{};
    defer turn.deinit();
    try drainTurn(&runtime, &turn);

    try runtime.compact(.{ .focus = "the parser" });
    var seen = Compactions{};
    defer seen.deinit();
    try drainCompactions(&runtime, &seen, true);
    try testing.expect(!execution.turn_open.load(.acquire));
    try testing.expect(!execution.compacting);
    try testing.expectEqual(@as(usize, 1), seen.started);
    try testing.expectEqual(@as(?CompactionOutcome, .completed), seen.outcome);
    try testing.expect(seen.text.items.len > 0);
    try testing.expect(seen.agent_end == null);
    try testing.expectEqual(@as(usize, 2), script.calls);

    try runtime.submitTurn("and after");
    var after = Seen{};
    defer after.deinit();
    try drainTurn(&runtime, &after);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), after.end);
}

test "a compaction over OXAP with nothing to compact is refused before anything is sent, as the local loop refuses it" {
    var script = Script{ .reply = "the session so far" };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.start();
    try testing.expectError(error.NothingToCompact, runtime.compact(.{}));
    try testing.expect(runtime.streamEvents().poll() == null);
    try testing.expect(!execution.turn_open.load(.acquire));

    try runtime.submitTurn("remember the parser");
    var turn = Seen{};
    defer turn.deinit();
    try drainTurn(&runtime, &turn);
    try runtime.compact(.{});
    var seen = Compactions{};
    defer seen.deinit();
    try drainCompactions(&runtime, &seen, true);
    try testing.expectEqual(@as(?CompactionOutcome, .completed), seen.outcome);
    try testing.expectError(error.NothingToCompact, runtime.compact(.{}));

    try runtime.submitTurn("and after");
    var after = Seen{};
    defer after.deinit();
    try drainTurn(&runtime, &after);
    try runtime.compact(.{});
    var again = Compactions{};
    defer again.deinit();
    try drainCompactions(&runtime, &again, true);
    try testing.expectEqual(@as(?CompactionOutcome, .completed), again.outcome);
}

test "an autocompact setting reaches the endpoint as its policy, and the next run compacts inside itself" {
    var script = Script{ .tool_first = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.setCompactionPolicy("{\"kind\":\"tokens\",\"tokens\":1}");
    try testing.expectEqualStrings("{\"kind\":\"tokens\",\"tokens\":1}", execution.sent_policy);
    try runtime.submitTurn("use the tool");
    var seen = Compactions{};
    defer seen.deinit();
    try drainCompactions(&runtime, &seen, false);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.agent_end);
    try testing.expectEqual(@as(usize, 1), seen.in_run_started);
    try testing.expectEqual(@as(usize, 1), seen.in_run_completed);
    try testing.expectEqual(@as(usize, 0), seen.started);
}

test "a compaction and a policy are refused before anything is sent when the session does not carry them" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.start();
    execution.live_compaction = false;
    execution.live_policy = false;
    try testing.expectError(error.UnavailableOverOxap, runtime.compact(.{}));
    try testing.expectError(error.UnavailableOverOxap, runtime.setCompactionPolicy("{\"kind\":\"off\"}"));
    try testing.expect(runtime.isIdle());
    try testing.expectEqual(@as(usize, 0), execution.sent_policy.len);
}

test "a compaction in flight refuses a follow-up, a refused settings update forgets the policy, and a torn-down turn forgets the compaction" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();
    try runtime.start();

    execution.compacting = true;
    try testing.expectError(error.CompactionInProgress, OxapExecution.followUp(execution, "later"));
    execution.endTurn(.@"error");
    try testing.expect(!execution.compacting);
    while (runtime.streamEvents().poll()) |event| {
        var owned = event;
        owned.deinit(testing.allocator);
    }

    try runtime.setCompactionPolicy("{\"kind\":\"share\",\"share_percent\":50}");
    try testing.expect(execution.sent_policy.len > 0);
    try execution.translateLine("{\"type\":\"error.response\",\"in_reply_to\":\"settings-9\",\"payload\":{\"error\":{\"code\":\"run_active\",\"message\":\"busy\"}}}");
    try testing.expectEqual(@as(usize, 0), execution.sent_policy.len);
}

test "a steer sent during a turn over OXAP joins it at the next turn boundary and is shown once applied" {
    var script = Script{ .hold_first = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("first");
    waitForRun(execution);
    try runtime.steer("change course");
    try testing.expectEqual(@as(usize, 1), runtime.queuedCounts().steering);
    try testing.expectEqual(@as(u64, 0), runtime.steersConsumedCount());
    waitForSteer(execution);
    script.released.store(true, .release);

    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqual(@as(usize, 1), seen.agent_starts);
    try testing.expectEqual(@as(usize, 2), script.calls);
    try testing.expectEqualStrings("firstchange course", seen.user_text.items);
    try testing.expectEqual(@as(usize, 0), seen.warnings);
    try testing.expectEqual(@as(usize, 0), runtime.queuedCounts().steering);
    try testing.expectEqual(@as(u64, 1), runtime.steersConsumedCount());
}

test "a steer sent while no turn runs over OXAP starts one and counts as settled" {
    var script = Script{};
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.start();
    try runtime.steer("now");
    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .completed), seen.end);
    try testing.expectEqual(@as(usize, 1), script.calls);
    try testing.expectEqual(@as(u64, 1), runtime.steersConsumedCount());
}

test "a steer still waiting when the turn is cancelled over OXAP settles without a warning" {
    var script = Script{ .wait_for_cancel = true };
    var execution: *OxapExecution = undefined;
    var runtime = try remoteRuntime(&script, &execution, .low);
    defer execution.destroy();
    defer runtime.deinit();

    try runtime.submitTurn("first");
    waitForRun(execution);
    try runtime.steer("change course");
    waitForSteer(execution);
    runtime.cancel();

    var seen = Seen{};
    defer seen.deinit();
    try drainTurn(&runtime, &seen);
    try testing.expectEqual(@as(?session_events.SessionEndReason, .cancelled), seen.end);
    try testing.expectEqual(@as(usize, 0), seen.warnings);
    try testing.expectEqualStrings("first", seen.user_text.items);
    try testing.expectEqual(@as(usize, 0), runtime.queuedCounts().steering);
    try testing.expectEqual(@as(u64, 1), runtime.steersConsumedCount());
}
