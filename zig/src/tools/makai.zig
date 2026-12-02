const repeat = @import("repeat").repeat;
const std = @import("std");
const compat = @import("compat");
const ai_types = @import("ai_types");
const api_registry = @import("api_registry");
const register_builtins = @import("register_builtins");
const auth_protocol_server = @import("auth_server");
const protocol_server = @import("protocol_server");
const auth_cli = @import("auth_cli");
const oauth_storage = @import("oauth/storage");
const mcp_oauth_login = @import("mcp_oauth_login");
const event_stream = @import("event_stream");
const agent_loop = @import("agent_loop");
const agent_bridge = @import("agent_bridge");
const transport = @import("transport");
const model_ref = @import("model_ref");
const in_process = @import("transports/in_process");
const stdio = @import("stdio");
const tui_app = @import("tui_app");
const session_store = @import("tui_session_store");
const model_catalog = @import("model_catalog");
const provider_base_url = @import("provider_base_url");
const provider_catalog = @import("provider_catalog");
const provider_credential = @import("provider_credential");
const auth_providers = @import("auth/providers");

const oap_conformance = @import("oap_conformance");
const oap_auth_adapter = @import("oap_auth_adapter");
const agent_oap_provider_bridge = @import("agent_oap_provider_bridge");
const oap_remote_provider_transport = @import("oap_remote_provider_transport");
const oap_provider_http_policy = @import("oap_provider_http_policy");
const pre_transform = @import("pre_transform");
const semantic = @import("semantic");
const provider_semantic = @import("provider_semantic");
const validator = @import("validator");
const decode = @import("decode");
const oap_provider_types = @import("oap_provider_types");
const oap_provider_envelope = @import("oap_provider_envelope");
const oap_provider_server = @import("oap_provider_server");
const oap_provider_catalog = @import("oap_provider_catalog");
const oap_provider_runtime = @import("oap_provider_runtime");
const oap_provider_grant_channel = @import("oap_provider_grant_channel");
const auth_resolver = @import("auth_resolver");
const oap_types = @import("oap_types");
const adapter_endpoint = @import("adapter_endpoint");
const adapter_contract = @import("adapter_contract");
const adapter_config = @import("adapter_config");
const claude_adapter = @import("claude_adapter");
const codex_adapter = @import("codex_adapter");
const acp_adapter = @import("acp_adapter");
const pi_adapter = @import("pi_adapter");
const deepseek_adapter = @import("deepseek_adapter");
const opencode_adapter = @import("opencode_adapter");
const opencode_server = @import("opencode_server");
const opencode_install = @import("opencode_install");
const hermes_adapter = @import("hermes_adapter");
const memory_adapter = @import("memory_adapter");
const oapx_adapter = @import("oapx_adapter");
const hub = @import("hub");
const hub_stdio = @import("hub_stdio");
const hub_daemon = @import("hub_daemon");
const hub_http = @import("hub_http");
const bounded_output = @import("bounded_output");
const endpoint_signals = @import("endpoint_signals");
const one_shot = @import("one_shot");

const builtin = @import("builtin");

pub const VERSION = @import("version_options").version;

const release_os_name = switch (builtin.target.os.tag) {
    .macos => "macos",
    .windows => "windows",
    else => @tagName(builtin.target.os.tag),
};
const release_arch_name = switch (builtin.target.cpu.arch) {
    .aarch64, .aarch64_be => "arm64",
    .x86_64 => "x64",
    else => @tagName(builtin.target.cpu.arch),
};
pub const RELEASE_NAME = "oxap-" ++ VERSION ++ "-" ++ release_os_name ++ "-" ++ release_arch_name;
const AuthProtocolServer = auth_protocol_server.AuthProtocolServer;
const STDIO_IDLE_SLEEP_NS = std.time.ns_per_ms;
const STDIO_THREAD_JOIN_TIMEOUT_MS: u64 = 5_000;

const defaultBaseUrlForRef = provider_base_url.defaultBaseUrlForRef;
const isReasoningModelRef = provider_base_url.isReasoningModelRef;

fn isResponsesOnlyModel(model_id: []const u8) bool {
    return provider_catalog.isResponsesOnlyModel(model_id);
}

const transparentProxyCompat = provider_base_url.transparentProxyCompat;

fn modelFromCanonicalRef(allocator: std.mem.Allocator, ref: []const u8) !ai_types.Model {
    var parsed = model_ref.parseModelRef(allocator, ref) catch return error.InvalidModelRef;
    errdefer parsed.deinit(allocator);

    if (oap_provider_types.parseModelRef(ref)) |oap_ref| {
        if (try servedOapModel(allocator, oap_ref.provider_id, oap_ref.wire, oap_ref.wire_id, oap_ref.model_id)) |served| {
            parsed.deinit(allocator);
            return served;
        }
        const api = oap_provider_catalog.apiForWire(oap_ref.wire, oap_ref.wire_id) orelse return error.InvalidModelRef;
        if (provider_catalog.provider(oap_ref.provider_id) != null and !provider_catalog.declaresWire(oap_ref.provider_id, api)) return error.InvalidModelRef;
        const owned_api = try allocator.dupe(u8, api);
        allocator.free(parsed.api);
        parsed.api = owned_api;
    }

    if (try modelFromProductionCatalog(allocator, parsed)) |model| {
        parsed.deinit(allocator);
        return model;
    }

    const name = try allocator.dupe(u8, parsed.model_id);
    errdefer allocator.free(name);

    const base_url = if (std.mem.eql(u8, parsed.provider_id, "openai") and
        std.mem.eql(u8, parsed.api, "openai-completions") and
        isResponsesOnlyModel(parsed.model_id))
        try allocator.dupe(u8, "")
    else
        try defaultBaseUrlForRef(allocator, parsed.provider_id, parsed.api);
    errdefer allocator.free(base_url);

    const input = try allocator.alloc([]const u8, 1);
    errdefer allocator.free(input);
    input[0] = try allocator.dupe(u8, "text");
    errdefer allocator.free(input[0]);

    const compat_options = try transparentProxyCompat(allocator, parsed.provider_id);

    const model = ai_types.Model{
        .id = parsed.model_id,
        .name = name,
        .api = parsed.api,
        .provider = parsed.provider_id,
        .base_url = base_url,
        .reasoning = isReasoningModelRef(parsed.provider_id, parsed.model_id),
        .input = input,
        .image_input_known = true,
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 200_000,
        .max_tokens = 4_096,
        .compat = compat_options,
        .is_owned = true,
    };
    parsed.provider_id = &.{};
    parsed.api = &.{};
    parsed.model_id = &.{};
    return model;
}

fn modelFromProductionCatalog(
    allocator: std.mem.Allocator,
    parsed: model_ref.ParsedModelRef,
) !?ai_types.Model {
    const models = model_catalog.loadProductionModels(allocator) catch |err| {
        if (err == error.OutOfMemory) return err;
        return null;
    };
    defer model_catalog.deinitModels(allocator, models);

    for (models) |model| {
        if (!std.mem.eql(u8, model.provider, parsed.provider_id)) continue;
        if (!std.mem.eql(u8, model.api, parsed.api)) continue;
        if (!std.mem.eql(u8, model.id, parsed.model_id)) continue;
        return try ai_types.cloneModel(allocator, model);
    }

    return null;
}

const StderrNotice = struct {
    file: std.Io.File,

    fn write(context: *anyopaque, line: []const u8) void {
        const self: *StderrNotice = @ptrCast(@alignCast(context));
        compat.stdio.writeAll(self.file, line) catch {};
        compat.stdio.writeAll(self.file, "\n") catch {};
    }

    fn notice(self: *StderrNotice) adapter_endpoint.Endpoint.Notice {
        return .{ .context = self, .write = write };
    }
};

const RouteRedactions = struct {
    const Key = struct { variable: []const u8, value: []const u8 };

    keys: std.ArrayList(Key) = .empty,

    fn text(self: *const RouteRedactions, arena: std.mem.Allocator, bytes: []const u8) std.mem.Allocator.Error![]const u8 {
        var rest = bytes;
        var out: std.ArrayList(u8) = .empty;
        while (true) {
            var first = rest.len;
            var matched: ?Key = null;
            for (self.keys.items) |key| {
                const at = std.mem.find(u8, rest, key.value) orelse continue;
                if (at > first or (at == first and key.value.len <= matched.?.value.len)) continue;
                first = at;
                matched = key;
            }
            const key = matched orelse break;
            try out.appendSlice(arena, rest[0..first]);
            try out.appendSlice(arena, key.variable);
            rest = rest[first + key.value.len ..];
        }
        if (rest.ptr == bytes.ptr) return bytes;
        try out.appendSlice(arena, rest);
        return out.items;
    }

    fn value(self: *const RouteRedactions, arena: std.mem.Allocator, node: *std.json.Value) std.mem.Allocator.Error!bool {
        var changed = false;
        switch (node.*) {
            .string => |original| {
                node.string = try self.text(arena, original);
                return original.ptr != node.string.ptr;
            },
            .array => |*array| for (array.items) |*item| {
                changed = (try self.value(arena, item)) or changed;
            },
            .object => |*object| {
                for (object.keys(), object.values()) |*name, *item| {
                    const original = name.*;
                    name.* = try self.text(arena, original);
                    changed = (try self.value(arena, item)) or changed or original.ptr != name.ptr;
                }
            },
            else => {},
        }
        return changed;
    }

    fn json(context: *const anyopaque, arena: std.mem.Allocator, bytes: []const u8) std.mem.Allocator.Error![]const u8 {
        const self: *const RouteRedactions = @ptrCast(@alignCast(context));
        if (self.keys.items.len == 0) return bytes;
        var parsed = std.json.parseFromSliceLeaky(std.json.Value, arena, bytes, .{ .parse_numbers = false }) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return self.text(arena, bytes),
        };
        if (!try self.value(arena, &parsed)) return bytes;
        return std.json.Stringify.valueAlloc(arena, parsed, .{});
    }
};

const StdoutSink = struct {
    file: std.Io.File,
    io: std.Io,
    redactions: ?*const RouteRedactions = null,
    json: bool = false,

    fn write(context: *anyopaque, line: []const u8) anyerror!void {
        const self: *StdoutSink = @ptrCast(@alignCast(context));
        var scratch = std.heap.ArenaAllocator.init(std.heap.page_allocator);
        defer scratch.deinit();
        const bytes = if (self.redactions) |redactions|
            if (self.json) try RouteRedactions.json(redactions, scratch.allocator(), line) else try redactions.text(scratch.allocator(), line)
        else
            line;
        try self.file.writeStreamingAll(self.io, bytes);
        try self.file.writeStreamingAll(self.io, "\n");
    }
};

fn wallClockNanoseconds() u64 {
    return @intCast(compat.time.nowNanos());
}

fn unavailable(
    stderr: std.Io.File,
    surface: []const u8,
    flag: []const u8,
    reason: []const u8,
) error{Unavailable}!void {
    var buffer: [512]u8 = undefined;
    const message = std.fmt.bufPrint(&buffer, "oxap {s}: {s}: unavailable: {s}\n", .{ surface, flag, reason }) catch "oxap: unavailable\n";
    compat.stdio.writeAll(stderr, message) catch {};
    return error.Unavailable;
}

const ServedSessions = struct {
    allocator: std.mem.Allocator,
    store: session_store.Store,
    recorders: std.StringHashMapUnmanaged(session_store.Recorder) = .empty,
    recorders_mutex: std.Io.Mutex = .init,
    writer: ?std.Thread = null,
    writer_attempted: bool = false,
    queue_buffer: [256]Queued = undefined,
    queue: std.Io.Queue(Queued) = undefined,

    const Queued = union(enum) {
        event: Captured,
        barrier: *std.Io.Event,
    };

    const Captured = struct {
        metadata: session_store.SessionMetadata,
        event: tui_app.SessionEvent,

        fn init(allocator: std.mem.Allocator, metadata: session_store.SessionMetadata, event: tui_app.SessionEvent) !Captured {
            var owned_metadata = try metadata.clone(allocator);
            errdefer owned_metadata.deinit(allocator);
            const owned_event = try event.clone(allocator);
            return .{ .metadata = owned_metadata, .event = owned_event };
        }

        fn deinit(self: *Captured, allocator: std.mem.Allocator) void {
            self.metadata.deinit(allocator);
            self.event.deinit(allocator);
            self.* = undefined;
        }
    };

    fn init(allocator: std.mem.Allocator, store: session_store.Store) ServedSessions {
        return .{ .allocator = allocator, .store = store };
    }

    fn deinit(self: *ServedSessions) void {
        if (self.writer) |thread| {
            self.queue.close(hubIo());
            thread.join();
        }
        var held = self.recorders.iterator();
        while (held.next()) |entry| {
            entry.value_ptr.deinit(self.allocator);
            self.allocator.free(entry.key_ptr.*);
        }
        self.recorders.deinit(self.allocator);
        self.store.deinit();
        self.* = undefined;
    }

    fn attach(self: *ServedSessions, adapter: *oapx_adapter.Adapter) void {
        self.startWriter() catch {};
        adapter.history = .{ .ctx = self, .load = load, .read = read, .entries = entries, .stamp = stamp };
        adapter.transcripts = .{ .ctx = self, .save = saveTranscript };
        adapter.recorder = .{ .ctx = self, .record = record };
    }

    fn startWriter(self: *ServedSessions) !void {
        if (self.writer_attempted) return;
        self.writer_attempted = true;
        self.queue = .init(&self.queue_buffer);
        self.writer = try std.Thread.spawn(.{}, writeQueued, .{self});
    }

    fn writeQueued(self: *ServedSessions) void {
        var queued: [64]Queued = undefined;
        var batch = session_store.Batch{ .allocator = self.allocator };
        defer batch.deinit();
        var store = self.store;
        store.batch = &batch;
        while (true) {
            const count = self.queue.getUncancelable(hubIo(), &queued, 1) catch break;
            self.recorders_mutex.lockUncancelable(hubIo());
            defer self.recorders_mutex.unlock(hubIo());
            for (queued[0..count]) |*item| switch (item.*) {
                .event => |*captured| {
                    self.writeTo(store, captured.metadata, &captured.event);
                    captured.deinit(self.allocator);
                },
                .barrier => |done| {
                    batch.flush(self.store);
                    done.set(hubIo());
                },
            };
            batch.flush(self.store);
            if (batch.failed) {
                var recorders = self.recorders.valueIterator();
                while (recorders.next()) |recorder| recorder.written = false;
                batch.failed = false;
            }
        }
    }

    fn enqueue(self: *ServedSessions, metadata: session_store.SessionMetadata, event: tui_app.SessionEvent) !void {
        var captured = try Captured.init(self.allocator, metadata, event);
        errdefer captured.deinit(self.allocator);
        try self.queue.putOneUncancelable(hubIo(), .{ .event = captured });
    }

    fn flush(self: *ServedSessions) void {
        if (self.writer == null) return;
        var done: std.Io.Event = .unset;
        self.queue.putOneUncancelable(hubIo(), .{ .barrier = &done }) catch return;
        done.waitUncancelable(hubIo());
    }

    fn recorderFor(self: *ServedSessions, session_id: []const u8) !*session_store.Recorder {
        const entry = try self.recorders.getOrPut(self.allocator, session_id);
        if (!entry.found_existing) {
            entry.key_ptr.* = self.allocator.dupe(u8, session_id) catch |err| {
                self.recorders.removeByPtr(entry.key_ptr);
                return err;
            };
            entry.value_ptr.* = .{};
        }
        return entry.value_ptr;
    }

    fn load(ctx: *anyopaque, arena: std.mem.Allocator, session_id: []const u8) anyerror!?[]const ai_types.Message {
        const self: *ServedSessions = @ptrCast(@alignCast(ctx));
        self.flush();
        self.recorders_mutex.lockUncancelable(hubIo());
        defer self.recorders_mutex.unlock(hubIo());
        var loaded = try self.store.load(session_id);
        defer loaded.deinit(self.store.allocator);
        try (try self.recorderFor(session_id)).adopt(self.allocator, loaded.metadata);
        return try cloneMessages(arena, loaded.messages.items);
    }

    fn read(ctx: *anyopaque, arena: std.mem.Allocator, session_id: []const u8) anyerror!?[]const ai_types.Message {
        const self: *ServedSessions = @ptrCast(@alignCast(ctx));
        self.flush();
        self.recorders_mutex.lockUncancelable(hubIo());
        defer self.recorders_mutex.unlock(hubIo());
        var loaded = try self.store.load(session_id);
        defer loaded.deinit(self.store.allocator);
        return try cloneMessages(arena, loaded.messages.items);
    }

    fn entries(ctx: *anyopaque, arena: std.mem.Allocator, session_id: []const u8) anyerror![]const oapx_adapter.transcript.SavedEntry {
        const self: *ServedSessions = @ptrCast(@alignCast(ctx));
        self.flush();
        self.recorders_mutex.lockUncancelable(hubIo());
        defer self.recorders_mutex.unlock(hubIo());
        const stored = try self.store.readEntries(arena, session_id);
        const saved = try arena.alloc(oapx_adapter.transcript.SavedEntry, stored.len);
        for (stored, saved) |entry, *slot| slot.* = switch (entry.item) {
            .message => |message| .{ .offset = entry.offset, .at_ms = entry.at_ms, .message = message },
            .compaction => |summary| .{ .offset = entry.offset, .at_ms = entry.at_ms, .compaction = summary },
        };
        return saved;
    }

    fn stamp(ctx: *anyopaque, session_id: []const u8) anyerror!?oapx_adapter.SavedStamp {
        const self: *ServedSessions = @ptrCast(@alignCast(ctx));
        self.flush();
        self.recorders_mutex.lockUncancelable(hubIo());
        defer self.recorders_mutex.unlock(hubIo());
        const stat = (try self.store.conversationStat(session_id)) orelse return null;
        return .{ .size = stat.size, .inode = @intCast(stat.inode), .mtime_ns = stat.mtime.nanoseconds, .ctime_ns = stat.ctime.nanoseconds };
    }

    fn cloneMessages(arena: std.mem.Allocator, loaded: []const ai_types.Message) ![]const ai_types.Message {
        const messages = try arena.alloc(ai_types.Message, loaded.len);
        for (loaded, messages) |message, *slot| slot.* = try ai_types.cloneMessage(arena, message);
        return messages;
    }

    fn saveTranscript(ctx: *anyopaque, allocator: std.mem.Allocator, session_id: []const u8, index: usize, history: []const ai_types.Message) ?[]u8 {
        const self: *ServedSessions = @ptrCast(@alignCast(ctx));
        const saved = self.store.saveTranscript(session_id, index, history) catch return null;
        defer self.store.allocator.free(saved);
        return allocator.dupe(u8, saved) catch null;
    }

    fn record(ctx: *anyopaque, session_id: []const u8, model: ?ai_types.Model, event: *const tui_app.SessionEvent) void {
        const self: *ServedSessions = @ptrCast(@alignCast(ctx));
        const meta = session_store.SessionMetadata{
            .session_id = @constCast(session_id),
            .model = @constCast(if (model) |held| held.id else ""),
            .provider = @constCast(if (model) |held| held.provider else ""),
            .last_active = compat.time.nowMillis(),
        };
        if (self.writer != null) {
            self.enqueue(meta, event.*) catch {
                self.flush();
                self.write(meta, event);
            };
            return;
        }
        self.write(meta, event);
    }

    fn write(self: *ServedSessions, meta: session_store.SessionMetadata, event: *const tui_app.SessionEvent) void {
        self.recorders_mutex.lockUncancelable(hubIo());
        defer self.recorders_mutex.unlock(hubIo());
        self.writeTo(self.store, meta, event);
    }

    fn writeTo(self: *ServedSessions, store: session_store.Store, meta: session_store.SessionMetadata, event: *const tui_app.SessionEvent) void {
        const recorder = self.recorderFor(meta.session_id) catch return;
        const saved = recorder.record(self.allocator, store, meta, event.*) orelse return;
        if (!saved.metadata and event.* != .agent_end) return;
        var previous: ?session_store.SessionMetadata = store.loadIndex(meta.session_id) catch |err| switch (err) {
            error.OutOfMemory => return,
            else => null,
        };
        defer if (previous) |*metadata| metadata.deinit(self.allocator);
        var next = previous orelse meta;
        next.model = meta.model;
        next.provider = meta.provider;
        next.last_active = meta.last_active;
        if (saved.compaction_offset) |offset| {
            next.compaction_offset = offset;
            next.compactions +|= 1;
        }
        store.saveIndex(next) catch {};
    }
};

const AgentRegistry = struct {
    allocator: std.mem.Allocator,
    environ: *const std.process.Environ.Map,
    surface: ConfigSurface,
    configured_sources: []const adapter_contract.ConfiguredSource = &.{},
    session_tool_sources: bool = false,
    production: ?*tui_app.ProductionRuntime = null,
    provider_service: ?*const oap_remote_provider_transport.Config = null,
    provider_bridge: agent_oap_provider_bridge.InProcessOapProviderBridge = undefined,
    provider_models: ?[]ai_types.Model = null,
    saved: ?*ServedSessions = null,
    ids: ?*adapter_contract.TaggedIds = null,
    memories: std.ArrayList(*memory_adapter.Adapter) = .empty,
    builtins: std.ArrayList(*oapx_adapter.Adapter) = .empty,
    claudes: std.ArrayList(*claude_adapter.Adapter) = .empty,
    codexes: std.ArrayList(*codex_adapter.Adapter) = .empty,
    hermeses: std.ArrayList(*hermes_adapter.Adapter) = .empty,
    opencode_servers: std.ArrayList(*opencode_server.Server) = .empty,

    fn deinit(self: *AgentRegistry) void {
        for (self.opencode_servers.items) |server| server.deinit();
        self.opencode_servers.deinit(self.allocator);
        for (self.claudes.items) |claude| claude.deinit();
        self.claudes.deinit(self.allocator);
        for (self.codexes.items) |codex| codex.deinit();
        self.codexes.deinit(self.allocator);
        for (self.hermeses.items) |hermes| hermes.deinit();
        self.hermeses.deinit(self.allocator);
        for (self.builtins.items) |adapter| adapter.deinit();
        self.builtins.deinit(self.allocator);
        if (self.production) |production| {
            production.deinit();
            self.allocator.destroy(production);
        }
        if (self.provider_models) |models| {
            for (models) |*model| model.deinit(self.allocator);
            self.allocator.free(models);
        }
        for (self.memories.items) |memory| memory.deinit();
        self.memories.deinit(self.allocator);
        self.* = undefined;
    }

    fn runtime(self: *AgentRegistry) !*tui_app.ProductionRuntime {
        if (self.production) |production| return production;
        const production = try self.allocator.create(tui_app.ProductionRuntime);
        errdefer self.allocator.destroy(production);
        production.* = try tui_app.ProductionRuntime.init(self.allocator, .{});
        production.initBridge();
        self.production = production;
        return production;
    }

    fn build(context: *anyopaque, arena: std.mem.Allocator, entry: adapter_config.AdapterEntry) adapter_contract.Failure!adapter_contract.Adapter {
        const self: *AgentRegistry = @ptrCast(@alignCast(context));
        return self.make(arena, entry) catch |failure| switch (failure) {
            error.OutOfMemory => error.OutOfMemory,
            else => error.Unavailable,
        };
    }

    fn make(self: *AgentRegistry, arena: std.mem.Allocator, entry: adapter_config.AdapterEntry) !adapter_contract.Adapter {
        if (std.mem.eql(u8, entry.kind, "claude")) {
            var config = try claudeBackendConfig(self.surface, arena, entry, self.environ);
            config.ids = self.ids;
            const built = try arena.create(claude_adapter.Adapter);
            built.* = claude_adapter.Adapter.init(self.allocator, config);
            try self.claudes.append(self.allocator, built);
            return built.adapter();
        }
        if (std.mem.eql(u8, entry.kind, "codex")) {
            var config = try codexBackendConfig(self.surface, arena, entry, self.environ);
            config.session_tool_sources = self.session_tool_sources;
            config.ids = self.ids;
            const built = try arena.create(codex_adapter.Adapter);
            built.* = codex_adapter.Adapter.init(self.allocator, config);
            try self.codexes.append(self.allocator, built);
            try built.discoverModels(arena);
            return built.adapter();
        }
        if (std.mem.eql(u8, entry.kind, "pi")) {
            var config = try piBackendConfig(self.surface, arena, entry, self.environ);
            config.ids = self.ids;
            const built = try arena.create(pi_adapter.Adapter);
            built.* = pi_adapter.Adapter.init(self.allocator, config);
            return built.adapter();
        }
        if (std.mem.eql(u8, entry.kind, "acp")) {
            var config = try acpBackendConfig(self.surface, arena, entry, self.environ);
            config.ids = self.ids;
            const built = try arena.create(acp_adapter.Adapter);
            built.* = acp_adapter.Adapter.init(self.allocator, config);
            return built.adapter();
        }
        if (std.mem.eql(u8, entry.kind, "deepseek")) {
            var config = try deepseekBackendConfig(self.surface, arena, entry, self.environ);
            config.ids = self.ids;
            const built = try arena.create(deepseek_adapter.Adapter);
            built.* = deepseek_adapter.Adapter.init(self.allocator, config);
            return built.adapter();
        }
        if (std.mem.eql(u8, entry.kind, "opencode")) {
            try self.opencode_servers.ensureUnusedCapacity(self.allocator, 1);
            var started: ?*opencode_server.Server = null;
            var config = try opencodeBackendConfig(self.allocator, self.surface, arena, entry, self.environ, &started);
            if (started) |server| self.opencode_servers.appendAssumeCapacity(server);
            config.ids = self.ids;
            const built = try arena.create(opencode_adapter.Adapter);
            built.* = opencode_adapter.Adapter.init(self.allocator, config);
            return built.adapter();
        }
        if (std.mem.eql(u8, entry.kind, "hermes")) {
            var config = try hermesBackendConfig(self.surface, arena, entry, self.environ);
            config.ids = self.ids;
            const built = try arena.create(hermes_adapter.Adapter);
            built.* = hermes_adapter.Adapter.init(self.allocator, config);
            try self.hermeses.append(self.allocator, built);
            return built.adapter();
        }
        if (std.mem.eql(u8, entry.kind, "memory")) {
            const built = try arena.create(memory_adapter.Adapter);
            built.* = memory_adapter.Adapter.init(self.allocator);
            built.tagged = self.ids;
            try self.memories.append(self.allocator, built);
            return built.adapter();
        }
        if (std.mem.eql(u8, entry.kind, "oapx")) {
            const production = try self.runtime();
            var options = production.options();
            if (self.provider_service) |service| {
                if (self.provider_models == null) {
                    self.provider_models = try oap_remote_provider_transport.discoverModels(self.allocator, service);
                    self.provider_bridge = agent_oap_provider_bridge.InProcessOapProviderBridge.init(service.factory());
                }
                options.models = self.provider_models.?;
                options.protocol = self.provider_bridge.protocolClient();
            }
            if (entry.model.len > 0) {
                const chosen = model_ref.parseModelRef(arena, entry.model) catch |err| switch (err) {
                    error.OutOfMemory => return error.OutOfMemory,
                    else => {
                        try self.surface.refuse("{s} \"{s}\": model takes a model ref, provider/api@model", .{ self.surface.noun, entry.name });
                        return error.BackendRefused;
                    },
                };
                if (!catalogues(options.models, chosen)) {
                    try self.surface.refuse("{s} \"{s}\": model names a model the catalog does not list", .{ self.surface.noun, entry.name });
                    return error.BackendRefused;
                }
                options.initial_model = .{ .id = chosen.model_id, .provider = chosen.provider_id, .api = chosen.api };
            }
            const built = try arena.create(oapx_adapter.Adapter);
            built.* = oapx_adapter.Adapter.init(self.allocator, options);
            built.environment = entry.environment;
            built.configured_sources = self.configured_sources;
            errdefer built.deinit();
            try self.builtins.append(self.allocator, built);
            if (self.saved) |saved| saved.attach(built);
            return built.adapter();
        }
        try self.surface.refuse("{s} \"{s}\" is of type \"{s}\", which oxap does not know; it serves claude, codex, pi, acp, hermes, deepseek, opencode, memory and oapx", .{ self.surface.noun, entry.name, entry.kind });
        return error.BackendRefused;
    }
};

fn idTag() [4]u8 {
    var entropy: [4]u8 = undefined;
    compat.random.fillSecureBytes(&entropy);
    return entropy;
}

fn configuredSources(
    arena: std.mem.Allocator,
    configured: []const adapter_config.ToolSource,
) ![]const adapter_contract.ConfiguredSource {
    const sources = try arena.alloc(adapter_contract.ConfiguredSource, configured.len);
    for (configured, sources) |source, *slot| {
        slot.* = .{
            .id = source.id,
            .kind = source.kind,
            .display_name = source.display_name,
            .protocol = source.protocol,
            .endpoint = source.endpoint,
            .command = source.command,
            .args = source.args,
            .environment = source.environment,
            .headers = source.headers,
        };
    }
    return sources;
}

fn hubBindRefusal(stderr: std.Io.File, message: []const u8) error{InvalidHubOption} {
    compat.stdio.writeAll(stderr, "oxap serve: ") catch {};
    compat.stdio.writeAll(stderr, message) catch {};
    compat.stdio.writeAll(stderr, "\n") catch {};
    return error.InvalidHubOption;
}
const hub_accept_poll_ms: i32 = if (hub_http.pollable) -1 else 10;

fn runHubHttp(
    allocator: std.mem.Allocator,
    arena: std.mem.Allocator,
    core: *hub.Hub,
    bind: []const u8,
    served: []const u8,
    redactions: *const RouteRedactions,
    stdout: std.Io.File,
    stderr: std.Io.File,
) !void {
    const wanted = hub_http.parseBind(bind) catch |failure| return hubBindRefusal(stderr, switch (failure) {
        error.NoPort => "--addr names no port; write host:port, as 127.0.0.1:6270",
        error.NoHost => "--addr names no host; write one, as 127.0.0.1:6270 or [::1]:6270",
        error.UnclosedBracket => "--addr opens a bracket and closes none; write an IPv6 host as [::1]:6270",
        error.UnbracketedIpv6 => "--addr cannot tell its port from an unbracketed IPv6 host; write it as [::1]:6270",
        error.NotAPort => "--addr names a port that is not a number; write host:port, as 127.0.0.1:6270",
    });
    const allow = hub_http.loopbackHosts(bind);
    const address = try compat.net.resolveAddress(arena, wanted.host, wanted.port);
    var listener = try compat.net.tcpListen(address, .{ .reuse_address = true });
    defer compat.net.closeServer(&listener);
    try compat.stdio.writeAll(stdout, "listening on http://");
    try compat.stdio.writeAll(stdout, try hub_http.addressText(arena, compat.net.listenAddress(&listener)));
    try compat.stdio.writeAll(stdout, "\n");
    try compat.stdio.writeAll(stderr, "oxap: serving adapters: ");
    try compat.stdio.writeAll(stderr, served);
    try compat.stdio.writeAll(stderr, " (restart kills all sessions)\n");
    if (allow == null) {
        try compat.stdio.writeAll(stderr, "oxap: this bind is not loopback; the single-user model is opted out of\n");
    }
    if (comptime !hub_http.pollable) {
        try compat.stdio.writeAll(stderr, "oxap: on this platform a signal ends the process rather than the hub; the Windows path is #460\n");
    }

    var daemon = try hub_daemon.Daemon.init(allocator, core, allow orelse &.{}, hub_http.always_going);
    defer daemon.deinit();
    var notices = StdoutSink{ .file = stderr, .io = hubIo(), .redactions = redactions };
    if (redactions.keys.items.len > 0) {
        daemon.redact_json = RouteRedactions.json;
        daemon.redaction_context = redactions;
    }
    daemon.signals = endpoint_signals.count;
    daemon.signal_readable = endpoint_signals.readable();
    daemon.frontend.notices = .{ .context = &notices, .write = StdoutSink.write };
    const failed = hub_daemon.serveListener(&daemon, &listener, hub_accept_poll_ms);
    if (failed) |failure| {
        sweepHubSessions(core, stderr);
        try compat.stdio.writeAll(stderr, "oxap: stopped\n");
        return failure;
    }
    try compat.stdio.writeAll(stderr, "oxap: shutting down\n");
    sweepHubSessions(core, stderr);
    try compat.stdio.writeAll(stderr, "oxap: stopped\n");
}

fn hubTakesSignals() bool {
    return @import("builtin").os.tag != .windows;
}

fn sweepHubSessions(core: *hub.Hub, stderr: std.Io.File) void {
    const summary = core.closeSessions();
    if (summary.clean()) return;
    var buffer: [256]u8 = undefined;
    const message = std.fmt.bufPrint(&buffer, "oxap: shutdown: closed {d} of {d} sessions; {d} still held a run after {d} attempts, {d} were never reached; the rest were torn down\n", .{
        summary.closed,
        summary.sessions,
        summary.refused,
        summary.refused_attempts,
        summary.unattempted,
    }) catch "oxap: shutdown: a session was not closed cleanly\n";
    compat.stdio.writeAll(stderr, message) catch {};
}

const default_park_after_ns: u64 = 5 * std.time.ns_per_s;

fn parkAfterNs(text: []const u8) error{InvalidHubOption}!u64 {
    const seconds = std.fmt.parseInt(u64, text, 10) catch return error.InvalidHubOption;
    return std.math.mul(u64, seconds, std.time.ns_per_s) catch error.InvalidHubOption;
}

const MultiSessionOptions = struct {
    address: ?[]const u8 = null,
    history_path: ?[]const u8 = null,
    session_tool_sources_path: ?[]const u8 = null,
    save_sessions: ?bool = null,
    park_after_ns: u64 = default_park_after_ns,
    configured: bool = false,
    provider_service: ?*const oap_remote_provider_transport.Config = null,
};

fn loadServiceConfig(arena: std.mem.Allocator, path: []const u8, environ: *const std.process.Environ.Map, stderr: std.Io.File) !adapter_config.ServiceConfig {
    const surface = withSurface(hub_config_surface, arena, stderr);
    const bytes = compat.fs.readFileAlloc(arena, compat.fs.getCwd(), path, backend_config_read_limit) catch |err| {
        try surface.refuse("cannot read --config {s}: {s}", .{ path, @errorName(err) });
        return error.BackendRefused;
    };
    var diagnostic = adapter_config.Diagnostic{};
    return adapter_config.parseService(arena, bytes, environ, &diagnostic) catch |err| {
        if (err != error.ConfigInvalid) return err;
        try surface.refuse("{s}: {s}", .{ path, diagnostic.message });
        return error.BackendRefused;
    };
}

fn runHub(
    allocator: std.mem.Allocator,
    args: []const []const u8,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
) !void {
    var over_stdio = false;
    var config: ?[]const u8 = null;
    var addr: ?[]const u8 = null;
    var history_path: ?[]const u8 = null;
    var session_tool_sources_path: ?[]const u8 = null;
    var save_sessions: ?bool = null;
    var park_after_ns: u64 = default_park_after_ns;
    var index: usize = 0;
    while (index < args.len) : (index += 1) {
        const argument = args[index];
        if (std.mem.eql(u8, argument, "--save-oapx-sessions")) {
            save_sessions = true;
        } else if (std.mem.eql(u8, argument, "--no-save-oapx-sessions")) {
            save_sessions = false;
        } else if (std.mem.eql(u8, argument, "--session-tool-sources")) {
            index += 1;
            if (index >= args.len) return error.InvalidHubOption;
            session_tool_sources_path = args[index];
        } else if (std.mem.startsWith(u8, argument, "--session-tool-sources=")) {
            session_tool_sources_path = argument["--session-tool-sources=".len..];
        } else if (std.mem.eql(u8, argument, "--session-history")) {
            index += 1;
            if (index >= args.len) return error.InvalidHubOption;
            history_path = args[index];
        } else if (std.mem.startsWith(u8, argument, "--session-history=")) {
            history_path = argument["--session-history=".len..];
        } else if (std.mem.eql(u8, argument, "--park-after")) {
            index += 1;
            if (index >= args.len) return error.InvalidHubOption;
            park_after_ns = try parkAfterNs(args[index]);
        } else if (std.mem.startsWith(u8, argument, "--park-after=")) {
            park_after_ns = try parkAfterNs(argument["--park-after=".len..]);
        } else if (std.mem.eql(u8, argument, "--stdio")) {
            over_stdio = true;
        } else if (std.mem.eql(u8, argument, "--config")) {
            index += 1;
            if (index >= args.len) return error.InvalidHubOption;
            config = args[index];
        } else if (std.mem.startsWith(u8, argument, "--config=")) {
            config = argument["--config=".len..];
        } else if (std.mem.eql(u8, argument, "--addr")) {
            index += 1;
            if (index >= args.len) return error.InvalidHubOption;
            addr = args[index];
        } else if (std.mem.startsWith(u8, argument, "--addr=")) {
            addr = argument["--addr=".len..];
        } else {
            try compat.stdio.writeAll(stderr, "oxap serve: unknown flag\n\n");
            return error.InvalidHubOption;
        }
    }
    if (!over_stdio and session_tool_sources_path != null) {
        try compat.stdio.writeAll(stderr, "oxap serve: --session-tool-sources requires --stdio\n");
        return error.InvalidHubOption;
    }
    if (over_stdio and addr != null) {
        try compat.stdio.writeAll(stderr, "oxap serve: --stdio takes no listen address; --addr and --stdio are mutually exclusive\n");
        return error.InvalidHubOption;
    }

    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var environ = try compat.createEnvMap(arena);
    const surface = withSurface(hub_config_surface, arena, stderr);
    var file = adapter_config.File{ .adapters = &.{.{ .name = "memory", .kind = "memory" }} };
    if (config) |path| {
        const bytes = compat.fs.readFileAlloc(arena, compat.fs.getCwd(), path, backend_config_read_limit) catch |err| {
            try surface.refuse("cannot read --config {s}: {s}", .{ path, @errorName(err) });
            return error.BackendRefused;
        };
        var diagnostic = adapter_config.Diagnostic{};
        file = adapter_config.parse(arena, bytes, &environ, &diagnostic) catch |err| {
            if (err != error.ConfigInvalid) return err;
            try surface.refuse("{s}: {s}", .{ path, diagnostic.message });
            return error.BackendRefused;
        };
    }
    return runMultiSessionAgent(allocator, arena, &environ, file, .{
        .address = if (over_stdio) null else addr orelse hub_http.defaultBind(),
        .history_path = history_path,
        .session_tool_sources_path = session_tool_sources_path,
        .save_sessions = save_sessions,
        .park_after_ns = park_after_ns,
    }, stdin, stdout, stderr);
}

fn runMultiSessionAgent(
    allocator: std.mem.Allocator,
    arena: std.mem.Allocator,
    environ: *const std.process.Environ.Map,
    file: adapter_config.File,
    options: MultiSessionOptions,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
) !void {
    var redactions: RouteRedactions = .{};
    var surface = withSurface(hub_config_surface, arena, stderr);
    surface.redactions = &redactions;
    for (file.adapters) |entry| {
        if (entry.model_endpoint) |endpoint| {
            const value = environ.get(endpoint.credential_env).?;
            try redactions.keys.append(arena, .{ .variable = endpoint.credential_env, .value = value });
        }
    }
    const source_dir = if (options.session_tool_sources_path) |path|
        hub.session_tool_sources.open(path) catch |err| {
            try surface.refuse("cannot open --session-tool-sources directory: {s}", .{@errorName(err)});
            return error.BackendRefused;
        }
    else
        null;
    defer if (source_dir) |dir| dir.close(compat.fs.defaultIo());
    const tool_sources = try configuredSources(arena, file.tool_sources);
    var registry = AgentRegistry{ .allocator = allocator, .environ = environ, .surface = surface, .configured_sources = tool_sources, .session_tool_sources = source_dir != null, .provider_service = options.provider_service };
    defer registry.deinit();
    var saved: ?ServedSessions = null;
    defer if (saved) |*held| held.deinit();
    if (options.save_sessions orelse true) open: {
        const store = session_store.Store.initDefault(allocator) catch |err| {
            if (options.save_sessions == null and err == error.HomeNotFound) {
                compat.stdio.writeAll(stderr, "oxap: HOME is not set, so served sessions are not saved\n") catch {};
                break :open;
            }
            try surface.refuse("cannot open the oxap session store: {s}", .{@errorName(err)});
            return error.BackendRefused;
        };
        saved = ServedSessions.init(allocator, store);
        registry.saved = &saved.?;
    }
    var bindings: ?hub.binding.Store = null;
    defer if (bindings) |*store| store.deinit();
    var runs: ?hub.run_store.Store = null;
    defer if (runs) |*store| store.deinit();
    const history = options.history_path orelse if (compat.getEnvVarOwned(arena, "HOME")) |home| try std.fs.path.join(arena, &.{ home, compat.state.dir_name, "sessions.jsonl" }) else |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => "",
    };
    var ids = adapter_contract.TaggedIds.init(idTag());
    if (history.len > 0) registry.ids = &ids;
    var core = hub.Hub.init(allocator, wallClockNanoseconds, .{ .tool_sources = tool_sources, .session_tool_source_dir = source_dir, .park_after_ns = options.park_after_ns });
    defer core.deinit();
    var load_diagnostic = adapter_config.Diagnostic{};
    core.load(arena, file, .{ .context = &registry, .make = AgentRegistry.build }, &load_diagnostic) catch |failure| {
        if (failure != error.ConfigRefused) return failure;
        try surface.refuse("{s}", .{load_diagnostic.message});
        return error.BackendRefused;
    };
    if (history.len > 0) {
        bindings = hub.binding.Store.open(allocator, history) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            if (err == error.SessionHistoryInUse) {
                try surface.refuse("another oxap hub is using the session history {s}; pass --session-history <path> to give this one its own", .{history});
            } else {
                try surface.refuse("cannot open --session-history {s}: {s}", .{ history, @errorName(err) });
            }
            return error.BackendRefused;
        };
    }
    if (history.len > 0) {
        const runs_path = try std.fmt.allocPrint(arena, "{s}.runs", .{history});
        runs = hub.run_store.Store.open(allocator, runs_path) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            try surface.refuse("cannot open the run records {s}: {s}", .{ runs_path, @errorName(err) });
            return error.BackendRefused;
        };
    }
    if (bindings) |*store| core.bindings = store.bindings();
    if (runs) |*store| core.runs = store.runs();

    if (hubTakesSignals()) {
        if (!options.configured) endpoint_signals.install() catch {
            try compat.stdio.writeAll(stderr, "oxap serve: the process cannot take a signal handler; refusing to serve a hub that cannot be stopped\n");
            return error.BackendRefused;
        };
    } else if (!options.configured) {
        try compat.stdio.writeAll(stderr, "oxap serve: a console interrupt ends this process rather than the hub; the Windows path is #460\n");
    }

    const served = try redactions.text(arena, try std.mem.join(arena, ", ", try core.names(arena)));
    if (options.address) |address| return runHubHttp(allocator, arena, &core, address, served, &redactions, stdout, stderr);

    var sink = StdoutSink{ .file = stdout, .io = hubIo(), .redactions = &redactions, .json = true };
    var frontend = try hub_stdio.Frontend.init(allocator, &core, .{ .context = &sink, .write = StdoutSink.write }, .{});
    defer frontend.deinit();
    var notices = StdoutSink{ .file = stderr, .io = hubIo(), .redactions = &redactions };
    frontend.notices = .{ .context = &notices, .write = StdoutSink.write };
    try compat.stdio.writeAll(stderr, "oxap: serving adapters over stdio: ");
    try compat.stdio.writeAll(stderr, served);
    try compat.stdio.writeAll(stderr, " (exit kills all sessions)\n");
    var input = stdin;
    hub_stdio.serve(allocator, &frontend, .{
        .read = readStdin,
        .context = &input,
        .readable = input.handle,
        .signals = endpoint_signals.count,
        .signal_readable = endpoint_signals.readable(),
    }) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        error.StdinFailed, error.FrameLimitTooSmall => {
            if (frontend.defect()) |line| {
                var buffer: [640]u8 = undefined;
                const message = std.fmt.bufPrint(&buffer, "oxap: framing defect, stopped serving: {s}{s}\n", .{
                    line,
                    if (frontend.recorded.cut) " (cut)" else "",
                }) catch "oxap: framing defect, stopped serving\n";
                const filtered = try redactions.text(arena, message);
                compat.stdio.writeAll(stderr, filtered) catch {};
            } else {
                compat.stdio.writeAll(stderr, "oxap: framing defect, stopped serving\n") catch {};
            }
            sweepHubSessions(&core, stderr);
            return error.FramingDefect;
        },
        error.InputFailed => {
            sweepHubSessions(&core, stderr);
            try compat.stdio.writeAll(stderr, "oxap: the request stream failed, stopped serving\n");
            return error.InputFailed;
        },
        error.OutputStalled => {
            sweepHubSessions(&core, stderr);
            try compat.stdio.writeAll(stderr, "oxap: the host stopped reading, stopped serving\n");
            return error.OutputStalled;
        },
        else => return err,
    };
    if (endpoint_signals.received()) try compat.stdio.writeAll(stderr, "oxap: shutting down\n");
    sweepHubSessions(&core, stderr);
    try compat.stdio.writeAll(stderr, "oxap: stopped\n");
}

fn hubIo() std.Io {
    return if (@import("builtin").is_test) std.testing.io else std.Io.Threaded.global_single_threaded.io();
}

fn readStdin(context: *anyopaque, buffer: []u8) anyerror!usize {
    const file: *std.Io.File = @ptrCast(@alignCast(context));
    return file.readStreaming(hubIo(), &.{buffer});
}

const ConfiguredServer = struct {
    allocator: std.mem.Allocator,
    arena: std.mem.Allocator,
    environ: *const std.process.Environ.Map,
    config: adapter_config.ServiceConfig,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
    failure: ?anyerror = null,
    provider_stop: std.atomic.Value(bool) = .init(false),

    fn run(self: *ConfiguredServer) !void {
        try endpoint_signals.install();
        if (self.config.agent) |*agent| switch (agent.binding) {
            .raw_stdio => |*entry| if (std.mem.eql(u8, entry.kind, "oapx") and entry.model.len == 0) {
                entry.model = self.environ.get("OXAP_OAP_MODEL") orelse "";
            },
            else => {},
        };
        const provider = self.config.provider orelse {
            const binding = self.config.agent.?.binding;
            if (binding != .raw_stdio or !std.mem.eql(u8, binding.raw_stdio.kind, "oapx")) return self.runAgent(null, null, self.stdout);
            const remote = try remoteProviderFromEnv(self.arena);
            return self.runAgent(if (remote) |*config| config else null, null, self.stdout);
        };
        switch (provider) {
            .raw_stdio => |raw| {
                if (self.config.agent == null) return self.runProvider(raw);
                if (self.config.agent.?.binding == .raw_stdio) return self.runAgent(null, raw, self.stdout);
                const agent_thread = try std.Thread.spawn(.{}, backgroundAgent, .{self});
                const result = self.runProvider(raw);
                endpoint_signals.requestShutdown();
                agent_thread.join();
                try result;
            },
            .http => |http| {
                var listener = try bindProviderHttp(self.allocator, http.address);
                defer compat.net.closeServer(&listener);
                if (self.config.agent == null) return serveProviderHttp(self.allocator, &listener, .signal);
                const service: oap_remote_provider_transport.Config = .{
                    .base_url = try std.fmt.allocPrint(self.arena, "http://{s}", .{http.address}),
                    .security = .loopback,
                };
                const provider_thread = try std.Thread.spawn(.{}, backgroundProvider, .{ self, &listener });
                const result = self.runAgent(if (self.config.agent.?.cohosted_provider) &service else null, null, self.stdout);
                self.provider_stop.store(true, .release);
                provider_thread.join();
                try result;
            },
        }
        if (self.failure) |failure| return failure;
    }

    fn runAgent(self: *ConfiguredServer, service: ?*const oap_remote_provider_transport.Config, provider_stdio: ?adapter_config.RawProvider, notices: std.Io.File) !void {
        const agent = self.config.agent.?;
        return switch (agent.binding) {
            .raw_stdio => |entry| runRawAgent(self.allocator, self.arena, self.environ, entry, agent.registry.tool_sources, service, provider_stdio, true, self.stdin, notices, self.stderr),
            .http, .multi_session_stdio => runMultiSessionAgent(self.allocator, self.arena, self.environ, agent.registry, .{
                .address = if (agent.binding == .http) agent.binding.http.address else null,
                .history_path = agent.sessions.history,
                .session_tool_sources_path = agent.sessions.tool_sources,
                .save_sessions = agent.sessions.save,
                .park_after_ns = agent.sessions.park_after_ns orelse default_park_after_ns,
                .configured = true,
                .provider_service = service,
            }, self.stdin, notices, self.stderr),
        };
    }

    fn runProvider(self: *ConfiguredServer, raw: adapter_config.RawProvider) !void {
        return runProviderStdio(self.allocator, self.stdin, self.stdout, self.stderr, raw.specimens, null, null);
    }

    fn backgroundAgent(self: *ConfiguredServer) void {
        defer endpoint_signals.requestShutdown();
        self.runAgent(null, null, self.stderr) catch |err| {
            self.failure = err;
        };
    }

    fn backgroundProvider(self: *ConfiguredServer, listener: *compat.net.Server) void {
        serveProviderHttp(self.allocator, listener, .{ .flag = &self.provider_stop }) catch |err| {
            self.failure = err;
            endpoint_signals.requestShutdown();
        };
    }
};

fn runServeConfig(allocator: std.mem.Allocator, path: []const u8, stdin: std.Io.File, stdout: std.Io.File, stderr: std.Io.File) !void {
    var scratch = std.heap.ArenaAllocator.init(allocator);
    defer scratch.deinit();
    const arena = scratch.allocator();
    var environ = try compat.createEnvMap(arena);
    var server = ConfiguredServer{
        .allocator = allocator,
        .arena = arena,
        .environ = &environ,
        .config = try loadServiceConfig(arena, path, &environ, stderr),
        .stdin = stdin,
        .stdout = stdout,
        .stderr = stderr,
    };
    return server.run();
}

fn runServe(
    allocator: std.mem.Allocator,
    args: []const []const u8,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
) !void {
    if (args.len == 0) {
        try compat.stdio.writeAll(stderr, "serve takes a role, agent or provider\n\n");
        return error.InvalidServeRole;
    }
    if (isCombinedServeRole(args[0])) {
        return runOapMode(allocator, args[1..], stdin, stdout, stderr, true);
    }
    const role = serveRole(args[0]) orelse {
        var buf: [256]u8 = undefined;
        const msg = try std.fmt.bufPrint(&buf, "serve takes a role, agent or provider: {s}\n\n", .{args[0]});
        try compat.stdio.writeAll(stderr, msg);
        return error.InvalidServeRole;
    };
    return switch (role) {
        .agent => runOapMode(allocator, args[1..], stdin, stdout, stderr, false),
        .provider => runServeProvider(allocator, args[1..], stdin, stdout, stderr),
    };
}

const ServeRole = enum { agent, provider };

fn isCombinedServeRole(name: []const u8) bool {
    return std.mem.eql(u8, name, "agent,provider") or std.mem.eql(u8, name, "provider,agent");
}

fn serveRole(name: []const u8) ?ServeRole {
    if (std.mem.eql(u8, name, "agent")) return .agent;
    if (std.mem.eql(u8, name, "provider")) return .provider;
    return null;
}

fn runServeProvider(
    allocator: std.mem.Allocator,
    args: []const []const u8,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
) !void {
    var answers_specimens = false;
    var http_bind: ?[]const u8 = null;
    var stdio_selected = false;
    var index: usize = 0;
    while (index < args.len) : (index += 1) {
        const arg = args[index];
        if (std.mem.eql(u8, arg, "--specimens")) {
            answers_specimens = true;
            continue;
        }
        if (std.mem.eql(u8, arg, "--stdio")) {
            stdio_selected = true;
            continue;
        }
        if (std.mem.eql(u8, arg, "--http")) {
            if (http_bind != null) return error.InvalidServeOption;
            index += 1;
            if (index >= args.len) return error.MissingHttpBind;
            http_bind = args[index];
            continue;
        }
        var buf: [256]u8 = undefined;
        const msg = try std.fmt.bufPrint(&buf, "invalid serve provider option: {s}\n\n", .{arg});
        try compat.stdio.writeAll(stderr, msg);
        return error.InvalidServeOption;
    }
    if (http_bind) |bind| {
        if (answers_specimens or stdio_selected) return error.InvalidServeOption;
        return runOapProviderHttpMode(allocator, bind);
    }
    return runOapProviderMode(allocator, stdin, stdout, stderr, answers_specimens);
}

const validate_read_limit = 64 * 1024 * 1024;

const provider_profile = oap_provider_types.PROFILE;

fn namesProviderProfile(trace: []std.json.Value) bool {
    for (trace) |envelope| {
        if (envelope != .object) continue;
        const declared = envelope.object.get("profile") orelse continue;
        if (declared == .string and std.mem.eql(u8, declared.string, provider_profile)) return true;
    }
    return false;
}

const ValidatePhase = enum { decode, schema, semantic };

const ValidateFinding = struct {
    phase: ValidatePhase,
    code: []const u8,
    index: usize,
    line: usize = 0,
};

const ValidateFormat = enum { human, json };

const ConformanceFormat = enum { text, json };

fn writeConformanceString(allocator: std.mem.Allocator, out: *std.ArrayList(u8), value: []const u8) !void {
    const quoted = try std.json.Stringify.valueAlloc(allocator, value, .{});
    defer allocator.free(quoted);
    try out.appendSlice(allocator, quoted);
}

fn runConformance(
    allocator: std.mem.Allocator,
    args: []const []const u8,
    stdout: std.Io.File,
    stderr: std.Io.File,
) !bool {
    var format: ConformanceFormat = .text;
    var command: ?[]const u8 = null;
    var endpoint_args = std.ArrayList([]const u8).empty;
    defer endpoint_args.deinit(allocator);
    var environment = std.ArrayList([]const u8).empty;
    defer environment.deinit(allocator);
    var session: []const u8 = "conformance";
    var probe_budget_ms: i64 = oap_conformance.default_probe_budget_ms;
    var exit_grace_ms: i64 = oap_conformance.default_exit_grace_ms;

    var index: usize = 0;
    while (index < args.len) : (index += 1) {
        const arg = args[index];
        if (std.mem.eql(u8, arg, "--command")) {
            index += 1;
            if (index >= args.len) return error.InvalidArgument;
            command = args[index];
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--command=")) {
            command = arg["--command=".len..];
            continue;
        }
        if (std.mem.eql(u8, arg, "--format")) {
            index += 1;
            if (index >= args.len) return error.InvalidArgument;
            format = std.meta.stringToEnum(ConformanceFormat, args[index]) orelse return error.InvalidArgument;
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--format=")) {
            format = std.meta.stringToEnum(ConformanceFormat, arg["--format=".len..]) orelse return error.InvalidArgument;
            continue;
        }
        if (std.mem.eql(u8, arg, "--env")) {
            index += 1;
            if (index >= args.len) return error.InvalidArgument;
            try environment.append(allocator, args[index]);
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--env=")) {
            try environment.append(allocator, arg["--env=".len..]);
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--exit-grace-ms=")) {
            exit_grace_ms = std.fmt.parseInt(i64, arg["--exit-grace-ms=".len..], 10) catch return error.InvalidArgument;
            if (exit_grace_ms <= 0) return error.InvalidArgument;
            continue;
        }
        if (std.mem.eql(u8, arg, "--exit-grace-ms")) {
            index += 1;
            if (index >= args.len) return error.InvalidArgument;
            exit_grace_ms = std.fmt.parseInt(i64, args[index], 10) catch return error.InvalidArgument;
            if (exit_grace_ms <= 0) return error.InvalidArgument;
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--session=")) {
            session = arg["--session=".len..];
            continue;
        }
        if (std.mem.eql(u8, arg, "--session")) {
            index += 1;
            if (index >= args.len) return error.InvalidArgument;
            session = args[index];
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--timeout-ms=")) {
            probe_budget_ms = std.fmt.parseInt(i64, arg["--timeout-ms=".len..], 10) catch return error.InvalidArgument;
            if (probe_budget_ms <= 0) return error.InvalidArgument;
            continue;
        }
        if (std.mem.eql(u8, arg, "--timeout-ms")) {
            index += 1;
            if (index >= args.len) return error.InvalidArgument;
            probe_budget_ms = std.fmt.parseInt(i64, args[index], 10) catch return error.InvalidArgument;
            if (probe_budget_ms <= 0) return error.InvalidArgument;
            continue;
        }
        try endpoint_args.append(allocator, arg);
    }

    const named = command orelse {
        try compat.stdio.writeAll(stderr, "conformance: --command CMD is required; there is no built-in endpoint to drive\n");
        return true;
    };

    var report = oap_conformance.run(allocator, .{
        .command = named,
        .args = endpoint_args.items,
        .environment = environment.items,
        .session_id = session,
        .probe_budget_ms = probe_budget_ms,
        .exit_grace_ms = exit_grace_ms,
    }) catch |err| {
        try compat.stdio.writeAll(stderr, try std.fmt.allocPrint(allocator, "conformance: {s}\n", .{@errorName(err)}));
        return true;
    };
    defer report.deinit();

    var out = std.ArrayList(u8).empty;
    defer out.deinit(allocator);
    if (format == .json) try out.appendSlice(allocator, "{\"endpoint\":");
    if (format == .json) try writeConformanceString(allocator, &out, report.endpoint);
    if (format == .json) try out.appendSlice(allocator, ",\"checks\":[");
    for (report.checks.items, 0..) |check, position| {
        if (position != 0) try out.appendSlice(allocator, if (format == .json) "," else "\n");
        if (format == .json) {
            try out.appendSlice(allocator, "{\"name\":");
            try writeConformanceString(allocator, &out, check.name);
            try out.appendSlice(allocator, ",\"passed\":");
            try out.appendSlice(allocator, if (check.passed) "true" else "false");
            if (check.skipped) try out.appendSlice(allocator, ",\"skipped\":true");
            if (check.detail.len != 0) {
                try out.appendSlice(allocator, ",\"detail\":");
                try writeConformanceString(allocator, &out, check.detail);
            }
            try out.appendSlice(allocator, "}");
        } else {
            try out.appendSlice(allocator, if (check.passed) "PASS " else "FAIL ");
            try out.appendSlice(allocator, check.name);
            if (check.detail.len != 0) {
                try out.appendSlice(allocator, "\n     ");
                try out.appendSlice(allocator, check.detail);
            }
        }
    }
    if (format == .json) {
        try out.appendSlice(allocator, "],\"passed\":");
        try out.appendSlice(allocator, if (report.passed()) "true" else "false");
        try out.appendSlice(allocator, "}\n");
    } else {
        try out.appendSlice(allocator, if (report.passed()) "\nconformance: PASS\n" else "\nconformance: FAIL\n");
    }
    try compat.stdio.writeAll(stdout, out.items);
    return !report.passed();
}

const ValidateVerdict = union(enum) {
    judged: []ValidateFinding,
    unjudged: []const u8,
};

fn freeFindings(allocator: std.mem.Allocator, findings: *std.ArrayList(ValidateFinding)) void {
    for (findings.items) |finding| allocator.free(finding.code);
    findings.deinit(allocator);
}

fn appendFinding(allocator: std.mem.Allocator, out: *std.ArrayList(ValidateFinding), phase: ValidatePhase, code: []const u8, index: usize, line: usize) !void {
    const owned = try allocator.dupe(u8, code);
    errdefer allocator.free(owned);
    try out.append(allocator, .{ .phase = phase, .code = owned, .index = index, .line = line });
}

fn validateTrace(allocator: std.mem.Allocator, judge: *validator.Validator, source: []const u8, out: *std.ArrayList(ValidateFinding)) !void {
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const items = switch (try decode.traceItems(arena, source)) {
        .malformed => |at| {
            try appendFinding(allocator, out, .decode, decode.code_malformed_json, at.index, at.line);
            return;
        },
        .items => |held| held,
    };
    const trace = try arena.alloc(std.json.Value, items.len);
    for (trace, items) |*value, item| value.* = item.value;

    const provider = namesProviderProfile(trace);
    const schema_document = if (provider) "provider-envelope.schema.json" else "envelope.schema.json";
    var compiled = try judge.schema();
    defer compiled.deinit();
    for (items, 0..) |item, index| {
        if (try decode.repeatsAKey(allocator, item.raw)) {
            try appendFinding(allocator, out, .decode, decode.code_duplicate_key, index, item.line);
            continue;
        }
        if (try compiled.validateWithBranches(schema_document, item.value, judge.branchesFor(schema_document)) != null) {
            try appendFinding(allocator, out, .schema, "schema_invalid", index, item.line);
        } else if (decode.noncanonicalUsage(item.value)) {
            try appendFinding(allocator, out, .decode, "payload_decode", index, item.line);
        }
    }
    if (out.items.len != 0) return;

    if (provider) {
        var machine = provider_semantic.Machine.init(allocator);
        defer machine.deinit();
        for (trace, 0..) |envelope, index| try machine.apply(index, envelope);
        try machine.close();
        for (machine.diagnostics.items) |diagnostic| try appendFinding(allocator, out, .semantic, diagnostic.code, diagnostic.index, lineOf(items, diagnostic.index));
        return;
    }

    var machine = semantic.Machine.init(allocator);
    defer machine.deinit();
    machine.packs = judge.semanticPacks();
    for (trace, 0..) |envelope, index| try machine.apply(index, envelope);
    try machine.close();
    for (machine.diagnostics.items) |diagnostic| try appendFinding(allocator, out, .semantic, diagnostic.code, diagnostic.index, lineOf(items, diagnostic.index));
}

fn lineOf(items: []const decode.Item, index: usize) usize {
    return if (index < items.len) items[index].line else 0;
}

const partial_semantic_note = "semantic rules partial: this validator has not ported every rule; goap validate checks them all";
const partial_load_note = "pack load checks partial: a descriptor whose id, version or schemas is the wrong shape is refused, a schemas path is checked to stay relative, lexically contained and beneath the pack root with symlinks resolved, and a declared name outside the pack's own id or an id overlapping another's is refused; a refusal now fails the whole load and prints its codes, so no pack is silently dropped. Other descriptor fields are not shape-checked, so a wrong-shaped payload_members or envelope_types reads as absent, a payload_members entry missing payload_type, member or an object schema contributes no member, and a schema ref that is absent or not a string is skipped without a refusal. A ref that names a file the pack does not contribute, or a pointer that does not resolve or does not land on an object, is refused with no code and the load fails; a branch whose resolved schema carries no type const is refused pack_branch_unpinned, and one whose const names a type other than its own declared type is refused pack_branch_undeclared_type. A schema ref carrying no fragment is judged against the document itself, so it is accepted when that document carries the pin and refused pack_branch_unpinned when it does not; a cited name that climbs out is refused with no code. A cited name spelled with a leading separator is not a spelling the descriptor's schemas lists, but it normalises to the same name that is registered, so the branch resolves and is accepted; a declared type with no usable (absent or non-string) schema is skipped for its branch rather than refused, though its type is still registered. The rest of Decision 0004's load refusals do not run, and a pack's payload members are not widened, so a pack goap refuses may be accepted here and a trace carrying a declared member is refused schema_invalid in strict mode; in tolerant mode the core schemas are widened and the member subschema is not run on its own, so a declared member can pass unchecked";

fn writeHumanReport(out: *std.ArrayList(u8), allocator: std.mem.Allocator, path: []const u8, verdict: ValidateVerdict) !void {
    switch (verdict) {
        .unjudged => |reason| try out.print(allocator, "UNJUDGED {s}: {s}\n", .{ path, reason }),
        .judged => |findings| {
            if (findings.len == 0) {
                try out.print(allocator, "PASS {s} ({s})\n", .{ path, partial_semantic_note });
                return;
            }
            for (findings) |finding| {
                if (finding.line == 0) {
                    try out.print(allocator, "FAIL {s}: {s} {s} at {d}\n", .{ path, @tagName(finding.phase), finding.code, finding.index });
                } else {
                    try out.print(allocator, "FAIL {s}: {s} {s} at {d} (line {d})\n", .{ path, @tagName(finding.phase), finding.code, finding.index, finding.line });
                }
            }
        },
    }
}

fn writeJsonReport(out: *std.ArrayList(u8), allocator: std.mem.Allocator, path: []const u8, verdict: ValidateVerdict) !void {
    var writer: std.Io.Writer.Allocating = .fromArrayList(allocator, out);
    defer out.* = writer.toArrayList();
    var json: std.json.Stringify = .{ .writer = &writer.writer };
    try json.beginObject();
    try json.objectField("file");
    try json.write(path);
    switch (verdict) {
        .unjudged => |reason| {
            try json.objectField("valid");
            try json.write(false);
            try json.objectField("complete");
            try json.write(false);
            try json.objectField("unjudged");
            try json.write(reason);
            try json.objectField("diagnostics");
            try json.beginArray();
            try json.endArray();
        },
        .judged => |findings| {
            try json.objectField("valid");
            try json.write(findings.len == 0);
            try json.objectField("complete");
            try json.write(false);
            try json.objectField("diagnostics");
            try json.beginArray();
            for (findings) |finding| {
                try json.beginObject();
                try json.objectField("phase");
                try json.write(@tagName(finding.phase));
                try json.objectField("code");
                try json.write(finding.code);
                try json.objectField("index");
                try json.write(finding.index);
                if (finding.line != 0) {
                    try json.objectField("line");
                    try json.write(finding.line);
                }
                try json.endObject();
            }
            try json.endArray();
        },
    }
    try json.endObject();
}

fn judgeTrace(allocator: std.mem.Allocator, judge: *validator.Validator, source: []const u8, findings: *std.ArrayList(ValidateFinding)) !?[]const u8 {
    validateTrace(allocator, judge, source, findings) catch |err| switch (err) {
        error.OutOfMemory => return err,
        error.UnsupportedKeyword, error.UnsupportedPattern, error.UnresolvableRef, error.InvalidSchema => return "the schema interpreter cannot judge this trace",
        else => return @errorName(err),
    };
    return null;
}

fn validateFlagRefusal(arg: []const u8) ?[]const u8 {
    if (!std.mem.startsWith(u8, arg, "-")) return null;
    if (std.mem.eql(u8, arg, "--format") or std.mem.eql(u8, arg, "-format")) return null;
    if (std.mem.startsWith(u8, arg, "--format=")) return null;
    if (std.mem.eql(u8, arg, "--mode") or std.mem.eql(u8, arg, "-mode")) return null;
    if (std.mem.startsWith(u8, arg, "--mode=")) return null;
    if (std.mem.eql(u8, arg, "--pack") or std.mem.eql(u8, arg, "-pack")) return null;
    if (std.mem.startsWith(u8, arg, "--pack=")) return null;
    if (std.mem.eql(u8, arg, "--provider")) return "the override is not carried; a trace declaring the profile routes itself, in #367";
    return "oxap validate does not carry this flag";
}

fn runValidate(
    allocator: std.mem.Allocator,
    args: []const []const u8,
    stdout: std.Io.File,
    stderr: std.Io.File,
) !bool {
    var format: ValidateFormat = .human;
    var mode: validator.Mode = .strict;
    var pack_dirs = std.ArrayList([]const u8).empty;
    defer pack_dirs.deinit(allocator);
    var paths = std.ArrayList([]const u8).empty;
    defer paths.deinit(allocator);
    var index: usize = 0;
    while (index < args.len) : (index += 1) {
        const arg = args[index];
        if (validateFlagRefusal(arg)) |reason| try unavailable(stderr, "validate", arg, reason);
        if (std.mem.eql(u8, arg, "--format") or std.mem.eql(u8, arg, "-format")) {
            index += 1;
            if (index >= args.len) return error.InvalidArgument;
            format = std.meta.stringToEnum(ValidateFormat, args[index]) orelse return error.InvalidArgument;
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--format=")) {
            format = std.meta.stringToEnum(ValidateFormat, arg["--format=".len..]) orelse return error.InvalidArgument;
            continue;
        }
        if (std.mem.eql(u8, arg, "--mode") or std.mem.eql(u8, arg, "-mode")) {
            index += 1;
            if (index >= args.len) return error.UnsupportedMode;
            mode = validator.parseMode(args[index]) orelse return error.UnsupportedMode;
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--mode=")) {
            mode = validator.parseMode(arg["--mode=".len..]) orelse return error.UnsupportedMode;
            continue;
        }
        if (std.mem.eql(u8, arg, "--pack") or std.mem.eql(u8, arg, "-pack")) {
            index += 1;
            if (index >= args.len) return error.InvalidArgument;
            try pack_dirs.append(allocator, args[index]);
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--pack=")) {
            try pack_dirs.append(allocator, arg["--pack=".len..]);
            continue;
        }
        try paths.append(allocator, arg);
    }
    if (paths.items.len == 0) return error.InvalidArgument;

    var load_codes: std.ArrayList(u8) = .empty;
    defer load_codes.deinit(allocator);
    var judge = validator.Validator.init(allocator, .{
        .mode = mode,
        .pack_dirs = pack_dirs.items,
        .io = compat.fs.defaultIo(),
        .codes = &load_codes,
    }) catch |err| {
        if (load_codes.items.len != 0) {
            try compat.stdio.writeAll(stderr, "pack load refused:");
            try compat.stdio.writeAll(stderr, load_codes.items);
            try compat.stdio.writeAll(stderr, "\n");
        }
        var buf: [512]u8 = undefined;
        const reason = std.fmt.bufPrint(&buf, "{s} did not load as a pack: {s}", .{
            if (pack_dirs.items.len == 1) pack_dirs.items[0] else "a --pack directory",
            @errorName(err),
        }) catch "a pack did not load";
        try unavailable(stderr, "validate", "--pack", reason);
        return error.Unavailable;
    };
    defer judge.deinit();
    if (pack_dirs.items.len != 0) try compat.stdio.writeAll(stderr, partial_load_note ++ "\n");

    var report = std.ArrayList(u8).empty;
    defer report.deinit(allocator);
    if (format == .json) try report.appendSlice(allocator, "[");
    var any_rejected = false;
    for (paths.items, 0..) |path, position| {
        if (format == .json and position != 0) try report.appendSlice(allocator, ",");
        const source = compat.fs.readFileAlloc(allocator, compat.fs.getCwd(), path, validate_read_limit) catch |err| {
            var buf: [512]u8 = undefined;
            const msg = try std.fmt.bufPrint(&buf, "{s}: unreadable: {s}\n", .{ path, @errorName(err) });
            try compat.stdio.writeAll(stderr, msg);
            any_rejected = true;
            const verdict: ValidateVerdict = .{ .unjudged = "unreadable" };
            if (format == .json) try writeJsonReport(&report, allocator, path, verdict);
            continue;
        };
        defer allocator.free(source);

        var findings = std.ArrayList(ValidateFinding).empty;
        defer freeFindings(allocator, &findings);
        const verdict: ValidateVerdict = if (try judgeTrace(allocator, &judge, source, &findings)) |reason|
            .{ .unjudged = reason }
        else
            .{ .judged = findings.items };
        switch (verdict) {
            .unjudged => any_rejected = true,
            .judged => |found| if (found.len != 0) {
                any_rejected = true;
            },
        }
        switch (format) {
            .human => try writeHumanReport(&report, allocator, path, verdict),
            .json => try writeJsonReport(&report, allocator, path, verdict),
        }
    }
    if (format == .json) try report.appendSlice(allocator, "]\n");
    try compat.stdio.writeAll(stdout, report.items);
    return any_rejected;
}

fn printUsage(file: std.Io.File) !void {
    try compat.stdio.writeAll(file,
        \\Usage:
        \\  oxap                                             Start the terminal UI
        \\  oxap tui [--context-window <tokens>]           The terminal UI, over OAP through the in-process endpoint; what oxap alone starts
        \\                                                   --context-window takes a whole number, optionally with k or m
        \\  oxap tui --attach <url> [--adapter <name>]     The terminal UI over a running oxap serve's HTTP wire; adapter defaults to oapx
        \\  oxap harness install opencode [--version <v>]   Install the catalog-pinned OpenCode
        \\  oxap opencode install                            Alias for oxap harness install opencode
        \\  oxap tui --backend opencode [--config <path>]  The terminal UI over an OpenCode server oxap starts, or the entry's endpoint
        \\  oxap run [--backend <name>] [--config <path>] [--model <id>] [--system <text>] [--json] [--approve] ["<prompt>"]
        \\  oxap serve --config <path>
        \\  oxap serve agent [--stdio] [--model <model-ref>]
        \\  oxap serve agent [--stdio] --backend <name> [--config <path>]
        \\  oxap serve provider [--stdio] [--specimens]
        \\  oxap claude-permission-hook --endpoint <url>  A Claude Code PermissionRequest hook: asks <url>, and leaves the prompt to the session when no allow or deny comes back
        \\  oxap serve provider --http 127.0.0.1:<port>
        \\  oxap serve agent,provider --stdio [--model <model-ref>]
        \\  oxap serve --stdio | --addr <host:port> [--config <path>] [--session-history <path>] [--no-save-oapx-sessions]
        \\                  [--session-tool-sources <directory>]  Resolve one-time tool credentials in the stdio hub
        \\                  [--park-after <seconds>]         Stop a session's harness once idle that long (default 5, 0 never); its next input reopens it
        \\                                                   Many sessions on one wire; hub is its old name
        \\  oxap validate [--format human|json] [--mode strict|tolerant] [--pack DIR]... <trace.json>...
        \\  oxap conformance --command CMD [--session <id>] [--timeout-ms <n>]
        \\                        [--exit-grace-ms <n>] [--env NAME]... [--format text|json]
        \\                   --timeout-ms bounds one probe: the whole correlation,
        \\                   not each line, so unrelated frames cannot extend it.
        \\  oxap auth providers [--json]
        \\  oxap auth login --provider <id> [--json]
        \\  oxap auth mcp-login --endpoint <url>
        \\  oxap auth mcp-status --endpoint <url>
        \\  oxap --version                                Print the release name, oxap-<version>-<os>-<arch>
        \\
        \\Commands:
        \\  hub              The multi-session hub: one process holding many
        \\                   sessions over one adapter registry. --config
        \\                   names the registry document; without it the
        \\                   built-in memory adapter is served alone.
        \\  run              Run one prompt to its end and print the reply. The
        \\                   prompt is the argument, or stdin when it is absent
        \\                   or "-". It is served by oxap serve --config: --backend
        \\                   and --config pick the harness, and --model the
        \\                   model (provider/api@model for the built-in loop).
        \\                   --system adds instructions, --json prints every
        \\                   envelope as one line, and --approve grants the
        \\                   permissions the agent asks for, which are denied
        \\                   otherwise. Exits 1 when the run does not complete.
        \\  serve agent      Serve agent-control-core over stdio, one envelope per line
        \\                   Remote provider: set OXAP_PROVIDER_SERVICE_URL and
        \\                   OXAP_PROVIDER_SERVICE_SECURITY=loopback|tls|mesh_proxy
        \\                   Optional OXAP_PROVIDER_SERVICE_TOKEN sends a bearer header
        \\                   Token requires URL and an RFC 6750 b64token value
        \\                   Use --backend claude, codex or pi to serve a Claude Code,
        \\                   Codex app-server or Pi child instead of the built-in
        \\                   loop, or an ACP agent, Hermes gateway, DeepSeek harness
        \\                   or OpenCode server named by a --config entry;
        \\                   --config reads an oap-serve.json registry entry.
        \\                   --backend memory serves the in-memory reference script.
        \\                   --backend oapx serves the built-in loop as the TUI builds it.
        \\  serve provider   Serve model-provider-core over stdio, one envelope per line
        \\                   Use --specimens to print one of every envelope it emits.
        \\                   Use --http for a loopback-only HTTP/SSE endpoint.
        \\  serve agent,provider  Serve both OAP profiles over one stdio connection
        \\  validate         Judge traces: decode, schema, then the ported semantic rules
        \\  conformance      Drive an OAP endpoint and judge it: the handshake, then
        \\                   one submitted run through to its terminal event. Needs
        \\                   --command; everything after the flags is the endpoint's
        \\                   own argv. The endpoint inherits this process's
        \\                   environment unless --env narrows it. Diagnostics go to
        \\                   stderr, so --format json stays parseable. Exits
        \\                   non-zero on any failed check.
        \\  auth providers   List oauth-capable providers
        \\  auth login       Run OAuth flow and persist credentials
        \\  auth mcp-login   Sign in to a remote MCP source
        \\  auth mcp-status  Check whether MCP credentials are current
        \\  --version        Print the release name
        \\
        \\Superseded flags, still accepted: -p, --oap, --oap-provider
        \\
    );
}

const TuiArgError = error{
    UnknownOption,
    MissingContextWindow,
    ContextWindowNotATokenCount,
};

const TuiArgs = struct {
    context_window: ?u32 = null,
    attach: ?[]const u8 = null,
    adapter: []const u8 = "oapx",
    adapter_named: bool = false,
    backend: ?[]const u8 = null,
    config: ?[]const u8 = null,
};

fn parseTuiArgs(args: []const []const u8) TuiArgError!TuiArgs {
    var parsed = TuiArgs{};
    var index: usize = 0;
    while (index < args.len) : (index += 1) {
        const arg = args[index];
        if (std.mem.eql(u8, arg, "--attach") or std.mem.eql(u8, arg, "--adapter") or std.mem.eql(u8, arg, "--backend") or std.mem.eql(u8, arg, "--config")) {
            if (index + 1 >= args.len) return error.UnknownOption;
            index += 1;
            if (std.mem.eql(u8, arg, "--attach")) {
                parsed.attach = args[index];
            } else if (std.mem.eql(u8, arg, "--backend")) {
                parsed.backend = args[index];
            } else if (std.mem.eql(u8, arg, "--config")) {
                parsed.config = args[index];
            } else {
                parsed.adapter = args[index];
                parsed.adapter_named = true;
            }
            continue;
        }
        if (!std.mem.eql(u8, arg, "--context-window")) return error.UnknownOption;
        if (index + 1 >= args.len) return error.MissingContextWindow;
        index += 1;
        parsed.context_window = tui_app.parseContextWindow(args[index]) catch return error.ContextWindowNotATokenCount;
    }
    return parsed;
}

fn runTuiOverOap(allocator: std.mem.Allocator, io: std.Io, args: []const []const u8, stderr: std.Io.File) !void {
    const parsed = parseTuiArgs(args) catch |err| {
        switch (err) {
            error.MissingContextWindow => try compat.stdio.writeAll(stderr, "--context-window takes a token count\n\n"),
            error.ContextWindowNotATokenCount => try compat.stdio.writeAll(stderr, "--context-window takes a whole number of tokens, optionally with k or m\n\n"),
            error.UnknownOption => try compat.stdio.writeAll(stderr, "unknown argument to tui\n\n"),
        }
        try printUsage(stderr);
        return error.InvalidArgument;
    };
    if (parsed.attach == null and parsed.adapter_named) {
        try compat.stdio.writeAll(stderr, "--adapter names the hub adapter --attach opens a session on, so it needs --attach\n\n");
        try printUsage(stderr);
        return error.InvalidArgument;
    }
    if (parsed.config != null and parsed.backend == null) {
        try compat.stdio.writeAll(stderr, "--config names the registry --backend reads its entry from, so it needs --backend\n\n");
        try printUsage(stderr);
        return error.InvalidArgument;
    }
    if (parsed.backend) |name| {
        if (parsed.attach != null) {
            try compat.stdio.writeAll(stderr, "--attach and --backend each choose where the session runs; name one\n\n");
            try printUsage(stderr);
            return error.InvalidArgument;
        }
        return runTuiOverBackend(allocator, io, parsed, name, stderr);
    }
    const mode: tui_app.Execution = if (parsed.attach) |url| .{ .attach = .{ .url = url, .adapter = parsed.adapter } } else .in_process;
    try tui_app.runWith(allocator, io, parsed.context_window, mode);
}

fn runTuiOverBackend(allocator: std.mem.Allocator, io: std.Io, parsed: TuiArgs, name: []const u8, stderr: std.Io.File) !void {
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var environ = try compat.createEnvMap(arena);
    var sources: []const adapter_config.ToolSource = &.{};
    const surface = withSurface(tui_config_surface, arena, stderr);
    const entry = try backendEntry(surface, arena, name, parsed.config, &environ, &sources);
    if (!std.mem.eql(u8, entry.kind, "opencode")) {
        try surface.refuse("{s} \"{s}\" is of type \"{s}\"; the terminal UI runs an opencode backend, and oxap serve agent --backend serves the others", .{ surface.noun, entry.name, entry.kind });
        return error.BackendRefused;
    }
    var started: ?*opencode_server.Server = null;
    defer if (started) |server| server.deinit();
    var served = opencode_adapter.Adapter.init(allocator, try opencodeBackendConfig(allocator, surface, arena, entry, &environ, &started));
    try tui_app.runWith(allocator, io, parsed.context_window, .{ .served = served.adapter() });
}

test "the tui takes a context window and refuses anything else" {
    const none = try parseTuiArgs(&.{});
    try std.testing.expect(none.context_window == null);

    const sized = try parseTuiArgs(&.{ "--context-window", "1m" });
    try std.testing.expectEqual(@as(u32, 1_000_000), sized.context_window.?);

    const exact = try parseTuiArgs(&.{ "--context-window", "272000" });
    try std.testing.expectEqual(@as(u32, 272_000), exact.context_window.?);

    try std.testing.expectError(error.MissingContextWindow, parseTuiArgs(&.{"--context-window"}));
    try std.testing.expectError(error.ContextWindowNotATokenCount, parseTuiArgs(&.{ "--context-window", "loads" }));
    try std.testing.expectError(error.ContextWindowNotATokenCount, parseTuiArgs(&.{ "--context-window", "0" }));
    try std.testing.expectError(error.UnknownOption, parseTuiArgs(&.{ "--model", "gpt-5-codex" }));
}

test "the tui takes a backend and the registry its entry is read from" {
    const served = try parseTuiArgs(&.{ "--backend", "opencode", "--config", "oap-serve.json" });
    try std.testing.expectEqualStrings("opencode", served.backend.?);
    try std.testing.expectEqualStrings("oap-serve.json", served.config.?);
    try std.testing.expect(served.attach == null);
    try std.testing.expectError(error.UnknownOption, parseTuiArgs(&.{"--backend"}));
}

const PRODUCTION_AUTH_SERVER_OPTIONS = auth_protocol_server.AuthProtocolServer.Options{
    .persist_credentials = true,
    .enable_real_oauth = true,
};

fn handleAuth(
    args: []const []const u8,
    allocator: std.mem.Allocator,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
) !void {
    return handleAuthWithOptions(args, allocator, stdin, stdout, stderr, PRODUCTION_AUTH_SERVER_OPTIONS);
}

fn handleAuthWithOptions(
    args: []const []const u8,
    allocator: std.mem.Allocator,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
    server_options: auth_protocol_server.AuthProtocolServer.Options,
) !void {
    if (args.len == 0) {
        return error.InvalidArgument;
    }

    var file_io = auth_cli.FileIo.init(allocator, stdin, stdout, stderr);
    defer file_io.deinit();
    const io = file_io.io();

    if (std.mem.eql(u8, args[0], "mcp-login") or std.mem.eql(u8, args[0], "mcp-status")) {
        if (args.len != 3 or !std.mem.eql(u8, args[1], "--endpoint")) return error.InvalidArgument;
        if (std.mem.eql(u8, args[0], "mcp-status")) {
            const status = try mcp_oauth_login.status(allocator, args[2]);
            if (!status.authenticated) return error.AuthLoginFailed;
            try io.writeOut(if (status.refreshable) "authenticated (refreshable)\n" else "authenticated\n");
        } else {
            var context = io;
            try mcp_oauth_login.login(allocator, args[2], &context, showMcpAuthorizationUrl);
            try io.writeOut("authenticated\n");
        }
        return;
    }

    if (std.mem.eql(u8, args[0], "providers")) {
        var json_mode = false;
        if (args.len > 1) {
            if (args.len == 2 and std.mem.eql(u8, args[1], "--json")) {
                json_mode = true;
            } else {
                return error.InvalidArgument;
            }
        }
        try auth_cli.runProvidersCommand(allocator, io, server_options, .{ .json_mode = json_mode });
        return;
    }

    if (std.mem.eql(u8, args[0], "login")) {
        var provider_id: ?[]const u8 = null;
        var json_mode = false;

        var i: usize = 1;
        while (i < args.len) : (i += 1) {
            if (std.mem.eql(u8, args[i], "--provider")) {
                i += 1;
                if (i >= args.len) return error.InvalidArgument;
                provider_id = args[i];
                continue;
            }
            if (std.mem.eql(u8, args[i], "--json")) {
                json_mode = true;
                continue;
            }
            return error.InvalidArgument;
        }

        const provider = provider_id orelse return error.InvalidArgument;
        try auth_cli.runLoginCommand(allocator, io, server_options, .{
            .provider_id = provider,
            .json_mode = json_mode,
        });
        return;
    }

    return error.InvalidArgument;
}

fn showMcpAuthorizationUrl(ctx: *anyopaque, url: []const u8) !void {
    const io: *auth_cli.AuthCliIo = @ptrCast(@alignCast(ctx));
    try io.writeOut(url);
    try io.writeOut("\n");
}

test "the hub's wall clock is in nanoseconds, which is the unit the hub divides" {
    const nanos = wallClockNanoseconds();
    const millis = @divTrunc(nanos, std.time.ns_per_ms);
    try std.testing.expect(millis > 1_600_000_000_000);
    try std.testing.expect(nanos > millis);
}

const TEST_AUTH_SERVER_OPTIONS = auth_protocol_server.AuthProtocolServer.Options{
    .persist_credentials = false,
    .enable_real_oauth = false,
};

const AuthCliHarness = struct {
    allocator: std.mem.Allocator,
    args: []const []const u8,

    stdin_read: std.Io.File,
    stdin_write: std.Io.File,
    stdout_read: std.Io.File,
    stdout_write: std.Io.File,
    stderr_read: std.Io.File,
    stderr_write: std.Io.File,

    err: ?anyerror = null,

    fn init(allocator: std.mem.Allocator, args: []const []const u8) !AuthCliHarness {
        const stdin_pipe = try compat.stdio.pipe();
        const stdout_pipe = try compat.stdio.pipe();
        const stderr_pipe = try compat.stdio.pipe();

        return .{
            .allocator = allocator,
            .args = args,
            .stdin_read = stdin_pipe[0],
            .stdin_write = stdin_pipe[1],
            .stdout_read = stdout_pipe[0],
            .stdout_write = stdout_pipe[1],
            .stderr_read = stderr_pipe[0],
            .stderr_write = stderr_pipe[1],
        };
    }

    fn run(self: *AuthCliHarness) void {
        defer {
            compat.stdio.close(self.stdout_write);
            compat.stdio.close(self.stderr_write);
            compat.stdio.close(self.stdin_read);
        }

        handleAuthWithOptions(
            self.args,
            self.allocator,
            self.stdin_read,
            self.stdout_write,
            self.stderr_write,
            TEST_AUTH_SERVER_OPTIONS,
        ) catch |err| {
            self.err = err;
        };
    }

    fn readAll(file: std.Io.File, allocator: std.mem.Allocator) ![]u8 {
        var buf = std.ArrayList(u8).empty;
        defer buf.deinit(allocator);
        var chunk: [4096]u8 = undefined;
        while (true) {
            const n = compat.stdio.read(file, &chunk) catch break;
            if (n == 0) break;
            try buf.appendSlice(allocator, chunk[0..n]);
        }
        return try allocator.dupe(u8, buf.items);
    }
};

test "handleAuth providers end-to-end through CLI wrapper emits provider ids" {
    const allocator = std.testing.allocator;

    var harness = try AuthCliHarness.init(allocator, &.{"providers"});
    const thread = try std.Thread.spawn(.{}, AuthCliHarness.run, .{&harness});

    compat.stdio.close(harness.stdin_write);

    const stdout_bytes = try AuthCliHarness.readAll(harness.stdout_read, allocator);
    defer allocator.free(stdout_bytes);
    const stderr_bytes = try AuthCliHarness.readAll(harness.stderr_read, allocator);
    defer allocator.free(stderr_bytes);

    thread.join();
    compat.stdio.close(harness.stdout_read);
    compat.stdio.close(harness.stderr_read);

    try std.testing.expect(harness.err == null);
    try std.testing.expect(std.mem.find(u8, stdout_bytes, "anthropic\n") != null);
    try std.testing.expect(std.mem.find(u8, stdout_bytes, "github-copilot\n") != null);
    try std.testing.expect(std.mem.find(u8, stdout_bytes, "deepseek\n") != null);
    try std.testing.expect(std.mem.find(u8, stdout_bytes, "openrouter\n") != null);
    try std.testing.expectEqual(@as(usize, 0), stderr_bytes.len);
}

test "handleAuth providers --json end-to-end emits backward-compatible shape" {
    const allocator = std.testing.allocator;

    var harness = try AuthCliHarness.init(allocator, &.{ "providers", "--json" });
    const thread = try std.Thread.spawn(.{}, AuthCliHarness.run, .{&harness});

    compat.stdio.close(harness.stdin_write);

    const stdout_bytes = try AuthCliHarness.readAll(harness.stdout_read, allocator);
    defer allocator.free(stdout_bytes);
    const stderr_bytes = try AuthCliHarness.readAll(harness.stderr_read, allocator);
    defer allocator.free(stderr_bytes);

    thread.join();
    compat.stdio.close(harness.stdout_read);
    compat.stdio.close(harness.stderr_read);

    try std.testing.expect(harness.err == null);

    const trimmed = std.mem.trim(u8, stdout_bytes, " \t\r\n");
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, trimmed, .{});
    defer parsed.deinit();

    const root = parsed.value.object;
    try std.testing.expectEqualStrings("providers", root.get("type").?.string);
    const providers = root.get("providers").?.array;
    try std.testing.expect(providers.items.len >= 3);
    try std.testing.expectEqual(@as(usize, 0), stderr_bytes.len);
}

test "handleAuth login end-to-end drives prompt loop through CLI wrapper" {
    auth_providers.test_fixture_opt_in = true;
    defer auth_providers.test_fixture_opt_in = null;
    const allocator = std.testing.allocator;

    var harness = try AuthCliHarness.init(allocator, &.{ "login", "--provider", "test-fixture" });
    const thread = try std.Thread.spawn(.{}, AuthCliHarness.run, .{&harness});

    try compat.stdio.writeAll(harness.stdin_write, "not-the-answer\nok\n");
    compat.stdio.close(harness.stdin_write);

    const stdout_bytes = try AuthCliHarness.readAll(harness.stdout_read, allocator);
    defer allocator.free(stdout_bytes);
    const stderr_bytes = try AuthCliHarness.readAll(harness.stderr_read, allocator);
    defer allocator.free(stderr_bytes);

    thread.join();
    compat.stdio.close(harness.stdout_read);
    compat.stdio.close(harness.stderr_read);

    try std.testing.expect(harness.err == null);
    try std.testing.expect(std.mem.find(
        u8,
        stdout_bytes,
        "https://example.invalid/makai-test-fixture-login",
    ) != null);
    try std.testing.expect(std.mem.find(u8, stdout_bytes, "Login successful.") != null);

    try std.testing.expect(std.mem.find(u8, stdout_bytes, "fixture-refresh-token") == null);
    try std.testing.expect(std.mem.find(u8, stdout_bytes, "fixture-access-token") == null);
    try std.testing.expect(std.mem.find(u8, stderr_bytes, "fixture-refresh-token") == null);
    try std.testing.expect(std.mem.find(u8, stderr_bytes, "fixture-access-token") == null);
}

test "handleAuth login surfaces typed error for unknown provider via CLI wrapper" {
    const allocator = std.testing.allocator;

    var harness = try AuthCliHarness.init(allocator, &.{ "login", "--provider", "no-such-provider" });
    const thread = try std.Thread.spawn(.{}, AuthCliHarness.run, .{&harness});

    compat.stdio.close(harness.stdin_write);

    const stdout_bytes = try AuthCliHarness.readAll(harness.stdout_read, allocator);
    defer allocator.free(stdout_bytes);
    const stderr_bytes = try AuthCliHarness.readAll(harness.stderr_read, allocator);
    defer allocator.free(stderr_bytes);

    thread.join();
    compat.stdio.close(harness.stdout_read);
    compat.stdio.close(harness.stderr_read);

    try std.testing.expectEqual(auth_cli.AuthCliError.AuthLoginFailed, harness.err.?);
    try std.testing.expect(std.mem.find(u8, stderr_bytes, "auth login failed") != null);
}

fn refuseUnmigratedState(arena: std.mem.Allocator, stderr: compat.stdio.File) !bool {
    const workspace = try std.process.currentPathAlloc(backendIo(), arena);
    const home = compat.getEnvVarOwned(arena, "HOME") catch null;
    for ([_]?[]const u8{ home, workspace }) |base| {
        const found = try compat.state.unmigratedUnder(arena, base orelse continue) orelse continue;
        try compat.stdio.writeAll(stderr, try std.fmt.allocPrint(arena, "oxap: {s} holds state from before 0.2 and needs a manual migration: move it to {s} (oxap moves and deletes nothing), then run oxap again\n", .{ found.legacy, found.expected }));
        return true;
    }
    return false;
}

pub fn main(init: std.process.Init) !void {
    const allocator = if (builtin.link_libc and builtin.os.tag != .linux) std.heap.c_allocator else init.gpa;

    const stdout = compat.stdio.stdout();
    const stderr = compat.stdio.stderr();
    const stdin = compat.stdio.stdin();

    const args = try init.minimal.args.toSlice(init.arena.allocator());

    const stateless = args.len > 1 and for ([_][]const u8{ "--help", "-h", "--version", "validate", "conformance", "claude-permission-hook", "codex-bridge" }) |command| {
        if (std.mem.eql(u8, args[1], command)) break true;
    } else false;
    if (!stateless and try refuseUnmigratedState(init.arena.allocator(), stderr)) std.process.exit(1);

    if (args.len <= 1) {
        runTuiOverOap(allocator, init.io, &.{}, stderr) catch |err| switch (err) {
            error.InvalidArgument => return error.InvalidArgument,
            else => return err,
        };
        return;
    }

    if (std.mem.eql(u8, args[1], "--help") or std.mem.eql(u8, args[1], "-h")) {
        try printUsage(stdout);
        return;
    }

    if (std.mem.eql(u8, args[1], "--version")) {
        try compat.stdio.writeAll(stdout, RELEASE_NAME ++ "\n");
        return;
    }

    if (std.mem.eql(u8, args[1], "harness")) {
        if (args.len < 4 or !std.mem.eql(u8, args[2], "install") or (args.len != 4 and args.len != 6) or (args.len == 6 and !std.mem.eql(u8, args[4], "--version"))) {
            try compat.stdio.writeAll(stderr, "usage: oxap harness install <id> [--version <v>]\n");
            std.process.exit(1);
        }
        if (!std.mem.eql(u8, args[3], "opencode")) {
            try compat.stdio.writeAll(stderr, try std.fmt.allocPrint(init.arena.allocator(), "oxap harness install: no pinned installable artifact for {s}\n", .{args[3]}));
            std.process.exit(1);
        }
        if (args.len == 6 and !std.mem.eql(u8, args[5], opencode_install.label) and !std.mem.eql(u8, args[5], opencode_install.version)) {
            try compat.stdio.writeAll(stderr, try std.fmt.allocPrint(init.arena.allocator(), "oxap harness install: version {s} is unavailable; the catalog pins {s}\n", .{ args[5], opencode_install.label }));
            std.process.exit(1);
        }
        installOpenCode(allocator, stdout, stderr, "oxap harness install") catch |err| {
            if (err == error.InstallRefused) std.process.exit(1);
            return err;
        };
        return;
    }

    if (std.mem.eql(u8, args[1], "opencode")) {
        if (args.len != 3 or !std.mem.eql(u8, args[2], "install")) {
            try printUsage(stderr);
            return error.InvalidArgument;
        }
        installOpenCode(allocator, stdout, stderr, "oxap opencode install") catch |err| {
            if (err == error.InstallRefused) std.process.exit(1);
            return err;
        };
        return;
    }

    if (std.mem.eql(u8, args[1], "tui")) {
        runTuiOverOap(allocator, init.io, args[2..], stderr) catch |err| switch (err) {
            error.InvalidArgument => return error.InvalidArgument,
            error.BackendRefused => std.process.exit(1),
            else => return err,
        };
        return;
    }

    if (std.mem.eql(u8, args[1], "serve")) {
        const path = if (args.len == 4 and std.mem.eql(u8, args[2], "--config") and !std.mem.startsWith(u8, args[3], "--"))
            args[3]
        else if (args.len == 3 and std.mem.startsWith(u8, args[2], "--config="))
            args[2]["--config=".len..]
        else
            null;
        if (path) |file| {
            runServeConfig(allocator, file, stdin, stdout, stderr) catch |err| {
                if (err != error.BackendRefused) {
                    var buffer: [160]u8 = undefined;
                    try compat.stdio.writeAll(stderr, try std.fmt.bufPrint(&buffer, "oxap serve: {s}\n", .{@errorName(err)}));
                }
                std.process.exit(1);
            };
            return;
        }
    }

    if (std.mem.eql(u8, args[1], "hub") or (std.mem.eql(u8, args[1], "serve") and (args.len == 2 or std.mem.startsWith(u8, args[2], "-")))) {
        runHub(allocator, args[2..], stdin, stdout, stderr) catch |err| {
            if (err == error.InvalidHubOption) {
                try printUsage(stderr);
                return error.InvalidArgument;
            }
            if (err == error.FramingDefect or err == error.InputFailed or err == error.OutputStalled) std.process.exit(1);
            return err;
        };
        return;
    }

    if (std.mem.eql(u8, args[1], "serve")) {
        runServe(allocator, args[2..], stdin, stdout, stderr) catch |err| {
            if (err == error.InvalidServeRole or err == error.InvalidServeOption) {
                try printUsage(stderr);
                return error.InvalidArgument;
            }
            if (err == error.MalformedLine or err == error.UnaddressableEnvelope) std.process.exit(1);
            if (err == error.FrameTooLarge or err == error.BackendRefused or err == error.StdinFailed or err == error.OutputStalled or err == error.BrokenPipe) std.process.exit(1);
            return err;
        };
        return;
    }

    if (std.mem.eql(u8, args[1], "claude-permission-hook")) {
        if (args.len != 4 or !std.mem.eql(u8, args[2], "--endpoint")) {
            try compat.stdio.writeAll(stderr, "usage: oxap claude-permission-hook --endpoint <url>\n");
            return error.InvalidArgument;
        }
        var arena_state = std.heap.ArenaAllocator.init(allocator);
        defer arena_state.deinit();
        const arena = arena_state.allocator();
        const request = readAllFrom(arena, stdin) catch return;
        if (claude_adapter.permission_hook.ask(arena, args[3], request)) |output| {
            try compat.stdio.writeAll(stdout, output);
            try compat.stdio.writeAll(stdout, "\n");
        }
        return;
    }

    if (std.mem.eql(u8, args[1], "codex-bridge")) {
        if (args.len != 4 or !std.mem.eql(u8, args[2], "--sock")) {
            try compat.stdio.writeAll(stderr, "usage: oxap codex-bridge --sock <path>\n");
            return error.InvalidArgument;
        }
        if (comptime @import("builtin").os.tag == .windows) {
            try compat.stdio.writeAll(stderr, "oxap codex-bridge: Codex's control socket is a Unix socket; this platform has none\n");
            std.process.exit(1);
        }
        codex_adapter.bridge.run(allocator, args[3], std.posix.STDIN_FILENO, std.posix.STDOUT_FILENO) catch |err| {
            var line_buffer: [128]u8 = undefined;
            try compat.stdio.writeAll(stderr, std.fmt.bufPrint(&line_buffer, "oxap codex-bridge: {s}\n", .{@errorName(err)}) catch "oxap codex-bridge: failed\n");
            std.process.exit(1);
        };
        return;
    }

    if (std.mem.eql(u8, args[1], "validate")) {
        const failed = runValidate(allocator, args[2..], stdout, stderr) catch |err| {
            if (err == error.Unavailable) std.process.exit(1);
            if (err == error.UnsupportedMode) {
                try compat.stdio.writeAll(stderr, "oxap validate: --mode: strict or tolerant\n");
                std.process.exit(1);
            }
            if (err == error.InvalidArgument) try printUsage(stderr);
            return err;
        };
        if (failed) std.process.exit(1);
        return;
    }

    if (std.mem.eql(u8, args[1], "conformance")) {
        const failed = runConformance(allocator, args[2..], stdout, stderr) catch |err| {
            if (err == error.InvalidArgument) try printUsage(stderr);
            return err;
        };
        if (failed) std.process.exit(1);
        return;
    }

    if (std.mem.eql(u8, args[1], "run") or std.mem.eql(u8, args[1], "-p")) {
        const self_path = try std.process.executablePathAlloc(backendIo(), init.arena.allocator());
        const code = try one_shot.run(allocator, self_path, args[2..], stdin, stdout, stderr);
        if (code != 0) std.process.exit(code);
        return;
    }

    if (std.mem.eql(u8, args[1], "--stdio")) {
        try compat.stdio.writeAll(stderr, "oxap --stdio was the retired v1 wire; use oxap serve agent,provider --stdio\n");
        std.process.exit(2);
    }

    if (std.mem.eql(u8, args[1], "--oap")) {
        runOapMode(allocator, args[2..], stdin, stdout, stderr, false) catch |err| {
            if (err == error.MalformedLine or err == error.UnaddressableEnvelope) std.process.exit(1);
            return err;
        };
        return;
    }

    if (std.mem.eql(u8, args[1], "--oap-provider")) {
        var answers_specimens = false;
        if (args.len > 2) {
            if (args.len == 3 and std.mem.eql(u8, args[2], "--specimens")) {
                answers_specimens = true;
            } else {
                var buf: [256]u8 = undefined;
                const msg = try std.fmt.bufPrint(
                    &buf,
                    "--oap-provider takes only --specimens: {s}\n\n",
                    .{args[2]},
                );
                try compat.stdio.writeAll(stderr, msg);
                try printUsage(stderr);
                return error.UnknownOapProviderArgument;
            }
        }
        try runOapProviderMode(allocator, stdin, stdout, stderr, answers_specimens);
        return;
    }

    if (std.mem.eql(u8, args[1], "--tui")) {
        try compat.stdio.writeAll(stderr, "oxap --tui was removed; run oxap, which starts the terminal UI over OAP\n");
        return error.InvalidArgument;
    }

    if (std.mem.eql(u8, args[1], "auth")) {
        handleAuth(args[2..], allocator, stdin, stdout, stderr) catch |err| {
            if (err == error.InvalidArgument) {
                try printUsage(stderr);
            }
            return err;
        };
        return;
    }

    var msg_buf: [512]u8 = undefined;
    const msg = try std.fmt.bufPrint(&msg_buf, "unknown argument: {s}\n\n", .{args[1]});
    try compat.stdio.writeAll(stderr, msg);
    try printUsage(stderr);
    return error.InvalidArgument;
}

test "modelFromCanonicalRef applies default base URL for non-catalog refs" {
    const allocator = std.testing.allocator;
    var model = try modelFromCanonicalRef(allocator, "anthropic/anthropic-messages@claude-test-model");
    defer model.deinit(allocator);
    try std.testing.expect(model.base_url.len > 0);

    var reasoning = try modelFromCanonicalRef(allocator, "openai/openai-responses@o3-custom");
    defer reasoning.deinit(allocator);
    try std.testing.expect(reasoning.reasoning);

    var chat = try modelFromCanonicalRef(allocator, "openai/openai-responses@gpt-5-chat-latest");
    defer chat.deinit(allocator);
    try std.testing.expect(!chat.reasoning);

    var claude = try modelFromCanonicalRef(allocator, "anthropic/anthropic-messages@claude-test-model");
    defer claude.deinit(allocator);
    try std.testing.expect(claude.reasoning);

    var legacy = try modelFromCanonicalRef(allocator, "anthropic/anthropic-messages@claude-3-5-sonnet");
    defer legacy.deinit(allocator);
    try std.testing.expect(!legacy.reasoning);

    var sonnet37 = try modelFromCanonicalRef(allocator, "anthropic/anthropic-messages@claude-3-7-sonnet-latest");
    defer sonnet37.deinit(allocator);
    try std.testing.expect(sonnet37.reasoning);

    for ([_][]const u8{ "claude-2.0", "claude-1.2", "claude-v1", "claude-instant" }) |legacy_id| {
        const ref = try std.fmt.allocPrint(allocator, "anthropic/anthropic-messages@{s}", .{legacy_id});
        defer allocator.free(ref);
        var legacy_model = try modelFromCanonicalRef(allocator, ref);
        defer legacy_model.deinit(allocator);
        try std.testing.expect(!legacy_model.reasoning);
    }
}

test "a model missing from the catalog is text-only, so images become a note instead of a request the provider rejects" {
    const allocator = std.testing.allocator;
    var model = try modelFromCanonicalRef(allocator, "anthropic/anthropic-messages@claude-test-model");
    defer model.deinit(allocator);
    try std.testing.expect(model.image_input_known);
    try std.testing.expectEqual(@as(usize, 1), model.input.len);
    try std.testing.expectEqualStrings("text", model.input[0]);
}

test "OAP model wire reference resolves to local API without changing provider identity" {
    const allocator = std.testing.allocator;
    var model = try modelFromCanonicalRef(allocator, "ollama/other:ollama-chat@llama3");
    defer model.deinit(allocator);
    try std.testing.expectEqualStrings("ollama", model.provider);
    try std.testing.expectEqualStrings("ollama", model.api);
    try std.testing.expectEqualStrings("llama3", model.id);
    try std.testing.expectError(error.InvalidModelRef, modelFromCanonicalRef(allocator, "deepseek/openai-responses@deepseek-chat"));
    try std.testing.expectError(error.InvalidModelRef, modelFromCanonicalRef(allocator, "anthropic/openai-chat-completions@claude-sonnet-4-5"));
    var served = try modelFromCanonicalRef(allocator, "anthropic/anthropic-messages@claude-sonnet-4-5");
    defer served.deinit(allocator);
    try std.testing.expectEqual(@as(u32, 200_000), served.context_window);
    try std.testing.expectError(error.InvalidModelRef, modelFromCanonicalRef(allocator, "acme/other:no-such-wire@m"));
}

const OapModeArgs = struct {
    default_model_id: ?[]const u8 = null,
    answers_specimens: bool = false,
    backend: ?[]const u8 = null,
    config_path: ?[]const u8 = null,
};

const OapArgError = struct {
    unknown_option: ?[]const u8 = null,
    missing_option_value: ?[]const u8 = null,
    unexpected_positional: ?[]const u8 = null,
    repeated_option: ?[]const u8 = null,
    backend_conflict: ?[]const u8 = null,
};

fn takeOptionValue(args: []const []const u8, index: *usize, option: []const u8, slot: *?[]const u8, arg_error: *OapArgError) !void {
    if (slot.* != null) {
        arg_error.repeated_option = option;
        return error.InvalidArgument;
    }
    if (index.* + 1 >= args.len or std.mem.startsWith(u8, args[index.* + 1], "--")) {
        arg_error.missing_option_value = option;
        return error.InvalidArgument;
    }
    index.* += 1;
    slot.* = args[index.*];
}

fn parseOapModeArgs(args: []const []const u8, arg_error: *OapArgError) !OapModeArgs {
    var parsed = OapModeArgs{};
    var index: usize = 0;
    while (index < args.len) : (index += 1) {
        const arg = args[index];
        if (std.mem.eql(u8, arg, "--model")) {
            if (index + 1 >= args.len or std.mem.startsWith(u8, args[index + 1], "--")) {
                arg_error.missing_option_value = "--model";
                return error.InvalidArgument;
            }
            index += 1;
            parsed.default_model_id = args[index];
            continue;
        }
        if (std.mem.eql(u8, arg, "--backend")) {
            try takeOptionValue(args, &index, "--backend", &parsed.backend, arg_error);
            continue;
        }
        if (std.mem.eql(u8, arg, "--config")) {
            try takeOptionValue(args, &index, "--config", &parsed.config_path, arg_error);
            continue;
        }
        if (std.mem.eql(u8, arg, "--stdio")) continue;
        if (std.mem.eql(u8, arg, "--specimens")) {
            parsed.answers_specimens = true;
            continue;
        }
        if (std.mem.startsWith(u8, arg, "--")) {
            arg_error.unknown_option = arg;
            return error.InvalidArgument;
        }
        arg_error.unexpected_positional = arg;
        return error.InvalidArgument;
    }
    if (parsed.backend == null) {
        if (parsed.config_path != null) {
            arg_error.backend_conflict = "--config";
            return error.InvalidArgument;
        }
        return parsed;
    }
    if (parsed.default_model_id != null) {
        arg_error.backend_conflict = "--model";
        return error.InvalidArgument;
    }
    if (parsed.answers_specimens) {
        arg_error.backend_conflict = "--specimens";
        return error.InvalidArgument;
    }
    return parsed;
}

const OAP_PROVIDER_PROFILE_REVISION = "ea5e5b9b29dc27a3e84eb6fe6a0f5055fb437988";

const OAP_PROVIDER_EXHAUSTED_MESSAGE = "oxap --oap-provider: out of memory decoding a line on stdin; the endpoint is stopping rather than continuing in an unknown state\n";

test "the only failure that escapes handleLine is the one the stderr message names" {
    const E = @typeInfo(@typeInfo(@TypeOf(oap_provider_server.Server.handleLine)).@"fn".return_type.?).error_union.error_set;
    const escaping = @typeInfo(E).error_set.error_names.?;
    try std.testing.expectEqual(@as(usize, 1), escaping.len);
    try std.testing.expectEqualStrings("OutOfMemory", escaping[0]);
}

fn oapProviderCompatibility(
    provider_id: []const u8,
    flags: provider_base_url.ProxyCompatFlags,
) oap_provider_types.CompatibilityFacts {
    return oap_provider_runtime.mapCompatibility(
        provider_base_url.transparentProxyCompatForFlags(provider_id, flags),
    ).facts;
}

fn oapFallbackCatalogState() ?oap_provider_types.ModelCatalogState {
    return .{ .observed_at_ms = null, .complete = false };
}

const oap_served_output_modalities = [_]oap_provider_types.Modality{.text};

const oap_test_mixed_models = [_]ai_types.Model{
    .{ .id = "a1", .name = "A1", .api = "anthropic-messages", .provider = "anthropic", .base_url = "https://a.test", .reasoning = true, .input = &oap_test_text_input, .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 }, .context_window = 100_000, .max_tokens = 4_096 },
    .{ .id = "k1", .name = "K1", .api = "anthropic-messages", .provider = "kimi", .base_url = "https://k.test", .reasoning = true, .input = &oap_test_text_input, .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 }, .context_window = 64_000, .max_tokens = 2_048 },
    .{ .id = "a2", .name = "A2", .api = "anthropic-messages", .provider = "anthropic", .base_url = "https://a.test", .reasoning = false, .input = &oap_test_text_input, .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 }, .context_window = 200_000, .max_tokens = 8_192 },
    .{ .id = "k2", .name = "K2", .api = "openai-completions", .provider = "kimi", .base_url = "https://k.test/v1", .reasoning = false, .input = &oap_test_text_input, .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 }, .context_window = 64_000, .max_tokens = 2_048 },
    .{ .id = "x1", .name = "X1", .api = "no-wire-api", .provider = "acme", .base_url = "https://x.test", .reasoning = false, .input = &oap_test_text_input, .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 }, .context_window = 8_000, .max_tokens = 1_024 },
};

fn oapTestProviderServer(allocator: std.mem.Allocator) oap_provider_server.Server {
    return oap_provider_server.Server.init(allocator, .{
        .capability_revision = VERSION,
        .grant_channel = .unsupported,
        .accepts_inference = true,
        .resolves_own_credentials = true,
    });
}

test "a catalog row awaiting a credential the endpoint does not serve is kept undescribed when it has a fixed endpoint, and a create for it resolves its model, limits and capabilities from the row" {
    const allocator = std.testing.allocator;
    var server = oapTestProviderServer(allocator);
    defer server.deinit();
    try populateOapProviderCatalogFrom(allocator, &server, &oap_test_served_models);
    try populateAwaitingOapProviders(allocator, &server);

    try std.testing.expect(server.findAwaitingProvider("anthropic") == null);
    try std.testing.expect(server.findAwaitingProvider("ollama") == null);
    const kimi = server.findAwaitingProvider("kimi") orelse return error.TestAwaitingRowMissing;
    try std.testing.expect(server.findProvider("kimi") == null);
    try std.testing.expect(!kimi.allows_anonymous);
    for (server.awaiting.items) |awaiting| {
        try std.testing.expect(rowAwaitsCredential(provider_catalog.provider(awaiting.id).?));
        try std.testing.expect(server.findProvider(awaiting.id) == null);
        const probe = if (awaiting.wire_id) |wire_id|
            try std.fmt.allocPrint(allocator, "{s}/other:{s}@probe", .{ awaiting.id, wire_id })
        else
            try std.fmt.allocPrint(allocator, "{s}/{s}@probe", .{ awaiting.id, @tagName(awaiting.wire) });
        defer allocator.free(probe);
        var resolved = (try awaitingOapModel(allocator, &server, awaiting.id, probe)) orelse {
            std.debug.print("awaiting {s} accepts a grant but resolves no model for {s}\n", .{ awaiting.id, probe });
            return error.TestAwaitingRowUnresolvable;
        };
        resolved.deinit(allocator);
    }
    try std.testing.expect(server.findAwaitingProvider("openai-codex") == null);
    const azure = provider_catalog.provider("azure").?;
    try std.testing.expect(rowAwaitsCredential(azure));
    try std.testing.expect(provider_catalog.baseUrl("azure", provider_catalog.firstImplementedWire(azure).?.id, null) == null);
    try std.testing.expect(server.findAwaitingProvider("azure") == null);

    const ref = try std.fmt.allocPrint(allocator, "kimi/{s}@kimi-k2", .{@tagName(kimi.wire)});
    defer allocator.free(ref);
    var model = (try awaitingOapModel(allocator, &server, "kimi", ref)) orelse return error.TestAwaitingModelMissing;
    defer model.deinit(allocator);
    try std.testing.expectEqualStrings("kimi", model.provider);
    try std.testing.expectEqualStrings("kimi-k2", model.id);
    const row_model = provider_catalog.declaredModel("kimi", "kimi-k2");
    const window = ((if (row_model) |declared| declared.context_window else null) orelse provider_catalog.rowContextWindow("kimi")).?;
    const tokens = ((if (row_model) |declared| declared.max_tokens else null) orelse provider_catalog.rowMaxTokens("kimi")).?;
    try std.testing.expectEqual(window, model.context_window);
    try std.testing.expectEqual(tokens, model.max_tokens);
    try std.testing.expect(oapAwaitingDeclares(ref, .tools));
    try std.testing.expect(!oapAwaitingDeclares(ref, .vision));
    try std.testing.expect((try awaitingOapModel(allocator, &server, "anthropic", "anthropic/anthropic-messages@claude-sonnet-4-5")) == null);
}

test "the provider endpoint serves one row per provider and wire it loaded models for, with every loaded model on its own wire and no claimed source" {
    const allocator = std.testing.allocator;
    var server = oapTestProviderServer(allocator);
    defer server.deinit();
    try populateOapProviderCatalogFrom(allocator, &server, &oap_test_mixed_models);

    try std.testing.expectEqual(@as(usize, 3), server.providers.items.len);
    const anthropic = server.providers.items[0];
    try std.testing.expectEqualStrings("anthropic", anthropic.id);
    try std.testing.expectEqualStrings("https://a.test", anthropic.endpoint);
    try std.testing.expectEqual(@as(?u32, 200_000), anthropic.context_window);
    try std.testing.expectEqual(@as(?u32, 8_192), anthropic.max_output_tokens);
    try std.testing.expect(anthropic.round_trips_carry);
    const kimi_messages = server.providers.items[1];
    try std.testing.expectEqualStrings("kimi", kimi_messages.id);
    try std.testing.expectEqual(oap_provider_types.Wire.@"anthropic-messages", kimi_messages.wire);
    try std.testing.expectEqualStrings("https://k.test", kimi_messages.endpoint);
    try std.testing.expect(!kimi_messages.round_trips_carry);
    const kimi_completions = server.providers.items[2];
    try std.testing.expectEqualStrings("kimi", kimi_completions.id);
    try std.testing.expectEqual(oap_provider_types.Wire.@"openai-chat-completions", kimi_completions.wire);
    try std.testing.expectEqualStrings("https://k.test/v1", kimi_completions.endpoint);

    const refs = [_][]const u8{ "anthropic/anthropic-messages@a1", "anthropic/anthropic-messages@a2", "kimi/anthropic-messages@k1", "kimi/openai-chat-completions@k2" };
    try std.testing.expectEqual(refs.len, server.models.items.len);
    for (refs, server.models.items) |ref, entry| {
        try std.testing.expectEqualStrings(ref, entry.model_ref);
        try std.testing.expectEqual(@as(?oap_provider_types.ModelSource, null), entry.source);
        try std.testing.expectEqual(oap_provider_types.AuthStatus.unknown, entry.auth_status);
        for (oap_served_base_capabilities) |capability| {
            try std.testing.expect(std.mem.indexOfScalar(oap_provider_types.ModelCapability, entry.capabilities, capability) != null);
        }
    }
    try std.testing.expect(std.mem.indexOfScalar(oap_provider_types.ModelCapability, server.models.items[0].capabilities, .reasoning) != null);
    try std.testing.expect(std.mem.indexOfScalar(oap_provider_types.ModelCapability, server.models.items[1].capabilities, .reasoning) == null);
}

test "two unnamed wires under one provider are two rows, each listing only its own models" {
    const allocator = std.testing.allocator;
    const google = [_]ai_types.Model{
        .{ .id = "g1", .name = "G1", .api = "google-generative-ai", .provider = "google", .base_url = "https://g.test", .reasoning = false, .input = &oap_test_text_input, .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 }, .context_window = 8_000, .max_tokens = 1_024 },
        .{ .id = "g2", .name = "G2", .api = "google-gemini-cli", .provider = "google", .base_url = "https://cli.g.test", .reasoning = false, .input = &oap_test_text_input, .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 }, .context_window = 16_000, .max_tokens = 1_024 },
    };
    var server = oapTestProviderServer(allocator);
    defer server.deinit();
    try populateOapProviderCatalogFrom(allocator, &server, &google);

    try std.testing.expectEqual(@as(usize, 2), server.providers.items.len);
    try std.testing.expectEqualStrings("google-generative-ai", server.providers.items[0].wire_id.?);
    try std.testing.expectEqualStrings("https://g.test", server.providers.items[0].endpoint);
    try std.testing.expectEqualStrings("google-gemini-cli", server.providers.items[1].wire_id.?);
    try std.testing.expectEqualStrings("https://cli.g.test", server.providers.items[1].endpoint);
    try std.testing.expectEqual(@as(?u32, 8_000), server.providers.items[0].context_window);
    try std.testing.expectEqual(@as(?u32, 16_000), server.providers.items[1].context_window);
    try std.testing.expectEqual(@as(usize, 2), server.models.items.len);
    try std.testing.expectEqualStrings("google/other:google-generative-ai@g1", server.models.items[0].model_ref);
    try std.testing.expectEqualStrings("google/other:google-gemini-cli@g2", server.models.items[1].model_ref);
}

test "a served model reads as signed in only when its endpoint takes no credential" {
    const allocator = std.testing.allocator;
    var server = oapTestProviderServer(allocator);
    defer server.deinit();
    try populateOapProviderCatalogFrom(allocator, &server, &oap_test_served_models);
    var checked: usize = 0;
    for (server.models.items) |entry| {
        const anonymous = std.mem.eql(u8, entry.provider_id, "ollama");
        const expected: oap_provider_types.AuthStatus = if (anonymous) .authenticated else .unknown;
        try std.testing.expectEqual(expected, entry.auth_status);
        checked += 1;
    }
    try std.testing.expectEqual(oap_test_served_models.len, checked);
}

test "a served model accepts an inference that carries tools" {
    const allocator = std.testing.allocator;
    var server = oapTestProviderServer(allocator);
    defer server.deinit();
    try populateOapProviderCatalog(allocator, &server);
    const line =
        "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"" ++ oap_provider_types.PROFILE ++
        "\",\"type\":\"inference.create.request\",\"id\":\"q1\",\"payload\":{\"model_ref\":\"anthropic/anthropic-messages@claude-sonnet-4-5\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}],\"tools\":[{\"name\":\"lookup\",\"input_schema\":{\"type\":\"object\"}}]}}";
    try server.handleLine(line);
    var refused = false;
    while (server.popOutbound()) |out| {
        defer allocator.free(out);
        if (std.mem.indexOf(u8, out, "\"accepted\":false") != null) refused = true;
    }
    try std.testing.expect(!refused);
    try std.testing.expectEqual(@as(usize, 1), server.active.items.len);
}

test "a served lookup on an unnamed wire matches its discriminator and nothing else" {
    const allocator = std.testing.allocator;
    const google = [_]ai_types.Model{
        .{ .id = "g1", .name = "G1", .api = "google-generative-ai", .provider = "google", .base_url = "https://g.test", .reasoning = false, .input = &oap_test_text_input, .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 }, .context_window = 8_000, .max_tokens = 1_024 },
    };
    oap_served_models_for_test = &google;
    defer oap_served_models_for_test = null;

    var found = (try servedOapModel(allocator, "google", .other, "google-generative-ai", "g1")) orelse return error.ServedModelMissing;
    found.deinit(allocator);
    try std.testing.expect((try servedOapModel(allocator, "google", .other, "google-gemini-cli", "g1")) == null);
    try std.testing.expect((try servedOapModel(allocator, "google", .other, null, "g1")) == null);
}

var served_snapshot_loads: usize = 0;

fn countingServedLoad(allocator: std.mem.Allocator, refusals: *model_catalog.KeyRefusals) anyerror![]ai_types.Model {
    _ = refusals;
    served_snapshot_loads += 1;
    return cloneOapModels(allocator, &oap_test_served_models);
}

fn oapUnservedCode(provider_id: []const u8) ?oap_provider_types.ErrorCode {
    const refusal = oapUnservedRefusal(provider_id) orelse return null;
    return refusal.code;
}

var served_token_hold_ms: u64 = 0;
var served_token_answered = std.atomic.Value(bool).init(false);

fn servedCopilotTokenEndpoint(allocator: std.mem.Allocator, url: []const u8, options: compat.http.FetchOptions) compat.http.FetchError!compat.http.Fetched {
    if (!std.mem.endsWith(u8, url, "/copilot_internal/v2/token")) return .{ .status = 404, .body = try allocator.dupe(u8, "") };
    if (served_token_hold_ms > 0) compat.time.sleepMs(served_token_hold_ms);
    defer served_token_answered.store(true, .seq_cst);
    for (options.extra_headers) |header| {
        if (!std.ascii.eqlIgnoreCase(header.name, "authorization") or !std.mem.eql(u8, header.value, "Bearer gho-stored")) continue;
        const expires_at = @divTrunc(compat.time.nowMillis(), std.time.ms_per_s) + 1800;
        const body = std.fmt.allocPrint(allocator, "{{\"token\":\"tid=served-fresh\",\"expires_at\":{d},\"refresh_in\":1500}}", .{expires_at}) catch return error.OutOfMemory;
        return .{ .status = 200, .body = body };
    }
    return .{ .status = 401, .body = try allocator.dupe(u8, "{}") };
}

fn unusedTestStream(model: ai_types.Model, context: ai_types.Context, options: ?ai_types.StreamOptions, allocator: std.mem.Allocator) anyerror!*event_stream.AssistantMessageEventStream {
    _ = .{ model, context, options, allocator };
    return error.TestUnexpectedStream;
}

fn unusedTestStreamSimple(model: ai_types.Model, context: ai_types.Context, options: ?ai_types.SimpleStreamOptions, allocator: std.mem.Allocator) anyerror!*event_stream.AssistantMessageEventStream {
    _ = .{ model, context, options, allocator };
    return error.TestUnexpectedStream;
}

var vendor_refreshes: usize = 0;

fn renewVendorCredentials(credentials: oauth_storage.Credentials, allocator: std.mem.Allocator) anyerror!oauth_storage.Credentials {
    vendor_refreshes += 1;
    if (!std.mem.eql(u8, credentials.refresh, "vendor-refresh")) return error.TestUnexpectedRefresh;
    const refresh = try allocator.dupe(u8, credentials.refresh);
    errdefer allocator.free(refresh);
    const access = try allocator.dupe(u8, "sk-ant-oat-renewed");
    return .{ .refresh = refresh, .access = access, .expires = compat.time.nowMillis() + std.time.ms_per_hour };
}

fn vendorApiKey(credentials: oauth_storage.Credentials, allocator: std.mem.Allocator) anyerror![]const u8 {
    return allocator.dupe(u8, credentials.access);
}

const ResolvedOnThread = struct {
    provider: api_registry.ApiProvider,
    key: [32]u8 = undefined,
    len: usize = 0,
    found: bool = false,

    fn run(self: *ResolvedOnThread) void {
        var resolved = resolveOapCredential(std.testing.allocator, self.provider, "anthropic", provider_catalog.baseUrl("anthropic", "anthropic-messages", null).?, .none) orelse return;
        defer resolved.deinit(std.testing.allocator);
        self.len = @min(resolved.api_key.len, self.key.len);
        @memcpy(self.key[0..self.len], resolved.api_key[0..self.len]);
        self.found = true;
    }
};

test "serve provider waits for a renewal another request holds the lock for, and takes its token instead of renewing again" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();
    compat.time.test_clock_ms = 1_800_000_000_000;
    defer compat.time.test_clock_ms = null;

    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    try tmp.dir.createDirPath(std.testing.io, ".oxap");
    const stale = try std.fmt.allocPrint(allocator, "{{\"anthropic\":{{\"refresh\":\"vendor-refresh\",\"access\":\"sk-ant-oat-stale\",\"expires\":{d}}}}}", .{compat.time.nowMillis() - std.time.ms_per_hour});
    defer allocator.free(stale);
    try tmp.dir.writeFile(std.testing.io, .{ .sub_path = ".oxap/auth.json", .data = stale });
    const home = try tmp.dir.realPathFileAlloc(std.testing.io, ".", allocator);
    defer allocator.free(home);
    try compat.setTestEnv(allocator, "HOME", home);

    const held = switch (try protocol_server.process_refresh_lock.acquire("anthropic", null)) {
        .acquired => |generation| generation,
        else => return error.TestExpectedLock,
    };
    vendor_refreshes = 0;
    var waiter = ResolvedOnThread{ .provider = .{
        .api = "anthropic-messages",
        .stream = unusedTestStream,
        .stream_simple = unusedTestStreamSimple,
        .auth_provider_id = "anthropic",
        .auth_refresh_fn = renewVendorCredentials,
        .auth_get_api_key_fn = vendorApiKey,
    } };
    const thread = try std.Thread.spawn(.{}, ResolvedOnThread.run, .{&waiter});
    var polls: usize = 0;
    while (protocol_server.process_refresh_lock.refCountForTesting("anthropic", null) < 2) : (polls += 1) {
        if (polls >= 10_000) return error.TestWaiterNeverQueued;
        compat.time.sleepMs(1);
    }
    const renewed = try std.fmt.allocPrint(allocator, "{{\"anthropic\":{{\"refresh\":\"vendor-refresh\",\"access\":\"sk-ant-oat-elsewhere\",\"expires\":{d}}}}}", .{compat.time.nowMillis() + std.time.ms_per_hour});
    defer allocator.free(renewed);
    try tmp.dir.writeFile(std.testing.io, .{ .sub_path = ".oxap/auth.json", .data = renewed });
    protocol_server.process_refresh_lock.complete("anthropic", null, held, null);
    thread.join();

    try std.testing.expect(waiter.found);
    try std.testing.expectEqualStrings("sk-ant-oat-elsewhere", waiter.key[0..waiter.len]);
    try std.testing.expectEqual(@as(usize, 0), vendor_refreshes);
}

var served_sent_key: [32]u8 = undefined;
var served_sent_len: usize = 0;

fn keyRecordingStream(model: ai_types.Model, context: ai_types.Context, options: ?ai_types.StreamOptions, allocator: std.mem.Allocator) anyerror!*event_stream.AssistantMessageEventStream {
    _ = .{ model, context };
    const key = options.?.getApiKey() orelse return error.MissingApiKey;
    served_sent_len = @min(key.len, served_sent_key.len);
    @memcpy(served_sent_key[0..served_sent_len], key[0..served_sent_len]);
    const s = try allocator.create(event_stream.AssistantMessageEventStream);
    s.* = event_stream.AssistantMessageEventStream.init(allocator);
    s.ownership = .{ .owned = ai_types.cloneAssistantMessageEvent };
    s.complete(.{ .content = &.{}, .api = "openai-completions", .provider = "github-copilot", .model = "gpt-test", .usage = .{}, .stop_reason = .stop, .timestamp = compat.time.nowMillis() });
    s.markThreadDone();
    return s;
}

fn writeExpiredCopilotStore(allocator: std.mem.Allocator, tmp: *std.testing.TmpDir) ![:0]u8 {
    try tmp.dir.createDirPath(std.testing.io, ".oxap");
    const stored = try std.fmt.allocPrint(allocator, "{{\"github-copilot\":{{\"refresh\":\"gho-stored\",\"access\":\"tid=stale\",\"expires\":{d}}}}}", .{compat.time.nowMillis() - 25 * std.time.ms_per_hour});
    defer allocator.free(stored);
    try tmp.dir.writeFile(std.testing.io, .{ .sub_path = ".oxap/auth.json", .data = stored });
    return tmp.dir.realPathFileAlloc(std.testing.io, ".", allocator);
}

test "serve provider hands back an inference's stream while its token is still being renewed, then sends the renewed token" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();
    compat.time.test_clock_ms = 1_800_000_000_000;
    defer compat.time.test_clock_ms = null;
    protocol_server.test_copilot_fetch = servedCopilotTokenEndpoint;
    defer protocol_server.test_copilot_fetch = null;
    served_token_hold_ms = 500;
    defer served_token_hold_ms = 0;
    served_token_answered.store(false, .seq_cst);
    served_sent_len = 0;

    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const home = try writeExpiredCopilotStore(allocator, &tmp);
    defer allocator.free(home);
    try compat.setTestEnv(allocator, "HOME", home);

    const completions = api_registry.ApiProvider{ .api = "openai-completions", .stream = keyRecordingStream, .stream_simple = unusedTestStreamSimple };
    const model = ai_types.Model{
        .id = "gpt-test",
        .name = "gpt-test",
        .api = "openai-completions",
        .provider = "github-copilot",
        .base_url = "https://api.individual.githubcopilot.com",
        .reasoning = false,
        .input = &.{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 1024,
        .max_tokens = 16,
    };
    try std.testing.expect(oapRenewalDue(allocator, completions, "github-copilot", model.base_url, .none));
    const messages = [_]ai_types.Message{.{ .user = .{ .content = .{ .text = "hi" }, .timestamp = 0 } }};

    const stream = try startDeferredOapStream(allocator, completions, "github-copilot", model, .{ .messages = &messages }, .{});
    defer _ = stream.deinitAndDestroy();
    try std.testing.expect(!served_token_answered.load(.seq_cst));
    while (stream.wait()) |event| stream.releaseEvent(event);
    try std.testing.expect(stream.getError() == null);
    try std.testing.expectEqualStrings("tid=served-fresh", served_sent_key[0..served_sent_len]);
    try std.testing.expect(!oapRenewalDue(allocator, completions, "github-copilot", model.base_url, .none));
}

const flood_events: usize = 3000;

fn floodEvents(stream: *event_stream.AssistantMessageEventStream) void {
    for (0..flood_events) |_| {
        if (!stream.pushBlocking(.keepalive)) break;
    }
    stream.complete(.{ .content = &.{}, .api = "openai-completions", .provider = "github-copilot", .model = "gpt-test", .usage = .{}, .stop_reason = .stop, .timestamp = compat.time.nowMillis() });
    stream.markThreadDone();
}

fn floodStream(model: ai_types.Model, context: ai_types.Context, options: ?ai_types.StreamOptions, allocator: std.mem.Allocator) anyerror!*event_stream.AssistantMessageEventStream {
    _ = .{ model, context, options };
    const s = try allocator.create(event_stream.AssistantMessageEventStream);
    errdefer allocator.destroy(s);
    s.* = event_stream.AssistantMessageEventStream.init(allocator);
    s.ownership = .{ .owned = ai_types.cloneAssistantMessageEvent };
    const thread = try std.Thread.spawn(.{}, floodEvents, .{s});
    s.wait_for_thread_on_deinit = true;
    thread.detach();
    return s;
}

test "serve provider forwards every event of a renewed inference while nothing reads its stream" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();
    compat.time.test_clock_ms = 1_800_000_000_000;
    defer compat.time.test_clock_ms = null;
    protocol_server.test_copilot_fetch = servedCopilotTokenEndpoint;
    defer protocol_server.test_copilot_fetch = null;

    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const home = try writeExpiredCopilotStore(allocator, &tmp);
    defer allocator.free(home);
    try compat.setTestEnv(allocator, "HOME", home);

    const flood = api_registry.ApiProvider{ .api = "openai-completions", .stream = floodStream, .stream_simple = unusedTestStreamSimple };
    const model = ai_types.Model{
        .id = "gpt-test",
        .name = "gpt-test",
        .api = "openai-completions",
        .provider = "github-copilot",
        .base_url = "https://api.individual.githubcopilot.com",
        .reasoning = false,
        .input = &.{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 1024,
        .max_tokens = 16,
    };
    const messages = [_]ai_types.Message{.{ .user = .{ .content = .{ .text = "hi" }, .timestamp = 0 } }};
    const stream = try startDeferredOapStream(allocator, flood, "github-copilot", model, .{ .messages = &messages }, .{});
    defer _ = stream.deinitAndDestroy();
    compat.time.sleepMs(300);

    var forwarded: usize = 0;
    while (stream.wait()) |event| {
        if (event == .keepalive) forwarded += 1;
        stream.releaseEvent(event);
    }
    try std.testing.expect(stream.getError() == null);
    try std.testing.expectEqual(flood_events, forwarded);
}

test "serve provider renews a Copilot token a day past its expiry from the stored GitHub token" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();
    compat.time.test_clock_ms = 1_800_000_000_000;
    defer compat.time.test_clock_ms = null;
    protocol_server.test_copilot_fetch = servedCopilotTokenEndpoint;
    defer protocol_server.test_copilot_fetch = null;

    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    try tmp.dir.createDirPath(std.testing.io, ".oxap");
    const stored = try std.fmt.allocPrint(allocator, "{{\"github-copilot\":{{\"refresh\":\"gho-stored\",\"access\":\"tid=stale\",\"expires\":{d}}}}}", .{compat.time.nowMillis() - 25 * std.time.ms_per_hour});
    defer allocator.free(stored);
    try tmp.dir.writeFile(std.testing.io, .{ .sub_path = ".oxap/auth.json", .data = stored });
    const home = try tmp.dir.realPathFileAlloc(std.testing.io, ".", allocator);
    defer allocator.free(home);
    try compat.setTestEnv(allocator, "HOME", home);

    const completions = api_registry.ApiProvider{ .api = "openai-completions", .stream = unusedTestStream, .stream_simple = unusedTestStreamSimple };
    var resolved = resolveOapCredential(allocator, completions, "github-copilot", "https://api.individual.githubcopilot.com", .none) orelse return error.TestExpectedCredential;
    defer resolved.deinit(allocator);
    try std.testing.expectEqualStrings("tid=served-fresh", resolved.api_key);
}

test "serve provider renews an expired OAuth token once through the refresh its wire registers, keeps the renewed token, leaves an environment key in charge, and never sends another provider's token to that refresh" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();
    compat.time.test_clock_ms = 1_800_000_000_000;
    defer compat.time.test_clock_ms = null;

    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    try tmp.dir.createDirPath(std.testing.io, ".oxap");
    const stored = try std.fmt.allocPrint(allocator, "{{\"anthropic\":{{\"refresh\":\"vendor-refresh\",\"access\":\"sk-ant-oat-stale\",\"expires\":{d}}},\"kimi\":{{\"refresh\":\"kimi-refresh\",\"access\":\"sk-kimi\",\"expires\":{d}}}}}", .{ compat.time.nowMillis() - std.time.ms_per_hour, compat.time.nowMillis() - std.time.ms_per_hour });
    defer allocator.free(stored);
    try tmp.dir.writeFile(std.testing.io, .{ .sub_path = ".oxap/auth.json", .data = stored });
    const home = try tmp.dir.realPathFileAlloc(std.testing.io, ".", allocator);
    defer allocator.free(home);
    try compat.setTestEnv(allocator, "HOME", home);

    const messages = api_registry.ApiProvider{
        .api = "anthropic-messages",
        .stream = unusedTestStream,
        .stream_simple = unusedTestStreamSimple,
        .auth_provider_id = "anthropic",
        .auth_refresh_fn = renewVendorCredentials,
        .auth_get_api_key_fn = vendorApiKey,
    };
    vendor_refreshes = 0;
    if (resolveOapCredential(allocator, messages, "kimi", "https://api.kimi.example", .none)) |held| {
        var kimi = held;
        kimi.deinit(allocator);
    }
    try std.testing.expectEqual(@as(usize, 0), vendor_refreshes);
    try compat.setTestEnv(allocator, provider_catalog.credentialEnv("anthropic")[1], "sk-ant-env");
    {
        var from_env = resolveOapCredential(allocator, messages, "anthropic", provider_catalog.baseUrl("anthropic", "anthropic-messages", null).?, .none) orelse return error.TestExpectedCredential;
        defer from_env.deinit(allocator);
        try std.testing.expectEqualStrings("sk-ant-env", from_env.api_key);
    }
    try std.testing.expectEqual(@as(usize, 0), vendor_refreshes);
    try compat.setTestEnv(allocator, provider_catalog.credentialEnv("anthropic")[1], "");
    for (0..2) |_| {
        var resolved = resolveOapCredential(allocator, messages, "anthropic", provider_catalog.baseUrl("anthropic", "anthropic-messages", null).?, .none) orelse return error.TestExpectedCredential;
        defer resolved.deinit(allocator);
        try std.testing.expectEqualStrings("sk-ant-oat-renewed", resolved.api_key);
    }
    try std.testing.expectEqual(@as(usize, 1), vendor_refreshes);
}

test "an unserved catalog provider that needs a credential is refused as credential_missing until one resolves, then as provider_unavailable after asking for a reload" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();
    try compat.setTestEnv(allocator, "HOME", "/nonexistent/oapx-awaits-credential-test-home");
    served_oap_models.last_stale_reload_ms.store(std.math.minInt(i64), .seq_cst);
    defer served_oap_models.last_stale_reload_ms.store(std.math.minInt(i64), .seq_cst);

    try std.testing.expectEqual(@as(?oap_provider_types.ErrorCode, .credential_missing), oapUnservedCode("anthropic"));
    try std.testing.expectEqual(@as(?oap_provider_types.ErrorCode, .credential_missing), oapUnservedCode("deepseek"));
    try std.testing.expectEqual(@as(?oap_provider_types.ErrorCode, null), oapUnservedCode("ollama"));
    try std.testing.expectEqual(@as(?oap_provider_types.ErrorCode, null), oapUnservedCode("no-such-provider"));
    try std.testing.expect(served_oap_models.claimStaleReload(0, served_oap_stale_reload_interval_ms));
    served_oap_models.last_stale_reload_ms.store(std.math.minInt(i64), .seq_cst);

    try std.testing.expect(rowAwaitsCredential(.{ .id = "keyed", .auth = &.{.api_key}, .wires = &.{"openai-completions"} }));
    try std.testing.expect(!rowAwaitsCredential(.{ .id = "keyless", .auth = &.{ .none, .api_key }, .wires = &.{"openai-completions"} }));
    try std.testing.expect(!rowAwaitsCredential(.{ .id = "unwired", .auth = &.{.api_key}, .wires = &.{"no-such-wire"} }));

    try compat.setTestEnv(allocator, provider_catalog.credentialEnv("anthropic")[1], "sk-ant-present");
    try std.testing.expectEqual(@as(?oap_provider_types.ErrorCode, .provider_unavailable), oapUnservedCode("anthropic"));
    try std.testing.expect(!served_oap_models.claimStaleReload(compat.time.nowMillis(), served_oap_stale_reload_interval_ms));
    try std.testing.expectEqual(@as(?oap_provider_types.ErrorCode, .credential_missing), oapUnservedCode("deepseek"));

    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    try tmp.dir.createDirPath(std.testing.io, ".oxap");
    try tmp.dir.writeFile(std.testing.io, .{ .sub_path = ".oxap/auth.json", .data = "{\"deepseek\":{\"api_key\":\"sk-stored\"}}" });
    const home = try tmp.dir.realPathFileAlloc(std.testing.io, ".", allocator);
    defer allocator.free(home);
    try compat.setTestEnv(allocator, "HOME", home);
    try std.testing.expectEqual(@as(?oap_provider_types.ErrorCode, .provider_unavailable), oapUnservedCode("deepseek"));
    try std.testing.expectEqual(@as(?oap_provider_types.ErrorCode, .credential_missing), oapUnservedCode("openai"));

    defer {
        served_oap_models.deinit();
        served_oap_models = .{};
    }
    try served_oap_models.reload(allocator, refusingServedLoad);
    served_oap_models.last_stale_reload_ms.store(std.math.minInt(i64), .seq_cst);
    try std.testing.expectEqual(@as(?oap_provider_types.ErrorCode, .credential_rejected), oapUnservedCode("deepseek"));
    try std.testing.expect(served_oap_models.claimStaleReload(compat.time.nowMillis(), served_oap_stale_reload_interval_ms));
    try std.testing.expectEqual(@as(?oap_provider_types.ErrorCode, .provider_unavailable), oapUnservedCode("anthropic"));
}

fn refusingServedLoad(allocator: std.mem.Allocator, refusals: *model_catalog.KeyRefusals) anyerror![]ai_types.Model {
    try refusals.add("deepseek");
    return cloneOapModels(allocator, &.{});
}

test "a stale reload is claimed at most once per interval" {
    var cache: ServedOapModels = .{};
    defer cache.deinit();
    try std.testing.expect(cache.claimStaleReload(1_000, 30_000));
    try std.testing.expect(!cache.claimStaleReload(1_000, 30_000));
    try std.testing.expect(!cache.claimStaleReload(30_999, 30_000));
    try std.testing.expect(cache.claimStaleReload(31_000, 30_000));
}

fn failingServedLoad(allocator: std.mem.Allocator, refusals: *model_catalog.KeyRefusals) anyerror![]ai_types.Model {
    _ = allocator;
    try refusals.add("deepseek");
    served_snapshot_loads += 1;
    return error.NetworkUnreachable;
}

test "a reload that loads replaces the snapshot and advances its generation, and one that fails keeps both" {
    const allocator = std.testing.allocator;
    served_snapshot_loads = 0;
    var cache: ServedOapModels = .{};
    defer cache.deinit();

    const empty = try cache.snapshot(allocator);
    defer model_catalog.deinitModels(allocator, empty);
    try std.testing.expectEqual(@as(usize, 0), empty.len);
    try std.testing.expectEqual(@as(usize, 0), served_snapshot_loads);

    try cache.reload(allocator, countingServedLoad);
    try std.testing.expectEqual(@as(u64, 1), cache.generation.load(.seq_cst));
    try std.testing.expectError(error.NetworkUnreachable, cache.reload(allocator, failingServedLoad));
    try std.testing.expectEqual(@as(u64, 1), cache.generation.load(.seq_cst));
    try std.testing.expect(!cache.refusedKey("deepseek"));
    const kept = try cache.snapshot(allocator);
    defer model_catalog.deinitModels(allocator, kept);
    try std.testing.expectEqual(oap_test_served_models.len, kept.len);
    try std.testing.expectEqual(@as(usize, 2), served_snapshot_loads);
}

var mid_load_cache: ?*ServedOapModels = null;
var mid_load_requests: usize = 0;

fn loadThatAsksForAnotherReload(allocator: std.mem.Allocator, refusals: *model_catalog.KeyRefusals) anyerror![]ai_types.Model {
    _ = refusals;
    served_snapshot_loads += 1;
    if (mid_load_requests > 0) {
        mid_load_requests -= 1;
        if (mid_load_cache.?.requestReload()) return error.SecondWorkerStarted;
    }
    return cloneOapModels(allocator, &oap_test_served_models);
}

test "a reload asked for while one is loading runs after it, on the same worker" {
    const allocator = std.testing.allocator;
    var cache: ServedOapModels = .{};
    defer cache.deinit();
    served_snapshot_loads = 0;
    mid_load_cache = &cache;
    defer mid_load_cache = null;
    mid_load_requests = 1;

    try std.testing.expect(cache.requestReload());
    cache.runReloads(allocator, loadThatAsksForAnotherReload);
    try std.testing.expectEqual(@as(usize, 2), served_snapshot_loads);
    try std.testing.expectEqual(@as(u64, 2), cache.generation.load(.seq_cst));
    try std.testing.expect(!cache.reloading.load(.seq_cst));
    try std.testing.expect(cache.requestReload());
}

var window_requests: usize = 0;

fn requestInTheReleaseWindow(cache: *ServedOapModels) void {
    if (window_requests == 0) return;
    window_requests -= 1;
    std.debug.assert(!cache.requestReload());
}

test "a reload asked for just before the worker releases is not lost" {
    const allocator = std.testing.allocator;
    var cache: ServedOapModels = .{ .before_release = requestInTheReleaseWindow };
    defer cache.deinit();
    served_snapshot_loads = 0;
    window_requests = 1;

    try std.testing.expect(cache.requestReload());
    cache.runReloads(allocator, countingServedLoad);
    try std.testing.expectEqual(@as(usize, 2), served_snapshot_loads);
    try std.testing.expect(!cache.reloading.load(.seq_cst));
}

test "a reload advertises the grant channel the endpoint was started with, and none when it takes no grants" {
    const allocator = std.testing.allocator;
    var cache: ServedOapModels = .{};
    defer cache.deinit();
    try cache.reload(allocator, countingServedLoad);

    var closed = oapTestProviderServer(allocator);
    defer closed.deinit();
    var closed_applied: u64 = 0;
    try std.testing.expect(try applyServedOapReload(allocator, &closed, &cache, &closed_applied));
    for (closed.providers.items) |descriptor| {
        try std.testing.expectEqual(oap_provider_types.CredentialGrantChannel.none, descriptor.credential_grant);
        try std.testing.expectEqual(@as(usize, 0), descriptor.grant_kinds.len);
    }

    var open = oap_provider_server.Server.init(allocator, .{ .accepts_inference = true, .grant_channel = .out_of_band });
    defer open.deinit();
    var open_applied: u64 = 0;
    try std.testing.expect(try applyServedOapReload(allocator, &open, &cache, &open_applied));
    const expected: oap_provider_types.CredentialGrantChannel = if (oap_provider_grant_channel.GrantChannel.supported) .out_of_band else .none;
    for (open.providers.items) |descriptor| try std.testing.expectEqual(expected, descriptor.credential_grant);
}

test "a finished reload replaces the providers the endpoint serves, once per generation" {
    const allocator = std.testing.allocator;
    var server = oapTestProviderServer(allocator);
    defer server.deinit();
    oap_served_models_for_test = oap_test_served_models[1..2];
    defer oap_served_models_for_test = null;
    try populateOapProviderCatalog(allocator, &server);
    try std.testing.expectEqual(@as(usize, 1), server.providers.items.len);

    var cache: ServedOapModels = .{};
    defer cache.deinit();
    var applied: u64 = 0;
    try std.testing.expect(!try applyServedOapReload(allocator, &server, &cache, &applied));
    try std.testing.expectEqual(@as(usize, 1), server.providers.items.len);

    try cache.reload(allocator, countingServedLoad);
    try std.testing.expect(try applyServedOapReload(allocator, &server, &cache, &applied));
    try std.testing.expectEqual(@as(usize, 3), server.providers.items.len);
    try std.testing.expectEqualStrings("anthropic", server.providers.items[0].id);
    try std.testing.expect(!try applyServedOapReload(allocator, &server, &cache, &applied));
}

fn servedOapDescribeRevision(allocator: std.mem.Allocator, server: *oap_provider_server.Server) ![]u8 {
    const line =
        "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"" ++ oap_provider_types.PROFILE ++
        "\",\"type\":\"provider.describe.request\",\"id\":\"q\",\"payload\":{}}";
    try server.handleLine(line);
    const out = server.popOutbound() orelse return error.MissingDescribeResponse;
    defer allocator.free(out);
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, out, .{});
    defer parsed.deinit();
    return allocator.dupe(u8, parsed.value.object.get("capability_revision").?.string);
}

test "a reload that changes what the provider endpoint serves changes its capability revision, and one serving the same catalog keeps it" {
    const allocator = std.testing.allocator;
    var server = oap_provider_server.Server.init(allocator, servedOapProviderOptions(.unsupported));
    defer server.deinit();
    oap_served_models_for_test = oap_test_served_models[1..2];
    defer oap_served_models_for_test = null;
    try populateOapProviderCatalog(allocator, &server);
    const before = try servedOapDescribeRevision(allocator, &server);
    defer allocator.free(before);
    try std.testing.expect(std.mem.startsWith(u8, before, VERSION ++ "+"));

    var cache: ServedOapModels = .{};
    defer cache.deinit();
    var applied: u64 = 0;
    try cache.reload(allocator, countingServedLoad);
    try std.testing.expect(try applyServedOapReload(allocator, &server, &cache, &applied));
    const reloaded = try servedOapDescribeRevision(allocator, &server);
    defer allocator.free(reloaded);
    try std.testing.expect(!std.mem.eql(u8, before, reloaded));

    try cache.reload(allocator, countingServedLoad);
    try std.testing.expect(try applyServedOapReload(allocator, &server, &cache, &applied));
    const same = try servedOapDescribeRevision(allocator, &server);
    defer allocator.free(same);
    try std.testing.expectEqualStrings(reloaded, same);
}

test "the provider endpoint serves no provider when it discovered no model, as with no key present" {
    const allocator = std.testing.allocator;
    var server = oapTestProviderServer(allocator);
    defer server.deinit();
    try populateOapProviderCatalogFrom(allocator, &server, &.{});
    try std.testing.expectEqual(@as(usize, 0), server.providers.items.len);
    try std.testing.expectEqual(@as(usize, 0), server.models.items.len);
}

test "an inference for a model the endpoint does not serve fails as model_not_found, even on a served provider" {
    const allocator = std.testing.allocator;
    const refs = [_][]const u8{"anthropic/anthropic-messages@claude-unserved"};
    for (refs) |ref| {
        var registry = api_registry.ApiRegistry.init(allocator);
        defer registry.deinit();
        var server = oapTestProviderServer(allocator);
        defer server.deinit();
        try populateOapProviderCatalog(allocator, &server);
        var running = std.ArrayList(RunningOapInference).empty;
        defer running.deinit(allocator);

        const line = try std.fmt.allocPrint(
            allocator,
            "{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"{s}\",\"type\":\"inference.create.request\",\"id\":\"q1\",\"payload\":{{\"model_ref\":\"{s}\",\"messages\":[{{\"role\":\"user\",\"content\":\"hi\"}}]}}}}",
            .{ oap_provider_types.PROFILE, ref },
        );
        defer allocator.free(line);
        try server.handleLine(line);
        while (server.popOutbound()) |out| allocator.free(out);
        try std.testing.expectEqual(@as(usize, 1), server.active.items.len);
        const inference_id = try allocator.dupe(u8, server.active.items[0].id);
        defer allocator.free(inference_id);

        try startOapInference(allocator, &registry, &server, &running, inference_id, &.{});
        try std.testing.expectEqual(@as(usize, 0), running.items.len);
        var refused = false;
        while (server.popOutbound()) |out| {
            defer allocator.free(out);
            if (std.mem.indexOf(u8, out, "\"model_not_found\"") != null) refused = true;
        }
        try std.testing.expect(refused);
    }
}

test "the served rows publish no lifecycle, because none states one" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();

    var server = oap_provider_server.Server.init(allocator, .{
        .capability_revision = VERSION,
        .grant_channel = if (oap_provider_grant_channel.GrantChannel.supported) .out_of_band else .unsupported,
        .accepts_inference = true,
        .resolves_own_credentials = true,
        .profile_revision = OAP_PROVIDER_PROFILE_REVISION,
        .catalog = oapFallbackCatalogState(),
    });
    defer server.deinit();
    try populateOapProviderCatalog(allocator, &server);

    if (server.models.items.len == 0) return error.NoBuiltInRowsPopulated;
    for (server.models.items) |row| {
        if (row.lifecycle != null) {
            std.debug.print("built-in row {s} published lifecycle {s} without stating one\n", .{ row.model_id, @tagName(row.lifecycle.?) });
            return error.BuiltInRowPublishedAnUnstatedLifecycle;
        }
    }

    const request = try std.fmt.allocPrint(allocator, "{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"{s}\",\"type\":\"provider.models.list.request\",\"id\":\"q1\",\"payload\":{{}}}}", .{oap_provider_types.PROFILE});
    defer allocator.free(request);
    try server.handleLine(request);

    if (server.outbound.items.len == 0) return error.NoResponseEmitted;
    const line = server.outbound.items[server.outbound.items.len - 1];
    if (std.mem.indexOf(u8, line, "provider.models.list.response") == null) return error.NotAModelsListResponse;
    if (std.mem.indexOf(u8, line, "model_ref") == null) return error.NoModelsPublished;
    if (std.mem.indexOf(u8, line, "lifecycle") != null) {
        std.debug.print("the built-in models.list.response published lifecycle: {s}\n", .{line});
        return error.ResponsePublishedAnUnstatedLifecycle;
    }
}

fn populateOapProviderCatalog(allocator: std.mem.Allocator, server: *oap_provider_server.Server) !void {
    const models = try loadServedOapModels(allocator);
    defer model_catalog.deinitModels(allocator, models);
    try populateOapProviderCatalogFrom(allocator, server, models);
    try populateAwaitingOapProviders(allocator, server);
}

fn populateOapProviderCatalogFrom(allocator: std.mem.Allocator, server: *oap_provider_server.Server, models: []const ai_types.Model) !void {
    const proxy_flags = try provider_base_url.proxyCompatFlagsFromEnv(allocator);
    for (models, 0..) |model, index| {
        const mapping = oap_provider_catalog.mapApiToWire(model.api) orelse continue;
        if (servedBefore(models[0..index], model.provider, mapping)) continue;

        var context_window: u32 = 0;
        var max_output_tokens: u32 = 0;
        var reasons = false;
        for (models[index..]) |sibling| {
            if (!std.mem.eql(u8, sibling.provider, model.provider)) continue;
            const sibling_mapping = oap_provider_catalog.mapApiToWire(sibling.api) orelse continue;
            if (!oap_provider_catalog.sameWire(sibling_mapping, mapping)) continue;
            context_window = @max(context_window, sibling.context_window);
            max_output_tokens = @max(max_output_tokens, sibling.max_tokens);
            reasons = reasons or sibling.reasoning;
        }

        var provider_transferred = false;
        const id = try allocator.dupe(u8, model.provider);
        errdefer if (!provider_transferred) allocator.free(id);
        const endpoint = try allocator.dupe(u8, model.base_url);
        errdefer if (!provider_transferred) allocator.free(endpoint);
        const policies = try allocator.dupe(
            oap_provider_types.SnapshotPolicy,
            oap_provider_server.IMPLEMENTED_SNAPSHOT_POLICIES,
        );
        errdefer if (!provider_transferred) allocator.free(policies);
        const wire_id = if (mapping.wire_id) |value| try allocator.dupe(u8, value) else null;
        errdefer if (!provider_transferred) {
            if (wire_id) |value| allocator.free(value);
        };
        const grant = servedOapGrant(server.options.grant_channel);
        const grant_kinds = if (grant == .none)
            try allocator.dupe(oap_provider_types.GrantKind, &.{})
        else
            try allocator.dupe(oap_provider_types.GrantKind, &.{.static});
        errdefer if (!provider_transferred) allocator.free(grant_kinds);

        try server.addProvider(.{
            .id = id,
            .wire = mapping.wire,
            .wire_id = wire_id,
            .framing = mapping.framing,
            .endpoint = endpoint,
            .allows_anonymous = model.allows_anonymous,
            .snapshot_policies = policies,
            .answers_sync = oap_provider_server.IMPLEMENTS_SYNC,
            .compatibility = oapProviderCompatibility(model.provider, proxy_flags),
            .credential_grant = grant,
            .grant_kinds = grant_kinds,
            .context_window = if (context_window > 0) context_window else null,
            .max_output_tokens = if (max_output_tokens > 0) max_output_tokens else null,
            .round_trips_carry = reasons and mapping.wire == .@"anthropic-messages" and std.mem.eql(u8, model.provider, "anthropic"),
        });
        provider_transferred = true;

        const entries = try oap_provider_catalog.ownedModelEntriesForWire(allocator, models, model.provider, mapping, .discovered);
        var added: usize = 0;
        defer {
            for (entries[added..]) |*entry| entry.deinit(allocator);
            allocator.free(entries);
        }
        for (entries) |*entry| {
            const declared = try servedOapCapabilities(allocator, entry.capabilities);
            allocator.free(entry.capabilities);
            entry.capabilities = declared;
            entry.source = null;
            entry.auth_status = if (model.allows_anonymous) .authenticated else .unknown;
            entry.output_modalities = try allocator.dupe(oap_provider_types.Modality, &oap_served_output_modalities);
            try server.addModel(entry.*);
            added += 1;
        }
    }
}

fn populateAwaitingOapProviders(allocator: std.mem.Allocator, server: *oap_provider_server.Server) !void {
    for (provider_catalog.all) |row| {
        if (!rowAwaitsCredential(row)) continue;
        if (server.findProvider(row.id) != null) continue;
        const wire = provider_catalog.firstImplementedWire(row) orelse continue;
        const mapping = oap_provider_catalog.mapApiToWire(wire.id) orelse continue;
        const resolved_api = oap_provider_catalog.apiForWire(mapping.wire, mapping.wire_id) orelse continue;
        if (!provider_catalog.declaresWire(row.id, resolved_api)) continue;
        const base = provider_catalog.baseUrl(row.id, wire.id, provider_catalog.defaultRegion(row.id)) orelse continue;

        var transferred = false;
        const id = try allocator.dupe(u8, row.id);
        errdefer if (!transferred) allocator.free(id);
        const endpoint = try allocator.dupe(u8, base);
        errdefer if (!transferred) allocator.free(endpoint);
        const policies = try allocator.dupe(oap_provider_types.SnapshotPolicy, oap_provider_server.IMPLEMENTED_SNAPSHOT_POLICIES);
        errdefer if (!transferred) allocator.free(policies);
        const wire_id = if (mapping.wire_id) |value| try allocator.dupe(u8, value) else null;
        errdefer if (!transferred) {
            if (wire_id) |value| allocator.free(value);
        };
        try server.addAwaitingProvider(.{
            .id = id,
            .wire = mapping.wire,
            .wire_id = wire_id,
            .framing = mapping.framing,
            .endpoint = endpoint,
            .allows_anonymous = false,
            .snapshot_policies = policies,
            .answers_sync = oap_provider_server.IMPLEMENTS_SYNC,
            .credential_grant = servedOapGrant(server.options.grant_channel),
        });
        transferred = true;
    }
}

const oap_served_base_capabilities = [_]oap_provider_types.ModelCapability{ .chat, .streaming, .tools };

fn servedOapCapabilities(allocator: std.mem.Allocator, found: []const oap_provider_types.ModelCapability) ![]const oap_provider_types.ModelCapability {
    var list = std.ArrayList(oap_provider_types.ModelCapability).empty;
    errdefer list.deinit(allocator);
    try list.appendSlice(allocator, &oap_served_base_capabilities);
    for (found) |capability| {
        if (std.mem.indexOfScalar(oap_provider_types.ModelCapability, list.items, capability) == null) try list.append(allocator, capability);
    }
    return list.toOwnedSlice(allocator);
}

fn servedOapGrant(channel: oap_provider_server.GrantChannel) oap_provider_types.CredentialGrantChannel {
    return switch (channel) {
        .out_of_band => if (oap_provider_grant_channel.GrantChannel.supported) .out_of_band else .none,
        .on_envelope => .on_envelope,
        .unsupported => .none,
    };
}

fn servedBefore(earlier: []const ai_types.Model, provider_id: []const u8, mapping: oap_provider_catalog.WireMapping) bool {
    for (earlier) |model| {
        if (!std.mem.eql(u8, model.provider, provider_id)) continue;
        const earlier_mapping = oap_provider_catalog.mapApiToWire(model.api) orelse continue;
        if (oap_provider_catalog.sameWire(earlier_mapping, mapping)) return true;
    }
    return false;
}

var oap_served_models_for_test: ?[]const ai_types.Model = null;

fn loadServedOapModels(allocator: std.mem.Allocator) ![]ai_types.Model {
    if (@import("builtin").is_test) return cloneOapModels(allocator, oap_served_models_for_test orelse &oap_test_served_models);
    return served_oap_models.snapshot(allocator);
}

fn loadProductionServedModels(allocator: std.mem.Allocator, refusals: *model_catalog.KeyRefusals) anyerror![]ai_types.Model {
    return model_catalog.loadProductionModelsNotingRefusals(allocator, refusals);
}

const ServedOapModels = struct {
    mutex: std.Io.Mutex = .init,
    models: ?[]ai_types.Model = null,
    refusals: ?model_catalog.KeyRefusals = null,
    cache_allocator: ?std.mem.Allocator = null,
    generation: std.atomic.Value(u64) = .init(0),
    reloading: std.atomic.Value(bool) = .init(false),
    reload_again: std.atomic.Value(bool) = .init(false),
    last_stale_reload_ms: std.atomic.Value(i64) = .init(std.math.minInt(i64)),
    before_release: ?*const fn (*ServedOapModels) void = null,

    fn snapshot(self: *ServedOapModels, allocator: std.mem.Allocator) ![]ai_types.Model {
        self.mutex.lockUncancelable(hubIo());
        defer self.mutex.unlock(hubIo());
        return cloneOapModels(allocator, self.models orelse &.{});
    }

    fn reload(
        self: *ServedOapModels,
        cache_allocator: std.mem.Allocator,
        load: *const fn (std.mem.Allocator, *model_catalog.KeyRefusals) anyerror![]ai_types.Model,
    ) !void {
        var refusals = model_catalog.KeyRefusals.init(cache_allocator);
        errdefer refusals.deinit();
        const fresh = try load(cache_allocator, &refusals);
        self.mutex.lockUncancelable(hubIo());
        defer self.mutex.unlock(hubIo());
        if (self.models) |previous| model_catalog.deinitModels(self.cache_allocator.?, previous);
        if (self.refusals) |*previous| previous.deinit();
        self.models = fresh;
        self.refusals = refusals;
        self.cache_allocator = cache_allocator;
        _ = self.generation.fetchAdd(1, .seq_cst);
    }

    fn refusedKey(self: *ServedOapModels, provider_id: []const u8) bool {
        self.mutex.lockUncancelable(hubIo());
        defer self.mutex.unlock(hubIo());
        const refusals = self.refusals orelse return false;
        return refusals.contains(provider_id);
    }

    fn claimStaleReload(self: *ServedOapModels, now_ms: i64, interval_ms: i64) bool {
        const last = self.last_stale_reload_ms.load(.seq_cst);
        if (now_ms -| last < interval_ms) return false;
        return self.last_stale_reload_ms.cmpxchgStrong(last, now_ms, .seq_cst, .seq_cst) == null;
    }

    fn requestReload(self: *ServedOapModels) bool {
        self.reload_again.store(true, .seq_cst);
        return !self.reloading.swap(true, .seq_cst);
    }

    fn runReloads(
        self: *ServedOapModels,
        cache_allocator: std.mem.Allocator,
        load: *const fn (std.mem.Allocator, *model_catalog.KeyRefusals) anyerror![]ai_types.Model,
    ) void {
        while (true) {
            self.reload_again.store(false, .seq_cst);
            self.reload(cache_allocator, load) catch {};
            if (self.reload_again.load(.seq_cst)) continue;
            if (self.before_release) |hook| hook(self);
            self.reloading.store(false, .seq_cst);
            if (!self.reload_again.load(.seq_cst)) return;
            if (self.reloading.swap(true, .seq_cst)) return;
        }
    }

    fn deinit(self: *ServedOapModels) void {
        if (self.models) |models| model_catalog.deinitModels(self.cache_allocator.?, models);
        if (self.refusals) |*refusals| refusals.deinit();
        self.* = undefined;
    }
};

var served_oap_models: ServedOapModels = .{};

const served_oap_startup_wait_ms: i64 = 2_000;
const served_oap_stale_reload_interval_ms: i64 = 30_000;

fn startServedOapReload() void {
    if (@import("builtin").is_test) return;
    if (!served_oap_models.requestReload()) return;
    const thread = std.Thread.spawn(.{}, servedOapReloadThread, .{}) catch {
        served_oap_models.reloading.store(false, .seq_cst);
        return;
    };
    thread.detach();
}

fn servedOapReloadThread() void {
    served_oap_models.runReloads(std.heap.page_allocator, loadProductionServedModels);
}

fn startServingOapCatalog(allocator: std.mem.Allocator, server: *oap_provider_server.Server) !u64 {
    const before = served_oap_models.generation.load(.seq_cst);
    startServedOapReload();
    if (!@import("builtin").is_test) {
        const deadline = compat.time.nowMillis() + served_oap_startup_wait_ms;
        while (served_oap_models.generation.load(.seq_cst) == before and compat.time.nowMillis() < deadline) compat.time.sleepMs(10);
    }
    try populateOapProviderCatalog(allocator, server);
    return served_oap_models.generation.load(.seq_cst);
}

fn servedOapProviderOptions(grant_channel: oap_provider_server.GrantChannel) oap_provider_server.Options {
    return .{
        .unserved_refusal = oapUnservedRefusal,
        .awaiting_declares = oapAwaitingDeclares,
        .session_header = oapSessionHeader,
        .capability_revision = VERSION,
        .revision_follows_catalog = true,
        .grant_channel = grant_channel,
        .accepts_inference = true,
        .resolves_own_credentials = true,
        .profile_revision = OAP_PROVIDER_PROFILE_REVISION,
        .catalog = oapFallbackCatalogState(),
    };
}

fn applyServedOapReload(allocator: std.mem.Allocator, server: *oap_provider_server.Server, cache: *ServedOapModels, applied: *u64) !bool {
    const current = cache.generation.load(.seq_cst);
    if (current == applied.*) return false;
    const models = try cache.snapshot(allocator);
    defer model_catalog.deinitModels(allocator, models);
    server.clearCatalog();
    try populateOapProviderCatalogFrom(allocator, server, models);
    try populateAwaitingOapProviders(allocator, server);
    applied.* = current;
    return true;
}

fn oapSessionHeader(model_ref_value: []const u8) ?[]const u8 {
    const parsed = oap_provider_types.parseModelRef(model_ref_value) orelse return null;
    const api = oap_provider_catalog.apiForWire(parsed.wire, parsed.wire_id) orelse return null;
    return provider_catalog.sessionHeader(parsed.provider_id, api);
}

test "the served session header is the one the catalog names for that provider and wire, and none elsewhere" {
    try std.testing.expectEqualStrings("x-opencode-session", oapSessionHeader("opencode-go/openai-chat-completions@deepseek-v4.1-flash").?);
    try std.testing.expectEqualStrings("x-opencode-session", oapSessionHeader("opencode-go/anthropic-messages@minimax-m3").?);
    try std.testing.expect(oapSessionHeader("opencode-zen/openai-chat-completions@gpt-6-luna") == null);
    try std.testing.expect(oapSessionHeader("not-a-ref") == null);
}

fn oapUnservedRefusal(provider_id: []const u8) ?oap_provider_server.UnservedRefusal {
    const row = provider_catalog.provider(provider_id) orelse return null;
    if (!rowAwaitsCredential(row)) return null;
    if (!oapCredentialResolves(std.heap.page_allocator, provider_id)) {
        return .{ .code = .credential_missing, .message = "this provider is served once it has a credential: sign in or set its key" };
    }
    if (served_oap_models.refusedKey(provider_id)) {
        return .{ .code = .credential_rejected, .message = "the provider refused this key: sign in again or set a new key" };
    }
    if (served_oap_models.claimStaleReload(compat.time.nowMillis(), served_oap_stale_reload_interval_ms)) startServedOapReload();
    return .{ .code = .provider_unavailable, .message = "this provider has a credential but its models are not loaded: retry after they reload" };
}

fn oapStorageFor(allocator: std.mem.Allocator, provider_id: []const u8) !oauth_storage.AuthStorage {
    if (std.mem.eql(u8, provider_id, "openai-codex")) return oauth_storage.AuthStorage.loadDefault(allocator);
    return oauth_storage.AuthStorage.loadDefaultStoredOnly(allocator);
}

fn oapCredentialResolves(allocator: std.mem.Allocator, provider_id: []const u8) bool {
    if (provider_catalog.credentialEnvIsSet(allocator, provider_id) catch false) return true;
    var storage = oapStorageFor(allocator, provider_id) catch return false;
    defer storage.deinit();
    return storage.providers.contains(provider_catalog.credentialKey(provider_id)) or storage.providers.contains(provider_id);
}

fn rowAwaitsCredential(row: provider_catalog.Provider) bool {
    for (row.auth) |kind| {
        if (kind == .none) return false;
    }
    return provider_catalog.firstImplementedWire(row) != null;
}

fn cloneOapModels(allocator: std.mem.Allocator, models: []const ai_types.Model) ![]ai_types.Model {
    const cloned = try allocator.alloc(ai_types.Model, models.len);
    var filled: usize = 0;
    errdefer {
        for (cloned[0..filled]) |*model| model.deinit(allocator);
        allocator.free(cloned);
    }
    for (models, cloned) |model, *slot| {
        slot.* = try ai_types.cloneModel(allocator, model);
        filled += 1;
    }
    return cloned;
}

fn servedOapModel(allocator: std.mem.Allocator, provider_id: []const u8, wire: oap_provider_types.Wire, wire_id: ?[]const u8, model_id: []const u8) !?ai_types.Model {
    const models = try loadServedOapModels(allocator);
    defer model_catalog.deinitModels(allocator, models);
    for (models) |model| {
        if (!std.mem.eql(u8, model.provider, provider_id)) continue;
        if (!std.mem.eql(u8, model.id, model_id)) continue;
        const mapping = oap_provider_catalog.mapApiToWire(model.api) orelse continue;
        if (mapping.wire != wire) continue;
        if (wire == .other and !sameWireId(mapping.wire_id, wire_id)) continue;
        return try ai_types.cloneModel(allocator, model);
    }
    return null;
}

fn awaitingOapModel(allocator: std.mem.Allocator, server: *oap_provider_server.Server, provider_id: []const u8, model_ref_text: []const u8) !?ai_types.Model {
    if (server.findAwaitingProvider(provider_id) == null) return null;
    var model = modelFromCanonicalRef(allocator, model_ref_text) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => return null,
    };
    const declared = provider_catalog.declaredModel(provider_id, model.id);
    if ((if (declared) |row_model| row_model.context_window else null) orelse provider_catalog.rowContextWindow(provider_id)) |window| model.context_window = window;
    if ((if (declared) |row_model| row_model.max_tokens else null) orelse provider_catalog.rowMaxTokens(provider_id)) |tokens| model.max_tokens = tokens;
    return model;
}

fn oapAwaitingDeclares(model_ref_text: []const u8, capability: oap_provider_types.ModelCapability) bool {
    const parsed = oap_provider_types.parseModelRef(model_ref_text) orelse return false;
    if (capability == .reasoning) return isReasoningModelRef(parsed.provider_id, parsed.model_id);
    return std.mem.indexOfScalar(oap_provider_types.ModelCapability, &oap_served_base_capabilities, capability) != null;
}

fn sameWireId(served: ?[]const u8, named: ?[]const u8) bool {
    const left = served orelse return false;
    const right = named orelse return false;
    return std.mem.eql(u8, left, right);
}

const oap_test_text_input = [_][]const u8{"text"};

const oap_test_served_models = [_]ai_types.Model{
    .{
        .id = "claude-sonnet-4-5",
        .name = "Claude Sonnet 4.5",
        .api = "anthropic-messages",
        .provider = "anthropic",
        .base_url = provider_catalog.baseUrlOrCompileError("anthropic", "anthropic-messages", null),
        .reasoning = true,
        .input = &oap_test_text_input,
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 200_000,
        .max_tokens = 8_192,
    },
    .{
        .id = "gpt-4o",
        .name = "GPT-4o",
        .api = "openai-responses",
        .provider = "openai",
        .base_url = provider_catalog.baseUrlOrCompileError("openai", "openai-responses", null),
        .reasoning = false,
        .input = &oap_test_text_input,
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 128_000,
        .max_tokens = 16_384,
    },
    .{
        .id = "llama3",
        .name = "Llama 3",
        .api = "ollama",
        .provider = "ollama",
        .base_url = "http://127.0.0.1:11434",
        .reasoning = false,
        .input = &oap_test_text_input,
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 128_000,
        .max_tokens = 8_192,
        .allows_anonymous = true,
    },
};

const OAP_PROVIDER_STREAM_IDLE_TTL_DEFAULT_MS: i64 = 600_000;

fn oapProviderStreamIdleTtlMs(allocator: std.mem.Allocator) i64 {
    const raw = provider_base_url.envOwnedOrNull(allocator, "OXAP_OAP_PROVIDER_STREAM_IDLE_TTL_MS") catch
        return OAP_PROVIDER_STREAM_IDLE_TTL_DEFAULT_MS;
    const value = raw orelse return OAP_PROVIDER_STREAM_IDLE_TTL_DEFAULT_MS;
    defer allocator.free(value);
    const parsed = std.fmt.parseInt(i64, std.mem.trim(u8, value, " \t\r\n"), 10) catch
        return OAP_PROVIDER_STREAM_IDLE_TTL_DEFAULT_MS;
    if (parsed < 0) return OAP_PROVIDER_STREAM_IDLE_TTL_DEFAULT_MS;
    return parsed;
}

const OapGrantChannel = struct {
    nonce: []const u8,
    channel: oap_provider_grant_channel.GrantChannel,

    fn deinit(self: *OapGrantChannel, allocator: std.mem.Allocator) void {
        self.channel.deinit();
        allocator.free(self.nonce);
        self.* = undefined;
    }
};

const OapGrantedValue = struct {
    reference: []const u8,
    value: []const u8,

    fn deinit(self: *OapGrantedValue, allocator: std.mem.Allocator) void {
        allocator.free(self.reference);
        allocator.free(self.value);
        self.* = undefined;
    }
};

fn announceOapGrants(
    allocator: std.mem.Allocator,
    server: *oap_provider_server.Server,
    channels: *std.ArrayList(OapGrantChannel),
    ordinal: *u64,
) !bool {
    var did_work = false;
    while (server.nextUnannouncedGrant()) |grant| {
        const nonce = try allocator.dupe(u8, grant.nonce);
        errdefer allocator.free(nonce);

        var channel = oap_provider_grant_channel.GrantChannel.open(allocator, ordinal.*) catch {
            try server.refuseGrant(nonce, "the endpoint could not open a credential channel");
            allocator.free(nonce);
            did_work = true;
            continue;
        };
        ordinal.* += 1;
        errdefer channel.deinit();

        try channels.ensureUnusedCapacity(allocator, 1);
        try server.announceChannel(nonce, channel.path());
        channels.appendAssumeCapacity(.{ .nonce = nonce, .channel = channel });
        did_work = true;
    }
    return did_work;
}

fn pumpOapGrants(
    allocator: std.mem.Allocator,
    server: *oap_provider_server.Server,
    channels: *std.ArrayList(OapGrantChannel),
    granted: *std.ArrayList(OapGrantedValue),
    now_ms: i64,
) !bool {
    var did_work = false;
    var index: usize = 0;
    while (index < channels.items.len) {
        var entry = &channels.items[index];
        var settled = false;

        switch (try entry.channel.poll(entry.nonce)) {
            .pending => {},
            .rejected => {
                try server.refuseGrant(entry.nonce, "the credential channel closed without a value");
                settled = true;
            },
            .value => |value| {
                var owned_value = value;
                errdefer allocator.free(owned_value);
                const reference = try server.completeGrant(entry.nonce);
                try granted.ensureUnusedCapacity(allocator, 1);
                granted.appendAssumeCapacity(.{ .reference = reference, .value = owned_value });
                owned_value = &.{};
                settled = true;
            },
        }

        if (!settled and server.expiredGrantNonce(now_ms) != null) {
            try server.refuseGrant(entry.nonce, "no credential arrived before the deadline");
            settled = true;
        }

        if (!settled) {
            index += 1;
            continue;
        }

        var removed = channels.orderedRemove(index);
        removed.deinit(allocator);
        did_work = true;
    }

    server.burnExpiredGrants(now_ms);
    index = 0;
    while (index < granted.items.len) {
        if (server.holdsGrant(granted.items[index].reference)) {
            index += 1;
            continue;
        }
        var dropped = granted.orderedRemove(index);
        dropped.deinit(allocator);
        did_work = true;
    }
    return did_work;
}

fn grantedValueFor(granted: []const OapGrantedValue, reference: []const u8) ?[]const u8 {
    for (granted) |entry| {
        if (std.mem.eql(u8, entry.reference, reference)) return entry.value;
    }
    return null;
}

const RunningOapInference = struct {
    inference_id: []const u8,
    stream: *event_stream.AssistantMessageStream,
    context: ai_types.Context,
    model: ai_types.Model,
    cancelled: *std.atomic.Value(bool),
    last_progress_ms: i64,

    fn deinit(self: *RunningOapInference, allocator: std.mem.Allocator) void {
        self.cancelled.store(true, .release);
        const joined = self.stream.deinitAndDestroy();
        if (self.inference_id.len > 0) allocator.free(self.inference_id);
        self.context.deinit(allocator);
        self.model.deinit(allocator);
        if (joined) allocator.destroy(self.cancelled);
    }
};

fn failOapInference(
    server: *oap_provider_server.Server,
    inference_id: []const u8,
    code: oap_provider_types.ErrorCode,
    message: []const u8,
) !void {
    try server.settleFailed(inference_id, code, message, null);
    server.releaseInference(inference_id);
}

fn resolveOapCredential(
    allocator: std.mem.Allocator,
    provider: api_registry.ApiProvider,
    provider_id: []const u8,
    base_url: []const u8,
    lookup: auth_resolver.OverrideLookup,
) ?auth_resolver.ResolvedKey {
    if (auth_resolver.storedCredentialWithheld(allocator, lookup, provider_id, base_url)) {
        return auth_resolver.resolveApiKeyOfKind(allocator, null, provider_id, null, .api_key_only) catch null;
    }
    var storage = oapStorageFor(allocator, provider_id) catch return null;
    defer storage.deinit();
    const env_credential = provider_catalog.credentialEnvIsSet(allocator, provider_id) catch false;
    if (protocol_server.authProvider(provider, provider_id)) |oauth| {
        if (!env_credential and std.mem.eql(u8, oauth.id, provider_id) and storage.credentialsExpired(provider_id)) {
            const outcome = protocol_server.refreshUnderLock(&protocol_server.process_refresh_lock, &storage, provider_id, oauth) catch return null;
            if (outcome == .renewed_elsewhere) {
                const reloaded = oapStorageFor(allocator, provider_id) catch return null;
                storage.deinit();
                storage = reloaded;
            }
        }
    }
    const resolved = auth_resolver.resolveApiKey(allocator, &storage, provider_id, null) catch return null;
    if (resolved.api_key.len == 0) {
        var owned = resolved;
        owned.deinit(allocator);
        return null;
    }
    return resolved;
}

const missing_credential_message = "this provider needs a credential and none resolved";
const unrefreshed_credential_message = "the stored credential could not be refreshed";

const OapStartFailure = struct { code: oap_provider_types.ErrorCode, message: []const u8 };

fn oapStartFailure(err: anyerror) OapStartFailure {
    return switch (err) {
        error.MissingApiKey, error.AuthRequired => .{ .code = .credential_missing, .message = missing_credential_message },
        error.AuthRefreshFailed => .{ .code = .credential_expired, .message = unrefreshed_credential_message },
        else => .{ .code = .provider_unavailable, .message = "the provider refused the request" },
    };
}

fn oapRenewalDue(allocator: std.mem.Allocator, provider: api_registry.ApiProvider, provider_id: []const u8, base_url: []const u8, lookup: auth_resolver.OverrideLookup) bool {
    if (auth_resolver.storedCredentialWithheld(allocator, lookup, provider_id, base_url)) return false;
    if (provider_catalog.credentialEnvIsSet(allocator, provider_id) catch false) return false;
    const oauth = protocol_server.authProvider(provider, provider_id) orelse return false;
    if (!std.mem.eql(u8, oauth.id, provider_id)) return false;
    var storage = oapStorageFor(allocator, provider_id) catch return false;
    defer storage.deinit();
    return storage.credentialsExpired(provider_id);
}

const DeferredOapStream = struct {
    allocator: std.mem.Allocator,
    provider: api_registry.ApiProvider,
    provider_id: []u8,
    model: ai_types.Model,
    context: ai_types.Context,
    options: ai_types.StreamOptions,
    outer: *event_stream.AssistantMessageStream,

    fn run(self: *DeferredOapStream) void {
        const allocator = self.allocator;
        const outer = self.outer;
        defer {
            allocator.free(self.provider_id);
            self.model.deinit(allocator);
            self.context.deinit(allocator);
            allocator.destroy(self);
            outer.markThreadDone();
        }
        var resolved = resolveOapCredential(allocator, self.provider, self.provider_id, self.model.base_url, .none);
        defer if (resolved) |*key| key.deinit(allocator);
        var options = self.options;
        if (resolved) |key| options.api_key = @TypeOf(options.api_key).initBorrowed(key.api_key);
        const inner = self.provider.stream(self.model, self.context, options, allocator) catch |err| {
            outer.completeWithError(oapStartFailure(err).message);
            return;
        };
        defer _ = inner.deinitAndDestroy();
        while (inner.wait()) |event| {
            const forwarded = outer.pushBlocking(event);
            inner.releaseEvent(event);
            if (!forwarded) return outer.completeWithError("the endpoint could not forward the provider's events");
        }
        if (inner.getError()) |message| return outer.completeWithError(message);
        const result = inner.getResult() orelse return outer.completeWithError("the provider stream ended with no result");
        const cloned = ai_types.cloneAssistantMessage(allocator, result) catch return outer.completeWithError("out of memory");
        outer.complete(cloned);
    }
};

fn startDeferredOapStream(
    allocator: std.mem.Allocator,
    provider: api_registry.ApiProvider,
    provider_id: []const u8,
    model: ai_types.Model,
    context: ai_types.Context,
    options: ai_types.StreamOptions,
) !*event_stream.AssistantMessageStream {
    const outer = try allocator.create(event_stream.AssistantMessageStream);
    errdefer allocator.destroy(outer);
    outer.* = event_stream.AssistantMessageStream.init(allocator);
    errdefer outer.deinit();
    outer.ownership = .{ .owned = ai_types.cloneAssistantMessageEvent };
    const deferred = try allocator.create(DeferredOapStream);
    errdefer allocator.destroy(deferred);
    const provider_id_owned = try allocator.dupe(u8, provider_id);
    errdefer allocator.free(provider_id_owned);
    var model_owned = try ai_types.cloneModel(allocator, model);
    errdefer model_owned.deinit(allocator);
    var context_owned = try ai_types.cloneContext(allocator, context);
    errdefer context_owned.deinit(allocator);
    deferred.* = .{
        .allocator = allocator,
        .provider = provider,
        .provider_id = provider_id_owned,
        .model = model_owned,
        .context = context_owned,
        .options = options,
        .outer = outer,
    };
    const thread = try std.Thread.spawn(.{}, DeferredOapStream.run, .{deferred});
    outer.wait_for_thread_on_deinit = true;
    thread.detach();
    return outer;
}

fn startOapInference(
    allocator: std.mem.Allocator,
    registry: *api_registry.ApiRegistry,
    server: *oap_provider_server.Server,
    running: *std.ArrayList(RunningOapInference),
    inference_id: []const u8,
    granted: []const OapGrantedValue,
) !void {
    const inference = server.findInference(inference_id) orelse return;

    const parsed = oap_provider_server.Server.parseModelRef(inference.model_ref) orelse {
        try failOapInference(server, inference_id, .invalid_request, "model_ref is not parseable");
        return;
    };
    const provider_id = parsed.provider_id;

    var served = (try servedOapModel(allocator, provider_id, parsed.wire, parsed.wire_id, parsed.model_id)) orelse
        (try awaitingOapModel(allocator, server, provider_id, inference.model_ref)) orelse {
        try failOapInference(server, inference_id, .model_not_found, "this endpoint serves no such model");
        return;
    };
    defer served.deinit(allocator);

    const provider = registry.getApiProvider(served.api) orelse {
        try failOapInference(server, inference_id, .provider_unavailable, "the api is not registered");
        return;
    };

    var lookup = try auth_resolver.overrideLookup(allocator, provider_id);
    defer lookup.deinit(allocator);
    var model = buildOapInferenceModel(allocator, served, lookup) catch |err| switch (err) {
        error.MissingHeaderEnvironment => {
            try failOapInference(server, inference_id, .invalid_request, "a required provider header environment variable is missing or empty");
            return;
        },
        else => return err,
    };
    errdefer model.deinit(allocator);
    var context = try buildOapInferenceContext(allocator, inference.messages, .{
        .provider = model.provider,
        .api = model.api,
        .model_id = model.id,
    });
    errdefer context.deinit(allocator);
    context.tools = try buildOapInferenceTools(allocator, inference.tools);

    const cancelled = try allocator.create(std.atomic.Value(bool));
    errdefer allocator.destroy(cancelled);
    cancelled.* = std.atomic.Value(bool).init(false);

    var options: ai_types.StreamOptions = .{};
    var resolved_credential: ?auth_resolver.ResolvedKey = null;
    defer if (resolved_credential) |*key| key.deinit(allocator);

    if (options.getApiKey() == null) if (inference.credential_ref) |reference| {
        if (grantedValueFor(granted, reference)) |value| options.api_key = @TypeOf(options.api_key).initBorrowed(value);
    };
    const renewal_due = options.getApiKey() == null and oapRenewalDue(allocator, provider, provider_id, model.base_url, lookup);
    if (!renewal_due and (options.getApiKey() == null or options.getApiKey().?.len == 0)) {
        resolved_credential = resolveOapCredential(allocator, provider, provider_id, model.base_url, lookup);
        if (resolved_credential) |key| options.api_key = @TypeOf(options.api_key).initBorrowed(key.api_key);
    }
    options.cancel_token = .{ .cancelled = cancelled };
    if (inference.max_output_tokens) |max| options.max_tokens = max;
    if (inference.temperature) |value| options.temperature = value;
    if (inference.tool_choice) |choice| options.tool_choice = switch (choice) {
        .auto => ai_types.ToolChoice{ .auto = {} },
        .none => ai_types.ToolChoice{ .none = {} },
        .required => ai_types.ToolChoice{ .required = {} },
        .function => |name| ai_types.ToolChoice{ .function = name },
    };
    applyOapReasoning(&options, inference.reasoning);
    if (inference.session) |value| options.session_id = @TypeOf(options.session_id).initBorrowed(value);

    const started = if (renewal_due) startDeferredOapStream(allocator, provider, provider_id, model, context, options) else provider.stream(model, context, options, allocator);
    const stream = started catch |err| {
        const failure = oapStartFailure(err);
        model.deinit(allocator);
        context.deinit(allocator);
        allocator.destroy(cancelled);
        try failOapInference(server, inference_id, failure.code, failure.message);
        return;
    };
    errdefer {
        cancelled.store(true, .release);
        _ = stream.deinitAndDestroy();
    }

    const owned_id = try allocator.dupe(u8, inference_id);
    errdefer allocator.free(owned_id);
    try running.ensureUnusedCapacity(allocator, 1);

    running.appendAssumeCapacity(.{
        .inference_id = owned_id,
        .stream = stream,
        .context = context,
        .model = model,
        .cancelled = cancelled,
        .last_progress_ms = compat.time.nowMillis(),
    });
}

fn pumpOapInferences(
    allocator: std.mem.Allocator,
    server: *oap_provider_server.Server,
    running: *std.ArrayList(RunningOapInference),
    idle_ttl_ms: i64,
) !bool {
    var did_work = false;
    var index: usize = 0;
    while (index < running.items.len) {
        const entry = &running.items[index];
        var settled = false;
        var aborted = false;

        if (server.findInference(entry.inference_id)) |inference| {
            if (inference.cancel_requested) {
                entry.cancelled.store(true, .release);
                if (!inference.terminal_emitted) {
                    server.abandonOpenPart(entry.inference_id);
                    server.settleFailed(entry.inference_id, .aborted, "the caller cancelled this inference", null) catch {};
                    did_work = true;
                }
            }
            aborted = inference.terminal_emitted;
        }

        if (idle_ttl_ms > 0 and compat.time.nowMillis() - entry.last_progress_ms > idle_ttl_ms) {
            entry.cancelled.store(true, .release);
        }

        while (entry.stream.poll()) |event| {
            did_work = true;
            entry.last_progress_ms = compat.time.nowMillis();
            defer entry.stream.releaseEvent(event);
            const terminal = event == .done or event == .@"error";
            if (terminal) settled = true;
            if (aborted) continue;
            oap_provider_runtime.pumpEvent(server, entry.inference_id, event) catch {
                if (terminal) {
                    server.abandonOpenPart(entry.inference_id);
                    server.settleFailed(
                        entry.inference_id,
                        .endpoint_error,
                        "the endpoint could not deliver the terminal for this inference",
                        null,
                    ) catch {};
                }
            };
        }

        if (!settled and entry.stream.isDone()) {
            if (!aborted) settleOapInference(server, entry) catch {
                server.abandonOpenPart(entry.inference_id);
                server.settleFailed(
                    entry.inference_id,
                    .endpoint_error,
                    "the endpoint could not assemble a terminal for this inference",
                    null,
                ) catch {};
            };
            settled = true;
            did_work = true;
        }

        if (!settled) {
            index += 1;
            continue;
        }

        var removed = running.orderedRemove(index);
        server.releaseInference(removed.inference_id);
        removed.deinit(allocator);
    }
    return did_work;
}

fn settleOapInference(
    server: *oap_provider_server.Server,
    entry: *const RunningOapInference,
) !void {
    if (entry.stream.getError()) |message| {
        const code: oap_provider_types.ErrorCode = if (std.mem.eql(u8, message, missing_credential_message))
            .credential_missing
        else if (std.mem.eql(u8, message, unrefreshed_credential_message))
            .credential_expired
        else
            oap_provider_runtime.failureCode(message);
        try server.settleFailed(entry.inference_id, code, message, null);
        return;
    }

    const result = entry.stream.getResult() orelse {
        try server.settleFailed(
            entry.inference_id,
            .provider_unavailable,
            "the provider stream ended with no result",
            null,
        );
        return;
    };

    const usage = oap_types.Usage{
        .input_tokens = result.usage.input,
        .cache_read_input_tokens = if (result.usage.cache_read > 0) result.usage.cache_read else null,
        .cache_write_input_tokens = if (result.usage.cache_write > 0) result.usage.cache_write else null,
        .output_tokens = result.usage.output,
        .total_tokens = if (result.usage.total_tokens > 0)
            result.usage.total_tokens
        else
            result.usage.input +| result.usage.output +| result.usage.cache_read +| result.usage.cache_write,
    };

    if (result.stop_reason == .@"error") {
        try server.settleFailed(
            entry.inference_id,
            .provider_unavailable,
            result.getErrorMessage() orelse "the provider reported a failure",
            usage,
        );
        return;
    }

    try server.settleCompletedFromResult(
        entry.inference_id,
        oap_provider_runtime.mapStopReason(result.stop_reason),
        usage,
        result.content,
    );
}

fn buildOapInferenceModel(
    allocator: std.mem.Allocator,
    served: ai_types.Model,
    lookup: auth_resolver.OverrideLookup,
) !ai_types.Model {
    var model = try ai_types.cloneModel(allocator, served);
    errdefer model.deinit(allocator);
    const file = switch (lookup) {
        .endpoint => |found| found,
        else => null,
    };
    if (file) |found| {
        if (found.base_url.len > 0) {
            const base_url = provider_base_url.defaultBaseUrlForRefWithFile(allocator, served.provider, served.api, null, found.base_url) catch
                try allocator.dupe(u8, found.base_url);
            allocator.free(model.base_url);
            model.base_url = base_url;
        }
    }
    const from_file = if (file) |found| auth_resolver.overrideApplies(allocator, found, served.provider, model.base_url) else false;
    if (from_file and file.?.base_url.len > 0) model.carries_version = file.?.carries_version;
    if (from_file and file.?.headers.len > 0) {
        var combined: std.ArrayList(ai_types.HeaderPair) = .empty;
        defer combined.deinit(allocator);
        try combined.appendSlice(allocator, file.?.headers);
        if (model.headers) |previous| {
            for (previous) |header| {
                var present = false;
                for (combined.items) |current| {
                    if (std.ascii.eqlIgnoreCase(current.name, header.name)) present = true;
                }
                if (!present) try combined.append(allocator, header);
            }
        }
        const headers = try dupeHeaderPairs(allocator, combined.items);
        if (model.headers) |previous| {
            for (previous) |header| {
                allocator.free(header.name);
                allocator.free(header.value);
            }
            allocator.free(previous);
        }
        model.headers = headers;
    }
    const catalog_headers = try provider_catalog.resolveHeaders(allocator, served.provider);
    defer provider_catalog.freeResolvedHeaders(allocator, catalog_headers);
    if (catalog_headers.len > 0) {
        var combined: std.ArrayList(ai_types.HeaderPair) = .empty;
        defer combined.deinit(allocator);
        if (model.headers) |previous| try combined.appendSlice(allocator, previous);
        for (catalog_headers) |header| {
            var present = false;
            for (combined.items) |current| {
                if (std.ascii.eqlIgnoreCase(current.name, header.name)) present = true;
            }
            if (!present) try combined.append(allocator, header);
        }
        const headers = try dupeHeaderPairs(allocator, combined.items);
        if (model.headers) |previous| {
            for (previous) |header| {
                allocator.free(header.name);
                allocator.free(header.value);
            }
            allocator.free(previous);
        }
        model.headers = headers;
    }
    model.credential_withheld = auth_resolver.storedCredentialWithheld(allocator, lookup, served.provider, model.base_url);
    return model;
}

fn dupeHeaderPairs(allocator: std.mem.Allocator, given: []const ai_types.HeaderPair) ![]ai_types.HeaderPair {
    const copied = try allocator.alloc(ai_types.HeaderPair, given.len);
    var filled: usize = 0;
    errdefer {
        for (copied[0..filled]) |header| {
            allocator.free(header.name);
            allocator.free(header.value);
        }
        allocator.free(copied);
    }
    for (given, copied) |header, *slot| {
        const name = try allocator.dupe(u8, header.name);
        errdefer allocator.free(name);
        slot.* = .{ .name = name, .value = try allocator.dupe(u8, header.value) };
        filled += 1;
    }
    return copied;
}

fn oapRoleIsSystem(role: oap_types.Role) bool {
    return role == .system or role == .developer;
}

fn oapMessageText(allocator: std.mem.Allocator, message: oap_types.Message) ![]const u8 {
    return switch (message.content) {
        .text => |value| try allocator.dupe(u8, value),
        .parts => |parts| blk: {
            var buffer = std.ArrayList(u8).empty;
            errdefer buffer.deinit(allocator);
            for (parts) |part| {
                switch (part) {
                    .text => |value| try buffer.appendSlice(allocator, value),
                    else => {},
                }
            }
            break :blk try buffer.toOwnedSlice(allocator);
        },
    };
}

fn buildOapInferenceTools(
    allocator: std.mem.Allocator,
    source: []const oap_provider_types.ToolDefinition,
) !?[]const ai_types.Tool {
    if (source.len == 0) return null;
    const out = try allocator.alloc(ai_types.Tool, source.len);
    var built: usize = 0;
    errdefer {
        for (out[0..built]) |*tool| tool.deinit(allocator);
        allocator.free(out);
    }
    for (source, 0..) |tool, index| {
        const name = try allocator.dupe(u8, tool.name);
        errdefer allocator.free(name);
        const description = try allocator.dupe(u8, tool.description orelse "");
        errdefer allocator.free(description);
        const schema = try allocator.dupe(u8, tool.input_schema_json orelse "{\"type\":\"object\"}");
        out[index] = .{ .name = name, .description = description, .parameters_schema_json = schema };
        built += 1;
    }
    return out;
}

fn applyOapReasoning(options: *ai_types.StreamOptions, reasoning: ?oap_provider_types.ReasoningOptions) void {
    const source = reasoning orelse return;
    if (source.enabled) |enabled| {
        options.thinking_enabled = enabled;
        options.reasoning_enabled = enabled;
    }
    if (source.budget_tokens) |budget| options.thinking_budget_tokens = budget;
    if (source.effort) |effort| {
        options.thinking_effort = @TypeOf(options.thinking_effort).initBorrowed(effort);
        options.reasoning_effort = @TypeOf(options.reasoning_effort).initBorrowed(effort);
    }
}

const OapModelIdentity = struct {
    provider: []const u8,
    api: []const u8,
    model_id: []const u8,
};

fn buildOapInferenceContext(
    allocator: std.mem.Allocator,
    source: []const oap_types.Message,
    identity: OapModelIdentity,
) !ai_types.Context {
    var system = std.ArrayList(u8).empty;
    errdefer system.deinit(allocator);

    var built_messages = std.ArrayList(ai_types.Message).empty;
    errdefer {
        for (built_messages.items) |*message| message.deinit(allocator);
        built_messages.deinit(allocator);
    }

    for (source) |message| {
        if (message.role == .assistant) {
            const content = try oapAssistantContent(allocator, message);
            const assistant = try buildOapAssistantMessage(allocator, content, identity);
            var assistant_transferred = false;
            errdefer if (!assistant_transferred) {
                var owned = assistant;
                owned.deinit(allocator);
            };
            try built_messages.ensureUnusedCapacity(allocator, 1);
            built_messages.appendAssumeCapacity(.{ .assistant = assistant });
            assistant_transferred = true;
            continue;
        }

        if (oapMessageToolResults(message)) |parts| {
            for (parts) |part| {
                if (part != .tool_result) continue;
                const result = try buildOapToolResult(allocator, part.tool_result, source);
                var result_transferred = false;
                errdefer if (!result_transferred) {
                    var owned = result;
                    owned.deinit(allocator);
                };
                try built_messages.ensureUnusedCapacity(allocator, 1);
                built_messages.appendAssumeCapacity(.{ .tool_result = result });
                result_transferred = true;
            }

            const spoken = try oapMessageText(allocator, message);
            errdefer allocator.free(spoken);
            if (spoken.len == 0) {
                allocator.free(spoken);
                continue;
            }
            try built_messages.ensureUnusedCapacity(allocator, 1);
            built_messages.appendAssumeCapacity(.{
                .user = .{ .content = .{ .text = spoken }, .timestamp = compat.time.nowMillis() },
            });
            continue;
        }

        const text = try oapMessageText(allocator, message);
        if (oapRoleIsSystem(message.role)) {
            defer allocator.free(text);
            if (system.items.len > 0) try system.appendSlice(allocator, "\n\n");
            try system.appendSlice(allocator, text);
            continue;
        }
        errdefer allocator.free(text);
        try built_messages.ensureUnusedCapacity(allocator, 1);
        built_messages.appendAssumeCapacity(.{ .user = .{ .content = .{ .text = text }, .timestamp = compat.time.nowMillis() } });
    }

    const messages = try built_messages.toOwnedSlice(allocator);
    errdefer {
        for (messages) |*message| message.deinit(allocator);
        allocator.free(messages);
    }

    const system_prompt = try system.toOwnedSlice(allocator);
    errdefer allocator.free(system_prompt);

    return ai_types.Context{
        .system_prompt = ai_types.OwnedSlice(u8).initOwned(system_prompt),
        .messages = messages,
        .is_owned = true,
    };
}

fn oapMessageToolResults(message: oap_types.Message) ?[]const oap_types.ContentPart {
    const parts = switch (message.content) {
        .parts => |value| value,
        else => return null,
    };
    for (parts) |part| {
        if (part == .tool_result) return parts;
    }
    return null;
}

fn oapToolNameForCall(source: []const oap_types.Message, tool_call_id: []const u8) []const u8 {
    for (source) |message| {
        const parts = switch (message.content) {
            .parts => |value| value,
            else => continue,
        };
        for (parts) |part| {
            if (part != .tool_call) continue;
            if (std.mem.eql(u8, part.tool_call.tool_call_id, tool_call_id)) return part.tool_call.name;
        }
    }
    return "";
}

fn buildOapToolResult(
    allocator: std.mem.Allocator,
    part: oap_types.ToolResultPart,
    source: []const oap_types.Message,
) !ai_types.ToolResultMessage {
    const id = try allocator.dupe(u8, part.tool_call_id);
    errdefer allocator.free(id);
    const name = try allocator.dupe(u8, oapToolNameForCall(source, part.tool_call_id));
    errdefer allocator.free(name);
    const body = try allocator.dupe(u8, part.result_json);
    errdefer allocator.free(body);
    const content = try allocator.alloc(ai_types.UserContentPart, 1);
    content[0] = .{ .text = .{ .text = body } };

    return ai_types.ToolResultMessage{
        .tool_call_id = id,
        .tool_name = name,
        .content = content,
        .is_error = part.is_error orelse false,
        .timestamp = compat.time.nowMillis(),
    };
}

fn oapAssistantContent(
    allocator: std.mem.Allocator,
    message: oap_types.Message,
) ![]ai_types.AssistantContent {
    var blocks = std.ArrayList(ai_types.AssistantContent).empty;
    errdefer {
        ai_types.deinitAssistantContentElements(allocator, blocks.items);
        blocks.deinit(allocator);
    }

    switch (message.content) {
        .text => |value| {
            const owned = try allocator.dupe(u8, value);
            errdefer allocator.free(owned);
            try blocks.append(allocator, .{ .text = .{ .text = owned } });
        },
        .parts => |parts| {
            for (parts) |part| switch (part) {
                .text => |value| {
                    const owned = try allocator.dupe(u8, value);
                    errdefer allocator.free(owned);
                    try blocks.append(allocator, .{ .text = .{ .text = owned } });
                },
                .reasoning => |value| {
                    const owned = try allocator.dupe(u8, value.text);
                    errdefer allocator.free(owned);
                    const signature = if (value.carry) |carry| try allocator.dupe(u8, carry) else null;
                    errdefer if (signature) |owned_carry| allocator.free(owned_carry);
                    try blocks.append(allocator, .{ .thinking = .{
                        .thinking = owned,
                        .thinking_signature = signature,
                    } });
                },
                .tool_call => |value| {
                    const id = try allocator.dupe(u8, value.tool_call_id);
                    errdefer allocator.free(id);
                    const name = try allocator.dupe(u8, value.name);
                    errdefer allocator.free(name);
                    const arguments = try allocator.dupe(u8, value.arguments_json);
                    errdefer allocator.free(arguments);
                    const signature = if (value.carry) |carry| try allocator.dupe(u8, carry) else null;
                    errdefer if (signature) |owned_carry| allocator.free(owned_carry);
                    try blocks.append(allocator, .{ .tool_call = .{
                        .id = id,
                        .name = name,
                        .arguments_json = arguments,
                        .thought_signature = signature,
                    } });
                },
                else => {},
            };
        },
    }

    return blocks.toOwnedSlice(allocator);
}

fn buildOapAssistantMessage(
    allocator: std.mem.Allocator,
    content: []ai_types.AssistantContent,
    identity: OapModelIdentity,
) !ai_types.AssistantMessage {
    errdefer ai_types.deinitAssistantContent(allocator, content);
    const api = try allocator.dupe(u8, identity.api);
    errdefer allocator.free(api);
    const provider = try allocator.dupe(u8, identity.provider);
    errdefer allocator.free(provider);
    const model = try allocator.dupe(u8, identity.model_id);

    return ai_types.AssistantMessage{
        .content = content,
        .api = api,
        .provider = provider,
        .model = model,
        .usage = .{},
        .stop_reason = .stop,
        .timestamp = compat.time.nowMillis(),
        .is_owned = true,
    };
}

fn oapSpecimenRequestId(line: []const u8, allocator: std.mem.Allocator) !?[]const u8 {
    if (std.mem.indexOf(u8, line, "\"control\"") == null) return null;
    var parsed = std.json.parseFromSlice(std.json.Value, allocator, line, .{}) catch return null;
    defer parsed.deinit();
    if (parsed.value != .object) return null;
    const control = parsed.value.object.get("control") orelse return null;
    if (control != .string) return null;
    if (!std.mem.eql(u8, control.string, "specimen")) return null;
    const id = parsed.value.object.get("id") orelse return try allocator.dupe(u8, "");
    if (id != .string) return try allocator.dupe(u8, "");
    return try allocator.dupe(u8, id.string);
}

const HttpProviderFrame = struct {
    line: []const u8,
    terminal: bool,
};

const HTTP_PROVIDER_MAX_WORKERS: usize = 128;

const HttpProviderExchange = struct {
    request_id: []const u8,
    inference_id: ?[]u8 = null,
    frames: std.ArrayList(HttpProviderFrame) = .empty,

    fn deinit(self: *HttpProviderExchange, allocator: std.mem.Allocator) void {
        if (self.inference_id) |id| allocator.free(id);
        for (self.frames.items) |frame| allocator.free(frame.line);
        self.frames.deinit(allocator);
    }
};

const HttpProviderRuntime = struct {
    allocator: std.mem.Allocator,
    mutex: std.Io.Mutex = .init,
    registry: api_registry.ApiRegistry,
    server: oap_provider_server.Server,
    running: std.ArrayList(RunningOapInference) = .empty,
    exchanges: std.ArrayList(*HttpProviderExchange) = .empty,
    idle_ttl_ms: i64,
    workers: std.atomic.Value(usize) = std.atomic.Value(usize).init(0),
    stopping: std.atomic.Value(bool) = std.atomic.Value(bool).init(false),
    served_generation: u64 = 0,

    fn init(allocator: std.mem.Allocator) !HttpProviderRuntime {
        var runtime = HttpProviderRuntime{
            .allocator = allocator,
            .registry = api_registry.ApiRegistry.init(allocator),
            .server = oap_provider_server.Server.init(allocator, servedOapProviderOptions(.unsupported)),
            .idle_ttl_ms = oapProviderStreamIdleTtlMs(allocator),
        };
        errdefer runtime.deinit();
        try register_builtins.registerBuiltInApiProviders(&runtime.registry);
        runtime.served_generation = try startServingOapCatalog(allocator, &runtime.server);
        return runtime;
    }

    fn deinit(self: *HttpProviderRuntime) void {
        for (self.running.items) |*entry| entry.deinit(self.allocator);
        self.running.deinit(self.allocator);
        self.exchanges.deinit(self.allocator);
        self.server.deinit();
        self.registry.deinit();
    }

    fn dispatch(self: *HttpProviderRuntime, current: ?*HttpProviderExchange) !void {
        while (self.server.popOutbound()) |line| {
            var delivered = false;
            defer if (!delivered) self.allocator.free(line);
            var env = try oap_provider_envelope.deserializeEnvelope(line, self.allocator);
            defer env.deinit(self.allocator);
            var target: ?*HttpProviderExchange = null;
            if (env.in_reply_to) |request_id| {
                if (current) |exchange| {
                    if (std.mem.eql(u8, exchange.request_id, request_id)) target = exchange;
                }
            }
            if (target == null) if (env.in_reply_to) |request_id| {
                for (self.exchanges.items) |exchange| {
                    if (std.mem.eql(u8, exchange.request_id, request_id)) {
                        target = exchange;
                        break;
                    }
                }
            };
            if (target == null) if (env.inference_id) |inference_id| {
                for (self.exchanges.items) |exchange| {
                    if (exchange.inference_id) |owned_id| {
                        if (std.mem.eql(u8, owned_id, inference_id)) {
                            target = exchange;
                            break;
                        }
                    }
                }
            };
            const exchange = target orelse continue;
            if (env.payload == .inference_create_response and env.payload.inference_create_response.accepted) {
                if (exchange.inference_id == null) exchange.inference_id = try self.allocator.dupe(u8, env.inference_id orelse return error.MissingInferenceId);
            }
            const terminal = switch (env.payload) {
                .inference_completed, .inference_failed, .protocol_error => true,
                .inference_create_response => |answer| !answer.accepted,
                else => false,
            };
            try exchange.frames.append(self.allocator, .{ .line = line, .terminal = terminal });
            delivered = true;
        }
    }
};

fn httpProviderIo() std.Io {
    return if (@import("builtin").is_test) std.testing.io else std.Io.Threaded.global_single_threaded.io();
}

fn readHttpProviderBody(allocator: std.mem.Allocator, stream: *compat.net.Stream) ![]u8 {
    var header: std.ArrayList(u8) = .empty;
    defer header.deinit(allocator);
    var byte: [1]u8 = undefined;
    while (header.items.len < 16 * 1024) {
        const n = try stream.read(&byte);
        if (n == 0) return error.IncompleteHttpRequest;
        try header.append(allocator, byte[0]);
        if (std.mem.endsWith(u8, header.items, "\r\n\r\n")) break;
    }
    if (!std.mem.endsWith(u8, header.items, "\r\n\r\n")) return error.HttpHeadersTooLarge;
    var lines = std.mem.splitSequence(u8, header.items, "\r\n");
    const request_line = lines.next() orelse return error.InvalidHttpRequest;
    if (!std.mem.startsWith(u8, request_line, "POST ")) return error.HttpMethodNotAllowed;
    if (!std.mem.eql(u8, request_line, "POST /oap/v0.1/provider HTTP/1.1")) return error.HttpNotFound;
    var content_length: ?usize = null;
    var json_content_type = false;
    while (lines.next()) |line| {
        if (line.len == 0) break;
        if (std.ascii.startsWithIgnoreCase(line, "content-length:")) {
            if (content_length != null) return error.InvalidHttpRequest;
            content_length = std.fmt.parseInt(usize, std.mem.trim(u8, line["content-length:".len..], " \t"), 10) catch return error.InvalidHttpRequest;
        } else if (std.ascii.startsWithIgnoreCase(line, "content-type:")) {
            const value = std.mem.trim(u8, line["content-type:".len..], " \t");
            json_content_type = std.mem.eql(u8, value, "application/json") or std.mem.startsWith(u8, value, "application/json;");
        } else if (std.ascii.startsWithIgnoreCase(line, "transfer-encoding:")) {
            return error.UnsupportedHttpTransferEncoding;
        }
    }
    if (!json_content_type) return error.UnsupportedHttpMediaType;
    const length = content_length orelse return error.InvalidHttpRequest;
    if (length > 1024 * 1024) return error.HttpBodyTooLarge;
    const body = try allocator.alloc(u8, length);
    errdefer allocator.free(body);
    var filled: usize = 0;
    while (filled < body.len) {
        const n = try stream.read(body[filled..]);
        if (n == 0) return error.IncompleteHttpRequest;
        filled += n;
    }
    return body;
}

fn writeHttpProviderStatus(stream: *compat.net.Stream, status: []const u8) !void {
    var buffer: [160]u8 = undefined;
    const header = try std.fmt.bufPrint(&buffer, "HTTP/1.1 {s}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", .{status});
    try stream.writeAll(header);
}

fn writeHttpProviderJson(stream: *compat.net.Stream, body: []const u8) !void {
    var buffer: [160]u8 = undefined;
    const header = try std.fmt.bufPrint(&buffer, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {d}\r\nConnection: close\r\n\r\n", .{body.len});
    try stream.writeAll(header);
    try stream.writeAll(body);
}

fn httpProviderRequestErrorStatus(err: anyerror) []const u8 {
    return switch (err) {
        error.HttpMethodNotAllowed => "405 Method Not Allowed",
        error.HttpNotFound => "404 Not Found",
        error.HttpHeadersTooLarge, error.HttpBodyTooLarge => "413 Content Too Large",
        error.UnsupportedHttpMediaType => "415 Unsupported Media Type",
        else => "400 Bad Request",
    };
}

fn unregisterHttpProviderExchange(runtime: *HttpProviderRuntime, exchange: *HttpProviderExchange) void {
    runtime.mutex.lockUncancelable(httpProviderIo());
    defer runtime.mutex.unlock(httpProviderIo());
    for (runtime.exchanges.items, 0..) |candidate, index| {
        if (candidate == exchange) {
            _ = runtime.exchanges.orderedRemove(index);
            return;
        }
    }
}

fn popHttpProviderFrame(runtime: *HttpProviderRuntime, exchange: *HttpProviderExchange) !?HttpProviderFrame {
    runtime.mutex.lockUncancelable(httpProviderIo());
    defer runtime.mutex.unlock(httpProviderIo());
    try runtime.dispatch(null);
    if (exchange.frames.items.len == 0) return null;
    return exchange.frames.orderedRemove(0);
}

fn pumpHttpProvider(runtime: *HttpProviderRuntime) void {
    while (!runtime.stopping.load(.acquire)) {
        runtime.mutex.lockUncancelable(httpProviderIo());
        _ = applyServedOapReload(runtime.allocator, &runtime.server, &served_oap_models, &runtime.served_generation) catch false;
        _ = pumpOapInferences(runtime.allocator, &runtime.server, &runtime.running, runtime.idle_ttl_ms) catch {};
        runtime.dispatch(null) catch {};
        runtime.mutex.unlock(httpProviderIo());
        compat.time.sleepMs(1);
    }
}

fn cancelHttpProviderInference(runtime: *HttpProviderRuntime, inference_id: []const u8) void {
    const cancel: oap_provider_types.Envelope = .{
        .id = "http-abandon",
        .inference_id = inference_id,
        .payload = .{ .inference_cancel_request = .{ .reason = "HTTP stream closed" } },
    };
    const line = oap_provider_envelope.serializeEnvelope(cancel, runtime.allocator) catch return;
    defer runtime.allocator.free(line);
    runtime.mutex.lockUncancelable(httpProviderIo());
    defer runtime.mutex.unlock(httpProviderIo());
    runtime.server.handleLine(line) catch return;
    runtime.dispatch(null) catch {};
}

fn httpProviderDecodeError(runtime: *HttpProviderRuntime, body: []const u8) ![]const u8 {
    runtime.mutex.lockUncancelable(httpProviderIo());
    defer runtime.mutex.unlock(httpProviderIo());
    try runtime.dispatch(null);
    try runtime.server.handleLine(body);
    return runtime.server.popOutbound() orelse error.MissingHttpProviderResponse;
}

fn handleHttpProviderConnection(runtime: *HttpProviderRuntime, connection: compat.net.Connection) void {
    defer _ = runtime.workers.fetchSub(1, .acq_rel);
    var conn = connection;
    defer conn.stream.close();
    handleHttpProviderConnectionFallible(runtime, &conn.stream) catch {};
}

fn handleHttpProviderConnectionFallible(runtime: *HttpProviderRuntime, stream: *compat.net.Stream) !void {
    const allocator = runtime.allocator;
    const body = readHttpProviderBody(allocator, stream) catch |err| {
        try writeHttpProviderStatus(stream, httpProviderRequestErrorStatus(err));
        return;
    };
    defer allocator.free(body);
    var request = oap_provider_envelope.deserializeEnvelope(body, allocator) catch {
        var parsed_json = std.json.parseFromSlice(std.json.Value, allocator, body, .{}) catch {
            try writeHttpProviderStatus(stream, "400 Bad Request");
            return;
        };
        defer parsed_json.deinit();
        if (parsed_json.value != .object) {
            try writeHttpProviderStatus(stream, "400 Bad Request");
            return;
        }
        const answer = try httpProviderDecodeError(runtime, body);
        defer allocator.free(answer);
        try writeHttpProviderJson(stream, answer);
        return;
    };
    defer request.deinit(allocator);
    const is_stream = request.payload == .inference_create_request;
    var exchange = HttpProviderExchange{ .request_id = request.id };
    defer exchange.deinit(allocator);
    runtime.mutex.lockUncancelable(httpProviderIo());
    runtime.exchanges.append(allocator, &exchange) catch |err| {
        runtime.mutex.unlock(httpProviderIo());
        return err;
    };
    runtime.server.handleLine(body) catch |err| {
        runtime.mutex.unlock(httpProviderIo());
        unregisterHttpProviderExchange(runtime, &exchange);
        return err;
    };
    while (runtime.server.popPendingStart()) |inference_id| {
        defer allocator.free(inference_id);
        startOapInference(allocator, &runtime.registry, &runtime.server, &runtime.running, inference_id, &.{}) catch |err| {
            runtime.mutex.unlock(httpProviderIo());
            unregisterHttpProviderExchange(runtime, &exchange);
            return err;
        };
    }
    runtime.dispatch(&exchange) catch |err| {
        runtime.mutex.unlock(httpProviderIo());
        unregisterHttpProviderExchange(runtime, &exchange);
        return err;
    };
    runtime.mutex.unlock(httpProviderIo());
    defer unregisterHttpProviderExchange(runtime, &exchange);

    if (!is_stream) {
        const frame = (try popHttpProviderFrame(runtime, &exchange)) orelse {
            try writeHttpProviderStatus(stream, "500 Internal Server Error");
            return;
        };
        defer allocator.free(frame.line);
        try writeHttpProviderJson(stream, frame.line);
        return;
    }

    var settled = false;
    defer if (!settled) {
        if (exchange.inference_id) |inference_id| cancelHttpProviderInference(runtime, inference_id);
    };
    try stream.writeAll("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n");
    var last_progress_ms = compat.time.nowMillis();
    while (true) {
        const frame = try popHttpProviderFrame(runtime, &exchange);
        if (frame) |value| {
            defer allocator.free(value.line);
            try stream.writeAll("data: ");
            try stream.writeAll(value.line);
            try stream.writeAll("\n\n");
            last_progress_ms = compat.time.nowMillis();
            if (value.terminal) {
                settled = true;
                break;
            }
        } else {
            if (runtime.idle_ttl_ms > 0 and compat.time.nowMillis() - last_progress_ms > runtime.idle_ttl_ms) return error.HttpProviderStreamTimedOut;
            compat.time.sleepMs(1);
        }
    }
}

fn runOapProviderHttpMode(allocator: std.mem.Allocator, bind: []const u8) !void {
    var listener = try bindProviderHttp(allocator, bind);
    defer compat.net.closeServer(&listener);
    return serveProviderHttp(allocator, &listener, .never);
}

fn bindProviderHttp(allocator: std.mem.Allocator, bind: []const u8) !compat.net.Server {
    const separator = std.mem.lastIndexOfScalar(u8, bind, ':') orelse return error.InvalidHttpBind;
    if (!std.mem.eql(u8, bind[0..separator], "127.0.0.1")) return error.HttpProviderMustBindLoopback;
    const port = std.fmt.parseInt(u16, bind[separator + 1 ..], 10) catch return error.InvalidHttpBind;
    if (port == 0) return error.InvalidHttpBind;
    const address = try compat.net.resolveAddress(allocator, "127.0.0.1", port);
    return compat.net.tcpListen(address, .{ .reuse_address = true });
}

const ProviderHttpStop = union(enum) {
    never,
    signal,
    flag: *const std.atomic.Value(bool),

    fn requested(self: ProviderHttpStop) bool {
        return switch (self) {
            .never => false,
            .signal => endpoint_signals.received(),
            .flag => |flag| flag.load(.acquire),
        };
    }
};

fn serveProviderHttp(allocator: std.mem.Allocator, listener: *compat.net.Server, stop: ProviderHttpStop) !void {
    var runtime = try HttpProviderRuntime.init(allocator);
    const pump_thread = std.Thread.spawn(.{}, pumpHttpProvider, .{&runtime}) catch |err| {
        runtime.deinit();
        return err;
    };
    defer {
        while (runtime.workers.load(.acquire) > 0) compat.time.sleepMs(1);
        runtime.stopping.store(true, .release);
        pump_thread.join();
        runtime.deinit();
    }
    while (!stop.requested()) {
        if (stop != .never and !try hub_daemon.listenerReadyWithin(allocator, listener, 25)) continue;
        if (stop.requested()) break;
        const connection = try compat.net.accept(listener);
        const existing = runtime.workers.fetchAdd(1, .acq_rel);
        if (existing >= HTTP_PROVIDER_MAX_WORKERS) {
            _ = runtime.workers.fetchSub(1, .acq_rel);
            var rejected = connection;
            writeHttpProviderStatus(&rejected.stream, "503 Service Unavailable") catch {};
            rejected.stream.close();
            continue;
        }
        const thread = std.Thread.spawn(.{}, handleHttpProviderConnection, .{ &runtime, connection }) catch |err| {
            _ = runtime.workers.fetchSub(1, .acq_rel);
            var failed = connection;
            failed.stream.close();
            return err;
        };
        thread.detach();
    }
}

test "HTTP provider listener requires a literal loopback bind" {
    try std.testing.expectError(error.HttpProviderMustBindLoopback, runOapProviderHttpMode(std.testing.allocator, "0.0.0.0:8080"));
    try std.testing.expectError(error.HttpProviderMustBindLoopback, runOapProviderHttpMode(std.testing.allocator, "provider.default.svc:8080"));
    try std.testing.expectError(error.InvalidHttpBind, runOapProviderHttpMode(std.testing.allocator, "127.0.0.1:0"));
}

test "HTTP provider runtime advertises managed credentials and routes discovery" {
    const allocator = std.testing.allocator;
    var runtime = try HttpProviderRuntime.init(allocator);
    defer runtime.deinit();
    const request = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.model-provider-core\",\"type\":\"provider.describe.request\",\"id\":\"http-test-describe\",\"payload\":{}}";
    var exchange = HttpProviderExchange{ .request_id = "http-test-describe" };
    defer exchange.deinit(allocator);
    try runtime.exchanges.append(allocator, &exchange);
    defer runtime.exchanges.clearRetainingCapacity();
    try runtime.server.handleLine(request);
    try runtime.dispatch(&exchange);
    try std.testing.expectEqual(@as(usize, 1), exchange.frames.items.len);
    var response = try oap_provider_envelope.deserializeEnvelope(exchange.frames.items[0].line, allocator);
    defer response.deinit(allocator);
    try std.testing.expectEqualStrings("http-test-describe", response.in_reply_to.?);
    try std.testing.expect(response.payload == .provider_describe_response);
    for (response.payload.provider_describe_response.providers) |provider| {
        try std.testing.expectEqual(oap_provider_types.CredentialGrantChannel.none, provider.credential_grant);
    }
}

test "HTTP provider routes same-id requests to their current exchange" {
    const allocator = std.testing.allocator;
    var runtime = try HttpProviderRuntime.init(allocator);
    defer runtime.deinit();
    var first = HttpProviderExchange{ .request_id = "reused" };
    defer first.deinit(allocator);
    var second = HttpProviderExchange{ .request_id = "reused" };
    defer second.deinit(allocator);
    try runtime.exchanges.append(allocator, &first);
    try runtime.exchanges.append(allocator, &second);
    defer runtime.exchanges.clearRetainingCapacity();
    const request = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.model-provider-core\",\"type\":\"inference.create.request\",\"id\":\"reused\",\"payload\":{\"model_ref\":\"missing/other:test@m\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}],\"stream\":true}}";
    try runtime.server.handleLine(request);
    try runtime.dispatch(&second);
    try std.testing.expectEqual(@as(usize, 0), first.frames.items.len);
    try std.testing.expectEqual(@as(usize, 1), second.frames.items.len);
    try std.testing.expect(second.frames.items[0].terminal);
}

test "HTTP provider returns OAP errors for decode-failed envelopes" {
    const allocator = std.testing.allocator;
    var runtime = try HttpProviderRuntime.init(allocator);
    defer runtime.deinit();
    const requests = [_][]const u8{
        "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"type\":\"provider.describe.request\",\"id\":\"wrong-profile\",\"payload\":{}}",
        "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.model-provider-core\",\"type\":\"unknown.request\",\"id\":\"unknown-type\",\"payload\":{}}",
        "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.model-provider-core\",\"type\":\"inference.create.request\",\"id\":\"missing-field\",\"payload\":{}}",
    };
    const ids = [_][]const u8{ "wrong-profile", "unknown-type", "missing-field" };
    const codes = [_]oap_provider_types.ErrorCode{ .protocol_violation, .invalid_request, .invalid_request };
    for (requests, ids, codes) |request, id, code| {
        const answer = try httpProviderDecodeError(&runtime, request);
        defer allocator.free(answer);
        var parsed = try oap_provider_envelope.deserializeEnvelope(answer, allocator);
        defer parsed.deinit(allocator);
        try std.testing.expectEqualStrings(id, parsed.in_reply_to.?);
        try std.testing.expect(parsed.payload == .protocol_error);
        try std.testing.expectEqual(code, parsed.payload.protocol_error.err.code);
        try std.testing.expect(parsed.payload.protocol_error.err.message.len > 0);
    }
}

fn runOapProviderMode(
    allocator: std.mem.Allocator,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
    answers_specimens: bool,
) !void {
    endpoint_signals.install() catch {};
    return runProviderStdio(allocator, stdin, stdout, stderr, answers_specimens, null, null);
}

fn runProviderStdio(
    allocator: std.mem.Allocator,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
    answers_specimens: bool,
    agent: ?*adapter_endpoint.Endpoint,
    auth: ?*StdioAgentAuth,
) !void {
    var registry = api_registry.ApiRegistry.init(allocator);
    defer registry.deinit();
    try register_builtins.registerBuiltInApiProviders(&registry);

    var server = oap_provider_server.Server.init(allocator, servedOapProviderOptions(if (oap_provider_grant_channel.GrantChannel.supported) .out_of_band else .unsupported));
    defer server.deinit();
    if (agent != null) unblockOutput(stdout);
    var output = bounded_output.Output.init(stdout, if (agent != null) backend_write_stall_ns else std.math.maxInt(u64));
    try output.start();
    defer output.deinit();

    var grant_channels = std.ArrayList(OapGrantChannel).empty;
    defer {
        for (grant_channels.items) |*entry| entry.deinit(allocator);
        grant_channels.deinit(allocator);
    }
    var granted_values = std.ArrayList(OapGrantedValue).empty;
    defer {
        for (granted_values.items) |*entry| entry.deinit(allocator);
        granted_values.deinit(allocator);
    }
    var grant_ordinal: u64 = 0;

    const idle_ttl_ms = oapProviderStreamIdleTtlMs(allocator);

    var running = std.ArrayList(RunningOapInference).empty;
    defer {
        for (running.items) |*entry| entry.deinit(allocator);
        running.deinit(allocator);
    }

    var served_generation = try startServingOapCatalog(allocator, &server);

    var async_receiver = if (agent != null)
        stdio.AsyncStdioReceiver.initWithFileAndLimit(stdin, adapter_endpoint.default_frame_limit)
    else
        stdio.AsyncStdioReceiver.initWithFile(stdin);
    var stdin_handle = try async_receiver.receiveStreamWithHandle(allocator);
    defer _ = stdin_handle.deinit(if (endpoint_signals.received()) 0 else STDIO_THREAD_JOIN_TIMEOUT_MS);
    const stdin_stream = stdin_handle.getStream();

    while (true) {
        var did_work = false;
        if (agent) |endpoint| try endpoint.takeSignals(endpoint_signals.count());
        if (try applyServedOapReload(allocator, &server, &served_oap_models, &served_generation)) did_work = true;

        while (if (endpoint_signals.received()) null else stdin_stream.poll()) |chunk| {
            var mutable_chunk = chunk;
            defer mutable_chunk.deinit(allocator);

            const line = std.mem.trim(u8, mutable_chunk.data, " \t\r\n");
            if (line.len == 0) continue;

            if (try oapSpecimenRequestId(line, allocator)) |request_id| {
                defer allocator.free(request_id);
                if (answers_specimens) {
                    try server.emitSpecimens(request_id);
                } else {
                    try server.emitSpecimenError(
                        request_id,
                        "this endpoint was not started with --specimens",
                    );
                }
                did_work = true;
                continue;
            }

            if (agent) |endpoint| {
                if (!try isProviderOapLine(allocator, line)) {
                    did_work = true;
                    if (auth) |state| {
                        if (try state.adapter.handleLine(line)) continue;
                    }
                    endpoint.handleAgentLine(line, true) catch |err| {
                        _ = try writeEndpointOutbound(&output, allocator, endpoint);
                        if (serveFatalMessage(err)) |message| try compat.stdio.writeAll(stderr, message);
                        return err;
                    };
                    _ = try writeEndpointOutbound(&output, allocator, endpoint);
                    continue;
                }
            }
            server.handleLine(line) catch |err| {
                _ = try drainOapProviderOutbound(&output, allocator, &server);
                try compat.stdio.writeAll(stderr, OAP_PROVIDER_EXHAUSTED_MESSAGE);
                return err;
            };
            did_work = true;
        }

        if (try announceOapGrants(allocator, &server, &grant_channels, &grant_ordinal)) did_work = true;
        if (try pumpOapGrants(allocator, &server, &grant_channels, &granted_values, compat.time.nowMillis())) did_work = true;

        while (server.popPendingStart()) |inference_id| {
            defer allocator.free(inference_id);
            try startOapInference(allocator, &registry, &server, &running, inference_id, granted_values.items);
            did_work = true;
        }

        if (try pumpOapInferences(allocator, &server, &running, idle_ttl_ms)) did_work = true;

        if (try drainOapProviderOutbound(&output, allocator, &server)) did_work = true;

        var done = oapInputEnded(stdin_stream);
        if (agent) |endpoint| {
            if (oapInputDrained(stdin_stream)) {
                if (stdin_stream.getError()) |failure| {
                    if (std.mem.eql(u8, failure, "stdio line too large")) return error.FrameTooLarge;
                    return error.StdinFailed;
                }
            }
            if (endpoint.sessionCount() > 0 and try endpoint.pump(if (did_work) 0 else STDIO_IDLE_SLEEP_NS)) did_work = true;
            if (try writeEndpointOutbound(&output, allocator, endpoint)) did_work = true;
            if (endpoint_signals.received()) done = try endpoint.shutdownComplete();
            if (auth) |state| {
                if (try state.advance(&output, oapInputDrained(stdin_stream) or endpoint.shutdown == .force, true)) did_work = true;
                if (endpoint.shutdown != .force and state.adapter.hasPendingFlows()) done = false;
            }
        }
        if (done and running.items.len == 0 and !did_work) break;
        if (!did_work) compat.time.sleepNs(STDIO_IDLE_SLEEP_NS);
    }

    if (agent) |endpoint| {
        try endpoint.finish(if (endpoint.shutdown == .force) 0 else adapter_endpoint.default_settle_window_ns, backendClock);
        _ = try writeEndpointOutbound(&output, allocator, endpoint);
    }
    _ = try drainOapProviderOutbound(&output, allocator, &server);
}

fn drainOapProviderOutbound(
    stdout: *bounded_output.Output,
    allocator: std.mem.Allocator,
    server: *oap_provider_server.Server,
) !bool {
    var wrote = false;
    while (server.popOutbound()) |line| {
        defer allocator.free(line);
        try stdout.writeAll(line);
        try stdout.writeAll("\n");
        wrote = true;
    }
    return wrote;
}

fn isProviderOapLine(allocator: std.mem.Allocator, line: []const u8) !bool {
    var parsed = std.json.parseFromSlice(std.json.Value, allocator, line, .{}) catch |err| {
        if (err == error.OutOfMemory) return err;
        return false;
    };
    defer parsed.deinit();
    if (parsed.value != .object) return false;
    const profile = parsed.value.object.get("profile") orelse return false;
    if (profile != .string) return false;
    if (std.mem.eql(u8, profile.string, provider_profile)) return true;
    return oap_types.isRetired(parsed.value.object) and std.mem.eql(u8, profile.string, oap_types.RETIRED_PROTOCOL ++ ".model-provider-core");
}

fn oapInputEnded(stream: *transport.ByteStream) bool {
    return endpoint_signals.received() or oapInputDrained(stream);
}

fn oapInputDrained(stream: *transport.ByteStream) bool {
    return stream.isDone() and !stream.hasPending();
}

fn remoteProviderFromEnv(arena: std.mem.Allocator) !?oap_remote_provider_transport.Config {
    const remote_url = try provider_base_url.envOwnedOrNull(arena, "OXAP_PROVIDER_SERVICE_URL");
    const remote_security_text = try provider_base_url.envOwnedOrNull(arena, "OXAP_PROVIDER_SERVICE_SECURITY");
    const remote_token = compat.getEnvVarOwned(arena, compat.provider_service_token_names[0]) catch |err| switch (err) {
        error.EnvironmentVariableMissing => null,
        else => return err,
    };
    if (comptime @hasField(std.process.Environ.Block, "slice")) {
        for (compat.runtimeEnviron().block.view().slice) |entry| {
            const text = std.mem.span(entry);
            inline for (compat.provider_service_token_names) |name| {
                const prefix = name ++ "=";
                if (std.mem.startsWith(u8, text, prefix)) {
                    std.crypto.secureZero(u8, @constCast(text[prefix.len..]));
                }
            }
        }
    }
    if (remote_token != null and remote_url == null) return error.ProviderServiceUrlRequired;
    try oap_provider_http_policy.validateToken(remote_token);
    const url = remote_url orelse {
        if (remote_security_text != null) return error.ProviderServiceUrlRequired;
        return null;
    };
    const security_text = remote_security_text orelse return error.ProviderServiceSecurityRequired;
    const security = std.meta.stringToEnum(oap_provider_http_policy.Security, security_text) orelse return error.InvalidProviderServiceSecurity;
    _ = try oap_provider_http_policy.validateBaseUrl(url, security);
    return .{ .base_url = url, .security = security, .token = remote_token };
}

fn runOapMode(
    allocator: std.mem.Allocator,
    args: []const []const u8,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
    serve_provider: bool,
) !void {
    var arg_error = OapArgError{};
    const parsed = parseOapModeArgs(args, &arg_error) catch |err| {
        if (arg_error.unknown_option) |option| {
            var buf: [256]u8 = undefined;
            const msg = try std.fmt.bufPrint(&buf, "unknown --oap option: {s}\n\n", .{option});
            try compat.stdio.writeAll(stderr, msg);
        } else if (arg_error.missing_option_value) |option| {
            var buf: [256]u8 = undefined;
            const msg = try std.fmt.bufPrint(&buf, "{s} requires a value\n\n", .{option});
            try compat.stdio.writeAll(stderr, msg);
        } else if (arg_error.unexpected_positional) |value| {
            var buf: [256]u8 = undefined;
            const msg = try std.fmt.bufPrint(&buf, "--oap takes no positional argument: {s}\n\n", .{value});
            try compat.stdio.writeAll(stderr, msg);
        } else if (arg_error.repeated_option) |option| {
            var buf: [256]u8 = undefined;
            const msg = try std.fmt.bufPrint(&buf, "{s} may be given once\n\n", .{option});
            try compat.stdio.writeAll(stderr, msg);
        } else if (arg_error.backend_conflict) |option| {
            var buf: [256]u8 = undefined;
            const msg = if (std.mem.eql(u8, option, "--config"))
                try std.fmt.bufPrint(&buf, "--config names a backend's registry entry and needs --backend\n\n", .{})
            else
                try std.fmt.bufPrint(&buf, "{s} applies to the built-in loop and cannot be combined with --backend\n\n", .{option});
            try compat.stdio.writeAll(stderr, msg);
        }
        try printUsage(stderr);
        return err;
    };
    endpoint_signals.install() catch {};
    if (parsed.backend) |name| {
        if (serve_provider) {
            try compat.stdio.writeAll(stderr, "--backend serves agent-control-core alone; serve agent,provider runs the built-in loop\n\n");
            try printUsage(stderr);
            return error.InvalidArgument;
        }
        return runBackendMode(allocator, name, parsed.config_path, stdin, stdout, stderr);
    }

    const env_model = try provider_base_url.envOwnedOrNull(allocator, "OXAP_OAP_MODEL");
    defer if (env_model) |value| allocator.free(value);
    const default_model_id: ?[]const u8 = parsed.default_model_id orelse env_model;

    var remote_arena = std.heap.ArenaAllocator.init(allocator);
    defer remote_arena.deinit();
    const remote_config = try remoteProviderFromEnv(remote_arena.allocator());
    if (serve_provider and remote_config != null) return error.RemoteProviderRequiresAgentRole;
    return runOapxServe(allocator, stdin, stdout, stderr, serve_provider, parsed.answers_specimens, default_model_id, if (remote_config) |*config| config else null);
}

const served_features = [_]adapter_contract.Feature{
    .{ .key = "auth.providers", .level = .native },
    .{ .key = "auth.login", .level = .native },
    .{ .key = adapter_contract.feature_models_list, .level = .native, .reason = "the catalog the endpoint loaded at start" },
};

const StdioAgentAuth = struct {
    server: AuthProtocolServer,
    adapter: oap_auth_adapter.Adapter,

    fn init(self: *StdioAgentAuth, allocator: std.mem.Allocator) void {
        self.server = AuthProtocolServer.init(allocator, .{ .answers_prompts = false });
        self.adapter = oap_auth_adapter.Adapter.init(allocator, &self.server);
        self.adapter.setCapabilityRevision(oapx_adapter.capability_revision);
    }

    fn deinit(self: *StdioAgentAuth) void {
        self.adapter.deinit();
        self.server.deinit();
    }

    fn advance(self: *StdioAgentAuth, output: *bounded_output.Output, disconnect: bool, reload_catalog: bool) !bool {
        const pumped = try self.adapter.pump() > 0;
        if (self.adapter.takeSignIn() and reload_catalog) startServedOapReload();
        if (disconnect) try self.adapter.cancelAllOnDisconnect();
        return (try writeOapAuthOutbound(output, self.adapter.allocator, &self.adapter)) or pumped;
    }
};

fn runOapxServe(
    allocator: std.mem.Allocator,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
    serve_provider: bool,
    answers_specimens: bool,
    default_model_ref: ?[]const u8,
    remote: ?*const oap_remote_provider_transport.Config,
) !void {
    var production = try tui_app.ProductionRuntime.init(allocator, .{});
    defer production.deinit();
    production.initBridge();
    var options = production.options();
    var remote_bridge: agent_oap_provider_bridge.InProcessOapProviderBridge = undefined;
    var remote_models: []ai_types.Model = &.{};
    defer {
        for (remote_models) |*model| model.deinit(allocator);
        if (remote != null) allocator.free(remote_models);
    }
    if (remote) |config| {
        remote_models = try oap_remote_provider_transport.discoverModels(allocator, config);
        remote_bridge = agent_oap_provider_bridge.InProcessOapProviderBridge.init(config.factory());
        options.protocol = remote_bridge.protocolClient();
        options.models = remote_models;
        options.initial_model = null;
    }
    var chosen: ?model_ref.ParsedModelRef = null;
    defer if (chosen) |*held| held.deinit(allocator);
    if (default_model_ref) |ref| {
        chosen = model_ref.parseModelRef(allocator, ref) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => {
                try compat.stdio.writeAll(stderr, "--model takes a model ref, provider/api@model\n");
                return error.InvalidArgument;
            },
        };
        const held = chosen.?;
        if (!catalogues(options.models, held)) {
            try compat.stdio.writeAll(stderr, "--model names a model the catalog does not list\n");
            return error.InvalidArgument;
        }
        options.initial_model = .{ .id = held.model_id, .provider = held.provider_id, .api = held.api };
    }
    var oapx = oapx_adapter.Adapter.init(allocator, options);
    defer oapx.deinit();
    try oapx.advertise(&served_features);
    var endpoint = adapter_endpoint.Endpoint.init(allocator, oapx.adapter(), .{});
    defer endpoint.deinit();
    var notices = StderrNotice{ .file = stderr };
    endpoint.notices = notices.notice();

    var auth: StdioAgentAuth = undefined;
    auth.init(allocator);
    defer auth.deinit();
    const auth_adapter = &auth.adapter;

    var provider_registry = api_registry.ApiRegistry.init(allocator);
    defer provider_registry.deinit();
    var provider_server = oap_provider_server.Server.init(allocator, servedOapProviderOptions(if (oap_provider_grant_channel.GrantChannel.supported) .out_of_band else .unsupported));
    defer provider_server.deinit();
    var grant_channels = std.ArrayList(OapGrantChannel).empty;
    defer {
        for (grant_channels.items) |*entry| entry.deinit(allocator);
        grant_channels.deinit(allocator);
    }
    var granted_values = std.ArrayList(OapGrantedValue).empty;
    defer {
        for (granted_values.items) |*entry| entry.deinit(allocator);
        granted_values.deinit(allocator);
    }
    var grant_ordinal: u64 = 0;
    var running_inferences = std.ArrayList(RunningOapInference).empty;
    defer {
        for (running_inferences.items) |*entry| entry.deinit(allocator);
        running_inferences.deinit(allocator);
    }
    const provider_idle_ttl_ms = oapProviderStreamIdleTtlMs(allocator);
    var served_generation: u64 = 0;
    if (serve_provider) {
        try register_builtins.registerBuiltInApiProviders(&provider_registry);
        served_generation = try startServingOapCatalog(allocator, &provider_server);
    }

    var async_receiver = stdio.AsyncStdioReceiver.initWithFileAndLimit(stdin, adapter_endpoint.default_frame_limit);
    var stdin_handle = try async_receiver.receiveStreamWithHandle(allocator);
    defer _ = stdin_handle.deinit(if (endpoint_signals.received()) 0 else STDIO_THREAD_JOIN_TIMEOUT_MS);
    const stdin_stream = stdin_handle.getStream();

    if (!serve_provider) unblockOutput(stdout);
    var output = bounded_output.Output.init(stdout, if (serve_provider) std.math.maxInt(u64) else backend_write_stall_ns);
    try output.start();
    defer output.deinit();
    if (!serve_provider) output.stall_notice = .{ .file = stderr, .message = OUTPUT_STALLED_MESSAGE };
    var auth_input_closed = false;

    while (true) {
        var did_work = false;
        try endpoint.takeSignals(endpoint_signals.count());
        while (if (endpoint.shutdown == .force) null else stdin_stream.poll()) |chunk| {
            var owned = chunk;
            defer owned.deinit(allocator);
            const line = std.mem.trim(u8, owned.data, " \t\r\n");
            if (line.len == 0) continue;
            did_work = true;
            if (serve_provider) {
                if (try oapSpecimenRequestId(line, allocator)) |request_id| {
                    defer allocator.free(request_id);
                    if (answers_specimens) {
                        try provider_server.emitSpecimens(request_id);
                    } else {
                        try provider_server.emitSpecimenError(request_id, "this endpoint was not started with --specimens");
                    }
                    continue;
                }
                if (try isProviderOapLine(allocator, line)) {
                    provider_server.handleLine(line) catch |err| {
                        _ = try drainOapProviderOutbound(&output, allocator, &provider_server);
                        try compat.stdio.writeAll(stderr, OAP_PROVIDER_EXHAUSTED_MESSAGE);
                        return err;
                    };
                    continue;
                }
            }
            if (try auth_adapter.handleLine(line)) continue;
            endpoint.handleLine(line) catch |err| {
                _ = try writeEndpointOutbound(&output, allocator, &endpoint);
                if (serveFatalMessage(err)) |message| try compat.stdio.writeAll(stderr, message);
                return err;
            };
            _ = try writeEndpointOutbound(&output, allocator, &endpoint);
        }
        if (stdin_stream.isDone() and !stdin_stream.hasPending()) {
            if (stdin_stream.getError()) |failure| {
                _ = try writeEndpointOutbound(&output, allocator, &endpoint);
                if (std.mem.eql(u8, failure, "stdio line too large")) {
                    try compat.stdio.writeAll(stderr, SERVE_FRAME_TOO_LARGE_MESSAGE);
                    return error.FrameTooLarge;
                }
                return error.StdinFailed;
            }
        }

        if (endpoint.sessionCount() > 0) {
            if (try endpoint.pump(if (did_work) 0 else STDIO_IDLE_SLEEP_NS)) did_work = true;
        }
        if (try auth_adapter.pump() > 0) did_work = true;
        if (auth_adapter.takeSignIn() and serve_provider) startServedOapReload();
        if (serve_provider) {
            if (try applyServedOapReload(allocator, &provider_server, &served_oap_models, &served_generation)) did_work = true;
            if (try announceOapGrants(allocator, &provider_server, &grant_channels, &grant_ordinal)) did_work = true;
            if (try pumpOapGrants(allocator, &provider_server, &grant_channels, &granted_values, compat.time.nowMillis())) did_work = true;
            while (provider_server.popPendingStart()) |inference_id| {
                defer allocator.free(inference_id);
                try startOapInference(allocator, &provider_registry, &provider_server, &running_inferences, inference_id, granted_values.items);
                did_work = true;
            }
            if (try pumpOapInferences(allocator, &provider_server, &running_inferences, provider_idle_ttl_ms)) did_work = true;
        }

        if ((oapInputDrained(stdin_stream) or endpoint.shutdown == .force) and !auth_input_closed) {
            try auth_adapter.cancelAllOnDisconnect();
            auth_input_closed = true;
        }

        if (try writeEndpointOutbound(&output, allocator, &endpoint)) did_work = true;
        if (try writeOapAuthOutbound(&output, allocator, auth_adapter)) did_work = true;
        if (serve_provider and try drainOapProviderOutbound(&output, allocator, &provider_server)) did_work = true;

        const co_hosted_idle = running_inferences.items.len == 0 and auth.server.activeFlowCount() == 0;
        if (try endpoint.shutdownComplete() and (endpoint.shutdown == .force or co_hosted_idle)) break;
        if (oapInputDrained(stdin_stream) and !did_work and co_hosted_idle) break;
        if (!did_work) compat.time.sleepNs(STDIO_IDLE_SLEEP_NS);
    }
    try endpoint.finish(if (endpoint.shutdown == .force) 0 else adapter_endpoint.default_settle_window_ns, backendClock);
    _ = try writeEndpointOutbound(&output, allocator, &endpoint);
    _ = try writeOapAuthOutbound(&output, allocator, auth_adapter);
    if (serve_provider) _ = try drainOapProviderOutbound(&output, allocator, &provider_server);
}

fn catalogues(models: []const ai_types.Model, wanted: model_ref.ParsedModelRef) bool {
    for (models) |model| {
        if (std.mem.eql(u8, model.id, wanted.model_id) and std.mem.eql(u8, model.provider, wanted.provider_id) and std.mem.eql(u8, model.api, wanted.api)) return true;
    }
    return false;
}

fn writeOapAuthOutbound(
    stdout: *bounded_output.Output,
    allocator: std.mem.Allocator,
    adapter: *oap_auth_adapter.Adapter,
) !bool {
    var wrote = false;
    while (adapter.popOutbound()) |line| {
        defer allocator.free(line);
        try stdout.writeAll(line);
        try stdout.writeAll("\n");
        wrote = true;
    }
    return wrote;
}

const backend_config_read_limit = 1024 * 1024;

const BACKEND_MALFORMED_LINE_MESSAGE = "oxap serve agent --backend: stdin carried a line that is not an OAP envelope or control frame; the stream's framing is in doubt and the endpoint will not resynchronise\n";
const BACKEND_UNADDRESSABLE_ENVELOPE_MESSAGE = "oxap serve agent --backend: stdin carried an envelope with no id; every response this binding defines is correlated by in_reply_to, so no refusal could be addressed to it\n";
const OUTPUT_STALLED_MESSAGE = "oxap serve agent: stdout made no progress within the stall bound; no host is reading it, so the endpoint stops rather than hold events it cannot deliver\n";
const BACKEND_OUTPUT_STALLED_MESSAGE = "oxap serve agent --backend: stdout made no progress within the stall bound; no host is reading it, so the endpoint stops rather than hold events it cannot deliver\n";
const BACKEND_FRAME_TOO_LARGE_MESSAGE = "oxap serve agent --backend: a frame exceeded the 1 MiB line bound; the endpoint will not truncate it or resynchronise\n";
const SERVE_MALFORMED_LINE_MESSAGE = "oxap serve agent: stdin carried a line that is not an OAP envelope or control frame; the stream's framing is in doubt and the endpoint will not resynchronise\n";
const SERVE_UNADDRESSABLE_ENVELOPE_MESSAGE = "oxap serve agent: stdin carried an envelope with no id; every response this binding defines is correlated by in_reply_to, so no refusal could be addressed to it\n";
const SERVE_FRAME_TOO_LARGE_MESSAGE = "oxap serve agent: a frame exceeded the 1 MiB line bound; the endpoint will not truncate it or resynchronise\n";

fn backendClock() u64 {
    return compat.time.monotonicNanos() catch 0;
}

fn backendIo() std.Io {
    return if (@import("builtin").is_test) std.testing.io else std.Io.Threaded.global_single_threaded.io();
}

const ConfigSurface = struct {
    label: []const u8,
    noun: []const u8,
    stderr: std.Io.File = undefined,
    arena: std.mem.Allocator = undefined,
    redactions: ?*RouteRedactions = null,

    fn refuse(self: ConfigSurface, comptime format: []const u8, args: anytype) !void {
        const message = try std.fmt.allocPrint(self.arena, "{s}: " ++ format ++ "\n", .{self.label} ++ args);
        const filtered = if (self.redactions) |redactions| try redactions.text(self.arena, message) else message;
        try compat.stdio.writeAll(self.stderr, filtered);
    }
};

const endpoint_config_surface = ConfigSurface{ .label = "oxap serve agent", .noun = "backend" };
const hub_config_surface = ConfigSurface{ .label = "oxap serve", .noun = "adapter" };
const tui_config_surface = ConfigSurface{ .label = "oxap tui", .noun = "backend" };

fn withSurface(base: ConfigSurface, arena: std.mem.Allocator, stderr: std.Io.File) ConfigSurface {
    return .{ .label = base.label, .noun = base.noun, .stderr = stderr, .arena = arena };
}

fn backendEntry(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    name: []const u8,
    config_path: ?[]const u8,
    environ: *const std.process.Environ.Map,
    sources: *[]const adapter_config.ToolSource,
) !adapter_config.AdapterEntry {
    const path = config_path orelse {
        if (std.mem.eql(u8, name, "claude")) return adapter_config.builtinClaude(arena, environ);
        if (std.mem.eql(u8, name, "codex")) return adapter_config.builtinCodex(arena, environ);
        if (std.mem.eql(u8, name, "pi")) return adapter_config.builtinPi(arena, environ);
        if (std.mem.eql(u8, name, "opencode")) return adapter_config.builtinOpencode(arena, environ);
        return .{ .name = name, .kind = name };
    };
    const bytes = compat.fs.readFileAlloc(arena, compat.fs.getCwd(), path, backend_config_read_limit) catch |err| {
        try surface.refuse("cannot read --config {s}: {s}", .{ path, @errorName(err) });
        return error.BackendRefused;
    };
    var diagnostic = adapter_config.Diagnostic{};
    const file = adapter_config.parse(arena, bytes, environ, &diagnostic) catch |err| {
        if (err != error.ConfigInvalid) return err;
        try surface.refuse("{s}: {s}", .{ path, diagnostic.message });
        return error.BackendRefused;
    };
    sources.* = file.tool_sources;
    const entry = file.adapter(name) orelse {
        try surface.refuse("--config {s} names no adapter \"{s}\"", .{ path, name });
        return error.BackendRefused;
    };
    if (entry.model_endpoint != null) {
        try surface.refuse("{s} \"{s}\" uses model_endpoint, which requires the hub", .{ surface.noun, entry.name });
        return error.BackendRefused;
    }
    return entry;
}

fn claudeBackendConfig(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    environ: *const std.process.Environ.Map,
) !claude_adapter.Config {
    var diagnostic = adapter_config.Diagnostic{};
    const posture = adapter_config.toolPosture(arena, entry, &diagnostic) catch |err| {
        if (err != error.ConfigInvalid) return err;
        try surface.refuse("{s}", .{diagnostic.message});
        return error.BackendRefused;
    };
    const wanted = if (entry.executable.len > 0) entry.executable else "claude";
    const executable = try adapter_config.resolveExecutable(arena, backendIo(), wanted, environ.get("PATH") orelse "") orelse {
        try surface.refuse("no executable \"{s}\" on PATH for {s} \"{s}\"; name one with \"executable\" in a --config entry", .{ wanted, surface.noun, entry.name });
        return error.BackendRefused;
    };
    const custom = entry.model_endpoint;
    const key = if (custom) |endpoint| environ.get(endpoint.credential_env).? else "";
    const environment = if (custom) |endpoint|
        try providerRouteEnvironment(arena, entry.environment, "ANTHROPIC_BASE_URL", endpoint.base_url, if (endpoint.bearer) "ANTHROPIC_AUTH_TOKEN" else "ANTHROPIC_API_KEY", key)
    else if (entry.model_provider.len > 0)
        try routedClaudeEnvironment(surface, arena, entry, environ, routeStorage)
    else
        entry.environment;
    return .{ .backend = .{
        .executable = executable,
        .args = entry.args,
        .environment = environment,
        .stderr_redaction = if (custom) |endpoint| .{ .value = key, .variable = endpoint.credential_env } else null,
        .working_directory = entry.working_directory,
        .model = entry.model,
        .tools = switch (posture) {
            .unrestricted => .unrestricted,
            .allowed => |tools| .{ .allowed = tools },
        },
    } };
}

const RouteStorage = *const fn (std.mem.Allocator) ?oauth_storage.AuthStorage;

fn routeStorage(allocator: std.mem.Allocator) ?oauth_storage.AuthStorage {
    if (@import("builtin").is_test) return null;
    return oauth_storage.AuthStorage.loadDefaultStoredOnly(allocator) catch null;
}

fn routedRow(surface: ConfigSurface, entry: adapter_config.AdapterEntry) !provider_catalog.Provider {
    return provider_catalog.provider(entry.model_provider) orelse {
        try surface.refuse("{s} \"{s}\" names model_provider \"{s}\", which is no catalog provider", .{ surface.noun, entry.name, entry.model_provider });
        return error.BackendRefused;
    };
}

fn refuseRoutedVariables(surface: ConfigSurface, entry: adapter_config.AdapterEntry, routed_names: []const []const u8) !void {
    for (entry.environment) |item| {
        const name = item[0 .. std.mem.indexOfScalar(u8, item, '=') orelse item.len];
        for (routed_names) |routed| {
            if (!std.mem.eql(u8, name, routed)) continue;
            try surface.refuse("{s} \"{s}\" sets {s} in \"environment\", which model_provider sets; drop one", .{ surface.noun, entry.name, name });
            return error.BackendRefused;
        }
    }
}

fn routedCredential(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    row: provider_catalog.Provider,
    environ: *const std.process.Environ.Map,
    load_storage: RouteStorage,
) !provider_credential.Credential {
    const id = entry.model_provider;
    var values = std.ArrayList(provider_credential.EnvironmentValue).empty;
    for (row.credential_env) |name| {
        const value = environ.get(name) orelse continue;
        try values.append(arena, .{ .name = name, .value = value });
    }
    var storage: ?oauth_storage.AuthStorage = null;
    defer if (storage) |*held| held.deinit();
    const from_environment = try provider_credential.lookup(arena, values.items, null, id);
    if (from_environment == null) storage = load_storage(arena);
    const credential = from_environment orelse (try provider_credential.lookup(arena, values.items, if (storage) |*held| held else null, id)) orelse {
        const variable = if (row.credential_env.len > 0) row.credential_env[0] else "its key";
        try surface.refuse("{s} \"{s}\" names model_provider \"{s}\", which has no credential; set {s} or sign in with oxap", .{ surface.noun, entry.name, id, variable });
        return error.BackendRefused;
    };
    if (credential.source == .oauth) {
        try surface.refuse("{s} \"{s}\" names model_provider \"{s}\", whose credential is an OAuth login, which oxap does not hand to a harness; set an API key", .{ surface.noun, entry.name, id });
        return error.BackendRefused;
    }
    return credential;
}

fn routedClaudeEnvironment(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    environ: *const std.process.Environ.Map,
    load_storage: RouteStorage,
) ![]const []const u8 {
    const id = entry.model_provider;
    const row = try routedRow(surface, entry);
    const base = provider_catalog.baseUrl(id, "anthropic-messages", provider_catalog.defaultRegion(id)) orelse {
        try surface.refuse("{s} \"{s}\" names model_provider \"{s}\", which serves no anthropic-messages endpoint, the only wire Claude Code's provider settings reach", .{ surface.noun, entry.name, id });
        return error.BackendRefused;
    };
    try refuseRoutedVariables(surface, entry, &adapter_config.claude_endpoint_variables);
    const credential = try routedCredential(surface, arena, entry, row, environ, load_storage);

    const variable = if (std.mem.eql(u8, credential.name, "ANTHROPIC_AUTH_TOKEN")) "ANTHROPIC_AUTH_TOKEN" else "ANTHROPIC_API_KEY";
    const trimmed = std.mem.trimEnd(u8, base, "/");
    const endpoint = if (provider_catalog.endpointCarriesVersion(id, base) and std.mem.endsWith(u8, trimmed, "/v1")) trimmed[0 .. trimmed.len - "/v1".len] else trimmed;
    return providerRouteEnvironment(arena, entry.environment, "ANTHROPIC_BASE_URL", endpoint, variable, credential.key);
}

fn providerRouteEnvironment(arena: std.mem.Allocator, inherited: []const []const u8, base_variable: []const u8, endpoint: []const u8, key_variable: []const u8, key: []const u8) ![]const []const u8 {
    const environment = try arena.alloc([]const u8, inherited.len + 2);
    @memcpy(environment[0..inherited.len], inherited);
    environment[inherited.len] = try std.fmt.allocPrint(arena, "{s}={s}", .{ base_variable, endpoint });
    environment[inherited.len + 1] = try std.fmt.allocPrint(arena, "{s}={s}", .{ key_variable, key });
    return environment;
}

fn routedDeepseekEnvironment(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    environ: *const std.process.Environ.Map,
) ![]const []const u8 {
    const id = entry.model_provider;
    const row = try routedRow(surface, entry);
    const base = provider_catalog.baseUrl(id, "anthropic-messages", provider_catalog.defaultRegion(id)) orelse {
        try surface.refuse("{s} \"{s}\" names model_provider \"{s}\", which serves no anthropic-messages endpoint, the wire the DeepSeek harness uses", .{ surface.noun, entry.name, id });
        return error.BackendRefused;
    };
    try refuseRoutedVariables(surface, entry, &adapter_config.deepseek_endpoint_variables);
    const credential = try routedCredential(surface, arena, entry, row, environ, routeStorage);

    return providerRouteEnvironment(arena, entry.environment, "DEEPSEEK_BASE_URL", base, "DEEPSEEK_API_KEY", credential.key);
}

const codex_route_key_variable = adapter_config.codex_endpoint_variable;

const CodexRoute = struct {
    args: []const []const u8,
    environment: []const []const u8,
};

fn tomlString(arena: std.mem.Allocator, value: []const u8) ![]const u8 {
    var out = std.ArrayList(u8).empty;
    try out.append(arena, '"');
    for (value) |c| {
        if (c == '"' or c == '\\') try out.append(arena, '\\');
        try out.append(arena, c);
    }
    try out.append(arena, '"');
    return out.items;
}

fn routedCodex(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    environ: *const std.process.Environ.Map,
    load_storage: RouteStorage,
) !CodexRoute {
    const id = entry.model_provider;
    const row = try routedRow(surface, entry);
    const request = provider_catalog.requestUrl(id, "openai-responses", provider_catalog.defaultRegion(id)) orelse {
        try surface.refuse("{s} \"{s}\" names model_provider \"{s}\", which serves no openai-responses endpoint at a fixed address, the only wire Codex's provider settings reach", .{ surface.noun, entry.name, id });
        return error.BackendRefused;
    };
    try refuseRoutedVariables(surface, entry, &.{codex_route_key_variable});
    const credential = try routedCredential(surface, arena, entry, row, environ, load_storage);

    const base = if (std.mem.endsWith(u8, request, "/responses")) request[0 .. request.len - "/responses".len] else request;
    const provider = try std.fmt.allocPrint(arena, "oapx-{s}", .{id});
    return codexRoute(arena, entry, provider, row.display_name orelse id, base, credential.key);
}

fn codexRoute(arena: std.mem.Allocator, entry: adapter_config.AdapterEntry, provider: []const u8, name: []const u8, base: []const u8, key: []const u8) !CodexRoute {
    const settings = [_][2][]const u8{
        .{ "model_provider", provider },
        .{ try std.fmt.allocPrint(arena, "model_providers.{s}.name", .{provider}), name },
        .{ try std.fmt.allocPrint(arena, "model_providers.{s}.base_url", .{provider}), base },
        .{ try std.fmt.allocPrint(arena, "model_providers.{s}.env_key", .{provider}), codex_route_key_variable },
        .{ try std.fmt.allocPrint(arena, "model_providers.{s}.wire_api", .{provider}), "responses" },
    };
    const args = try arena.alloc([]const u8, entry.args.len + settings.len * 2);
    @memcpy(args[0..entry.args.len], entry.args);
    for (settings, 0..) |setting, index| {
        args[entry.args.len + index * 2] = "-c";
        args[entry.args.len + index * 2 + 1] = try std.fmt.allocPrint(arena, "{s}={s}", .{ setting[0], try tomlString(arena, setting[1]) });
    }
    const environment = try arena.alloc([]const u8, entry.environment.len + 1);
    @memcpy(environment[0..entry.environment.len], entry.environment);
    environment[entry.environment.len] = try std.fmt.allocPrint(arena, "{s}={s}", .{ codex_route_key_variable, key });
    return .{ .args = args, .environment = environment };
}

fn codexBackendConfig(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    environ: *const std.process.Environ.Map,
) !codex_adapter.Config {
    if (entry.endpoint.len > 0) {
        if (entry.model_endpoint != null) {
            try surface.refuse("{s} \"{s}\" names an endpoint and a model_endpoint; route the executable oxap spawns instead", .{ surface.noun, entry.name });
            return error.BackendRefused;
        }
        const unix_scheme = "unix://";
        if (!std.mem.startsWith(u8, entry.endpoint, unix_scheme) or entry.endpoint.len == unix_scheme.len) {
            try surface.refuse("{s} \"{s}\" names endpoint \"{s}\"; a codex endpoint is unix://<path to the app-server control socket>", .{ surface.noun, entry.name, entry.endpoint });
            return error.BackendRefused;
        }
        if (entry.executable.len > 0 or entry.args.len > 0) {
            try surface.refuse("{s} \"{s}\" names an endpoint and an executable or args; a codex endpoint relays to a running app-server, so set one or the other", .{ surface.noun, entry.name });
            return error.BackendRefused;
        }
        if (entry.model_provider.len > 0) {
            try surface.refuse("{s} \"{s}\" names an endpoint and a model_provider; a running app-server chose its provider when it started, so route the executable oxap spawns instead", .{ surface.noun, entry.name });
            return error.BackendRefused;
        }
        const self_path = std.process.executablePathAlloc(backendIo(), arena) catch {
            try surface.refuse("{s} \"{s}\" needs this executable's own path to relay to its endpoint, and it could not be read", .{ surface.noun, entry.name });
            return error.BackendRefused;
        };
        return .{
            .executable = self_path,
            .control_socket = entry.endpoint[unix_scheme.len..],
            .environment = entry.environment,
            .working_directory = entry.working_directory,
            .model = entry.model,
            .approval_policy = entry.approval_policy,
            .sandbox = entry.sandbox,
        };
    }
    const wanted = if (entry.executable.len > 0) entry.executable else "codex";
    const executable = try adapter_config.resolveExecutable(arena, backendIo(), wanted, environ.get("PATH") orelse "") orelse {
        try surface.refuse("no executable \"{s}\" on PATH for {s} \"{s}\"; name one with \"executable\" in a --config entry", .{ wanted, surface.noun, entry.name });
        return error.BackendRefused;
    };
    const custom = entry.model_endpoint;
    const key = if (custom) |endpoint| environ.get(endpoint.credential_env).? else "";
    const route: CodexRoute = if (custom) |endpoint|
        try codexRoute(arena, entry, "oapx-custom", "Custom endpoint", endpoint.base_url, key)
    else if (entry.model_provider.len > 0)
        try routedCodex(surface, arena, entry, environ, routeStorage)
    else
        .{ .args = entry.args, .environment = entry.environment };
    return .{
        .executable = executable,
        .args = route.args,
        .environment = route.environment,
        .stderr_redaction = if (custom) |endpoint| .{ .value = key, .variable = endpoint.credential_env } else null,
        .working_directory = entry.working_directory,
        .model = entry.model,
        .approval_policy = entry.approval_policy,
        .sandbox = entry.sandbox,
    };
}

fn piBackendConfig(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    environ: *const std.process.Environ.Map,
) !pi_adapter.Config {
    const wanted = if (entry.executable.len > 0) entry.executable else "pi";
    const executable = try adapter_config.resolveExecutable(arena, backendIo(), wanted, environ.get("PATH") orelse "") orelse {
        try surface.refuse("no executable \"{s}\" on PATH for {s} \"{s}\"; name one with \"executable\" in a --config entry", .{ wanted, surface.noun, entry.name });
        return error.BackendRefused;
    };
    if (entry.model_endpoint) |endpoint| {
        const model_id = entry.model["oapx/".len..];
        const directory = try piRouteDirectory(surface, arena, entry, endpoint, model_id, environ);
        const key = environ.get(endpoint.credential_env).?;
        return .{
            .executable = executable,
            .args = try std.mem.concat(arena, []const u8, &.{ entry.args, &.{ "--provider", "oapx", "--model", model_id } }),
            .environment = try customChildEnvironment(arena, entry, endpoint, key, adapter_config.pi_endpoint_variable, directory),
            .stderr_redaction = .{ .value = key, .variable = endpoint.credential_env },
            .working_directory = entry.working_directory,
        };
    }
    return .{
        .executable = executable,
        .args = entry.args,
        .environment = entry.environment,
        .working_directory = entry.working_directory,
    };
}

fn piRouteDirectory(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    endpoint: adapter_config.ModelEndpoint,
    model_id: []const u8,
    environ: *const std.process.Environ.Map,
) ![]const u8 {
    const home = environ.get("HOME") orelse "";
    if (!std.fs.path.isAbsolute(home)) {
        try surface.refuse("{s} \"{s}\" needs an absolute HOME for Pi model_endpoint state", .{ surface.noun, entry.name });
        return error.BackendRefused;
    }
    const rendered = try std.json.Stringify.valueAlloc(arena, .{
        .providers = .{ .oapx = .{
            .baseUrl = endpoint.base_url,
            .api = endpoint.wire,
            .apiKey = try std.fmt.allocPrint(arena, "${{{s}}}", .{endpoint.credential_env}),
            .models = .{.{ .id = model_id }},
        } },
    }, .{});
    var digest: [32]u8 = undefined;
    std.crypto.hash.sha2.Sha256.hash(rendered, &digest, .{});
    const hash = std.fmt.bytesToHex(digest, .lower);
    const directory = try std.fs.path.join(arena, &.{ home, compat.state.dir_name, "pi", &hash });
    const path = try std.fs.path.join(arena, &.{ directory, "models.json" });
    writePiRoute(path, rendered) catch |err| {
        try surface.refuse("{s} \"{s}\" could not write Pi model_endpoint models.json: {s}", .{ surface.noun, entry.name, @errorName(err) });
        return error.BackendRefused;
    };
    return directory;
}

fn writePiRoute(path: []const u8, rendered: []const u8) !void {
    const io = backendIo();
    var file = try compat.fs.getCwd().createFileAtomic(io, path, .{ .make_path = true, .replace = true, .permissions = compat.fs.default_file_mode });
    defer file.deinit(io);
    try file.file.writeStreamingAll(io, rendered);
    try file.replace(io);
}

fn customChildEnvironment(
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    endpoint: adapter_config.ModelEndpoint,
    key: []const u8,
    destination: []const u8,
    value: []const u8,
) ![]const []const u8 {
    const environment = try arena.alloc([]const u8, entry.environment.len + 2);
    @memcpy(environment[0..entry.environment.len], entry.environment);
    environment[entry.environment.len] = try std.fmt.allocPrint(arena, "{s}={s}", .{ destination, value });
    environment[entry.environment.len + 1] = try std.fmt.allocPrint(arena, "{s}={s}", .{ endpoint.credential_env, key });
    return environment;
}

fn acpBackendConfig(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    environ: *const std.process.Environ.Map,
) !acp_adapter.Config {
    if (entry.executable.len == 0) {
        try surface.refuse("{s} \"{s}\" is an ACP agent and needs a --config entry naming its \"executable\"", .{ surface.noun, entry.name });
        return error.BackendRefused;
    }
    const executable = try adapter_config.resolveExecutable(arena, backendIo(), entry.executable, environ.get("PATH") orelse "") orelse {
        try surface.refuse("no executable \"{s}\" on PATH for {s} \"{s}\"", .{ entry.executable, surface.noun, entry.name });
        return error.BackendRefused;
    };
    const working_directory = entry.working_directory orelse try std.process.currentPathAlloc(backendIo(), arena);
    if (!std.fs.path.isAbsolute(working_directory)) {
        try surface.refuse("{s} \"{s}\" needs an absolute \"working_directory\"", .{ surface.noun, entry.name });
        return error.BackendRefused;
    }
    return .{
        .executable = executable,
        .args = entry.args,
        .environment = entry.environment,
        .working_directory = working_directory,
    };
}

fn hermesBackendConfig(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    environ: *const std.process.Environ.Map,
) !hermes_adapter.Config {
    if (entry.executable.len == 0) {
        try surface.refuse("{s} \"{s}\" is a Hermes gateway and needs a --config entry naming its \"executable\"", .{ surface.noun, entry.name });
        return error.BackendRefused;
    }
    const executable = try adapter_config.resolveExecutable(arena, backendIo(), entry.executable, environ.get("PATH") orelse "") orelse {
        try surface.refuse("no executable \"{s}\" on PATH for {s} \"{s}\"", .{ entry.executable, surface.noun, entry.name });
        return error.BackendRefused;
    };
    const working_directory = entry.working_directory orelse try std.process.currentPathAlloc(backendIo(), arena);
    if (!std.fs.path.isAbsolute(working_directory)) {
        try surface.refuse("{s} \"{s}\" needs an absolute \"working_directory\"", .{ surface.noun, entry.name });
        return error.BackendRefused;
    }
    if (entry.model_endpoint) |endpoint| {
        const home = environ.get("HOME") orelse "";
        if (!std.fs.path.isAbsolute(home)) {
            try surface.refuse("{s} \"{s}\" needs an absolute HOME for Hermes model_endpoint state", .{ surface.noun, entry.name });
            return error.BackendRefused;
        }
        const directory = hermesRouteHome(arena, home) catch |err| {
            if (err == error.OutOfMemory) return err;
            try surface.refuse("{s} \"{s}\" could not create HERMES_HOME for model_endpoint: {s}", .{ surface.noun, entry.name, @errorName(err) });
            return error.BackendRefused;
        };
        const key = environ.get(endpoint.credential_env).?;
        const routed = try providerRouteEnvironment(arena, entry.environment, "OPENAI_BASE_URL", endpoint.base_url, "OPENAI_API_KEY", key);
        const home_env = try std.fmt.allocPrint(arena, "HERMES_HOME={s}", .{directory});
        return .{
            .executable = executable,
            .args = entry.args,
            .environment = try std.mem.concat(arena, []const u8, &.{ routed, &.{home_env} }),
            .stderr_redaction = .{ .value = key, .variable = endpoint.credential_env },
            .working_directory = working_directory,
            .model = entry.model,
            .provider = "openai-api",
        };
    }
    return .{
        .executable = executable,
        .args = entry.args,
        .environment = entry.environment,
        .working_directory = working_directory,
        .model = entry.model,
    };
}

fn hermesRouteHome(arena: std.mem.Allocator, home: []const u8) ![]const u8 {
    const base = try std.fs.path.join(arena, &.{ home, compat.state.dir_name, "hermes" });
    try compat.fs.createDir(compat.fs.getCwd(), base);
    var random: [16]u8 = undefined;
    compat.random.fillSecureBytes(&random);
    const name = std.fmt.bytesToHex(random, .lower);
    const directory = try std.fs.path.join(arena, &.{ base, &name });
    try compat.fs.createPrivateDir(directory);
    return directory;
}

const WindowsProfile = if (builtin.os.tag == .windows) struct {
    const win = std.os.windows;
    const token_query = 0x0008;

    extern "advapi32" fn OpenProcessToken(process: win.HANDLE, access: win.DWORD, token: *win.HANDLE) callconv(.winapi) win.BOOL;
    extern "userenv" fn GetUserProfileDirectoryW(token: win.HANDLE, output: ?[*]u16, size: *win.DWORD) callconv(.winapi) win.BOOL;

    fn home(arena: std.mem.Allocator) !?[]const u8 {
        var token: win.HANDLE = undefined;
        if (OpenProcessToken(win.current_process, token_query, &token) == .FALSE) return null;
        defer win.CloseHandle(token);
        var size: win.DWORD = 0;
        _ = GetUserProfileDirectoryW(token, null, &size);
        if (size == 0) return null;
        const buffer = try arena.alloc(u16, size);
        if (GetUserProfileDirectoryW(token, buffer.ptr, &size) == .FALSE) return null;
        return try std.unicode.wtf16LeToWtf8Alloc(arena, std.mem.sliceTo(buffer, 0));
    }
} else struct {};

fn deepseekDefaultHome(arena: std.mem.Allocator) !?[]const u8 {
    if (builtin.os.tag == .windows) return WindowsProfile.home(arena);
    if (!builtin.link_libc) return null;
    var user: std.c.passwd = undefined;
    var result: ?*std.c.passwd = null;
    var buffer: [4096]u8 = undefined;
    if (std.c.getpwuid_r(std.c.geteuid(), &user, &buffer, buffer.len, &result) != 0 or result == null) return null;
    const home = user.dir orelse return null;
    return try arena.dupe(u8, std.mem.span(home));
}

fn deepseekHomeBlank(text: []const u8) bool {
    const view = std.unicode.Utf8View.init(text) catch return false;
    var chars = view.iterator();
    while (chars.nextCodepoint()) |c| switch (c) {
        0x09...0x0d, 0x20, 0xa0, 0x1680, 0x2000...0x200a, 0x2028, 0x2029, 0x202f, 0x205f, 0x3000, 0xfeff => {},
        else => return false,
    };
    return true;
}

fn checkDeepseekEndpoint(surface: ConfigSurface, arena: std.mem.Allocator, entry: adapter_config.AdapterEntry, working_directory: []const u8) !void {
    for (entry.args) |arg| {
        if (std.mem.eql(u8, arg, "--patch") or std.mem.startsWith(u8, arg, "--patch=")) {
            try surface.refuse("{s} \"{s}\" passes --patch, which can override model_endpoint", .{ surface.noun, entry.name });
            return error.BackendRefused;
        }
    }
    const home_variable = if (builtin.os.tag == .windows) "USERPROFILE" else "HOME";
    const env_names = std.process.Environ.Map.EnvNameHashContext{};
    var home: ?[]const u8 = null;
    var dsh: []const u8 = "";
    for (entry.environment) |item| {
        const name, const value = std.mem.cutScalar(u8, item, '=') orelse continue;
        if (env_names.eql(name, home_variable, 0)) home = value;
        if (env_names.eql(name, "DSH_HOME", 0)) dsh = value;
    }
    const default_home = deepseekHomeBlank(dsh);
    const tilde_home = std.mem.eql(u8, dsh, "~") or std.mem.startsWith(u8, dsh, "~/") or std.mem.startsWith(u8, dsh, "~\\");
    const home_dir = if (default_home or tilde_home) home orelse (try deepseekDefaultHome(arena)) orelse {
        try surface.refuse("{s} \"{s}\" cannot resolve the DeepSeek home for model_endpoint; set DSH_HOME", .{ surface.noun, entry.name });
        return error.BackendRefused;
    } else "";
    const selected = if (default_home)
        try std.fs.path.join(arena, &.{ home_dir, ".dsh" })
    else if (tilde_home)
        try std.fs.path.join(arena, &.{ home_dir, if (dsh.len > 1) dsh[2..] else "" })
    else
        dsh;
    const cwd: []const u8 = if (std.fs.path.isAbsolute(selected)) "" else std.Io.Dir.realPathFileAbsoluteAlloc(backendIo(), working_directory, arena) catch |err| {
        if (err == error.OutOfMemory) return err;
        try surface.refuse("{s} \"{s}\" cannot resolve the working directory for a relative DeepSeek home: {s}", .{ surface.noun, entry.name, @errorName(err) });
        return error.BackendRefused;
    };
    const dsh_home = try std.fs.path.resolveAlloc(arena, &.{ cwd, selected });
    const credentials = try std.fs.path.join(arena, &.{ dsh_home, ".credentials.yaml" });
    _ = compat.fs.getCwd().statFile(backendIo(), credentials, .{ .follow_symlinks = false }) catch |err| {
        if (err == error.FileNotFound) return;
        try surface.refuse("{s} \"{s}\" cannot check DeepSeek .credentials.yaml for model_endpoint: {s}", .{ surface.noun, entry.name, @errorName(err) });
        return error.BackendRefused;
    };
    try surface.refuse("{s} \"{s}\" has .credentials.yaml in its DeepSeek home, which can override model_endpoint", .{ surface.noun, entry.name });
    return error.BackendRefused;
}

fn deepseekBackendConfig(
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    environ: *const std.process.Environ.Map,
) !deepseek_adapter.Config {
    if (entry.executable.len == 0 or entry.provider.len == 0 or entry.model.len == 0) {
        try surface.refuse("{s} \"{s}\" is a DeepSeek harness and needs a --config entry naming its \"executable\", \"provider\" and \"model\"", .{ surface.noun, entry.name });
        return error.BackendRefused;
    }
    const executable = try adapter_config.resolveExecutable(arena, backendIo(), entry.executable, environ.get("PATH") orelse "") orelse {
        try surface.refuse("no executable \"{s}\" on PATH for {s} \"{s}\"", .{ entry.executable, surface.noun, entry.name });
        return error.BackendRefused;
    };
    const working_directory = entry.working_directory orelse try std.process.currentPathAlloc(backendIo(), arena);
    if (!std.fs.path.isAbsolute(working_directory)) {
        try surface.refuse("{s} \"{s}\" needs an absolute \"working_directory\"", .{ surface.noun, entry.name });
        return error.BackendRefused;
    }
    const custom = entry.model_endpoint;
    if (custom != null) try checkDeepseekEndpoint(surface, arena, entry, working_directory);
    const key = if (custom) |endpoint| environ.get(endpoint.credential_env).? else "";
    return .{
        .executable = executable,
        .args = entry.args,
        .environment = if (custom) |endpoint|
            try providerRouteEnvironment(arena, entry.environment, "DEEPSEEK_BASE_URL", endpoint.base_url, "DEEPSEEK_API_KEY", key)
        else if (entry.model_provider.len > 0)
            try routedDeepseekEnvironment(surface, arena, entry, environ)
        else
            entry.environment,
        .stderr_redaction = if (custom) |endpoint| .{ .value = key, .variable = endpoint.credential_env } else null,
        .working_directory = working_directory,
        .provider = entry.provider,
        .model = entry.model,
        .max_tokens = entry.max_tokens,
    };
}

fn installOpenCode(allocator: std.mem.Allocator, stdout: std.Io.File, stderr: std.Io.File, command: []const u8) !void {
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const home = compat.getEnvVarOwned(arena, "HOME") catch "";
    if (home.len == 0) {
        try compat.stdio.writeAll(stderr, try std.fmt.allocPrint(arena, "{s}: HOME is not set\n", .{command}));
        return error.InstallRefused;
    }
    const pinned = opencode_install.artifact orelse {
        try compat.stdio.writeAll(stderr, try std.fmt.allocPrint(arena, "{s}: oxap has not been tested with an OpenCode build for this platform\n", .{command}));
        return error.InstallRefused;
    };
    if (try opencode_install.installed(arena, home)) |path| {
        if (!opencode_install.matchesPinnedBinary(path, pinned)) {
            try compat.stdio.writeAll(stderr, try std.fmt.allocPrint(arena, "{s}: installed executable does not match the catalog sha256: {s}\n", .{ command, path }));
            return error.InstallRefused;
        }
        try compat.stdio.writeAll(stdout, try std.fmt.allocPrint(arena, "OpenCode {s} is already installed at {s}\n", .{ opencode_install.version, path }));
        return;
    }
    try compat.stdio.writeAll(stderr, try std.fmt.allocPrint(arena, "downloading OpenCode {s} ({s}, {d} MB)\n", .{ opencode_install.version, pinned.name, pinned.bytes / (1024 * 1024) }));
    var why: []const u8 = "";
    const path = opencode_install.install(allocator, arena, home, &why) catch |err| {
        if (err != error.InstallRefused) return err;
        try compat.stdio.writeAll(stderr, try std.fmt.allocPrint(arena, "{s}: {s}\n", .{ command, why }));
        return error.InstallRefused;
    };
    try compat.stdio.writeAll(stdout, try std.fmt.allocPrint(arena, "OpenCode {s} is installed at {s}\n", .{ opencode_install.version, path }));
}

fn opencodeBackendConfig(
    allocator: std.mem.Allocator,
    surface: ConfigSurface,
    arena: std.mem.Allocator,
    entry: adapter_config.AdapterEntry,
    environ: *const std.process.Environ.Map,
    started: *?*opencode_server.Server,
) !opencode_adapter.Config {
    if (entry.endpoint.len > 0) {
        if (entry.model_endpoint != null) {
            try surface.refuse("{s} \"{s}\" names an endpoint and a model_endpoint; route the executable oxap spawns instead", .{ surface.noun, entry.name });
            return error.BackendRefused;
        }
        if (entry.executable.len > 0) {
            try surface.refuse("{s} \"{s}\" names an endpoint and an executable; an OpenCode endpoint is a server already running, so set one or the other", .{ surface.noun, entry.name });
            return error.BackendRefused;
        }
        return .{ .endpoint = entry.endpoint, .agent = entry.agent, .username = opencode_server.username, .password = opencodePassword(entry.environment) };
    }
    const home = environ.get("HOME") orelse "";
    if (home.len == 0) {
        try surface.refuse("{s} \"{s}\" starts an OpenCode server, which logs under $HOME, and HOME is not set", .{ surface.noun, entry.name });
        return error.BackendRefused;
    }
    const wanted = if (entry.executable.len > 0) entry.executable else "opencode";
    const fetched = if (entry.executable.len > 0) null else try opencode_install.installed(arena, home);
    const executable = fetched orelse try adapter_config.resolveExecutable(arena, backendIo(), wanted, environ.get("PATH") orelse "") orelse {
        try surface.refuse("no executable \"{s}\" on PATH for {s} \"{s}\"; run oxap harness install opencode, or name one with \"executable\", or a running server with \"endpoint\", in a --config entry", .{ wanted, surface.noun, entry.name });
        return error.BackendRefused;
    };
    var config: opencode_adapter.Config = .{ .endpoint = "", .agent = entry.agent, .username = opencode_server.username };
    var environment = entry.environment;
    if (entry.model_endpoint) |endpoint| {
        const model_id = entry.model["oapx/".len..];
        config.model = .{ .id = model_id, .provider_id = "oapx" };
        const package = if (std.mem.eql(u8, endpoint.wire, "anthropic-messages"))
            "@opencode/ai/providers/anthropic-compatible"
        else if (std.mem.eql(u8, endpoint.wire, "openai-responses"))
            "@opencode/ai/providers/openai-compatible/responses"
        else
            "@opencode/ai/providers/openai-compatible";
        var models: std.json.ArrayHashMap(struct {}) = .{};
        try models.map.put(arena, model_id, .{});
        const overlay = try std.json.Stringify.valueAlloc(arena, .{
            .providers = .{ .oapx = .{
                .package = package,
                .settings = .{ .baseURL = endpoint.base_url, .apiKey = try std.fmt.allocPrint(arena, "{{env:{s}}}", .{endpoint.credential_env}) },
                .models = models,
            } },
        }, .{});
        const key = environ.get(endpoint.credential_env).?;
        environment = try customChildEnvironment(arena, entry, endpoint, key, adapter_config.opencode_endpoint_variables[1], overlay);
    }
    var why: []const u8 = "";
    const server = opencode_server.Server.start(allocator, arena, .{
        .executable = executable,
        .environment = environment,
        .working_directory = entry.working_directory,
        .log_path = try std.fs.path.join(arena, &.{ home, compat.state.dir_name, "opencode", try std.fmt.allocPrint(arena, "{s}.log", .{entry.name}) }),
    }, &why) catch |err| {
        if (err != error.ServerRefused) return err;
        try surface.refuse("{s} \"{s}\": {s}", .{ surface.noun, entry.name, why });
        return error.BackendRefused;
    };
    started.* = server;
    config.endpoint = server.endpoint;
    config.password = &server.password;
    return config;
}

fn opencodePassword(environment: []const []const u8) []const u8 {
    var found: []const u8 = "";
    for ([_][]const u8{ "OPENCODE_SERVER_PASSWORD=", "OPENCODE_PASSWORD=" }) |prefix| {
        for (environment) |entry| {
            if (std.mem.startsWith(u8, entry, prefix)) found = entry[prefix.len..];
        }
    }
    return found;
}

test "an OpenCode entry takes its server password from its allowlist, preferring the current name" {
    try std.testing.expectEqualStrings("", opencodePassword(&.{}));
    try std.testing.expectEqualStrings("", opencodePassword(&.{"OTHER=x"}));
    try std.testing.expectEqualStrings("legacy", opencodePassword(&.{"OPENCODE_SERVER_PASSWORD=legacy"}));
    try std.testing.expectEqualStrings("current", opencodePassword(&.{ "OPENCODE_PASSWORD=current", "OPENCODE_SERVER_PASSWORD=legacy" }));
    try std.testing.expectEqualStrings("current", opencodePassword(&.{ "OPENCODE_SERVER_PASSWORD=legacy", "OPENCODE_PASSWORD=current" }));
}

var backend_write_stall_ns: u64 = 2 * 60 * std.time.ns_per_s;

fn writeEndpointOutbound(stdout: *bounded_output.Output, allocator: std.mem.Allocator, endpoint: *adapter_endpoint.Endpoint) !bool {
    var wrote = false;
    while (endpoint.popOutbound()) |line| {
        defer allocator.free(line);
        try stdout.writeAll(line);
        try stdout.writeAll("\n");
        wrote = true;
    }
    return wrote;
}

fn unblockOutput(stdout: std.Io.File) void {
    if (@import("builtin").os.tag == .windows) return;
    const status = stdout.stat(backendIo()) catch return;
    if (status.kind != .named_pipe and status.kind != .unix_domain_socket) return;
    compat.stdio.setNonBlocking(stdout) catch {};
}

fn serveFatalMessage(err: anyerror) ?[]const u8 {
    return switch (err) {
        error.OutputStalled => OUTPUT_STALLED_MESSAGE,
        error.MalformedLine => SERVE_MALFORMED_LINE_MESSAGE,
        error.UnaddressableEnvelope => SERVE_UNADDRESSABLE_ENVELOPE_MESSAGE,
        error.FrameTooLarge => SERVE_FRAME_TOO_LARGE_MESSAGE,
        error.EventStreamFailed => "oxap serve agent: the adapter event stream failed; the endpoint is closing\n",
        else => null,
    };
}

fn backendFatalMessage(err: anyerror) ?[]const u8 {
    return switch (err) {
        error.OutputStalled => BACKEND_OUTPUT_STALLED_MESSAGE,
        error.MalformedLine => BACKEND_MALFORMED_LINE_MESSAGE,
        error.UnaddressableEnvelope => BACKEND_UNADDRESSABLE_ENVELOPE_MESSAGE,
        error.FrameTooLarge => BACKEND_FRAME_TOO_LARGE_MESSAGE,
        error.EventStreamFailed => "oxap serve agent --backend: the adapter event stream failed; the endpoint is closing\n",
        else => null,
    };
}

fn runBackendMode(
    allocator: std.mem.Allocator,
    name: []const u8,
    config_path: ?[]const u8,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
) !void {
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var environ = try compat.createEnvMap(arena);
    var configured_sources: []const adapter_config.ToolSource = &.{};
    const surface = withSurface(endpoint_config_surface, arena, stderr);
    const entry = try backendEntry(surface, arena, name, config_path, &environ, &configured_sources);
    return runRawAgent(allocator, arena, &environ, entry, configured_sources, null, null, false, stdin, stdout, stderr);
}

fn runRawAgent(
    allocator: std.mem.Allocator,
    arena: std.mem.Allocator,
    environ: *const std.process.Environ.Map,
    entry: adapter_config.AdapterEntry,
    configured_sources: []const adapter_config.ToolSource,
    provider_service: ?*const oap_remote_provider_transport.Config,
    provider_stdio: ?adapter_config.RawProvider,
    configured: bool,
    stdin: std.Io.File,
    stdout: std.Io.File,
    stderr: std.Io.File,
) !void {
    const surface = withSurface(endpoint_config_surface, arena, stderr);
    const tool_sources = try configuredSources(arena, configured_sources);
    var registry = AgentRegistry{ .allocator = allocator, .environ = environ, .surface = surface, .configured_sources = tool_sources, .provider_service = provider_service };
    defer registry.deinit();
    const served = try registry.make(arena, entry);
    var auth_state: StdioAgentAuth = undefined;
    const auth = if (configured) enabled: {
        const built = registry.builtins.getLastOrNull() orelse break :enabled null;
        try built.advertise(&served_features);
        auth_state.init(allocator);
        break :enabled &auth_state;
    } else null;
    defer if (auth) |state| state.deinit();

    var endpoint = adapter_endpoint.Endpoint.init(allocator, served, .{ .tool_sources = tool_sources });
    defer endpoint.deinit();
    var notices = StderrNotice{ .file = stderr };
    endpoint.notices = notices.notice();

    if (provider_stdio) |raw| return runProviderStdio(allocator, stdin, stdout, stderr, raw.specimens, &endpoint, auth);

    unblockOutput(stdout);
    var output = bounded_output.Output.init(stdout, backend_write_stall_ns);
    try output.start();
    defer output.deinit();
    output.stall_notice = .{ .file = stderr, .message = BACKEND_OUTPUT_STALLED_MESSAGE };
    var async_receiver = stdio.AsyncStdioReceiver.initWithFileAndLimit(stdin, adapter_endpoint.default_frame_limit);
    var stdin_handle = try async_receiver.receiveStreamWithHandle(allocator);
    defer _ = stdin_handle.deinit(if (endpoint_signals.received()) 0 else STDIO_THREAD_JOIN_TIMEOUT_MS);
    const stdin_stream = stdin_handle.getStream();

    while (true) {
        var did_work = false;
        try endpoint.takeSignals(endpoint_signals.count());
        while (if (endpoint.shutdown == .force) null else stdin_stream.poll()) |chunk| {
            var owned = chunk;
            defer owned.deinit(allocator);
            const line = std.mem.trim(u8, owned.data, " \t\r\n");
            if (line.len == 0) continue;
            did_work = true;
            if (auth) |state| {
                if (try state.adapter.handleLine(line)) continue;
            }
            endpoint.handleLine(line) catch |err| {
                _ = try writeEndpointOutbound(&output, allocator, &endpoint);
                if (backendFatalMessage(err)) |message| try compat.stdio.writeAll(stderr, message);
                return err;
            };
            _ = try writeEndpointOutbound(&output, allocator, &endpoint);
        }
        const input_drained = oapInputDrained(stdin_stream);
        if (input_drained) {
            if (stdin_stream.getError()) |failure| {
                _ = try writeEndpointOutbound(&output, allocator, &endpoint);
                if (std.mem.eql(u8, failure, "stdio line too large")) {
                    try compat.stdio.writeAll(stderr, BACKEND_FRAME_TOO_LARGE_MESSAGE);
                    return error.FrameTooLarge;
                }
                try surface.refuse("stdin failed: {s}", .{failure});
                return error.StdinFailed;
            }
            if (auth == null) break;
        }
        if (endpoint.sessionCount() > 0) {
            if (try endpoint.pump(if (did_work) 0 else STDIO_IDLE_SLEEP_NS)) did_work = true;
        }
        _ = try writeEndpointOutbound(&output, allocator, &endpoint);
        var auth_idle = true;
        if (auth) |state| {
            if (try state.advance(&output, input_drained or endpoint.shutdown == .force, false)) did_work = true;
            auth_idle = !state.adapter.hasPendingFlows();
        }
        if (try endpoint.shutdownComplete() and (endpoint.shutdown == .force or auth_idle)) break;
        if (input_drained and auth_idle) break;
        if (!did_work) compat.time.sleepNs(STDIO_IDLE_SLEEP_NS);
    }
    try endpoint.finish(if (endpoint.shutdown == .force) 0 else adapter_endpoint.default_settle_window_ns, backendClock);
    _ = try writeEndpointOutbound(&output, allocator, &endpoint);
}

test "oap mode arguments accept a default model" {
    var arg_error = OapArgError{};
    const parsed = try parseOapModeArgs(&[_][]const u8{ "--model", "anthropic/anthropic-messages@claude" }, &arg_error);
    try std.testing.expectEqualStrings("anthropic/anthropic-messages@claude", parsed.default_model_id.?);
}

test "oap mode arguments accept explicit stdio and specimen control" {
    var arg_error = OapArgError{};
    const parsed = try parseOapModeArgs(&[_][]const u8{ "--stdio", "--specimens" }, &arg_error);
    try std.testing.expect(parsed.answers_specimens);
}

test "oap mode arguments default to no configured model" {
    var arg_error = OapArgError{};
    const parsed = try parseOapModeArgs(&[_][]const u8{}, &arg_error);
    try std.testing.expect(parsed.default_model_id == null);
}

test "oap mode rejects unknown options, missing values, and positionals" {
    var unknown = OapArgError{};
    try std.testing.expectError(
        error.InvalidArgument,
        parseOapModeArgs(&[_][]const u8{"--unknown"}, &unknown),
    );
    try std.testing.expectEqualStrings("--unknown", unknown.unknown_option.?);

    var missing = OapArgError{};
    try std.testing.expectError(
        error.InvalidArgument,
        parseOapModeArgs(&[_][]const u8{"--model"}, &missing),
    );
    try std.testing.expectEqualStrings("--model", missing.missing_option_value.?);

    var followed = OapArgError{};
    try std.testing.expectError(
        error.InvalidArgument,
        parseOapModeArgs(&[_][]const u8{ "--model", "--other" }, &followed),
    );
    try std.testing.expectEqualStrings("--model", followed.missing_option_value.?);

    var positional = OapArgError{};
    try std.testing.expectError(
        error.InvalidArgument,
        parseOapModeArgs(&[_][]const u8{"write a haiku"}, &positional),
    );
    try std.testing.expectEqualStrings("write a haiku", positional.unexpected_positional.?);
}

test "serve agent takes --backend and its --config, and without --backend serves the built-in loop" {
    var arg_error = OapArgError{};
    const chosen = try parseOapModeArgs(&[_][]const u8{ "--stdio", "--backend", "claude", "--config", "oap-serve.json" }, &arg_error);
    try std.testing.expectEqualStrings("claude", chosen.backend.?);
    try std.testing.expectEqualStrings("oap-serve.json", chosen.config_path.?);

    const bare = try parseOapModeArgs(&[_][]const u8{ "--backend", "hermes" }, &arg_error);
    try std.testing.expectEqualStrings("hermes", bare.backend.?);
    try std.testing.expect(bare.config_path == null);

    const native = try parseOapModeArgs(&[_][]const u8{"--stdio"}, &arg_error);
    try std.testing.expect(native.backend == null);
}

test "a backend flag given twice, without a value, or beside a built-in loop flag is refused naming it" {
    const cases = [_]struct { args: []const []const u8, repeated: ?[]const u8 = null, missing: ?[]const u8 = null, conflict: ?[]const u8 = null }{
        .{ .args = &.{ "--backend", "claude", "--backend", "hermes" }, .repeated = "--backend" },
        .{ .args = &.{ "--backend", "claude", "--config", "a.json", "--config", "b.json" }, .repeated = "--config" },
        .{ .args = &.{"--backend"}, .missing = "--backend" },
        .{ .args = &.{ "--backend", "--stdio" }, .missing = "--backend" },
        .{ .args = &.{ "--backend", "claude", "--config" }, .missing = "--config" },
        .{ .args = &.{ "--config", "oap-serve.json" }, .conflict = "--config" },
        .{ .args = &.{ "--backend", "claude", "--model", "sonnet" }, .conflict = "--model" },
        .{ .args = &.{ "--backend", "claude", "--specimens" }, .conflict = "--specimens" },
    };
    for (cases) |case| {
        var arg_error = OapArgError{};
        try std.testing.expectError(error.InvalidArgument, parseOapModeArgs(case.args, &arg_error));
        if (case.repeated) |option| try std.testing.expectEqualStrings(option, arg_error.repeated_option.?);
        if (case.missing) |option| try std.testing.expectEqualStrings(option, arg_error.missing_option_value.?);
        if (case.conflict) |option| try std.testing.expectEqualStrings(option, arg_error.backend_conflict.?);
    }
}

const BackendRun = struct {
    allocator: std.mem.Allocator,
    name: []const u8,
    config_path: ?[]const u8,
    stdin_file: std.Io.File,
    stdout_file: std.Io.File,
    stderr_file: std.Io.File,
    err: ?anyerror = null,

    fn run(self: *BackendRun) void {
        runBackendMode(self.allocator, self.name, self.config_path, self.stdin_file, self.stdout_file, self.stderr_file) catch |err| {
            self.err = err;
        };
        compat.stdio.close(self.stdin_file);
        compat.stdio.close(self.stdout_file);
        compat.stdio.close(self.stderr_file);
    }
};

const BuiltinRun = struct {
    stdin_file: std.Io.File,
    stdout_file: std.Io.File,
    stderr_file: std.Io.File,
    err: ?anyerror = null,

    fn run(self: *BuiltinRun) void {
        runOapMode(std.heap.page_allocator, &.{}, self.stdin_file, self.stdout_file, self.stderr_file, false) catch |err| {
            self.err = err;
        };
        compat.stdio.close(self.stdin_file);
        compat.stdio.close(self.stdout_file);
        compat.stdio.close(self.stderr_file);
    }
};

fn readAllFrom(allocator: std.mem.Allocator, file: std.Io.File) ![]u8 {
    var collected = std.ArrayList(u8).empty;
    errdefer collected.deinit(allocator);
    var buffer: [4096]u8 = undefined;
    while (true) {
        const read = compat.stdio.read(file, &buffer) catch |err| switch (err) {
            error.EndOfStream => break,
            error.WouldBlock => continue,
            else => return err,
        };
        if (read == 0) break;
        try collected.appendSlice(allocator, buffer[0..read]);
    }
    return collected.toOwnedSlice(allocator);
}

test "the memory backend answers capabilities as the reference endpoint and exits clean at end of input" {
    const allocator = std.testing.allocator;
    const stdin_pipe = try compat.stdio.pipe();
    const stdout_pipe = try compat.stdio.pipe();
    const stderr_pipe = try compat.stdio.pipe();

    var runner = BackendRun{
        .allocator = allocator,
        .name = "memory",
        .config_path = null,
        .stdin_file = stdin_pipe[0],
        .stdout_file = stdout_pipe[1],
        .stderr_file = stderr_pipe[1],
    };
    const thread = try std.Thread.spawn(.{}, BackendRun.run, .{&runner});

    try compat.stdio.writeLine(stdin_pipe[1], "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"type\":\"capabilities.request\",\"id\":\"q1\",\"payload\":{}}");
    compat.stdio.close(stdin_pipe[1]);
    const written = try readAllFrom(allocator, stdout_pipe[0]);
    defer allocator.free(written);
    compat.stdio.close(stdout_pipe[0]);
    const complained = try readAllFrom(allocator, stderr_pipe[0]);
    defer allocator.free(complained);
    compat.stdio.close(stderr_pipe[0]);
    thread.join();

    try std.testing.expect(runner.err == null);
    try std.testing.expectEqual(@as(usize, 0), complained.len);
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, std.mem.trimEnd(u8, written, "\n"), .{});
    defer parsed.deinit();
    try std.testing.expectEqualStrings("q1", parsed.value.object.get("in_reply_to").?.string);
    try std.testing.expectEqualStrings("capabilities.response", parsed.value.object.get("type").?.string);
    try std.testing.expectEqualStrings(memory_adapter.capability_revision, parsed.value.object.get("capability_revision").?.string);
    try std.testing.expectEqualStrings(memory_adapter.endpoint_id, parsed.value.object.get("payload").?.object.get("endpoint").?.object.get("id").?.string);
}

fn refusedBackend(allocator: std.mem.Allocator, name: []const u8, config_path: ?[]const u8) ![]u8 {
    const stdin_pipe = try compat.stdio.pipe();
    const stdout_pipe = try compat.stdio.pipe();
    const stderr_pipe = try compat.stdio.pipe();
    var runner = BackendRun{
        .allocator = allocator,
        .name = name,
        .config_path = config_path,
        .stdin_file = stdin_pipe[0],
        .stdout_file = stdout_pipe[1],
        .stderr_file = stderr_pipe[1],
    };
    const thread = try std.Thread.spawn(.{}, BackendRun.run, .{&runner});
    compat.stdio.close(stdin_pipe[1]);
    const written = try readAllFrom(allocator, stdout_pipe[0]);
    defer allocator.free(written);
    compat.stdio.close(stdout_pipe[0]);
    const complained = try readAllFrom(allocator, stderr_pipe[0]);
    compat.stdio.close(stderr_pipe[0]);
    thread.join();
    errdefer allocator.free(complained);
    try std.testing.expectEqual(@as(?anyerror, error.BackendRefused), runner.err);
    try std.testing.expectEqual(@as(usize, 0), written.len);
    return complained;
}

test "a codex endpoint relays through this executable to the named socket, only a unix endpoint is accepted, and never beside an executable or args" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const stderr_pipe = try compat.stdio.pipe();
    defer compat.stdio.close(stderr_pipe[0]);
    var surface = hub_config_surface;
    surface.stderr = stderr_pipe[1];
    surface.arena = arena;
    var environ = std.process.Environ.Map.init(arena);
    const shared = try codexBackendConfig(surface, arena, .{ .name = "codexd", .kind = "codex", .endpoint = "unix:///tmp/codex.sock" }, &environ);
    try std.testing.expectEqualStrings("/tmp/codex.sock", shared.control_socket);
    try std.testing.expect(shared.executable.len > 0);
    try std.testing.expectEqual(@as(usize, 0), shared.args.len);
    try std.testing.expectError(error.BackendRefused, codexBackendConfig(surface, arena, .{ .name = "codexd", .kind = "codex", .endpoint = "ws://127.0.0.1:1" }, &environ));
    try std.testing.expectError(error.BackendRefused, codexBackendConfig(surface, arena, .{ .name = "codexd", .kind = "codex", .endpoint = "unix:///tmp/codex.sock", .executable = "/bin/codex" }, &environ));
    try std.testing.expectError(error.BackendRefused, codexBackendConfig(surface, arena, .{ .name = "codexd", .kind = "codex", .endpoint = "unix:///tmp/codex.sock", .args = &.{"-c"} }, &environ));
    compat.stdio.close(stderr_pipe[1]);
    const complained = try readAllFrom(std.testing.allocator, stderr_pipe[0]);
    defer std.testing.allocator.free(complained);
    try std.testing.expect(std.mem.indexOf(u8, complained, "unix://") != null);
}

fn storageHolding(allocator: std.mem.Allocator, id: []const u8, auth: oauth_storage.ProviderAuth) ?oauth_storage.AuthStorage {
    var storage = oauth_storage.AuthStorage{ .providers = std.StringHashMap(oauth_storage.ProviderAuth).init(allocator), .allocator = allocator };
    const key = allocator.dupe(u8, id) catch return null;
    storage.providers.put(key, auth) catch return null;
    return storage;
}

fn storedDeepseekKey(allocator: std.mem.Allocator) ?oauth_storage.AuthStorage {
    const key = allocator.dupe(u8, "ds-stored") catch return null;
    return storageHolding(allocator, "deepseek", .{ .api_key = key });
}

fn storedAnthropicLogin(allocator: std.mem.Allocator) ?oauth_storage.AuthStorage {
    const access = allocator.dupe(u8, "sk-ant-oat-login") catch return null;
    const refresh = allocator.dupe(u8, "refresh") catch return null;
    return storageHolding(allocator, "anthropic", .{ .oauth = .{ .access = access, .refresh = refresh, .expires = std.math.maxInt(i64) } });
}

fn noStoredCredential(allocator: std.mem.Allocator) ?oauth_storage.AuthStorage {
    _ = allocator;
    return null;
}

fn routedClaudeTestSurface(arena: std.mem.Allocator, stderr: std.Io.File) ConfigSurface {
    var surface = endpoint_config_surface;
    surface.stderr = stderr;
    surface.arena = arena;
    return surface;
}

test "a claude entry naming a catalog provider hands the child that row's endpoint and key through Claude Code's own settings, after the variables the entry lists" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const stderr_pipe = try compat.stdio.pipe();
    defer compat.stdio.close(stderr_pipe[0]);
    defer compat.stdio.close(stderr_pipe[1]);
    const surface = routedClaudeTestSurface(arena, stderr_pipe[1]);

    var environ = std.process.Environ.Map.init(arena);
    try environ.put("MINIMAX_API_KEY", "mm-env");
    try environ.put("ANTHROPIC_AUTH_TOKEN", "ambient-token");
    try environ.put("AWS_SECRET_ACCESS_KEY", "secret");

    const minimax = try claudeBackendConfig(surface, arena, .{ .name = "glm", .kind = "claude", .executable = "/bin/echo", .unrestricted_tools = true, .environment = &.{"HOME=/home/me"}, .model = "MiniMax-M2", .model_provider = "minimax-coding-plan" }, &environ);
    try std.testing.expectEqual(@as(usize, 3), minimax.backend.environment.len);
    try std.testing.expectEqualStrings("HOME=/home/me", minimax.backend.environment[0]);
    try std.testing.expectEqualStrings("ANTHROPIC_BASE_URL=https://api.minimax.io/anthropic", minimax.backend.environment[1]);
    try std.testing.expectEqualStrings("ANTHROPIC_API_KEY=mm-env", minimax.backend.environment[2]);
    try std.testing.expectEqualStrings("MiniMax-M2", minimax.backend.model);

    const stored = try routedClaudeEnvironment(surface, arena, .{ .name = "ds", .kind = "claude", .model_provider = "deepseek" }, &environ, storedDeepseekKey);
    try std.testing.expectEqual(@as(usize, 2), stored.len);
    try std.testing.expectEqualStrings("ANTHROPIC_BASE_URL=https://api.deepseek.com/anthropic", stored[0]);
    try std.testing.expectEqualStrings("ANTHROPIC_API_KEY=ds-stored", stored[1]);

    try environ.put("GLM_API_KEY", "glm-env");
    const zai = try routedClaudeEnvironment(surface, arena, .{ .name = "glm", .kind = "claude", .model_provider = "zai-coding-plan" }, &environ, noStoredCredential);
    try std.testing.expectEqualStrings("ANTHROPIC_BASE_URL=https://api.z.ai/api/anthropic", zai[0]);
    try std.testing.expectEqualStrings("ANTHROPIC_API_KEY=glm-env", zai[1]);

    const bearer = try routedClaudeEnvironment(surface, arena, .{ .name = "direct", .kind = "claude", .model_provider = "anthropic" }, &environ, noStoredCredential);
    try std.testing.expectEqualStrings("ANTHROPIC_BASE_URL=https://api.anthropic.com", bearer[0]);
    try std.testing.expectEqualStrings("ANTHROPIC_AUTH_TOKEN=ambient-token", bearer[1]);

    const unrouted = try claudeBackendConfig(surface, arena, .{ .name = "plain", .kind = "claude", .executable = "/bin/echo", .unrestricted_tools = true, .environment = &.{"HOME=/home/me"} }, &environ);
    try std.testing.expectEqual(@as(usize, 1), unrouted.backend.environment.len);
}

test "a deepseek entry routes the catalog endpoint and hub key to dsh after the entry environment" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var environ = std.process.Environ.Map.init(arena);
    try environ.put("OPENCODE_API_KEY", "go-env");

    var entry: adapter_config.AdapterEntry = .{
        .name = "ds",
        .kind = "deepseek",
        .executable = "/bin/echo",
        .working_directory = "/",
        .environment = &.{"DSH_HOME=/fixture"},
        .provider = "deepseek-official",
        .model = "deepseek-v4-pro",
        .model_provider = "opencode-go",
    };
    const config = try deepseekBackendConfig(hub_config_surface, arena, entry, &environ);
    try std.testing.expectEqual(@as(usize, 3), config.environment.len);
    try std.testing.expectEqualStrings("DSH_HOME=/fixture", config.environment[0]);
    try std.testing.expectEqualStrings("DEEPSEEK_BASE_URL=https://opencode.ai/inference/go", config.environment[1]);
    try std.testing.expectEqualStrings("DEEPSEEK_API_KEY=go-env", config.environment[2]);
    try std.testing.expectEqualStrings(entry.provider, config.provider);
    try std.testing.expectEqualStrings(entry.model, config.model);

    entry.model_provider = "";
    const unrouted = try deepseekBackendConfig(hub_config_surface, arena, entry, &environ);
    try std.testing.expectEqual(@as(usize, 1), unrouted.environment.len);
    try std.testing.expectEqualStrings(entry.environment[0], unrouted.environment[0]);
}

test "a claude entry naming a provider it cannot route to is refused by name before the child starts" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const stderr_pipe = try compat.stdio.pipe();
    defer compat.stdio.close(stderr_pipe[0]);
    const surface = routedClaudeTestSurface(arena, stderr_pipe[1]);
    var environ = std.process.Environ.Map.init(arena);
    try environ.put("OPENROUTER_API_KEY", "or-env");
    try environ.put("DEEPSEEK_API_KEY", "ds-env");

    try std.testing.expectError(error.BackendRefused, routedClaudeEnvironment(surface, arena, .{ .name = "a", .kind = "claude", .model_provider = "nonesuch" }, &environ, noStoredCredential));
    try std.testing.expectError(error.BackendRefused, routedClaudeEnvironment(surface, arena, .{ .name = "b", .kind = "claude", .model_provider = "openrouter" }, &environ, noStoredCredential));
    try std.testing.expectError(error.BackendRefused, routedClaudeEnvironment(surface, arena, .{ .name = "c", .kind = "claude", .environment = &.{"ANTHROPIC_BASE_URL=https://elsewhere.test"}, .model_provider = "deepseek" }, &environ, noStoredCredential));
    try std.testing.expectError(error.BackendRefused, routedClaudeEnvironment(surface, arena, .{ .name = "d", .kind = "claude", .model_provider = "minimax-coding-plan" }, &environ, noStoredCredential));
    try std.testing.expectError(error.BackendRefused, routedClaudeEnvironment(surface, arena, .{ .name = "e", .kind = "claude", .model_provider = "anthropic" }, &environ, storedAnthropicLogin));
    compat.stdio.close(stderr_pipe[1]);

    const complained = try readAllFrom(std.testing.allocator, stderr_pipe[0]);
    defer std.testing.allocator.free(complained);
    try std.testing.expectEqualStrings(
        "oxap serve agent: backend \"a\" names model_provider \"nonesuch\", which is no catalog provider\n" ++
            "oxap serve agent: backend \"b\" names model_provider \"openrouter\", which serves no anthropic-messages endpoint, the only wire Claude Code's provider settings reach\n" ++
            "oxap serve agent: backend \"c\" sets ANTHROPIC_BASE_URL in \"environment\", which model_provider sets; drop one\n" ++
            "oxap serve agent: backend \"d\" names model_provider \"minimax-coding-plan\", which has no credential; set MINIMAX_API_KEY or sign in with oxap\n" ++
            "oxap serve agent: backend \"e\" names model_provider \"anthropic\", whose credential is an OAuth login, which oxap does not hand to a harness; set an API key\n",
        complained,
    );
}

test "a codex entry naming a catalog provider points the child at that row's Responses endpoint through Codex's own -c settings, with the key only in the variable they name" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const stderr_pipe = try compat.stdio.pipe();
    defer compat.stdio.close(stderr_pipe[0]);
    defer compat.stdio.close(stderr_pipe[1]);
    const surface = routedClaudeTestSurface(arena, stderr_pipe[1]);
    var environ = std.process.Environ.Map.init(arena);
    try environ.put("OPENAI_API_KEY", "sk-env");

    const config = try codexBackendConfig(surface, arena, .{ .name = "gpt", .kind = "codex", .executable = "/bin/echo", .args = &.{"--enable-feature"}, .environment = &.{"HOME=/home/me"}, .model = "gpt-6.1-sol", .model_provider = "openai" }, &environ);
    const want_args = [_][]const u8{
        "--enable-feature",
        "-c",
        "model_provider=\"oapx-openai\"",
        "-c",
        "model_providers.oapx-openai.name=\"OpenAI\"",
        "-c",
        "model_providers.oapx-openai.base_url=\"https://api.openai.com/v1\"",
        "-c",
        "model_providers.oapx-openai.env_key=\"OXAP_PROVIDER_API_KEY\"",
        "-c",
        "model_providers.oapx-openai.wire_api=\"responses\"",
    };
    try std.testing.expectEqual(want_args.len, config.args.len);
    for (want_args, config.args) |want, got| try std.testing.expectEqualStrings(want, got);
    try std.testing.expectEqual(@as(usize, 2), config.environment.len);
    try std.testing.expectEqualStrings("HOME=/home/me", config.environment[0]);
    try std.testing.expectEqualStrings("OXAP_PROVIDER_API_KEY=sk-env", config.environment[1]);
    try std.testing.expectEqualStrings("gpt-6.1-sol", config.model);

    const unrouted = try codexBackendConfig(surface, arena, .{ .name = "plain", .kind = "codex", .executable = "/bin/echo", .environment = &.{"HOME=/home/me"} }, &environ);
    try std.testing.expectEqual(@as(usize, 0), unrouted.args.len);
    try std.testing.expectEqual(@as(usize, 1), unrouted.environment.len);
}

test "a codex entry naming a provider it cannot route to is refused by name before the child starts" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const stderr_pipe = try compat.stdio.pipe();
    defer compat.stdio.close(stderr_pipe[0]);
    var surface = hub_config_surface;
    surface.stderr = stderr_pipe[1];
    surface.arena = arena;
    var environ = std.process.Environ.Map.init(arena);
    try environ.put("DEEPSEEK_API_KEY", "ds-env");
    try environ.put("AZURE_OPENAI_API_KEY", "az-env");

    try std.testing.expectError(error.BackendRefused, routedCodex(surface, arena, .{ .name = "a", .kind = "codex", .model_provider = "deepseek" }, &environ, noStoredCredential));
    try std.testing.expectError(error.BackendRefused, routedCodex(surface, arena, .{ .name = "b", .kind = "codex", .model_provider = "azure" }, &environ, noStoredCredential));
    try std.testing.expectError(error.BackendRefused, routedCodex(surface, arena, .{ .name = "c", .kind = "codex", .environment = &.{"OXAP_PROVIDER_API_KEY=other"}, .model_provider = "openai" }, &environ, noStoredCredential));
    try std.testing.expectError(error.BackendRefused, routedCodex(surface, arena, .{ .name = "d", .kind = "codex", .model_provider = "openai" }, &environ, noStoredCredential));
    try std.testing.expectError(error.BackendRefused, codexBackendConfig(surface, arena, .{ .name = "e", .kind = "codex", .endpoint = "unix:///tmp/codex.sock", .model_provider = "openai" }, &environ));
    compat.stdio.close(stderr_pipe[1]);

    const complained = try readAllFrom(std.testing.allocator, stderr_pipe[0]);
    defer std.testing.allocator.free(complained);
    try std.testing.expectEqualStrings(
        "oxap serve: adapter \"a\" names model_provider \"deepseek\", which serves no openai-responses endpoint at a fixed address, the only wire Codex's provider settings reach\n" ++
            "oxap serve: adapter \"b\" names model_provider \"azure\", which serves no openai-responses endpoint at a fixed address, the only wire Codex's provider settings reach\n" ++
            "oxap serve: adapter \"c\" sets OXAP_PROVIDER_API_KEY in \"environment\", which model_provider sets; drop one\n" ++
            "oxap serve: adapter \"d\" names model_provider \"openai\", which has no credential; set OPENAI_API_KEY or sign in with oxap\n" ++
            "oxap serve: adapter \"e\" names an endpoint and a model_provider; a running app-server chose its provider when it started, so route the executable oxap spawns instead\n",
        complained,
    );
}

test "the hub's registry builds every entry a document names, and a child inherits only the variables its entry lists" {
    const allocator = std.testing.allocator;
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});
    defer complained_on.close(std.testing.io);

    var environ = std.process.Environ.Map.init(arena);
    try environ.put("HOME", "/home/me");
    try environ.put("AWS_SECRET_ACCESS_KEY", "secret");
    const document =
        "{\"adapters\":{" ++
        "\"claude\":{\"type\":\"claude\",\"executable\":\"/bin/echo\",\"allowed_tools\":[\"Read\"],\"environment\":[\"LITERAL=kept\",\"HOME\",\"UNSET_NAME\"]}," ++
        "\"memory\":{\"type\":\"memory\"}" ++
        "}}";
    var diagnostic = adapter_config.Diagnostic{};
    const file = try adapter_config.parse(arena, document, &environ, &diagnostic);
    try std.testing.expectEqual(@as(usize, 2), file.adapters.len);
    try std.testing.expectEqualStrings("claude", file.adapters[0].name);
    try std.testing.expectEqualStrings("memory", file.adapters[1].name);

    var registry = AgentRegistry{ .allocator = allocator, .environ = &environ, .surface = withSurface(hub_config_surface, arena, complained_on) };
    defer registry.deinit();
    const claude = try AgentRegistry.build(&registry, arena, file.adapter("claude").?);
    const claude_adapter_instance: *claude_adapter.Adapter = @ptrCast(@alignCast(claude.ptr));
    const inherited = claude_adapter_instance.config.backend.environment;
    try std.testing.expectEqual(@as(usize, 2), inherited.len);
    try std.testing.expectEqualStrings("LITERAL=kept", inherited[0]);
    try std.testing.expectEqualStrings("HOME=/home/me", inherited[1]);
    var refusal = adapter_contract.Refusal{};
    const claude_descriptor = try claude.probe(&refusal);
    try std.testing.expect(claude_descriptor.capability_revision.len > 0);

    const memory = try AgentRegistry.build(&registry, arena, file.adapter("memory").?);
    const memory_descriptor = try memory.probe(&refusal);
    try std.testing.expectEqualStrings("reference.memory", memory_descriptor.endpoint.id);
}

fn firstRunId(arena: std.mem.Allocator, tagged: bool) ![]const u8 {
    const allocator = std.testing.allocator;
    var environ = std.process.Environ.Map.init(arena);
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});
    defer complained_on.close(std.testing.io);
    var ids = adapter_contract.TaggedIds.init(idTag());
    var registry = AgentRegistry{ .allocator = allocator, .environ = &environ, .surface = withSurface(hub_config_surface, arena, complained_on), .ids = if (tagged) &ids else null };
    defer registry.deinit();
    const served = try AgentRegistry.build(&registry, arena, .{ .name = "memory", .kind = "memory" });
    var core = hub.Hub.init(allocator, wallClockNanoseconds, .{});
    defer core.deinit();
    try core.register("memory", served);
    _ = try core.open(arena, "memory", .{ .session_id = "s" });
    const messages = try arena.dupe(oap_types.Message, &.{.{ .role = .user, .content = .{ .text = "x" } }});
    const request = oap_types.MessageSubmitRequest{ .session_id = "s", .messages = messages, .delivery = .auto };
    const admitted = try core.submit(arena, "s", &request, "");
    const run_id = try arena.dupe(u8, admitted.run_id.?);
    const sweep = core.closeSessions();
    try std.testing.expectEqual(@as(usize, 1), sweep.closed);
    return run_id;
}

fn isRunId(id: []const u8, tagged: bool) bool {
    var parts = std.mem.splitScalar(u8, id, '-');
    if (!std.mem.eql(u8, parts.next() orelse return false, "run")) return false;
    if (tagged) {
        const tag = parts.next() orelse return false;
        if (tag.len != 8) return false;
        for (tag) |char| if (!std.ascii.isDigit(char) and !(char >= 'a' and char <= 'f')) return false;
    }
    const number = parts.next() orelse return false;
    _ = std.fmt.parseInt(u64, number, 10) catch return false;
    return parts.next() == null;
}

test "a registry given tagged ids mints tagged run ids per start and one without keeps them plain" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const before = try firstRunId(arena, true);
    const after = try firstRunId(arena, true);
    try std.testing.expect(isRunId(before, true));
    try std.testing.expect(isRunId(after, true));
    try std.testing.expect(!std.mem.eql(u8, before, after));
    try std.testing.expect(isRunId(try firstRunId(arena, false), false));
}

test "a stdio hub's shutdown announcement passes through the credential redaction its envelopes do" {
    const allocator = std.testing.allocator;
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var written_to = try tmp.dir.createFile(std.testing.io, "stdout", .{});
    defer written_to.close(std.testing.io);
    var redactions: RouteRedactions = .{};
    try redactions.keys.append(arena, .{ .variable = "OXAP_TEST_KEY", .value = "secret-session" });
    var served = memory_adapter.Adapter.init(allocator);
    defer served.deinit();
    var core = hub.Hub.init(allocator, wallClockNanoseconds, .{});
    defer core.deinit();
    try core.register("memory", served.adapter());
    var sink = StdoutSink{ .file = written_to, .io = std.testing.io, .redactions = &redactions, .json = true };
    var frontend = try hub_stdio.Frontend.init(allocator, &core, .{ .context = &sink, .write = StdoutSink.write }, .{});
    defer frontend.deinit();
    _ = try core.open(arena, "memory", .{ .session_id = "secret-session" });
    try frontend.handleLine("{\"id\":1,\"op\":\"events\",\"session_id\":\"secret-session\"}");
    const messages = try arena.dupe(oap_types.Message, &.{.{ .role = .user, .content = .{ .text = "x" } }});
    const running = oap_types.MessageSubmitRequest{ .session_id = "secret-session", .messages = messages, .delivery = .auto };
    _ = try core.submit(arena, "secret-session", &running, "");
    const queued = oap_types.MessageSubmitRequest{ .session_id = "secret-session", .messages = messages, .delivery = .queue };
    _ = try core.submit(arena, "secret-session", &queued, "");
    try frontend.handleLine("{\"id\":2,\"op\":\"shutdown\",\"request\":{\"mode\":\"graceful\"}}");

    const written = try tmp.dir.readFileAlloc(std.testing.io, "stdout", allocator, .limited(1 << 20));
    defer allocator.free(written);
    var announced: usize = 0;
    var lines = std.mem.splitScalar(u8, written, '\n');
    while (lines.next()) |line| {
        if (std.mem.indexOf(u8, line, "endpoint.shutdown.started") == null) continue;
        announced += 1;
        try std.testing.expect(std.mem.indexOf(u8, line, "secret-session") == null);
        const value = try std.json.parseFromSliceLeaky(std.json.Value, arena, line, .{});
        try std.testing.expectEqualStrings("OXAP_TEST_KEY", value.object.get("session_id").?.string);
        const lost = value.object.get("envelope").?.object.get("payload").?.object.get("lost").?.array.items;
        try std.testing.expectEqual(@as(usize, 1), lost.len);
        try std.testing.expectEqualStrings("OXAP_TEST_KEY", lost[0].object.get("session_id").?.string);
    }
    try std.testing.expectEqual(@as(usize, 1), announced);
}

test "the hub's registry refuses an entry of a type it does not know, naming the entry and the type" {
    const allocator = std.testing.allocator;
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});

    var environ = std.process.Environ.Map.init(arena);
    var diagnostic = adapter_config.Diagnostic{};
    const file = try adapter_config.parse(arena, "{\"adapters\":{\"ghost\":{\"type\":\"ghost\"}}}", &environ, &diagnostic);
    var registry = AgentRegistry{ .allocator = allocator, .environ = &environ, .surface = withSurface(hub_config_surface, arena, complained_on) };
    defer registry.deinit();
    try std.testing.expectError(error.Unavailable, AgentRegistry.build(&registry, arena, file.adapter("ghost").?));
    complained_on.close(std.testing.io);
    const complained = try tmp.dir.readFileAlloc(std.testing.io, "stderr", allocator, .limited(4096));
    defer allocator.free(complained);
    try std.testing.expectEqualStrings("oxap serve: adapter \"ghost\" is of type \"ghost\", which oxap does not know; it serves claude, codex, pi, acp, hermes, deepseek, opencode, memory and oapx\n", complained);
}

test "the hub's registry reports a known adapter's own requirement once, not as an unknown type" {
    const allocator = std.testing.allocator;
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});

    var environ = std.process.Environ.Map.init(arena);
    var diagnostic = adapter_config.Diagnostic{};
    const file = try adapter_config.parse(arena, "{\"adapters\":{\"a\":{\"type\":\"opencode\"}}}", &environ, &diagnostic);
    var registry = AgentRegistry{ .allocator = allocator, .environ = &environ, .surface = withSurface(hub_config_surface, arena, complained_on) };
    defer registry.deinit();
    try std.testing.expectError(error.Unavailable, AgentRegistry.build(&registry, arena, file.adapter("a").?));
    complained_on.close(std.testing.io);
    const complained = try tmp.dir.readFileAlloc(std.testing.io, "stderr", allocator, .limited(4096));
    defer allocator.free(complained);
    try std.testing.expectEqualStrings("oxap serve: adapter \"a\" starts an OpenCode server, which logs under $HOME, and HOME is not set\n", complained);
}

test "two entries of one type are two adapters, each with its own executable" {
    const allocator = std.testing.allocator;
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});
    defer complained_on.close(std.testing.io);

    var environ = std.process.Environ.Map.init(arena);
    const document =
        "{\"adapters\":{" ++
        "\"first\":{\"type\":\"claude\",\"executable\":\"/bin/one\",\"unrestricted_tools\":true,\"environment\":[\"LITERAL=first\"]}," ++
        "\"second\":{\"type\":\"claude\",\"executable\":\"/bin/two\",\"unrestricted_tools\":true,\"environment\":[\"LITERAL=second\"]}" ++
        "}}";
    var diagnostic = adapter_config.Diagnostic{};
    const file = try adapter_config.parse(arena, document, &environ, &diagnostic);
    var registry = AgentRegistry{ .allocator = allocator, .environ = &environ, .surface = withSurface(hub_config_surface, arena, complained_on) };
    defer registry.deinit();

    const first = try AgentRegistry.build(&registry, arena, file.adapter("first").?);
    const second = try AgentRegistry.build(&registry, arena, file.adapter("second").?);
    try std.testing.expect(first.ptr != second.ptr);
    const first_claude: *claude_adapter.Adapter = @ptrCast(@alignCast(first.ptr));
    const second_claude: *claude_adapter.Adapter = @ptrCast(@alignCast(second.ptr));
    try std.testing.expectEqualStrings("/bin/one", first_claude.config.backend.executable);
    try std.testing.expectEqualStrings("/bin/two", second_claude.config.backend.executable);
    try std.testing.expectEqualStrings("LITERAL=first", first_claude.config.backend.environment[0]);
    try std.testing.expectEqualStrings("LITERAL=second", second_claude.config.backend.environment[0]);
}

test "naming one pack twice, however it is spelled, loads one pack" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    try tmp.dir.createDir(std.testing.io, "pack", .default_dir);
    try tmp.dir.writeFile(std.testing.io, .{
        .sub_path = "pack/pack.json",
        .data = "{\"id\":\"com.example.note\",\"version\":\"1.0.0\",\"schemas\":[\"note.schema.json\"],\"envelope_types\":[{\"type\":\"com.example.note.thing\",\"role\":\"event\",\"schema\":\"note.schema.json#/$defs/thing\"}],\"gates\":[{\"type\":\"com.example.note.thing\",\"ungated\":true}]}",
    });
    try tmp.dir.writeFile(std.testing.io, .{
        .sub_path = "pack/note.schema.json",
        .data = "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"$defs\":{\"thing\":{\"type\":\"object\",\"required\":[\"type\",\"id\",\"payload\"],\"properties\":{\"type\":{\"const\":\"com.example.note.thing\"},\"id\":{\"type\":\"string\"},\"payload\":{\"type\":\"object\"}}}}}",
    });
    try tmp.dir.writeFile(std.testing.io, .{
        .sub_path = "trace.json",
        .data = "[{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"type\":\"com.example.note.thing\",\"id\":\"n1\",\"payload\":{}}]",
    });
    const cwd = try std.process.currentPathAlloc(std.testing.io, allocator);
    defer allocator.free(cwd);
    const base = try std.fmt.allocPrint(allocator, "{s}/.zig-cache/tmp/{s}", .{ cwd[0..], tmp.sub_path[0..] });
    defer allocator.free(base);
    const pack = try std.fmt.allocPrint(allocator, "{s}/pack", .{base});
    defer allocator.free(pack);
    const trace = try std.fmt.allocPrint(allocator, "{s}/trace.json", .{base});
    defer allocator.free(trace);
    const trailing = try std.fmt.allocPrint(allocator, "{s}/", .{pack});
    defer allocator.free(trailing);
    const dotted = try std.fmt.allocPrint(allocator, "{s}/./pack", .{base});
    defer allocator.free(dotted);

    const rounds = [_][]const []const u8{
        &.{pack},
        &.{ pack, pack },
        &.{ pack, trailing },
        &.{ dotted, pack },
        &.{ pack, trailing, dotted, pack },
    };
    for (rounds, 0..) |named, round| {
        var args = std.ArrayList([]const u8).empty;
        defer args.deinit(allocator);
        for (named) |dir| {
            try args.append(allocator, "--pack");
            try args.append(allocator, dir);
        }
        try args.append(allocator, "--format=json");
        try args.append(allocator, trace);
        const name = try std.fmt.allocPrint(allocator, "out{d}", .{round});
        defer allocator.free(name);
        var out = try tmp.dir.createFile(std.testing.io, name, .{});
        var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});
        _ = try runValidate(allocator, args.items, out, complained_on);
        out.close(std.testing.io);
        complained_on.close(std.testing.io);
        const judged = try tmp.dir.readFileAlloc(std.testing.io, name, allocator, .limited(1 << 20));
        defer allocator.free(judged);
        try std.testing.expect(std.mem.indexOf(u8, judged, "schema_invalid") == null);
    }
}

test "validate says the pack load checks are not the ones goap runs" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    try tmp.dir.createDir(std.testing.io, "pack", .default_dir);
    try tmp.dir.writeFile(std.testing.io, .{
        .sub_path = "pack/pack.json",
        .data = "{\"id\":\"com.example.note\",\"version\":\"1.0.0\"}",
    });
    var out = try tmp.dir.createFile(std.testing.io, "stdout", .{});
    var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});
    const dir = try tmp.dir.realPathFileAlloc(std.testing.io, "pack", allocator);
    defer allocator.free(dir);
    _ = try runValidate(allocator, &.{ "--pack", dir, "--format=json", "t.json" }, out, complained_on);
    out.close(std.testing.io);
    complained_on.close(std.testing.io);
    const said = try tmp.dir.readFileAlloc(std.testing.io, "stderr", allocator, .limited(4096));
    defer allocator.free(said);
    try std.testing.expect(std.mem.startsWith(u8, said, partial_load_note));
}

test "validate names the pack directory that would not load, and judges no trace" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var out = try tmp.dir.createFile(std.testing.io, "stdout", .{});
    var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});
    try std.testing.expectError(error.Unavailable, runValidate(allocator, &.{ "--pack", "storage", "t.json" }, out, complained_on));
    out.close(std.testing.io);
    complained_on.close(std.testing.io);
    const complained = try tmp.dir.readFileAlloc(std.testing.io, "stderr", allocator, .limited(4096));
    defer allocator.free(complained);
    const said = try tmp.dir.readFileAlloc(std.testing.io, "stdout", allocator, .limited(4096));
    defer allocator.free(said);
    try std.testing.expect(std.mem.indexOf(u8, complained, "oxap validate: --pack: unavailable: storage did not load as a pack:") != null);
    try std.testing.expect(said.len == 0);
}

test "validate refuses a flag it has never heard of, by the name it was given" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var out = try tmp.dir.createFile(std.testing.io, "stdout", .{});
    var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});
    try std.testing.expectError(error.Unavailable, runValidate(allocator, &.{"--bogus"}, out, complained_on));
    out.close(std.testing.io);
    complained_on.close(std.testing.io);
    const complained = try tmp.dir.readFileAlloc(std.testing.io, "stderr", allocator, .limited(4096));
    defer allocator.free(complained);
    try std.testing.expectEqualStrings("oxap validate: --bogus: unavailable: oxap validate does not carry this flag\n", complained);
}

test "validate names the goap flag it is refusing rather than a generic one" {
    try std.testing.expectEqualStrings("the override is not carried; a trace declaring the profile routes itself, in #367", validateFlagRefusal("--provider").?);
}

test "validate still takes a path, and every flag it does carry" {
    try std.testing.expect(validateFlagRefusal("fixtures/manifest.json") == null);
    try std.testing.expect(validateFlagRefusal("manifest.json") == null);
    try std.testing.expect(validateFlagRefusal("--format") == null);
    try std.testing.expect(validateFlagRefusal("-format") == null);
    try std.testing.expect(validateFlagRefusal("--format=json") == null);
    try std.testing.expect(validateFlagRefusal("--mode") == null);
    try std.testing.expect(validateFlagRefusal("-mode") == null);
    try std.testing.expect(validateFlagRefusal("--mode=tolerant") == null);
    try std.testing.expect(validateFlagRefusal("--pack") == null);
    try std.testing.expect(validateFlagRefusal("-pack") == null);
    try std.testing.expect(validateFlagRefusal("--pack=./p") == null);
}

test "a mode oapx does not carry is refused by name, and never read as a path" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var out = try tmp.dir.createFile(std.testing.io, "stdout", .{});
    var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});
    try std.testing.expectError(error.UnsupportedMode, runValidate(allocator, &.{ "--mode", "lenient", "t.json" }, out, complained_on));
    try std.testing.expectError(error.UnsupportedMode, runValidate(allocator, &.{ "--mode=lenient", "t.json" }, out, complained_on));
    try std.testing.expectError(error.UnsupportedMode, runValidate(allocator, &.{"--mode"}, out, complained_on));
    out.close(std.testing.io);
    complained_on.close(std.testing.io);
    const complained = try tmp.dir.readFileAlloc(std.testing.io, "stderr", allocator, .limited(4096));
    defer allocator.free(complained);
    try std.testing.expect(std.mem.indexOf(u8, complained, "unreadable") == null);
    try std.testing.expect(std.mem.indexOf(u8, complained, "lenient") == null);
    try std.testing.expect(std.mem.indexOf(u8, complained, "t.json") == null);
}

test "unavailable names the surface it was called for" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    var complained_on = try tmp.dir.createFile(std.testing.io, "stderr", .{});
    try std.testing.expectError(error.Unavailable, unavailable(complained_on, "serve", "--addr", "the HTTP and SSE transport lands with #388"));
    complained_on.close(std.testing.io);
    const complained = try tmp.dir.readFileAlloc(std.testing.io, "stderr", allocator, .limited(4096));
    defer allocator.free(complained);
    try std.testing.expectEqualStrings("oxap serve: --addr: unavailable: the HTTP and SSE transport lands with #388\n", complained);
}

test "a backend oapx does not know, or a --config entry it cannot serve, is refused on stderr before any request is read" {
    const allocator = std.testing.allocator;
    const unknown = try refusedBackend(allocator, "nonesuch", null);
    defer allocator.free(unknown);
    try std.testing.expectEqualStrings("oxap serve agent: backend \"nonesuch\" is of type \"nonesuch\", which oxap does not know; it serves claude, codex, pi, acp, hermes, deepseek, opencode, memory and oapx\n", unknown);

    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    try tmp.dir.writeFile(std.testing.io, .{ .sub_path = "oap-serve.json", .data = "{\"adapters\":{\"work\":{\"type\":\"claude\",\"executable\":\"/bin/sh\"}}}" });
    const cwd = try std.process.currentPathAlloc(std.testing.io, allocator);
    defer allocator.free(cwd);
    const path = try std.fs.path.join(allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..], "oap-serve.json" });
    defer allocator.free(path);

    const unstated = try refusedBackend(allocator, "work", path);
    defer allocator.free(unstated);
    try std.testing.expectEqualStrings("oxap serve agent: config: adapter \"work\": state its tool posture: set \"allowed_tools\" to the tools the child may use, or \"unrestricted_tools\": true to give it the harness default\n", unstated);

    const absent = try refusedBackend(allocator, "other", path);
    defer allocator.free(absent);
    try std.testing.expect(std.mem.endsWith(u8, absent, "names no adapter \"other\"\n"));

    try tmp.dir.writeFile(std.testing.io, .{ .sub_path = "oap-serve.json", .data = "{\"adapters\":{\"typo\":{\"type\":\"claude\",\"executble\":\"/bin/sh\"}}}" });
    const misspelt = try refusedBackend(allocator, "typo", path);
    defer allocator.free(misspelt);
    try std.testing.expect(std.mem.endsWith(u8, misspelt, "config: adapter \"typo\": unknown field \"executble\"\n"));
}

test "every provider the oap endpoint advertises accepts an inference" {
    const allocator = std.testing.allocator;

    var server = oap_provider_server.Server.init(allocator, .{
        .capability_revision = VERSION,
        .grant_channel = .unsupported,
        .accepts_inference = true,
        .resolves_own_credentials = true,
    });
    defer server.deinit();

    try populateOapProviderCatalog(allocator, &server);
    try std.testing.expect(server.providers.items.len > 0);
    try std.testing.expectEqual(server.providers.items.len, server.models.items.len);

    for (server.models.items, 0..) |entry, index| {
        const payload = try std.fmt.allocPrint(
            allocator,
            "{{\"model_ref\":\"{s}\",\"messages\":[{{\"role\":\"user\",\"content\":\"hi\"}}]}}",
            .{entry.model_ref},
        );
        defer allocator.free(payload);

        const line = try std.fmt.allocPrint(
            allocator,
            "{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"{s}\",\"type\":\"inference.create.request\",\"id\":\"q{d}\",\"payload\":{s}}}",
            .{ oap_provider_types.PROFILE, index, payload },
        );
        defer allocator.free(line);
        try server.handleLine(line);

        const outbound = server.popOutbound() orelse return error.TestExpectedOutbound;
        defer allocator.free(outbound);

        var parsed = try std.json.parseFromSlice(std.json.Value, allocator, outbound, .{});
        defer parsed.deinit();

        const response_payload = parsed.value.object.get("payload").?.object;
        const accepted = response_payload.get("accepted").?.bool;
        if (!accepted) {
            const message = response_payload.get("error").?.object.get("message").?.string;
            std.debug.print("\n{s} refused at create: {s}\n", .{ entry.model_ref, message });
        }
        try std.testing.expect(accepted);
    }
}

test "a failed start releases the inference it could not run" {
    const allocator = std.testing.allocator;

    var registry = api_registry.ApiRegistry.init(allocator);
    defer registry.deinit();

    var server = oap_provider_server.Server.init(allocator, .{
        .capability_revision = VERSION,
        .grant_channel = .unsupported,
        .accepts_inference = true,
        .resolves_own_credentials = true,
    });
    defer server.deinit();

    try populateOapProviderCatalog(allocator, &server);

    var running = std.ArrayList(RunningOapInference).empty;
    defer running.deinit(allocator);

    const entry = server.models.items[0];
    const line = try std.fmt.allocPrint(
        allocator,
        "{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"{s}\",\"type\":\"inference.create.request\",\"id\":\"q1\",\"payload\":{{\"model_ref\":\"{s}\",\"messages\":[{{\"role\":\"user\",\"content\":\"hi\"}}]}}}}",
        .{ oap_provider_types.PROFILE, entry.model_ref },
    );
    defer allocator.free(line);
    try server.handleLine(line);
    while (server.popOutbound()) |out| allocator.free(out);

    try std.testing.expectEqual(@as(usize, 1), server.active.items.len);
    const inference_id = try allocator.dupe(u8, server.active.items[0].id);
    defer allocator.free(inference_id);

    try startOapInference(allocator, &registry, &server, &running, inference_id, &.{});

    try std.testing.expectEqual(@as(usize, 0), running.items.len);
    if (server.active.items.len != 0) {
        std.debug.print(
            "\na failed start left {d} inference(s) in server.active\n",
            .{server.active.items.len},
        );
        return error.FailedStartLeakedInference;
    }
    while (server.popOutbound()) |out| allocator.free(out);
}

fn settleTestInference(
    allocator: std.mem.Allocator,
    server: *oap_provider_server.Server,
    cancel_first: bool,
    failure: []const u8,
) !oap_provider_types.ErrorCode {
    var running = std.ArrayList(RunningOapInference).empty;
    defer {
        for (running.items) |*entry| entry.deinit(allocator);
        running.deinit(allocator);
    }
    const stream = try runSilentTestInference(allocator, server, &running);
    if (cancel_first) server.active.items[0].cancel_requested = true;
    stream.completeWithError(failure);

    _ = try pumpOapInferences(allocator, server, &running, 0);
    const out = server.popOutbound() orelse return error.TestExpectedOutbound;
    defer allocator.free(out);
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, out, .{});
    defer parsed.deinit();
    const code = parsed.value.object.get("payload").?.object.get("error").?.object.get("code").?.string;
    return oap_provider_types.ErrorCode.parse(code).?;
}

test "a cancelled inference settles as aborted and a failed one does not" {
    const allocator = std.testing.allocator;

    var cancelled_server = oap_provider_server.Server.init(allocator, .{ .accepts_inference = true, .resolves_own_credentials = true });
    defer cancelled_server.deinit();
    try populateOapProviderCatalog(allocator, &cancelled_server);
    const cancelled_code = try settleTestInference(allocator, &cancelled_server, true, "request cancelled");
    try std.testing.expectEqual(oap_provider_types.ErrorCode.aborted, cancelled_code);
    try std.testing.expectEqual(oap_provider_types.ErrorAction.accept, cancelled_code.action());

    var failed_server = oap_provider_server.Server.init(allocator, .{ .accepts_inference = true, .resolves_own_credentials = true });
    defer failed_server.deinit();
    try populateOapProviderCatalog(allocator, &failed_server);
    const failed_code = try settleTestInference(allocator, &failed_server, false, "request cancelled");
    try std.testing.expectEqual(oap_provider_types.ErrorCode.provider_unavailable, failed_code);
    try std.testing.expectEqual(oap_provider_types.ErrorAction.retry, failed_code.action());
}

fn runSilentTestInference(
    allocator: std.mem.Allocator,
    server: *oap_provider_server.Server,
    running: *std.ArrayList(RunningOapInference),
) !*event_stream.AssistantMessageStream {
    const line =
        "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"" ++ oap_provider_types.PROFILE ++
        "\",\"type\":\"inference.create.request\",\"id\":\"q1\",\"payload\":{\"model_ref\":\"ollama/other:ollama-chat@llama3\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}}";
    try server.handleLine(line);
    while (server.popOutbound()) |out| allocator.free(out);

    const inference_id = try allocator.dupe(u8, server.active.items[0].id);
    errdefer allocator.free(inference_id);
    var model = try ai_types.cloneModel(allocator, .{
        .id = "m",
        .name = "m",
        .api = "ollama",
        .provider = "ollama",
        .base_url = "",
        .reasoning = false,
        .input = &.{},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 1,
        .max_tokens = 1,
    });
    errdefer model.deinit(allocator);
    const cancelled = try allocator.create(std.atomic.Value(bool));
    errdefer allocator.destroy(cancelled);
    cancelled.* = std.atomic.Value(bool).init(false);
    const stream = try allocator.create(event_stream.AssistantMessageStream);
    errdefer allocator.destroy(stream);
    stream.* = event_stream.AssistantMessageStream.init(allocator);

    try running.append(allocator, .{
        .inference_id = inference_id,
        .stream = stream,
        .context = .{ .messages = &.{} },
        .model = model,
        .cancelled = cancelled,
        .last_progress_ms = compat.time.nowMillis(),
    });
    return stream;
}

test "a cancel settles an inference as aborted while its provider stays silent" {
    const allocator = std.testing.allocator;
    var server = oap_provider_server.Server.init(allocator, .{ .accepts_inference = true, .resolves_own_credentials = true });
    defer server.deinit();
    try populateOapProviderCatalog(allocator, &server);
    var running = std.ArrayList(RunningOapInference).empty;
    defer {
        for (running.items) |*entry| entry.deinit(allocator);
        running.deinit(allocator);
    }

    const stream = try runSilentTestInference(allocator, &server, &running);
    const cancel = try std.fmt.allocPrint(
        allocator,
        "{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"{s}\",\"type\":\"inference.cancel.request\",\"id\":\"x1\",\"inference_id\":\"{s}\",\"payload\":{{}}}}",
        .{ oap_provider_types.PROFILE, running.items[0].inference_id },
    );
    defer allocator.free(cancel);
    try server.handleLine(cancel);
    while (server.popOutbound()) |out| allocator.free(out);

    _ = try pumpOapInferences(allocator, &server, &running, 0);
    const failed = server.popOutbound() orelse return error.TestExpectedOutbound;
    defer allocator.free(failed);
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, failed, .{});
    defer parsed.deinit();
    try std.testing.expectEqualStrings("inference.failed", parsed.value.object.get("type").?.string);
    try std.testing.expectEqualStrings("aborted", parsed.value.object.get("payload").?.object.get("error").?.object.get("code").?.string);

    stream.completeWithError("request cancelled");
    _ = try pumpOapInferences(allocator, &server, &running, 0);
    try std.testing.expectEqual(@as(usize, 0), running.items.len);
    try std.testing.expectEqual(@as(usize, 0), server.active.items.len);
    try std.testing.expect(server.popOutbound() == null);
}

test "an inference the provider refuses with HTTP 401 settles as a refused credential, which is not retried" {
    const allocator = std.testing.allocator;
    var server = oap_provider_server.Server.init(allocator, .{ .accepts_inference = true, .resolves_own_credentials = true });
    defer server.deinit();
    try populateOapProviderCatalog(allocator, &server);
    const code = try settleTestInference(allocator, &server, false, "ollama request failed: HTTP 401");
    try std.testing.expectEqual(oap_provider_types.ErrorCode.credential_rejected, code);
    try std.testing.expectEqual(oap_provider_types.ErrorAction.authenticate, code.action());
}

test "the host drops a granted secret when the grant passes its expiry" {
    const allocator = std.testing.allocator;

    var server = oap_provider_server.Server.init(allocator, .{
        .capability_revision = VERSION,
        .grant_channel = .out_of_band,
        .accepts_inference = true,
        .resolves_own_credentials = false,
        .profile_revision = OAP_PROVIDER_PROFILE_REVISION,
        .default_grant_ttl_ms = 1_000,
    });
    defer server.deinit();
    try populateOapProviderCatalog(allocator, &server);

    var channels = std.ArrayList(OapGrantChannel).empty;
    defer {
        for (channels.items) |*entry| entry.deinit(allocator);
        channels.deinit(allocator);
    }
    var granted = std.ArrayList(OapGrantedValue).empty;
    defer {
        for (granted.items) |*entry| entry.deinit(allocator);
        granted.deinit(allocator);
    }
    var ordinal: u64 = 78000;

    const request =
        "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"" ++ oap_provider_types.PROFILE ++
        "\",\"type\":\"provider.credential.grant.request\",\"id\":\"g1\",\"payload\":{\"provider_id\":\"anthropic\",\"nonce\":\"n-exp\"}}";
    try server.handleLine(request);

    try std.testing.expect(try announceOapGrants(allocator, &server, &channels, &ordinal));
    const announced = server.popOutbound() orelse return error.TestExpectedOutbound;
    defer allocator.free(announced);
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, announced, .{});
    defer parsed.deinit();
    const channel_path = parsed.value.object.get("payload").?.object.get("channel").?.string;

    try oap_provider_grant_channel.connectAndWrite(channel_path, "n-exp\nsk-expiring-secret");

    var rounds: usize = 0;
    while (rounds < 200 and granted.items.len == 0) : (rounds += 1) {
        _ = try pumpOapGrants(allocator, &server, &channels, &granted, compat.time.nowMillis());
    }
    try std.testing.expectEqual(@as(usize, 1), granted.items.len);
    try std.testing.expectEqualStrings("sk-expiring-secret", granted.items[0].value);
    try std.testing.expect(server.holdsGrant(granted.items[0].reference));

    _ = try pumpOapGrants(allocator, &server, &channels, &granted, compat.time.nowMillis() + 60_000);

    try std.testing.expectEqual(@as(usize, 0), granted.items.len);
    try std.testing.expectEqual(@as(usize, 0), server.grants.items.len);
}

test "a granted credential crosses the side channel and reaches the inference" {
    const allocator = std.testing.allocator;

    var server = oap_provider_server.Server.init(allocator, .{
        .capability_revision = VERSION,
        .grant_channel = .out_of_band,
        .accepts_inference = true,
        .resolves_own_credentials = false,
        .profile_revision = OAP_PROVIDER_PROFILE_REVISION,
    });
    defer server.deinit();
    try populateOapProviderCatalog(allocator, &server);

    var channels = std.ArrayList(OapGrantChannel).empty;
    defer {
        for (channels.items) |*entry| entry.deinit(allocator);
        channels.deinit(allocator);
    }
    var granted = std.ArrayList(OapGrantedValue).empty;
    defer {
        for (granted.items) |*entry| entry.deinit(allocator);
        granted.deinit(allocator);
    }
    var ordinal: u64 = 77000;

    const request =
        "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"" ++ oap_provider_types.PROFILE ++
        "\",\"type\":\"provider.credential.grant.request\",\"id\":\"g1\",\"payload\":{\"provider_id\":\"anthropic\",\"nonce\":\"n-123\"}}";
    try server.handleLine(request);

    try std.testing.expect(try announceOapGrants(allocator, &server, &channels, &ordinal));
    try std.testing.expectEqual(@as(usize, 1), channels.items.len);

    const announced = server.popOutbound() orelse return error.TestExpectedOutbound;
    defer allocator.free(announced);
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, announced, .{});
    defer parsed.deinit();
    const channel_path = parsed.value.object.get("payload").?.object.get("channel").?.string;

    try oap_provider_grant_channel.connectAndWrite(channel_path, "n-123\nsk-granted-secret");

    var rounds: usize = 0;
    while (rounds < 200 and granted.items.len == 0) : (rounds += 1) {
        _ = try pumpOapGrants(allocator, &server, &channels, &granted, compat.time.nowMillis());
    }

    try std.testing.expectEqual(@as(usize, 1), granted.items.len);
    try std.testing.expectEqualStrings("sk-granted-secret", granted.items[0].value);
    try std.testing.expectEqual(@as(usize, 0), channels.items.len);

    const reference = granted.items[0].reference;
    try std.testing.expectEqualStrings("sk-granted-secret", grantedValueFor(granted.items, reference) orelse "");
    try std.testing.expect(grantedValueFor(granted.items, "grant:nobody:0") == null);

    const create = try std.fmt.allocPrint(
        allocator,
        "{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"{s}\",\"type\":\"inference.create.request\",\"id\":\"q1\",\"payload\":{{\"model_ref\":\"anthropic/anthropic-messages@claude-sonnet-4-5\",\"messages\":[{{\"role\":\"user\",\"content\":\"hi\"}}],\"credential_ref\":\"{s}\"}}}}",
        .{ oap_provider_types.PROFILE, reference },
    );
    defer allocator.free(create);
    try server.handleLine(create);

    const response = server.popOutbound() orelse return error.TestExpectedOutbound;
    defer allocator.free(response);
    var decoded = try std.json.parseFromSlice(std.json.Value, allocator, response, .{});
    defer decoded.deinit();
    try std.testing.expect(decoded.value.object.get("payload").?.object.get("accepted").?.bool);

    const inference_id = server.active.items[0].id;
    try std.testing.expectEqualStrings(reference, server.active.items[0].credential_ref.?);
    _ = inference_id;
}

test "a descriptor claims the carry round trip only where the provider declares reasoning" {
    const allocator = std.testing.allocator;

    var server = oap_provider_server.Server.init(allocator, .{
        .capability_revision = VERSION,
        .grant_channel = .unsupported,
        .accepts_inference = true,
        .resolves_own_credentials = true,
    });
    defer server.deinit();

    try populateOapProviderCatalog(allocator, &server);
    try std.testing.expect(server.providers.items.len > 0);

    var claimed: usize = 0;
    for (server.providers.items) |descriptor| {
        if (!descriptor.round_trips_carry) continue;
        claimed += 1;
        var declares_reasoning = false;
        for (oap_test_served_models) |model| {
            if (!std.mem.eql(u8, model.provider, descriptor.id)) continue;
            declares_reasoning = declares_reasoning or model.reasoning;
        }
        if (!declares_reasoning) {
            std.debug.print(
                "\n{s} claims a carry round trip without declaring reasoning\n",
                .{descriptor.id},
            );
            return error.CarryRoundTripOverClaimed;
        }
    }
    try std.testing.expect(claimed > 0);
}

test "the signature lookup finds a carry only on the block that carries one" {
    const content = [_]ai_types.AssistantContent{
        .{ .text = .{ .text = "answer" } },
        .{ .thinking = .{ .thinking = "weighing", .thinking_signature = "sig-abc" } },
    };
    const partial = ai_types.AssistantMessage{
        .content = &content,
        .api = "anthropic-messages",
        .provider = "anthropic",
        .model = "m",
        .usage = .{},
        .stop_reason = .stop,
        .timestamp = 0,
    };

    try std.testing.expect(oap_provider_runtime.thinkingSignature(partial, 0) == null);
    const signature = oap_provider_runtime.thinkingSignature(partial, 1) orelse return error.TestExpectedSignature;
    try std.testing.expectEqualStrings("sig-abc", signature);
    try std.testing.expect(oap_provider_runtime.thinkingSignature(partial, 7) == null);
}

fn buildContextUnderFailure(allocator: std.mem.Allocator, source: []const oap_types.Message) !void {
    var context = try buildOapInferenceContext(allocator, source, .{
        .provider = "anthropic",
        .api = "anthropic-messages",
        .model_id = "claude-sonnet-4-5",
    });
    context.deinit(allocator);
}

test "building an inference context leaks nothing and frees nothing twice under allocation failure" {
    var parts = [_]oap_types.ContentPart{
        .{ .reasoning = .{ .text = "prior thinking", .carry = "SIG-MARKER" } },
        .{ .text = "spoken" },
        .{ .tool_call = .{
            .tool_call_id = "c1",
            .name = "search",
            .arguments_json = "{}",
            .carry = "TOOL-SIG",
        } },
    };
    const source = [_]oap_types.Message{
        .{ .role = .system, .content = .{ .text = "be brief" } },
        .{ .role = .user, .content = .{ .text = "first question" } },
        .{ .role = .assistant, .content = .{ .parts = parts[0..] } },
        .{ .role = .user, .content = .{ .text = "second question" } },
    };

    try std.testing.checkAllAllocationFailures(
        std.testing.allocator,
        buildContextUnderFailure,
        .{source[0..]},
    );
}

test "a replayed carry survives the transform that feeds the provider" {
    const allocator = std.testing.allocator;

    var parts = [_]oap_types.ContentPart{
        .{ .reasoning = .{ .text = "prior thinking", .carry = "SIG-MARKER" } },
        .{ .text = "prior answer" },
    };
    const source = [_]oap_types.Message{
        .{ .role = .assistant, .content = .{ .parts = parts[0..] } },
    };

    var context = try buildOapInferenceContext(allocator, source[0..], .{
        .provider = "anthropic",
        .api = "anthropic-messages",
        .model_id = "claude-sonnet-4-5",
    });
    defer context.deinit(allocator);

    var transformed = try pre_transform.preTransform(allocator, context.messages, .{
        .target_api = "anthropic-messages",
        .target_provider = "anthropic",
        .target_model_id = "claude-sonnet-4-5",
        .max_tool_id_len = 64,
        .insert_synthetic_results = true,
        .tools = null,
        .is_oauth = false,
    });
    defer transformed.deinit();

    const content = transformed.messages[0].assistant.content;
    try std.testing.expect(content[0] == .thinking);
    try std.testing.expectEqualStrings("SIG-MARKER", content[0].thinking.thinking_signature orelse "");
}

test "the inbound half puts a replayed carry back on the block it belongs to" {
    const allocator = std.testing.allocator;

    var parts = [_]oap_types.ContentPart{
        .{ .reasoning = .{ .text = "first", .carry = "sig-one" } },
        .{ .text = "spoken" },
        .{ .reasoning = .{ .text = "second", .carry = "sig-two" } },
    };
    const messages = [_]oap_types.Message{
        .{ .role = .assistant, .content = .{ .parts = parts[0..] } },
    };

    var context = try buildOapInferenceContext(allocator, messages[0..], .{
        .provider = "anthropic",
        .api = "anthropic-messages",
        .model_id = "m",
    });
    defer context.deinit(allocator);

    try std.testing.expectEqual(@as(usize, 1), context.messages.len);
    const content = context.messages[0].assistant.content;
    try std.testing.expectEqual(@as(usize, 3), content.len);

    try std.testing.expectEqualStrings("sig-one", content[0].thinking.thinking_signature orelse "");
    try std.testing.expectEqualStrings("first", content[0].thinking.thinking);
    try std.testing.expect(content[1] == .text);
    try std.testing.expectEqualStrings("sig-two", content[2].thinking.thinking_signature orelse "");
    try std.testing.expectEqualStrings("second", content[2].thinking.thinking);
}

test "reasoning options reach the stream options and the model declares reasoning" {
    const allocator = std.testing.allocator;

    var options: ai_types.StreamOptions = .{};
    applyOapReasoning(&options, .{ .enabled = true, .budget_tokens = 2048, .effort = null });
    try std.testing.expect(options.thinking_enabled);
    try std.testing.expectEqual(@as(?u32, 2048), options.thinking_budget_tokens);

    const served = oap_test_served_models[0];
    try std.testing.expect(served.reasoning);

    var model = try buildOapInferenceModel(allocator, served, .none);
    defer model.deinit(allocator);
    try std.testing.expect(model.reasoning);
}

test "a served model on an overridden row carries the override's base, headers and version, and withholds the stored key" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();
    const served = oap_test_served_models[1];
    var headers = [_]ai_types.HeaderPair{.{ .name = @constCast("X-Tenant"), .value = @constCast("acme") }};
    const lookup = auth_resolver.OverrideLookup{ .endpoint = .{ .base_url = @constCast("https://proxy.example/v1"), .forwards_credential = false, .carries_version = true, .headers = &headers } };

    var model = try buildOapInferenceModel(allocator, served, lookup);
    defer model.deinit(allocator);
    try std.testing.expectEqualStrings("https://proxy.example/v1", model.base_url);
    try std.testing.expectEqual(@as(?bool, true), model.carries_version);
    try std.testing.expectEqualStrings("X-Tenant", model.headers.?[0].name);
    try std.testing.expect(auth_resolver.storedCredentialWithheld(allocator, lookup, served.provider, model.base_url));
    try std.testing.expect(model.credential_withheld);

    var forwarding = lookup;
    forwarding.endpoint.forwards_credential = true;
    try std.testing.expect(!auth_resolver.storedCredentialWithheld(allocator, forwarding, served.provider, model.base_url));
}

test "describe names a draft revision that identifies a state rather than a stream" {
    const allocator = std.testing.allocator;

    const streams = [_][]const u8{ "main", "master", "HEAD", "head", "latest", "trunk", "drafts/main" };
    for (streams) |stream| {
        if (std.ascii.eqlIgnoreCase(OAP_PROVIDER_PROFILE_REVISION, stream)) {
            std.debug.print(
                "\nprofile_revision is \"{s}\", which names a stream and not a state\n",
                .{OAP_PROVIDER_PROFILE_REVISION},
            );
            return error.ProfileRevisionNamesAStream;
        }
    }
    try std.testing.expect(OAP_PROVIDER_PROFILE_REVISION.len > 0);

    var server = oap_provider_server.Server.init(allocator, .{
        .capability_revision = VERSION,
        .grant_channel = .unsupported,
        .accepts_inference = true,
        .resolves_own_credentials = true,
        .profile_revision = OAP_PROVIDER_PROFILE_REVISION,
    });
    defer server.deinit();

    const line =
        "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"" ++ oap_provider_types.PROFILE ++
        "\",\"type\":\"provider.describe.request\",\"id\":\"q1\",\"payload\":{}}";
    try server.handleLine(line);

    const outbound = server.popOutbound() orelse return error.TestExpectedOutbound;
    defer allocator.free(outbound);

    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, outbound, .{});
    defer parsed.deinit();

    const published = parsed.value.object.get("payload").?.object.get("profile_revision").?.string;
    try std.testing.expectEqualStrings(OAP_PROVIDER_PROFILE_REVISION, published);
}

fn populateCatalogUnderFailure(allocator: std.mem.Allocator) !void {
    var server = oap_provider_server.Server.init(allocator, .{
        .capability_revision = VERSION,
        .grant_channel = .unsupported,
        .accepts_inference = true,
        .resolves_own_credentials = true,
    });
    defer server.deinit();
    try populateOapProviderCatalog(allocator, &server);
}

test "populating the oap catalogue leaks nothing when an allocation fails" {
    try std.testing.checkAllAllocationFailures(
        std.testing.allocator,
        populateCatalogUnderFailure,
        .{},
    );
}

test "every capability the oap endpoint implements is advertised and honoured" {
    const allocator = std.testing.allocator;

    inline for (@typeInfo(oap_provider_types.SnapshotPolicy).@"enum".field_names) |name| {
        const policy = @field(oap_provider_types.SnapshotPolicy, name);
        var implemented = false;
        for (oap_provider_server.IMPLEMENTED_SNAPSHOT_POLICIES) |candidate| {
            if (candidate == policy) implemented = true;
        }
        try std.testing.expect(implemented);
    }

    var server = oap_provider_server.Server.init(allocator, .{
        .capability_revision = VERSION,
        .grant_channel = .unsupported,
        .accepts_inference = true,
        .resolves_own_credentials = true,
    });
    defer server.deinit();

    try populateOapProviderCatalog(allocator, &server);
    try std.testing.expect(server.providers.items.len > 0);

    for (server.providers.items) |descriptor| {
        try std.testing.expectEqual(oap_provider_server.IMPLEMENTS_SYNC, descriptor.answers_sync);
        try std.testing.expectEqual(
            oap_provider_server.IMPLEMENTED_SNAPSHOT_POLICIES.len,
            descriptor.snapshot_policies.len,
        );
    }

    var counter: usize = 0;
    for (server.models.items) |entry| {
        for (oap_provider_server.IMPLEMENTED_SNAPSHOT_POLICIES) |policy| {
            counter += 1;
            const payload = try std.fmt.allocPrint(
                allocator,
                "{{\"model_ref\":\"{s}\",\"messages\":[{{\"role\":\"user\",\"content\":\"hi\"}}],\"include_snapshot\":\"{s}\"}}",
                .{ entry.model_ref, @tagName(policy) },
            );
            defer allocator.free(payload);

            const line = try std.fmt.allocPrint(
                allocator,
                "{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"{s}\",\"type\":\"inference.create.request\",\"id\":\"s{d}\",\"payload\":{s}}}",
                .{ oap_provider_types.PROFILE, counter, payload },
            );
            defer allocator.free(line);
            try server.handleLine(line);

            const outbound = server.popOutbound() orelse return error.TestExpectedOutbound;
            defer allocator.free(outbound);

            var parsed = try std.json.parseFromSlice(std.json.Value, allocator, outbound, .{});
            defer parsed.deinit();

            const response_payload = parsed.value.object.get("payload").?.object;
            if (!response_payload.get("accepted").?.bool) {
                const message = response_payload.get("error").?.object.get("message").?.string;
                std.debug.print(
                    "\n{s} refused include_snapshot={s}: {s}\n",
                    .{ entry.model_ref, @tagName(policy), message },
                );
                return error.AdvertisedPolicyRefused;
            }

            const honoured = response_payload.get("honoured").?.object.get("include_snapshot").?.string;
            if (!std.mem.eql(u8, honoured, @tagName(policy))) {
                std.debug.print(
                    "\n{s} downgraded include_snapshot={s} to {s}\n",
                    .{ entry.model_ref, @tagName(policy), honoured },
                );
                return error.AdvertisedPolicyDowngraded;
            }
        }
    }
}

test "the oap descriptors state compatibility facts only where makai asserts them" {
    const silent = oapProviderCompatibility("openai", .{});
    try std.testing.expect(silent.isEmpty());

    const asserted = oapProviderCompatibility("openai", .{ .openai_proxy = true });
    try std.testing.expect(!asserted.isEmpty());
    try std.testing.expectEqual(@as(?bool, true), asserted.supports_store);
    try std.testing.expectEqual(@as(?bool, true), asserted.supports_developer_role);
    try std.testing.expectEqual(@as(?bool, true), asserted.supports_reasoning_effort);
    try std.testing.expect(asserted.max_tokens_field.? == .max_completion_tokens);

    const anthropic = oapProviderCompatibility("anthropic", .{ .anthropic_proxy = true });
    try std.testing.expectEqual(@as(?bool, true), anthropic.cache_ttl_control);

    const unasserted_anthropic = oapProviderCompatibility("anthropic", .{ .openai_proxy = true });
    try std.testing.expect(unasserted_anthropic.isEmpty());
}

test "serve names a role, and the role is a noun rather than a flag" {
    try std.testing.expectEqual(ServeRole.agent, serveRole("agent").?);
    try std.testing.expectEqual(ServeRole.provider, serveRole("provider").?);
    try std.testing.expect(serveRole("--agent") == null);
    try std.testing.expect(serveRole("Agent") == null);
    try std.testing.expect(serveRole("endpoint") == null);
    try std.testing.expect(serveRole("") == null);
    try std.testing.expect(isCombinedServeRole("agent,provider"));
    try std.testing.expect(isCombinedServeRole("provider,agent"));
    try std.testing.expect(!isCombinedServeRole("agent,agent"));
}

test "combined stdio drains queued input after reader reports EOF" {
    var stream = transport.ByteStream.init(std.testing.allocator);
    defer stream.deinit();
    try stream.push(.{ .data = "last request", .owned = false });
    stream.complete({});
    try std.testing.expect(!oapInputDrained(&stream));
    var chunk = stream.poll().?;
    chunk.deinit(std.testing.allocator);
    try std.testing.expect(oapInputDrained(&stream));
}

test "combined stdio dispatches only the provider profile to the provider handler" {
    const allocator = std.testing.allocator;
    try std.testing.expect(try isProviderOapLine(
        allocator,
        "{\"protocol\":\"oxap\",\"profile\":\"oxap.model-provider-core\",\"type\":\"provider.describe.request\",\"id\":\"q1\",\"payload\":{}}",
    ));
    try std.testing.expect(!try isProviderOapLine(
        allocator,
        "{\"protocol\":\"oxap\",\"profile\":\"oxap.agent-control-core\",\"type\":\"capabilities.request\",\"id\":\"q2\",\"payload\":{}}",
    ));
    try std.testing.expect(!try isProviderOapLine(allocator, "{broken"));
}

test "combined stdio dispatches a retired request naming the provider profile in either spelling to the provider handler" {
    const allocator = std.testing.allocator;
    try std.testing.expect(try isProviderOapLine(
        allocator,
        "{\"protocol\":\"open-agent-protocol\",\"version\":\"0.1\",\"profile\":\"open-agent-protocol.model-provider-core\",\"type\":\"provider.describe.request\",\"id\":\"q1\",\"payload\":{}}",
    ));
    try std.testing.expect(try isProviderOapLine(
        allocator,
        "{\"protocol\":\"open-agent-protocol\",\"version\":\"0.1\",\"profile\":\"oxap.model-provider-core\",\"type\":\"provider.describe.request\",\"id\":\"q2\",\"payload\":{}}",
    ));
    try std.testing.expect(!try isProviderOapLine(
        allocator,
        "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"open-agent-protocol.model-provider-core\",\"type\":\"provider.describe.request\",\"id\":\"q3\",\"payload\":{}}",
    ));
    try std.testing.expect(!try isProviderOapLine(
        allocator,
        "{\"protocol\":\"open-agent-protocol\",\"version\":\"0.1\",\"profile\":\"open-agent-protocol.agent-control-core\",\"type\":\"capabilities.request\",\"id\":\"q4\",\"payload\":{}}",
    ));
}

fn diagnosedCodes(allocator: std.mem.Allocator, trace: []const u8, out: *std.ArrayList([]const u8)) !void {
    var judge = try validator.Validator.init(allocator, .{ .io = std.testing.io });
    defer judge.deinit();
    var found = std.ArrayList(ValidateFinding).empty;
    defer freeFindings(allocator, &found);
    try validateTrace(allocator, &judge, trace, &found);
    for (found.items) |finding| try out.append(allocator, try allocator.dupe(u8, finding.code));
}

fn judgedFindings(allocator: std.mem.Allocator, trace: []const u8, out: *std.ArrayList(ValidateFinding)) !void {
    var judge = try validator.Validator.init(allocator, .{ .io = std.testing.io });
    defer judge.deinit();
    try validateTrace(allocator, &judge, trace, out);
}

test "validate accepts a trace the validator judges clean" {
    const allocator = std.testing.allocator;
    const trace =
        \\[
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"capabilities.request","id":"capq","payload":{}},
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"capabilities.response","id":"capr","in_reply_to":"capq","capability_revision":"v1","payload":{"endpoint":{"id":"agent"},"features":{"session.open":{"level":"native"}}}}
        \\]
    ;
    var codes = std.ArrayList([]const u8).empty;
    defer {
        for (codes.items) |code| allocator.free(code);
        codes.deinit(allocator);
    }
    try diagnosedCodes(allocator, trace, &codes);
    try std.testing.expectEqual(@as(usize, 0), codes.items.len);
}

test "validate reports the code a run event before its start earns" {
    const allocator = std.testing.allocator;
    const trace =
        \\[
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"session.message.submit.request","id":"submit","session_id":"s1","payload":{"session_id":"s1","messages":[{"role":"user","content":"go"}],"delivery":"auto"}},
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"session.message.submit.response","id":"admit","in_reply_to":"submit","session_id":"s1","payload":{"session_id":"s1","accepted":true,"submission_id":"sub1","requested_delivery":"auto","effective_delivery":"queue","admission":"queued","run_id":"r1","status":"queued"}},
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"content.delta","id":"delta","session_id":"s1","run_id":"r1","sequence":1,"payload":{"session_id":"s1","run_id":"r1","message_id":"m1","part":{"type":"text","text":"pre"}}}
        \\]
    ;
    var codes = std.ArrayList([]const u8).empty;
    defer {
        for (codes.items) |code| allocator.free(code);
        codes.deinit(allocator);
    }
    try diagnosedCodes(allocator, trace, &codes);
    var named_missing_start = false;
    var named_missing_terminal = false;
    for (codes.items) |code| {
        if (std.mem.eql(u8, code, semantic.code_missing_run_started)) named_missing_start = true;
        if (std.mem.eql(u8, code, semantic.code_missing_run_terminal)) named_missing_terminal = true;
    }
    try std.testing.expect(named_missing_start);
    try std.testing.expect(named_missing_terminal);
}

const ndjson_first = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"type\":\"capabilities.request\",\"id\":\"q1\",\"payload\":{}}";
const ndjson_repeating = "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"type\":\"capabilities.request\",\"id\":\"q2\",\"id\":\"q3\",\"payload\":{}}";

test "validate judges a lone object as a one-envelope trace on line 1" {
    const allocator = std.testing.allocator;
    var found = std.ArrayList(ValidateFinding).empty;
    defer freeFindings(allocator, &found);
    try judgedFindings(allocator, "{}", &found);
    try std.testing.expectEqual(@as(usize, 1), found.items.len);
    try std.testing.expectEqual(ValidatePhase.schema, found.items[0].phase);
    try std.testing.expectEqualStrings("schema_invalid", found.items[0].code);
    try std.testing.expectEqual(@as(usize, 0), found.items[0].index);
    try std.testing.expectEqual(@as(usize, 1), found.items[0].line);
}

test "an empty, blank or bracketed-empty trace has no envelopes and nothing to refuse" {
    const allocator = std.testing.allocator;
    for ([_][]const u8{ "", " \n\t\n", "[]" }) |source| {
        var found = std.ArrayList(ValidateFinding).empty;
        defer freeFindings(allocator, &found);
        try judgedFindings(allocator, source, &found);
        try std.testing.expectEqual(@as(usize, 0), found.items.len);
    }
}

test "a newline-delimited trace counts blank lines and names the envelope a repeated key spoils" {
    const allocator = std.testing.allocator;
    var found = std.ArrayList(ValidateFinding).empty;
    defer freeFindings(allocator, &found);
    try judgedFindings(allocator, ndjson_first ++ "\n\n" ++ ndjson_repeating ++ "\n", &found);
    try std.testing.expectEqual(@as(usize, 1), found.items.len);
    try std.testing.expectEqual(ValidatePhase.decode, found.items[0].phase);
    try std.testing.expectEqualStrings("duplicate_key", found.items[0].code);
    try std.testing.expectEqual(@as(usize, 1), found.items[0].index);
    try std.testing.expectEqual(@as(usize, 3), found.items[0].line);
}

test "a newline-delimited line that does not parse refuses the trace at that line" {
    const allocator = std.testing.allocator;
    var found = std.ArrayList(ValidateFinding).empty;
    defer freeFindings(allocator, &found);
    try judgedFindings(allocator, ndjson_first ++ "\n{\"broken\n" ++ ndjson_first ++ "\n", &found);
    try std.testing.expectEqual(@as(usize, 1), found.items.len);
    try std.testing.expectEqual(ValidatePhase.decode, found.items[0].phase);
    try std.testing.expectEqualStrings("malformed_json", found.items[0].code);
    try std.testing.expectEqual(@as(usize, 1), found.items[0].index);
    try std.testing.expectEqual(@as(usize, 2), found.items[0].line);
}

test "validate judges a provider trace with the provider machine, not the agent one" {
    const allocator = std.testing.allocator;
    const trace =
        \\[
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.model-provider-core","type":"inference.started","id":"e1","inference_id":"i1","sequence":1,"payload":{"model_ref":"anthropic/anthropic-messages@claude","started_at_ms":1}},
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.model-provider-core","type":"inference.part.ended","id":"n0","inference_id":"i1","sequence":2,"payload":{"part_index":0,"part_kind":"text","text":"hello"}},
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.model-provider-core","type":"inference.completed","id":"t1","inference_id":"i1","sequence":3,"payload":{"stop_reason":"stop","message":{"role":"assistant","content":[{"type":"text","text":"hello"}]},"usage":{"input_tokens":7,"output_tokens":3}}},
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.model-provider-core","type":"inference.part.delta","id":"late","inference_id":"i1","sequence":4,"payload":{"part_index":0,"delta":"more"}}
        \\]
    ;
    var codes = std.ArrayList([]const u8).empty;
    defer {
        for (codes.items) |code| allocator.free(code);
        codes.deinit(allocator);
    }
    try diagnosedCodes(allocator, trace, &codes);
    try std.testing.expect(codes.items.len != 0);
}

test "validate refuses an envelope the schema refuses before any semantic rule runs" {
    const allocator = std.testing.allocator;
    const trace =
        \\[
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"capabilities.request","payload":{}},
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"content.delta","id":"delta","session_id":"s1","run_id":"r1","sequence":1,"payload":{"session_id":"s1","run_id":"r1","message_id":"m1","part":{"type":"text","text":"pre"}}}
        \\]
    ;
    var found = std.ArrayList(ValidateFinding).empty;
    defer freeFindings(allocator, &found);
    try judgedFindings(allocator, trace, &found);
    try std.testing.expectEqual(@as(usize, 1), found.items.len);
    try std.testing.expectEqual(ValidatePhase.schema, found.items[0].phase);
    try std.testing.expectEqualStrings("schema_invalid", found.items[0].code);
    try std.testing.expectEqual(@as(usize, 0), found.items[0].index);
}

test "validate refuses a repeated key at decode, naming the envelope that repeats it" {
    const allocator = std.testing.allocator;
    const trace =
        \\[
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"capabilities.request","id":"q1","payload":{}},
        \\  {"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"capabilities.request","id":"q2","id":"q3","payload":{}}
        \\]
    ;
    var found = std.ArrayList(ValidateFinding).empty;
    defer freeFindings(allocator, &found);
    try judgedFindings(allocator, trace, &found);
    try std.testing.expectEqual(@as(usize, 1), found.items.len);
    try std.testing.expectEqual(ValidatePhase.decode, found.items[0].phase);
    try std.testing.expectEqualStrings("duplicate_key", found.items[0].code);
    try std.testing.expectEqual(@as(usize, 1), found.items[0].index);
}

test "validate reports malformed JSON as a decode finding" {
    const allocator = std.testing.allocator;
    var found = std.ArrayList(ValidateFinding).empty;
    defer freeFindings(allocator, &found);
    try judgedFindings(allocator, "[{\"protocol\":", &found);
    try std.testing.expectEqual(@as(usize, 1), found.items.len);
    try std.testing.expectEqual(ValidatePhase.decode, found.items[0].phase);
    try std.testing.expectEqualStrings("malformed_json", found.items[0].code);
}

test "a pass names its semantic rules as partial" {
    const allocator = std.testing.allocator;
    var out = std.ArrayList(u8).empty;
    defer out.deinit(allocator);
    try writeHumanReport(&out, allocator, "trace.json", .{ .judged = &.{} });
    try std.testing.expectEqualStrings("PASS trace.json (" ++ partial_semantic_note ++ ")\n", out.items);
}

test "a JSON report names the phase of each finding and never claims completeness" {
    const allocator = std.testing.allocator;
    var findings = [_]ValidateFinding{.{ .phase = .schema, .code = "schema_invalid", .index = 2 }};
    var out = std.ArrayList(u8).empty;
    defer out.deinit(allocator);
    try writeJsonReport(&out, allocator, "trace.json", .{ .judged = &findings });
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, out.items, .{});
    defer parsed.deinit();
    const report = parsed.value.object;
    try std.testing.expectEqualStrings("trace.json", report.get("file").?.string);
    try std.testing.expect(!report.get("valid").?.bool);
    try std.testing.expect(!report.get("complete").?.bool);
    const diagnostic = report.get("diagnostics").?.array.items[0].object;
    try std.testing.expectEqualStrings("schema", diagnostic.get("phase").?.string);
    try std.testing.expectEqualStrings("schema_invalid", diagnostic.get("code").?.string);
    try std.testing.expectEqual(@as(i64, 2), diagnostic.get("index").?.integer);
}

test "a SIGTERM shuts the idle served backend down gracefully, saying so on stderr, and exits clean" {
    if (@import("builtin").os.tag == .windows) return error.SkipZigTest;
    const allocator = std.testing.allocator;
    const stdin_pipe = try compat.stdio.pipe();
    const stdout_pipe = try compat.stdio.pipe();
    const stderr_pipe = try compat.stdio.pipe();
    endpoint_signals.install() catch {};
    defer endpoint_signals.reset();

    var runner = BackendRun{
        .allocator = std.heap.page_allocator,
        .name = "memory",
        .config_path = null,
        .stdin_file = stdin_pipe[0],
        .stdout_file = stdout_pipe[1],
        .stderr_file = stderr_pipe[1],
    };
    const thread = try std.Thread.spawn(.{}, BackendRun.run, .{&runner});
    try compat.stdio.writeLine(stdin_pipe[1], "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"type\":\"capabilities.request\",\"id\":\"q1\",\"payload\":{}}");
    try std.posix.raise(std.posix.SIG.TERM);
    const written = try readAllFrom(allocator, stdout_pipe[0]);
    defer allocator.free(written);
    compat.stdio.close(stdout_pipe[0]);
    const complained = try readAllFrom(allocator, stderr_pipe[0]);
    defer allocator.free(complained);
    compat.stdio.close(stderr_pipe[0]);
    thread.join();
    compat.stdio.close(stdin_pipe[1]);

    try std.testing.expect(runner.err == null);
    try std.testing.expectEqualStrings(IDLE_GRACEFUL_NOTICE, complained);
}

test "a SIGTERM shuts the idle built-in agent loop down gracefully after its answer is out, saying so on stderr" {
    if (@import("builtin").os.tag == .windows) return error.SkipZigTest;
    const allocator = std.testing.allocator;
    const stdin_pipe = try compat.stdio.pipe();
    const stdout_pipe = try compat.stdio.pipe();
    const stderr_pipe = try compat.stdio.pipe();
    defer endpoint_signals.reset();

    var runner = BuiltinRun{ .stdin_file = stdin_pipe[0], .stdout_file = stdout_pipe[1], .stderr_file = stderr_pipe[1] };
    const thread = try std.Thread.spawn(.{}, BuiltinRun.run, .{&runner});
    try compat.stdio.writeLine(stdin_pipe[1], "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"type\":\"capabilities.request\",\"id\":\"q1\",\"payload\":{}}");
    var first: [1]u8 = undefined;
    try std.testing.expectEqual(@as(usize, 1), try compat.stdio.read(stdout_pipe[0], &first));
    try std.posix.raise(std.posix.SIG.TERM);
    const rest = try readAllFrom(allocator, stdout_pipe[0]);
    defer allocator.free(rest);
    compat.stdio.close(stdout_pipe[0]);
    const complained = try readAllFrom(allocator, stderr_pipe[0]);
    defer allocator.free(complained);
    compat.stdio.close(stderr_pipe[0]);
    thread.join();
    compat.stdio.close(stdin_pipe[1]);

    try std.testing.expect(runner.err == null);
    try std.testing.expect(std.mem.indexOf(u8, rest, "\"capabilities.response\"") != null);
    try std.testing.expectEqualStrings(IDLE_GRACEFUL_NOTICE, complained);
}

const IDLE_GRACEFUL_NOTICE = "oxap: shutting down gracefully; still active: none; 0 queued run(s) lost; signal again to force\n";

test "the built-in agent loop stops once its unread stdout passes the stall bound, saying why" {
    if (@import("builtin").os.tag == .windows) return error.SkipZigTest;
    const allocator = std.testing.allocator;
    const stdin_pipe = try compat.stdio.pipe();
    const stdout_pipe = try compat.stdio.pipe();
    const stderr_pipe = try compat.stdio.pipe();
    const bound = backend_write_stall_ns;
    backend_write_stall_ns = 300 * std.time.ns_per_ms;
    defer backend_write_stall_ns = bound;

    var runner = BuiltinRun{ .stdin_file = stdin_pipe[0], .stdout_file = stdout_pipe[1], .stderr_file = stderr_pipe[1] };
    const thread = try std.Thread.spawn(.{}, BuiltinRun.run, .{&runner});
    var sent: usize = 0;
    while (sent < 400) : (sent += 1) {
        compat.stdio.writeLine(stdin_pipe[1], "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"type\":\"capabilities.request\",\"id\":\"q1\",\"payload\":{}}") catch break;
    }
    const complained = try readAllFrom(allocator, stderr_pipe[0]);
    defer allocator.free(complained);
    compat.stdio.close(stderr_pipe[0]);
    thread.join();
    compat.stdio.close(stdout_pipe[0]);
    compat.stdio.close(stdin_pipe[1]);

    try std.testing.expectEqual(@as(?anyerror, error.OutputStalled), runner.err);
    try std.testing.expectEqualStrings(OUTPUT_STALLED_MESSAGE, complained);
}

test "a served backend whose stdout nobody reads stops once the stall bound passes, saying why" {
    if (@import("builtin").os.tag == .windows) return error.SkipZigTest;
    const allocator = std.testing.allocator;
    const stdin_pipe = try compat.stdio.pipe();
    const stdout_pipe = try compat.stdio.pipe();
    const stderr_pipe = try compat.stdio.pipe();
    const bound = backend_write_stall_ns;
    backend_write_stall_ns = 300 * std.time.ns_per_ms;
    defer backend_write_stall_ns = bound;

    var runner = BackendRun{
        .allocator = std.heap.page_allocator,
        .name = "memory",
        .config_path = null,
        .stdin_file = stdin_pipe[0],
        .stdout_file = stdout_pipe[1],
        .stderr_file = stderr_pipe[1],
    };
    const thread = try std.Thread.spawn(.{}, BackendRun.run, .{&runner});
    var sent: usize = 0;
    while (sent < 400) : (sent += 1) {
        compat.stdio.writeLine(stdin_pipe[1], "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"type\":\"capabilities.request\",\"id\":\"q1\",\"payload\":{}}") catch break;
    }
    const complained = try readAllFrom(allocator, stderr_pipe[0]);
    defer allocator.free(complained);
    compat.stdio.close(stderr_pipe[0]);
    thread.join();
    compat.stdio.close(stdout_pipe[0]);
    compat.stdio.close(stdin_pipe[1]);

    try std.testing.expectEqual(@as(?anyerror, error.OutputStalled), runner.err);
    try std.testing.expectEqualStrings(BACKEND_OUTPUT_STALLED_MESSAGE, complained);
}

const CliCase = struct {
    good: [:0]u8,
    malformed: [:0]u8,
    core: [:0]u8,
    invalid: [:0]u8,
    base: [:0]u8,
};

fn cliCases(allocator: std.mem.Allocator, tmp: *std.testing.TmpDir) !CliCase {
    try tmp.dir.createDir(std.testing.io, "good", .default_dir);
    try tmp.dir.writeFile(std.testing.io, .{
        .sub_path = "good/pack.json",
        .data = "{\"id\":\"com.example.note\",\"version\":\"1.0.0\",\"schemas\":[\"note.schema.json\"],\"envelope_types\":[{\"type\":\"com.example.note.ping\",\"role\":\"event\",\"schema\":\"note.schema.json#/$defs/ping\"}],\"gates\":[{\"type\":\"com.example.note.ping\",\"ungated\":true}]}",
    });
    try tmp.dir.writeFile(std.testing.io, .{
        .sub_path = "good/note.schema.json",
        .data = "{\"$schema\":\"https://json-schema.org/draft/2020-12/schema\",\"$defs\":{\"ping\":{\"type\":\"object\",\"required\":[\"type\",\"session_id\"],\"properties\":{\"type\":{\"const\":\"com.example.note.ping\"},\"session_id\":{\"type\":\"string\"}}}}}",
    });
    try tmp.dir.createDir(std.testing.io, "malformed", .default_dir);
    try tmp.dir.writeFile(std.testing.io, .{
        .sub_path = "malformed/pack.json",
        .data = "{\"id\":\"com.example.malformed\",\"version\":\"1.0.0\",\"schemas\":\"note.schema.json\",\"envelope_types\":[]}",
    });
    const cwd = try std.process.currentPathAlloc(std.testing.io, allocator);
    defer allocator.free(cwd);
    const base = try std.fmt.allocPrintSentinel(allocator, "{s}/.zig-cache/tmp/{s}", .{ cwd[0..], tmp.sub_path[0..] }, 0);
    const good = try std.fmt.allocPrintSentinel(allocator, "{s}/good", .{base}, 0);
    const malformed = try std.fmt.allocPrintSentinel(allocator, "{s}/malformed", .{base}, 0);
    const core = try std.fmt.allocPrintSentinel(allocator, "{s}/fixtures/valid/core-completed.json", .{cwd[0..]}, 0);
    const invalid = try std.fmt.allocPrintSentinel(allocator, "{s}/fixtures/packs/bad-unprefixed-name", .{cwd[0..]}, 0);
    return .{ .good = good, .malformed = malformed, .core = core, .invalid = invalid, .base = base };
}

fn freeCliCases(allocator: std.mem.Allocator, cases: CliCase) void {
    allocator.free(cases.good);
    allocator.free(cases.malformed);
    allocator.free(cases.core);
    allocator.free(cases.invalid);
    allocator.free(cases.base);
}

fn runCliCase(
    allocator: std.mem.Allocator,
    tmp: *std.testing.TmpDir,
    stem: []const u8,
    packs: []const []const u8,
    trace: []const u8,
) !struct { refused: bool, said: []u8, judged: []u8 } {
    var args = std.ArrayList([]const u8).empty;
    defer args.deinit(allocator);
    for (packs) |dir| {
        try args.append(allocator, "--pack");
        try args.append(allocator, dir);
    }
    try args.append(allocator, "--format=json");
    try args.append(allocator, trace);
    const out_name = try std.fmt.allocPrint(allocator, "{s}out", .{stem});
    defer allocator.free(out_name);
    const err_name = try std.fmt.allocPrint(allocator, "{s}err", .{stem});
    defer allocator.free(err_name);
    var out = try tmp.dir.createFile(std.testing.io, out_name, .{});
    var complained = try tmp.dir.createFile(std.testing.io, err_name, .{});
    var refused = false;
    _ = runValidate(allocator, args.items, out, complained) catch |err| {
        try std.testing.expectEqual(error.Unavailable, err);
        refused = true;
    };
    out.close(std.testing.io);
    complained.close(std.testing.io);
    return .{
        .refused = refused,
        .said = try tmp.dir.readFileAlloc(std.testing.io, err_name, allocator, .limited(1 << 20)),
        .judged = try tmp.dir.readFileAlloc(std.testing.io, out_name, allocator, .limited(1 << 20)),
    };
}

test "validate judges a pure core trace and a contributed type with no refusal" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const cases = try cliCases(allocator, &tmp);
    defer freeCliCases(allocator, cases);

    const core = try runCliCase(allocator, &tmp, "core", &.{}, cases.core);
    defer allocator.free(core.said);
    defer allocator.free(core.judged);
    try std.testing.expect(!core.refused);
    try std.testing.expect(std.mem.indexOf(u8, core.judged, "schema_invalid") == null);

    const contributed = try runCliCase(allocator, &tmp, "contributed", &.{cases.good}, cases.core);
    defer allocator.free(contributed.said);
    defer allocator.free(contributed.judged);
    try std.testing.expect(!contributed.refused);
    try std.testing.expect(std.mem.indexOf(u8, contributed.judged, "schema_invalid") == null);
}

test "validate refuses the load when a pack is invalid, and says which code" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const cases = try cliCases(allocator, &tmp);
    defer freeCliCases(allocator, cases);

    const mixed = try runCliCase(allocator, &tmp, "mixed", &.{ cases.good, cases.invalid }, cases.core);
    defer allocator.free(mixed.said);
    defer allocator.free(mixed.judged);
    try std.testing.expect(mixed.refused);
    try std.testing.expect(std.mem.indexOf(u8, mixed.said, "pack_unprefixed_name") != null);
    try std.testing.expect(std.mem.indexOf(u8, mixed.judged, "\"valid\": true") == null);

    const malformed = try runCliCase(allocator, &tmp, "malformed", &.{cases.malformed}, cases.core);
    defer allocator.free(malformed.said);
    defer allocator.free(malformed.judged);
    try std.testing.expect(malformed.refused);
    try std.testing.expect(std.mem.indexOf(u8, malformed.judged, "\"valid\": true") == null);
}

test "validate names the code of a refusal whose pack id is longer than any fixed line buffer" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    try tmp.dir.createDir(std.testing.io, "longid", .default_dir);
    const long_id = try std.fmt.allocPrint(allocator, "com.example.{s}", .{repeat("x", 400)});
    defer allocator.free(long_id);
    const descriptor = try std.fmt.allocPrint(allocator,
        \\{{"id": "{s}", "version": "1.0.0", "capability_keys": ["capabilities.request.thing"]}}
    , .{long_id});
    defer allocator.free(descriptor);
    try tmp.dir.writeFile(std.testing.io, .{ .sub_path = "longid/pack.json", .data = descriptor });
    const long_dir = try tmp.dir.realPathFileAlloc(std.testing.io, "longid", allocator);
    defer allocator.free(long_dir);

    const cases = try cliCases(allocator, &tmp);
    defer freeCliCases(allocator, cases);

    const long_run = try runCliCase(allocator, &tmp, "longid", &.{long_dir}, cases.core);
    defer allocator.free(long_run.said);
    defer allocator.free(long_run.judged);
    try std.testing.expect(long_run.refused);
    try std.testing.expect(std.mem.indexOf(u8, long_run.said, "pack load refused:") != null);
    try std.testing.expect(std.mem.indexOf(u8, long_run.said, "pack_unprefixed_name") != null);
    try std.testing.expect(std.mem.indexOf(u8, long_run.said, long_id) != null);
    try std.testing.expect(std.mem.indexOf(u8, long_run.judged, "\"valid\": true") == null);

    const short_run = try runCliCase(allocator, &tmp, "shortid", &.{cases.invalid}, cases.core);
    defer allocator.free(short_run.said);
    defer allocator.free(short_run.judged);
    try std.testing.expect(short_run.refused);
    try std.testing.expect(std.mem.indexOf(u8, short_run.said, "pack load refused:") != null);
    try std.testing.expect(std.mem.indexOf(u8, short_run.said, "pack_unprefixed_name") != null);
    try std.testing.expect(std.mem.indexOf(u8, short_run.judged, "\"valid\": true") == null);
}

test "a served oapx session's events are saved, read back without adopting it, and load back as its conversation once the store is opened again" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const base = try tmp.dir.realPathFileAlloc(std.testing.io, ".", allocator);
    defer allocator.free(base);
    const OwnedText = @FieldType(@FieldType(tui_app.SessionEvent, "text_delta"), "delta");
    const model = ai_types.Model{ .id = "served-model", .name = "served", .api = "openai-responses", .provider = "served-provider", .base_url = "", .reasoning = false, .input = &.{}, .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 }, .context_window = 1000, .max_tokens = 100 };
    {
        var saved = ServedSessions.init(allocator, try session_store.Store.init(allocator, base));
        defer saved.deinit();
        try saved.startWriter();
        const events = [_]tui_app.SessionEvent{
            .{ .agent_start = .{} },
            .{ .message_start = .{ .role = .user } },
            .{ .message_end = .{ .role = .user, .at_ms = 1_700_000_000_001, .text = OwnedText.initBorrowed("hello there") } },
            .{ .message_start = .{ .role = .assistant } },
            .{ .text_delta = .{ .content_index = 0, .delta = OwnedText.initBorrowed("general ") } },
            .{ .text_delta = .{ .content_index = 0, .delta = OwnedText.initBorrowed("kenobi") } },
            .{ .message_end = .{ .role = .assistant, .at_ms = 1_700_000_000_002, .text = OwnedText.initBorrowed("general kenobi") } },
            .{ .agent_end = .{ .reason = .completed } },
        };
        for (&events) |*event| ServedSessions.record(&saved, "session-1", model, event);
        var live = std.heap.ArenaAllocator.init(allocator);
        defer live.deinit();
        const current = (try ServedSessions.read(&saved, live.allocator(), "session-1")).?;
        try std.testing.expectEqual(@as(usize, 2), current.len);
        try std.testing.expectEqualStrings("general kenobi", current[1].assistant.content[0].text.text);
        for (&events) |*event| ServedSessions.record(&saved, "compacted-session", model, event);
        saved.flush();
        const compacted_bytes = try saved.store.conversationBytes("compacted-session");
        const compacted = tui_app.SessionEvent{ .compaction_end = .{
            .outcome = .completed,
            .text = OwnedText.initBorrowed("This conversation was compacted.\n\n<summary>kept state</summary>"),
        } };
        ServedSessions.record(&saved, "compacted-session", model, &compacted);
        ServedSessions.record(&saved, "compacted-session", model, &events[events.len - 1]);
        saved.flush();
        var compacted_index = try saved.store.loadIndex("compacted-session");
        defer compacted_index.deinit(allocator);
        try std.testing.expectEqual(compacted_bytes, compacted_index.compaction_offset);
        try std.testing.expectEqual(@as(u32, 1), compacted_index.compactions);
        for (&events) |*event| ServedSessions.record(&saved, "compacted-session", model, event);
        saved.flush();
        var later_index = try saved.store.loadIndex("compacted-session");
        defer later_index.deinit(allocator);
        try std.testing.expectEqual(compacted_bytes, later_index.compaction_offset);
        try std.testing.expectEqual(@as(u32, 1), later_index.compactions);
        const Producer = struct {
            saved: *ServedSessions,
            events: []const tui_app.SessionEvent,
            model: ai_types.Model,

            fn run(self: *@This()) void {
                for (0..80) |index| {
                    var buffer: [32]u8 = undefined;
                    const text = std.fmt.bufPrint(&buffer, "queued-{d}", .{index}) catch return;
                    for (self.events) |original| {
                        var event = original;
                        if (event == .message_end and event.message_end.role == .user) event.message_end.text = OwnedText.initBorrowed(text);
                        ServedSessions.record(self.saved, "queued-session", self.model, &event);
                    }
                }
            }
        };
        var producer = Producer{ .saved = &saved, .events = &events, .model = model };
        saved.recorders_mutex.lockUncancelable(hubIo());
        const thread = std.Thread.spawn(.{}, Producer.run, .{&producer}) catch |err| {
            saved.recorders_mutex.unlock(hubIo());
            return err;
        };
        compat.time.sleepMs(20);
        saved.recorders_mutex.unlock(hubIo());
        thread.join();
        const queued = (try ServedSessions.read(&saved, live.allocator(), "queued-session")).?;
        try std.testing.expectEqual(@as(usize, 160), queued.len);
        for (0..80) |index| {
            const text = try std.fmt.allocPrint(live.allocator(), "queued-{d}", .{index});
            try std.testing.expectEqualStrings(text, queued[index * 2].user.content.text);
            try std.testing.expectEqualStrings("general kenobi", queued[index * 2 + 1].assistant.content[0].text.text);
        }
        try tmp.dir.createDir(std.testing.io, "blocked.jsonl", .default_dir);
        ServedSessions.record(&saved, "blocked", model, &events[0]);
        saved.flush();
        try tmp.dir.deleteDir(std.testing.io, "blocked.jsonl");
        for (&events) |*event| ServedSessions.record(&saved, "blocked", model, event);
        saved.flush();
        var recovered = try saved.store.load("blocked");
        defer recovered.deinit(allocator);
        try std.testing.expectEqualStrings("served-model", recovered.metadata.model);
        try std.testing.expectEqualStrings("served-provider", recovered.metadata.provider);
        try std.testing.expectEqual(@as(usize, 2), recovered.messages.items.len);
        const recovered_entries = try saved.store.readEntries(live.allocator(), "blocked");
        try std.testing.expectEqualStrings("served-model", recovered_entries[1].item.message.assistant.model);
        try std.testing.expectEqualStrings("served-provider", recovered_entries[1].item.message.assistant.provider);
        for (&events) |*event| ServedSessions.record(&saved, "session-2", model, event);
    }
    var reopened = ServedSessions.init(allocator, try session_store.Store.init(allocator, base));
    defer reopened.deinit();
    var arena = std.heap.ArenaAllocator.init(allocator);
    defer arena.deinit();
    const read = (try ServedSessions.read(&reopened, arena.allocator(), "session-1")).?;
    try std.testing.expectEqual(@as(usize, 2), read.len);
    try std.testing.expectEqual(@as(i64, 1_700_000_000_001), read[0].user.timestamp);
    try std.testing.expectEqual(@as(i64, 1_700_000_000_002), read[1].assistant.timestamp);
    try std.testing.expect(reopened.recorders.get("session-1") == null);
    const drained = (try ServedSessions.read(&reopened, arena.allocator(), "session-2")).?;
    try std.testing.expectEqual(@as(usize, 2), drained.len);
    try std.testing.expectEqualStrings("general kenobi", drained[1].assistant.content[0].text.text);
    const messages = (try ServedSessions.load(&reopened, arena.allocator(), "session-1")).?;
    try std.testing.expectEqual(@as(usize, 2), messages.len);
    try std.testing.expect(messages[0] == .user);
    try std.testing.expect(messages[1] == .assistant);
    try std.testing.expect(reopened.recorders.get("session-1").?.written);
    var index = try reopened.store.loadIndex("session-1");
    defer index.deinit(allocator);
    try std.testing.expectEqualStrings("served-model", index.model);
    try std.testing.expectEqualStrings("served-provider", index.provider);
}

fn captureServedEventProbe(allocator: std.mem.Allocator) !void {
    const metadata = session_store.SessionMetadata{
        .session_id = @constCast("captured"),
        .model = @constCast("model"),
        .provider = @constCast("provider"),
        .title = @constCast("title"),
        .last_active = 123,
    };
    const OwnedText = @FieldType(@FieldType(tui_app.SessionEvent, "text_delta"), "delta");
    var captured = try ServedSessions.Captured.init(allocator, metadata, .{
        .text_delta = .{ .content_index = 0, .delta = OwnedText.initBorrowed("é漢😀") },
    });
    defer captured.deinit(allocator);
    try std.testing.expectEqualStrings("captured", captured.metadata.session_id);
    try std.testing.expectEqualStrings("title", captured.metadata.title);
    try std.testing.expectEqualStrings("é漢😀", captured.event.text_delta.delta.slice());
}

test "queued session metadata and events unwind every failed capture allocation" {
    try std.testing.checkAllAllocationFailures(std.heap.smp_allocator, captureServedEventProbe, .{});
}
