const repeat = @import("repeat").repeat;
const std = @import("std");
const harness_pins = @import("harness_pins");
const builtin = @import("builtin");
const contract = @import("contract");
const oxap_types = @import("oxap_types");
const oxap_envelope = @import("oxap_envelope");
const process = @import("process");
const session = @import("session");
const native = @import("native");
const rpc = @import("rpc");
const compat = @import("compat");
const json_encode = @import("json_encode");

pub const bridge = @import("bridge.zig");
pub const endpoint_id = session.endpoint_id;
pub const capability_revision = harness_pins.codex_app_server_zig_capability_revision;
const app_server_args = [_][]const u8{ "-c", "thread_unload_delay_secs=0", "app-server", "--listen", "stdio://" };

const features = table: {
    @setEvalBranchQuota(20000);
    var built: [session.features.len + session.compact_features.len + 1]contract.Feature = undefined;
    var index: usize = 0;
    for (session.features ++ session.compact_features) |feature| {
        built[index] = .{
            .key = feature.name,
            .level = std.meta.stringToEnum(oxap_types.SupportLevel, feature.level).?,
            .reason = if (feature.reason.len > 0) feature.reason else null,
            .scope = if (feature.scope.len > 0) feature.scope else null,
            .modes = feature.modes,
            .constraints_json = if (std.mem.eql(u8, feature.name, "run.tool_selection")) session.selection_constraints else null,
        };
        index += 1;
        if (std.mem.eql(u8, feature.name, "session.message.delivery.auto")) {
            built[index] = .{ .key = "session.message.delivery.steer", .level = .native };
            index += 1;
        }
    }
    const done = built;
    break :table done;
};

pub const descriptor = contract.Descriptor{
    .endpoint = .{ .id = endpoint_id, .name = session.endpoint_name, .version = session.codex_commit, .adapter = session.adapter_name },
    .capability_revision = capability_revision,
    .features = &features,
};

const image_feature = "content.image";
const max_decoded_image = 4 << 20;
const max_encoded_images = 6 << 20;
const max_image_turn_frame = 7 << 20;
const image_features = features[0..5].* ++ [_]contract.Feature{
    .{ .key = image_feature, .level = .native, .reason = "inline image input on the configured model; a per-turn model must also advertise image input" },
} ++ features[5..].*;
const image_descriptor: contract.Descriptor = .{
    .endpoint = descriptor.endpoint,
    .capability_revision = capability_revision ++ "-image",
    .features = &image_features,
};

const attach_feature: contract.Feature = .{
    .key = contract.feature_tool_sources_attach,
    .level = .native,
    .modes = &.{ "session_open", "remote" },
    .limits_json = "{\"transports\":[\"remote\"]}",
};
const attach_features = features ++ [_]contract.Feature{attach_feature};
const image_attach_features = image_features ++ [_]contract.Feature{attach_feature};

fn withoutSelection(comptime input: []const contract.Feature) [input.len - 2]contract.Feature {
    var output: [input.len - 2]contract.Feature = undefined;
    var index: usize = 0;
    for (input) |feature| {
        if (std.mem.eql(u8, feature.key, "run.tool_selection") or std.mem.eql(u8, feature.key, contract.feature_skill_selection)) continue;
        output[index] = feature;
        index += 1;
    }
    return output;
}

const bridge_features = withoutSelection(&features);
const bridge_image_features = withoutSelection(&image_features);
const bridge_attach_features = withoutSelection(&attach_features);
const bridge_image_attach_features = withoutSelection(&image_attach_features);

pub const default_compact_above: usize = 256 * 1024;

pub const Config = struct {
    ids: ?*contract.TaggedIds = null,
    executable: []const u8,
    args: []const []const u8 = &.{},
    environment: []const []const u8 = &.{},
    stderr_redaction: ?process.StderrRedaction = null,
    session_tool_sources: bool = false,
    working_directory: ?[]const u8 = null,
    model: []const u8 = "",
    approval_policy: []const u8 = "",
    sandbox: []const u8 = "",
    control_socket: []const u8 = "",
    frame_limit: usize = rpc.frame_limit_default,
    exit_grace_ns: u64 = process.default_exit_grace_ns,
    request_timeout_ns: u64 = 60 * std.time.ns_per_s,
    poll_ns: u64 = 5 * std.time.ns_per_ms,
};

fn serverArgs(arena: std.mem.Allocator, config: Config) ![]const []const u8 {
    if (config.control_socket.len == 0) return &app_server_args;
    return try arena.dupe([]const u8, &.{ "codex-bridge", "--sock", config.control_socket });
}

test {
    _ = bridge;
}

test "a control socket swaps the app-server for the bridge" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const own = try serverArgs(arena.allocator(), .{ .executable = "codex" });
    try std.testing.expectEqualStrings("thread_unload_delay_secs=0", own[1]);
    const shared = try serverArgs(arena.allocator(), .{ .executable = "oxap", .control_socket = "/tmp/codex.sock" });
    try std.testing.expectEqual(@as(usize, 3), shared.len);
    try std.testing.expectEqualStrings("codex-bridge", shared[0]);
    try std.testing.expectEqualStrings("/tmp/codex.sock", shared[2]);
}

fn wallClock() i64 {
    return compat.time.nowMillis();
}

fn monotonic() u64 {
    return compat.time.monotonicNanos() catch 0;
}

pub const Adapter = struct {
    allocator: std.mem.Allocator,
    config: Config,
    ids: usize = 0,
    reader: ?OneShot = null,
    reader_lock: std.atomic.Mutex = .unlocked,
    image_models: []const []const u8 = &.{},
    default_model: []const u8 = "",

    pub fn init(allocator: std.mem.Allocator, config: Config) Adapter {
        return .{ .allocator = allocator, .config = config };
    }

    pub fn deinit(self: *Adapter) void {
        if (self.reader) |*kept| kept.deinit();
        self.* = undefined;
    }

    pub fn discoverModels(self: *Adapter, arena: std.mem.Allocator) error{OutOfMemory}!void {
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const temporary = scratch.allocator();
        var refusal: contract.Refusal = .{};
        var shot = OneShot.open(self, temporary, &refusal) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return,
        };
        defer shot.deinit();
        shot.config.request_timeout_ns = @min(shot.config.request_timeout_ns, 5 * std.time.ns_per_s);
        var images: std.ArrayList([]const u8) = .empty;
        var default: []const u8 = "";
        var params: std.json.ObjectMap = .empty;
        try params.put(temporary, "includeHidden", .{ .bool = true });
        for (0..4) |_| {
            const page = (shot.call(temporary, native.method_model_list, params, &refusal) catch |err| {
                if (err == error.OutOfMemory) return error.OutOfMemory;
                break;
            }) orelse break;
            const data = native.pointer(page, &.{"data"}) orelse break;
            if (data != .array) break;
            for (data.array.items) |model| {
                const modalities = native.pointer(model, &.{"inputModalities"}) orelse continue;
                if (modalities != .array) continue;
                for (modalities.array.items) |mode| {
                    if (mode != .string or !std.mem.eql(u8, mode.string, "image")) continue;
                    const slug = textOf(model, "model");
                    const id = textOf(model, "id");
                    if (id.len == 0 or slug.len == 0) break;
                    const kept = try arena.dupe(u8, slug);
                    try images.append(arena, kept);
                    if (!std.mem.eql(u8, id, slug)) try images.append(arena, try arena.dupe(u8, id));
                    const preferred = native.pointer(model, &.{"isDefault"}) orelse break;
                    if (preferred == .bool and preferred.bool) default = kept;
                    break;
                }
            }
            const cursor = textOf(page, "nextCursor");
            if (cursor.len == 0) break;
            try params.put(temporary, "cursor", .{ .string = cursor });
        }
        if (self.config.model.len == 0 and images.items.len != 0) {
            params = .empty;
            if (self.config.working_directory) |cwd| try params.put(temporary, "cwd", .{ .string = cwd });
            const read = shot.call(temporary, native.method_config_read, params, &refusal) catch |err| switch (err) {
                error.OutOfMemory => return error.OutOfMemory,
                else => null,
            };
            if (read) |result| {
                const configured = native.text(result, &.{ "config", "model" });
                if (configured.len > 0) default = try arena.dupe(u8, configured);
            } else default = "";
        }
        self.image_models = images.items;
        self.default_model = default;
    }

    fn supportsImages(self: *const Adapter, model: []const u8) bool {
        for (self.image_models) |id| {
            if (std.mem.eql(u8, id, model)) return true;
        }
        return false;
    }

    fn routeDescriptor(self: *const Adapter) contract.Descriptor {
        const model = if (self.config.model.len > 0) self.config.model else self.default_model;
        const images = self.supportsImages(model);
        var route = if (images) image_descriptor else descriptor;
        if (self.config.session_tool_sources) {
            route.private_tool_sources = true;
            route.features = if (images) &image_attach_features else &attach_features;
            route.capability_revision = if (images) capability_revision ++ "-image-mcp" else capability_revision ++ "-mcp";
        }
        if (self.config.control_socket.len != 0) {
            route.features = if (self.config.session_tool_sources)
                (if (images) &bridge_image_attach_features else &bridge_attach_features)
            else
                (if (images) &bridge_image_features else &bridge_features);
            route.capability_revision = if (self.config.session_tool_sources)
                (if (images) capability_revision ++ "-image-mcp-bridge" else capability_revision ++ "-mcp-bridge")
            else
                (if (images) capability_revision ++ "-image-bridge" else capability_revision ++ "-bridge");
        }
        return route;
    }

    fn ask(self: *Adapter, arena: std.mem.Allocator, method: []const u8, params: std.json.ObjectMap, refusal: *contract.Refusal) contract.Failure!?std.json.Value {
        if (!self.reader_lock.tryLock()) {
            var alone = try OneShot.open(self, arena, refusal);
            defer alone.deinit();
            return alone.call(arena, method, params, refusal);
        }
        defer self.reader_lock.unlock();
        const reused = self.reader != null;
        if (self.reader == null) self.reader = try OneShot.open(self, arena, refusal);
        if (self.reader.?.call(arena, method, params, refusal)) |answered| return answered else |err| {
            if (!self.reader.?.broken) return err;
            self.reader.?.deinit();
            self.reader = null;
            if (!reused) return err;
        }
        refusal.* = .{};
        self.reader = try OneShot.open(self, arena, refusal);
        return self.reader.?.call(arena, method, params, refusal) catch |err| {
            if (self.reader.?.broken) {
                self.reader.?.deinit();
                self.reader = null;
            }
            return err;
        };
    }

    pub fn adapter(self: *Adapter) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = open, .native_list = nativeList, .native_link = nativeLink, .native_read = nativeRead, .native_search = nativeSearch } };
    }

    const OneShot = struct {
        transport: *process.Transport,
        config: Config,
        next_id: i64 = 1,
        broken: bool = false,

        fn open(self: *Adapter, arena: std.mem.Allocator, refusal: *contract.Refusal) contract.Failure!OneShot {
            const config = self.config;
            const argv = try std.mem.concat(arena, []const u8, &.{ config.args, try serverArgs(arena, config) });
            const transport = process.Transport.open(self.allocator, .{
                .executable = config.executable,
                .args = argv,
                .environment = config.environment,
                .stderr_redaction = config.stderr_redaction,
                .working_directory = config.working_directory,
                .frame_limit = config.frame_limit,
                .exit_grace_ns = config.exit_grace_ns,
            }) catch |err| {
                if (err == error.OutOfMemory) return error.OutOfMemory;
                return refusal.fail(error.BackendFailed, try std.fmt.allocPrint(arena, "the codex app-server could not start: {s}", .{@errorName(err)}));
            };
            errdefer transport.deinit();
            const opening = [_][]const u8{
                "{\"jsonrpc\":\"2.0\",\"id\":0,\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"oxap\",\"version\":\"0\"}}}",
                "{\"jsonrpc\":\"2.0\",\"method\":\"initialized\",\"params\":{}}",
            };
            for (opening) |line| transport.write(line) catch return refusal.fail(error.BackendFailed, "the codex app-server closed before it was initialized");
            return .{ .transport = transport, .config = config };
        }

        fn deinit(shot: *OneShot) void {
            shot.transport.deinit();
        }

        fn call(shot: *OneShot, arena: std.mem.Allocator, method: []const u8, params: std.json.ObjectMap, refusal: *contract.Refusal) contract.Failure!?std.json.Value {
            const id = shot.next_id;
            shot.next_id += 1;
            const encoded = try std.json.Stringify.valueAlloc(arena, std.json.Value{ .object = params }, .{});
            const line = try std.fmt.allocPrint(arena, "{{\"jsonrpc\":\"2.0\",\"id\":{d},\"method\":\"{s}\",\"params\":{s}}}", .{ id, method, encoded });
            shot.transport.write(line) catch return shot.fail(refusal, error.BackendFailed, try std.fmt.allocPrint(arena, "the codex app-server closed before answering {s}", .{method}));
            const started = monotonic();
            while (monotonic() -| started < shot.config.request_timeout_ns) {
                const polled = shot.transport.poll(shot.config.poll_ns) catch return shot.fail(refusal, error.BackendFailed, "the codex app-server's answer could not be read");
                const frame = switch (polled) {
                    .frame => |frame| frame,
                    .quiet => continue,
                    .ended => return shot.fail(refusal, error.BackendFailed, try std.fmt.allocPrint(arena, "the codex app-server exited before answering {s}", .{method})),
                };
                const parsed = std.json.parseFromSliceLeaky(std.json.Value, arena, frame, .{}) catch continue;
                if (parsed != .object) continue;
                const answered = parsed.object.get("id") orelse continue;
                if (answered != .integer or answered.integer != id) continue;
                if (parsed.object.get("error")) |failure| {
                    const text = if (failure == .object) (if (failure.object.get("message")) |m| (if (m == .string) m.string else "") else "") else "";
                    return refusal.fail(error.BackendFailed, try std.fmt.allocPrint(arena, "codex {s} refused: {s}", .{ method, text }));
                }
                return parsed.object.get("result");
            }
            return shot.fail(refusal, error.BackendFailed, try std.fmt.allocPrint(arena, "the codex app-server did not answer {s} in time", .{method}));
        }

        fn fail(shot: *OneShot, refusal: *contract.Refusal, err: contract.Failure, message: []const u8) contract.Failure {
            shot.broken = true;
            return refusal.fail(err, message);
        }
    };

    fn nativeList(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.NativeListRequest, refusal: *contract.Refusal) contract.Failure![]const contract.NativeSession {
        const self: *Adapter = @ptrCast(@alignCast(ptr));
        return self.threads(arena, request.directory, request.limit, "", refusal);
    }

    fn nativeSearch(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.NativeSearchRequest, refusal: *contract.Refusal) contract.Failure![]const contract.NativeSession {
        const self: *Adapter = @ptrCast(@alignCast(ptr));
        return self.threads(arena, request.directory, request.limit, request.term, refusal);
    }

    fn threads(self: *Adapter, arena: std.mem.Allocator, asked_directory: []const u8, limit: usize, term: []const u8, refusal: *contract.Refusal) contract.Failure![]const contract.NativeSession {
        const directory = if (asked_directory.len > 0) asked_directory else self.config.working_directory orelse "";
        var params = std.json.ObjectMap.empty;
        try params.put(arena, "limit", .{ .integer = @intCast(limit) });
        if (directory.len > 0) try params.put(arena, "cwd", .{ .string = directory });
        if (term.len > 0) try params.put(arena, "searchTerm", .{ .string = term });
        return threadsOf(arena, try self.ask(arena, "thread/list", params, refusal));
    }

    fn nativeRead(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.NativeReadRequest, refusal: *contract.Refusal) contract.Failure![]const contract.NativeTurn {
        const self: *Adapter = @ptrCast(@alignCast(ptr));
        var found: std.ArrayList(contract.NativeTurn) = .empty;
        var cursor: []const u8 = "";
        const pages_max = request.max_turns / turn_page + 2;
        var pages: usize = 0;
        while (pages < pages_max) : (pages += 1) {
            var params = std.json.ObjectMap.empty;
            try params.put(arena, "threadId", .{ .string = request.native_id });
            try params.put(arena, "itemsView", .{ .string = "full" });
            try params.put(arena, "sortDirection", .{ .string = "asc" });
            try params.put(arena, "limit", .{ .integer = @intCast(turn_page) });
            if (cursor.len > 0) try params.put(arena, "cursor", .{ .string = cursor });
            const page = try self.ask(arena, "thread/turns/list", params, refusal) orelse break;
            turnsOf(arena, page, &found) catch |err| switch (err) {
                error.ModeratedHistory => return refusal.fail(error.BackendFailed, "codex app-server adapter: cannot represent moderation in native history"),
                error.OutOfMemory => return error.OutOfMemory,
            };
            if (found.items.len >= request.max_turns) break;
            cursor = if (page == .object) textOf(page, "nextCursor") else "";
            if (cursor.len == 0) break;
        }
        return found.items;
    }

    fn turnsOf(arena: std.mem.Allocator, page: std.json.Value, found: *std.ArrayList(contract.NativeTurn)) !void {
        if (page != .object) return;
        const data = page.object.get("data") orelse return;
        if (data != .array) return;
        for (data.array.items) |turn| {
            if (turn != .object) continue;
            const items = turn.object.get("items") orelse continue;
            if (items != .array) continue;
            var said: std.ArrayList(u8) = .empty;
            var reply: []const u8 = "";
            for (items.array.items) |item| {
                const kind = textOf(item, "type");
                if (std.mem.eql(u8, kind, "userMessage")) {
                    const content = item.object.get("content") orelse continue;
                    if (content != .array) continue;
                    for (content.array.items) |input| {
                        if (!std.mem.eql(u8, textOf(input, "type"), "text")) continue;
                        if (said.items.len > 0) try said.append(arena, '\n');
                        try said.appendSlice(arena, textOf(input, "text"));
                    }
                } else if (std.mem.eql(u8, kind, "agentMessage")) {
                    if (item.object.get("moderation")) |moderation| {
                        if (moderation != .null) return error.ModeratedHistory;
                    }
                    const text = textOf(item, "text");
                    if (text.len > 0) reply = text;
                }
            }
            if (said.items.len > 0) try found.append(arena, .{ .role = .user, .text = said.items, .at_ms = secondsOf(turn, "startedAt") });
            if (reply.len > 0) try found.append(arena, .{ .role = .assistant, .text = reply, .at_ms = secondsOf(turn, "completedAt") });
        }
    }

    fn secondsOf(value: std.json.Value, name: []const u8) i64 {
        const member = value.object.get(name) orelse return 0;
        return if (member == .integer) member.integer * std.time.ms_per_s else 0;
    }

    fn nativeLink(ptr: *anyopaque, arena: std.mem.Allocator, native_id: []const u8) std.mem.Allocator.Error![]const u8 {
        _ = ptr;
        return threadLink(arena, native_id);
    }

    fn threadLink(arena: std.mem.Allocator, native_id: []const u8) std.mem.Allocator.Error![]const u8 {
        return std.fmt.allocPrint(arena, "codex://threads/{s}", .{native_id});
    }

    const turn_page: usize = 100;

    fn threadsOf(arena: std.mem.Allocator, result: ?std.json.Value) ![]const contract.NativeSession {
        const body = result orelse return &.{};
        if (body != .object) return &.{};
        const data = body.object.get("data") orelse return &.{};
        if (data != .array) return &.{};
        var listed: std.ArrayList(contract.NativeSession) = .empty;
        for (data.array.items) |thread| {
            if (thread != .object) continue;
            const id = textOf(thread, "id");
            if (id.len == 0) continue;
            const name = textOf(thread, "name");
            const preview = textOf(thread, "preview");
            const first_line = preview[0 .. std.mem.indexOfScalar(u8, preview, '\n') orelse preview.len];
            const status = thread.object.get("status");
            const kind = if (status) |given| (if (given == .object) textOf(given, "type") else "") else "";
            const updated = thread.object.get("updatedAt");
            try listed.append(arena, .{
                .native_id = id,
                .title = if (name.len > 0) name else first_line[0..titleCut(first_line, 120)],
                .directory = textOf(thread, "cwd"),
                .updated_at_ms = if (updated) |seconds| (if (seconds == .integer) seconds.integer * std.time.ms_per_s else 0) else 0,
                .running = std.mem.eql(u8, kind, "active"),
                .link = try threadLink(arena, id),
            });
        }
        return listed.items;
    }

    fn titleCut(text: []const u8, limit: usize) usize {
        if (text.len <= limit) return text.len;
        var cut = limit;
        while (cut > 0 and text[cut] & 0xC0 == 0x80) cut -= 1;
        return cut;
    }

    fn textOf(value: std.json.Value, name: []const u8) []const u8 {
        if (value != .object) return "";
        const member = value.object.get(name) orelse return "";
        return if (member == .string) member.string else "";
    }

    fn probe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
        _ = refusal;
        const self: *Adapter = @ptrCast(@alignCast(ptr));
        return self.routeDescriptor();
    }

    fn open(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
        const self: *Adapter = @ptrCast(@alignCast(ptr));
        const opened = try Session.open(self, arena, request, refusal);
        return opened.handle();
    }
};

pub const Session = struct {
    owner: *Adapter,
    gpa: std.mem.Allocator,
    id: []u8,
    participant: []u8,
    reducer_arena: *std.heap.ArenaAllocator,
    transport: *process.Transport,
    reducer: session.Reducer,
    ended: bool = false,
    reaped: bool = false,
    pending_effort: []const u8 = "",
    compact_above: usize = default_compact_above,
    retained: usize = 0,
    context_updates: std.ArrayList(ContextUpdate) = .empty,
    source_arena: std.heap.ArenaAllocator,
    sources: []oxap_types.ToolSourceDescriptor,
    base_mcp: ?std.json.Value = null,
    selection: []const u8 = "",
    skill_selection: []const []const u8 = &.{},
    skill_arena: std.heap.ArenaAllocator,
    catalog: []const std.json.Value = &.{},
    catalog_arena: std.heap.ArenaAllocator,
    config_loaded: bool = true,
    watch_close: bool = false,
    saw_close: bool = false,

    const ContextUpdate = struct {
        after_run_events: usize,
        line: []const u8,
    };

    fn open(owner: *Adapter, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!*Session {
        if (request.reopen and request.native_session_id.len == 0) return refusal.unsupported(contract.feature_open_reopen, contract.reason_unsatisfiable);
        const self = try construct(owner, arena, request, refusal);
        errdefer self.destroy();
        self.reducer.attached_sources = self.sources;
        self.reducer.served_tools = try contract.copyToolAttribution(self.owned(), request.tool_attribution);
        try self.handshake(arena, refusal);
        self.base_mcp = try mcpServers(self.source_arena.allocator(), request.private_tool_sources);
        if (!request.reopen) {
            if (request.message_json) |raw| try self.prepareOpenChoice(arena, request, raw, refusal);
        }
        self.reducer.openWithPolicy(
            try self.selectedMcp(arena, self.selection, refusal),
            try self.selectedSkills(arena, self.skill_selection, refusal),
        ) catch |err| return lift(err);
        try self.flush();
        const method = if (request.reopen) native.method_thread_resume else native.method_thread_start;
        switch (try self.awaitSettled(arena, method, refusal)) {
            .opened => return self,
            .refused => |refused| {
                if (request.reopen) {
                    const detail = if (self.sources.len > 0) "the Codex app-server refused thread/resume with attached tool sources" else try describe(arena, refused);
                    refusal.* = .{ .feature = contract.feature_open_reopen, .reason = contract.reason_unsatisfiable, .detail = detail };
                    return error.UnsupportedFeature;
                }
                if (self.sources.len > 0) return refusal.fail(error.BackendFailed, "the Codex app-server refused thread/start with attached tool sources");
                return refusal.fail(error.BackendFailed, try describe(arena, refused));
            },
            else => return refusal.fail(error.BackendFailed, "the Codex app-server answered the thread open with an unrelated settlement"),
        }
    }

    fn toolChoice(arena: std.mem.Allocator, raw: []const u8, refusal: *contract.Refusal) contract.Failure!contract.ToolChoice {
        const choice = contract.parseToolChoice(arena, raw) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            error.InvalidPolicy => {
                refusal.* = .{ .feature = "run.tool_selection", .reason = contract.reason_unsatisfiable, .detail = try contract.toolChoiceDefect(arena, raw) };
                return error.UnsupportedFeature;
            },
        };
        if (choice.unsatisfiable(&.{}, false, &session.unexcludable)) |defect| return refuseChoice(refusal, defect.tool, defect.reason);
        return choice;
    }

    fn refuseChoice(refusal: *contract.Refusal, tool: []const u8, detail: []const u8) contract.Failure {
        refusal.* = .{ .feature = "run.tool_selection", .reason = contract.reason_unsatisfiable, .tool = tool, .field = "tool_choice", .detail = detail };
        return error.UnsupportedFeature;
    }

    fn prepareOpenChoice(self: *Session, arena: std.mem.Allocator, request: contract.OpenRequest, raw: []const u8, refusal: *contract.Refusal) contract.Failure!void {
        const opening = std.json.parseFromSliceLeaky(struct {
            tool_choice: ?std.json.Value = null,
            skill_choice: ?SkillChoice = null,
            allow_degraded_features: []const []const u8 = &.{},
        }, arena, raw, .{ .ignore_unknown_fields = true }) catch |err| return lift(err);
        if (opening.skill_choice) |choice| {
            if (self.owner.config.control_socket.len != 0) return refusal.unsupported(contract.feature_skill_selection, contract.reason_unadvertised);
            if (!contains(opening.allow_degraded_features, contract.feature_skill_selection)) return refusal.degraded(contract.feature_skill_selection);
            try self.keepSkillChoice(try canonicalSkills(arena, choice.disallowed));
        }
        const wanted = opening.tool_choice orelse return;
        if (self.owner.config.control_socket.len != 0) return refusal.unsupported("run.tool_selection", contract.reason_unadvertised);
        if (!contains(opening.allow_degraded_features, "run.tool_selection")) return refusal.degraded("run.tool_selection");
        const choice = try toolChoice(arena, try rpc.encodeValue(arena, wanted), refusal);
        const discovery = try construct(self.owner, arena, request, refusal);
        defer discovery.destroy();
        try discovery.handshake(arena, refusal);
        var host = self.reducer.hostPermissions();
        host.model = self.reducer.options.model;
        host.mcp_servers = self.base_mcp;
        var params = try native.threadStartParams(arena, host);
        try params.object.put(arena, "ephemeral", .{ .bool = true });
        const started = try discovery.policyCall(arena, "thread/start", params, refusal);
        const thread = native.text(started, &.{ "thread", "id" });
        if (thread.len == 0) return refusal.fail(error.BackendFailed, "Codex MCP discovery returned no thread");
        self.catalog = try discovery.readMcp(self.catalog_arena.allocator(), thread, refusal);
        self.selection = try self.toolFilters(self.source_arena.allocator(), choice, refusal);
    }

    fn contains(list: []const []const u8, name: []const u8) bool {
        for (list) |member| {
            if (std.mem.eql(u8, member, name)) return true;
        }
        return false;
    }

    fn policyCall(self: *Session, arena: std.mem.Allocator, method: []const u8, params: std.json.Value, refusal: *contract.Refusal) contract.Failure!std.json.Value {
        self.reducer.policyCall(method, params) catch |err| return lift(err);
        try self.flush();
        switch (try self.awaitSettled(arena, method, refusal)) {
            .policy => |value| return value,
            else => return refusal.fail(error.BackendFailed, "Codex refused a run policy request"),
        }
    }

    fn readMcp(self: *Session, arena: std.mem.Allocator, thread: []const u8, refusal: *contract.Refusal) contract.Failure![]const std.json.Value {
        var servers = std.ArrayList(std.json.Value).empty;
        var cursors: std.StringHashMapUnmanaged(void) = .empty;
        var cursor: []const u8 = "";
        const deadline = monotonic() +| @min(self.owner.config.request_timeout_ns, 5 * std.time.ns_per_s);
        for (0..4) |_| {
            if (monotonic() >= deadline) return refusal.fail(error.BackendFailed, "Codex MCP tool catalog timed out");
            self.reducer.listMcpFor(thread, cursor) catch |err| return lift(err);
            try self.flush();
            const page = try self.awaitMcpStatus(deadline, refusal);
            const rows = native.pointer(page, &.{"data"}) orelse return error.BackendFailed;
            if (rows != .array) return error.BackendFailed;
            for (rows.array.items) |server| {
                const raw = try rpc.encodeValue(arena, server);
                const copied = std.json.parseFromSliceLeaky(std.json.Value, arena, raw, .{}) catch |err| return lift(err);
                try servers.append(arena, copied);
            }
            cursor = native.text(page, &.{"nextCursor"});
            if (cursor.len == 0) return servers.items;
            if ((try cursors.getOrPut(arena, cursor)).found_existing) return error.BackendFailed;
        }
        return refusal.fail(error.BackendFailed, "Codex MCP tool catalog exceeded the page limit");
    }

    fn toolFilters(self: *Session, arena: std.mem.Allocator, choice: contract.ToolChoice, refusal: *contract.Refusal) contract.Failure![]const u8 {
        var names = std.ArrayList([]const u8).empty;
        var seen: std.StringHashMapUnmanaged(void) = .empty;
        var disabled: std.json.ObjectMap = .empty;
        for (self.catalog) |server| {
            const id = native.text(server, &.{"name"});
            const entries = native.pointer(server, &.{"tools"}) orelse return error.BackendFailed;
            if (id.len == 0 or entries != .object) return error.BackendFailed;
            for (entries.object.values()) |tool| {
                const raw = native.text(tool, &.{"name"});
                const name = try session.Reducer.mcpToolName(arena, id, raw);
                if (raw.len == 0 or (try seen.getOrPut(arena, name)).found_existing) return error.BackendFailed;
                try names.append(arena, name);
                if (choice.permits(name)) continue;
                const entry = try disabled.getOrPut(arena, id);
                if (!entry.found_existing) entry.value_ptr.* = .{ .array = std.json.Array.init(arena) };
                try entry.value_ptr.array.append(.{ .string = raw });
            }
        }
        if (choice.unsatisfiable(names.items, true, &session.unexcludable)) |defect| return refuseChoice(refusal, defect.tool, defect.reason);
        if (disabled.count() == 0) return "";
        return rpc.encodeValue(arena, .{ .object = disabled });
    }

    fn selectedMcp(self: *Session, arena: std.mem.Allocator, filters: []const u8, refusal: *contract.Refusal) contract.Failure!?std.json.Value {
        if (filters.len == 0) return self.base_mcp;
        var disabled = std.json.parseFromSliceLeaky(std.json.Value, arena, filters, .{}) catch |err| return lift(err);
        var params: std.json.ObjectMap = .empty;
        if (self.reducer.options.working_directory.len > 0) try params.put(arena, "cwd", .{ .string = self.reducer.options.working_directory });
        const base = try self.policyCall(arena, "config/read", .{ .object = params }, refusal);
        const host_config = native.pointer(base, &.{"config"}) orelse return error.BackendFailed;
        if (host_config != .object) return error.BackendFailed;
        for (disabled.object.keys(), disabled.object.values()) |server, *entry| {
            const prior = native.pointer(base, &.{ "config", "mcp_servers", server, "disabled_tools" }) orelse continue;
            if (prior != .array) return error.BackendFailed;
            try entry.array.appendSlice(prior.array.items);
        }
        var servers = if (self.base_mcp) |attached| try attached.object.clone(arena) else std.json.ObjectMap.empty;
        for (disabled.object.keys(), disabled.object.values()) |server, value| {
            const entry = try servers.getOrPut(arena, server);
            var config = if (entry.found_existing) try entry.value_ptr.object.clone(arena) else std.json.ObjectMap.empty;
            try config.put(arena, "disabled_tools", value);
            entry.value_ptr.* = .{ .object = config };
        }
        return .{ .object = servers };
    }

    fn applyRunPolicy(self: *Session, arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, refusal: *contract.Refusal) contract.Failure!void {
        if (self.reducer.closed or self.reducer.transport_closed) return error.SessionClosed;
        if (self.reducer.active != null) return error.RunActive;
        const filters = if (request.tool_choice_json) |raw| blk: {
            const choice = try toolChoice(arena, raw, refusal);
            if (choice.allowed == null and choice.disallowed.len == 0) break :blk "";
            if (self.catalog.len == 0 or (self.reducer.saved and self.config_loaded and self.selection.len == 0)) {
                _ = self.catalog_arena.reset(.retain_capacity);
                self.catalog = &.{};
                self.catalog = try self.readMcp(self.catalog_arena.allocator(), self.reducer.thread_id, refusal);
            }
            break :blk try self.toolFilters(arena, choice, refusal);
        } else "";
        const blocked = if (request.skill_choice_json) |raw| blk: {
            const choice = std.json.parseFromSliceLeaky(SkillChoice, arena, raw, .{}) catch |err| {
                if (err == error.OutOfMemory) return error.OutOfMemory;
                return refusal.unsupported(contract.feature_skill_selection, contract.reason_unsatisfiable);
            };
            break :blk try canonicalSkills(arena, choice.disallowed);
        } else &.{};
        if (self.config_loaded and sameSkills(self.skill_selection, blocked) and std.mem.eql(u8, self.selection, filters)) return;
        if (!self.reducer.saved) return refusal.fail(error.BackendFailed, "a first Codex run's choice must ride the open message");

        var host = self.reducer.hostPermissions();
        host.mcp_servers = try self.selectedMcp(arena, filters, refusal);
        host.skill_config = try self.selectedSkills(arena, blocked, refusal);
        self.config_loaded = false;
        self.watch_close = true;
        self.saw_close = false;
        defer self.watch_close = false;
        var params: std.json.ObjectMap = .empty;
        try params.put(arena, "threadId", .{ .string = self.reducer.thread_id });
        const unsubscribed = try self.policyCall(arena, "thread/unsubscribe", .{ .object = params }, refusal);
        if (std.mem.eql(u8, native.text(unsubscribed, &.{"status"}), "unsubscribed")) {
            const deadline = monotonic() +| @min(self.owner.config.request_timeout_ns, 5 * std.time.ns_per_s);
            while (!self.saw_close and !self.ended and monotonic() < deadline) {
                _ = try self.step(self.owner.config.poll_ns);
            }
        }
        const loaded = try self.policyCall(arena, "thread/loaded/list", .{ .object = .empty }, refusal);
        const threads = native.pointer(loaded, &.{"data"}) orelse return error.BackendFailed;
        if (threads != .array) return error.BackendFailed;
        for (threads.array.items) |thread| {
            if (thread != .string or std.mem.eql(u8, thread.string, self.reducer.thread_id))
                return refusal.fail(error.BackendFailed, "Codex could not confirm that the thread unloaded");
        }
        const resumed = try self.policyCall(arena, "thread/resume", try native.threadResumeParams(arena, self.reducer.thread_id, host), refusal);
        if (!native.decodes(resumed, native.thread_resume_response) or
            !std.mem.eql(u8, native.text(resumed, &.{ "thread", "id" }), self.reducer.thread_id) or
            native.unconfirmedHostPermission(host, resumed) != null)
            return refusal.fail(error.BackendFailed, "Codex could not reattach the thread with the run policy");
        const keep = self.source_arena.allocator();
        const previous = self.selection;
        self.selection = try keep.dupe(u8, filters);
        keep.free(previous);
        try self.keepSkillChoice(blocked);
        self.config_loaded = true;
    }

    const SkillChoice = struct { disallowed: []const []const u8 };

    fn canonicalSkills(arena: std.mem.Allocator, names: []const []const u8) ![]const []const u8 {
        const sorted = try arena.dupe([]const u8, names);
        std.mem.sort([]const u8, sorted, {}, lessName);
        var count: usize = 0;
        for (sorted) |name| {
            if (count > 0 and std.mem.eql(u8, sorted[count - 1], name)) continue;
            sorted[count] = name;
            count += 1;
        }
        return sorted[0..count];
    }

    fn lessName(_: void, left: []const u8, right: []const u8) bool {
        return std.mem.lessThan(u8, left, right);
    }

    fn sameSkills(left: []const []const u8, right: []const []const u8) bool {
        if (left.len != right.len) return false;
        for (left, right) |a, b| {
            if (!std.mem.eql(u8, a, b)) return false;
        }
        return true;
    }

    fn keepSkillChoice(self: *Session, blocked: []const []const u8) !void {
        _ = self.skill_arena.reset(.retain_capacity);
        self.skill_selection = &.{};
        const keep = self.skill_arena.allocator();
        const names = try keep.alloc([]const u8, blocked.len);
        for (blocked, names) |name, *out| out.* = try keep.dupe(u8, name);
        self.skill_selection = names;
    }

    fn selectedSkills(self: *Session, arena: std.mem.Allocator, excluded: []const []const u8, refusal: *contract.Refusal) contract.Failure!?std.json.Value {
        if (excluded.len == 0) return null;
        var params: std.json.ObjectMap = .empty;
        const cwd = if (self.reducer.skill_directory.len > 0) self.reducer.skill_directory else self.reducer.options.working_directory;
        if (cwd.len > 0) try params.put(arena, "cwd", .{ .string = cwd });
        const base = try self.policyCall(arena, "config/read", .{ .object = params }, refusal);
        const host = native.pointer(base, &.{"config"}) orelse return error.BackendFailed;
        if (host != .object) return error.BackendFailed;
        var entries = std.json.Array.init(arena);
        if (native.pointer(host, &.{ "skills", "config" })) |prior| {
            if (prior != .array) return error.BackendFailed;
            for (prior.array.items) |entry| {
                if (!contains(excluded, native.text(entry, &.{"name"}))) try entries.append(entry);
            }
        }
        for (excluded) |name| {
            var entry: std.json.ObjectMap = .empty;
            try entry.put(arena, "name", .{ .string = name });
            try entry.put(arena, "enabled", .{ .bool = false });
            try entries.append(.{ .object = entry });
        }
        var config: std.json.ObjectMap = .empty;
        try config.put(arena, "config", .{ .array = entries });
        return .{ .object = config };
    }

    fn skills(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.SkillsListRequest, refusal: *contract.Refusal) contract.Failure!contract.SkillSet {
        const self = cast(ptr);
        if (self.ended or self.reducer.closed) return error.SessionClosed;
        if (!std.mem.eql(u8, request.session_id, self.id)) return error.RunNotFound;
        self.reducer.listSkills() catch |err| return lift(err);
        try self.flush();
        const deadline = monotonic() +| @min(self.owner.config.request_timeout_ns, 5 * std.time.ns_per_s);
        const response = self.awaitMcpStatus(deadline, refusal) catch |err|
            return refusal.fail(err, "Codex could not list the session's skills");
        const data = native.pointer(response, &.{"data"}) orelse return error.BackendFailed;
        if (data != .array or data.array.items.len != 1) return error.BackendFailed;
        const directory = data.array.items[0];
        if (native.pointer(directory, &.{"errors"})) |errors| {
            if (errors != .array or errors.array.items.len > 0) return error.BackendFailed;
        }
        const rows = native.pointer(directory, &.{"skills"}) orelse return error.BackendFailed;
        if (rows != .array) return error.BackendFailed;
        const excluded = if (self.reducer.active) |index| blk: {
            const run = self.reducer.runs.items[index];
            break :blk if (run.admitted and !run.terminal) self.skill_selection else &.{};
        } else &.{};
        var index: std.StringArrayHashMapUnmanaged(oxap_types.SkillDescriptor) = .empty;
        for (rows.array.items) |skill| {
            const name = native.text(skill, &.{"name"});
            const enabled = native.pointer(skill, &.{"enabled"}) orelse return error.BackendFailed;
            if (name.len == 0 or enabled != .bool) return error.BackendFailed;
            const entry = try index.getOrPut(arena, name);
            const effective = enabled.bool and !contains(excluded, name);
            if (entry.found_existing) {
                entry.value_ptr.enabled = entry.value_ptr.enabled or effective;
            } else {
                const owned_name = try arena.dupe(u8, name);
                const description = try arena.dupe(u8, native.text(skill, &.{"description"}));
                entry.value_ptr.* = .{
                    .name = owned_name,
                    .description = description,
                    .enabled = effective,
                };
            }
        }
        const listed = try arena.dupe(oxap_types.SkillDescriptor, index.values());
        std.mem.sort(oxap_types.SkillDescriptor, listed, {}, struct {
            fn less(_: void, left: oxap_types.SkillDescriptor, right: oxap_types.SkillDescriptor) bool {
                return std.mem.lessThan(u8, left.name, right.name);
            }
        }.less);
        return .{ .revision = self.reducer.options.revision, .response = .{ .session_id = self.id, .skills = listed } };
    }

    fn mcpServers(arena: std.mem.Allocator, sources: []const contract.ConfiguredSource) !?std.json.Value {
        if (sources.len == 0) return null;
        var servers = std.json.ObjectMap.empty;
        for (sources) |source| {
            var server = std.json.ObjectMap.empty;
            try server.put(arena, "url", .{ .string = try arena.dupe(u8, source.endpoint) });
            if (source.headers.len != 0) {
                var headers = std.json.ObjectMap.empty;
                for (source.headers) |header| try headers.put(arena, try arena.dupe(u8, header.name), .{ .string = try arena.dupe(u8, header.value) });
                try server.put(arena, "http_headers", .{ .object = headers });
            }
            if (source.approve_tools) try server.put(arena, "default_tools_approval_mode", .{ .string = "approve" });
            try servers.put(arena, try arena.dupe(u8, source.id), .{ .object = server });
        }
        return .{ .object = servers };
    }

    fn publicSources(arena: std.mem.Allocator, sources: []const contract.ConfiguredSource) ![]oxap_types.ToolSourceDescriptor {
        const published = try arena.alloc(oxap_types.ToolSourceDescriptor, sources.len);
        for (sources, published) |source, *entry| {
            const id = try arena.dupe(u8, source.id);
            const endpoint = try arena.dupe(u8, source.endpoint);
            const display_name = if (source.display_name.len == 0) null else try arena.dupe(u8, source.display_name);
            entry.* = .{ .id = id, .kind = "remote", .protocol = "mcp", .endpoint = endpoint, .display_name = display_name };
        }
        return published;
    }

    fn construct(owner: *Adapter, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!*Session {
        const gpa = owner.allocator;
        const config = owner.config;
        const self = try gpa.create(Session);
        errdefer gpa.destroy(self);
        const id = if (request.session_id.len > 0) try gpa.dupe(u8, request.session_id) else try mint(owner, gpa, "session");
        errdefer gpa.free(id);
        const participant = try gpa.dupe(u8, request.participant);
        errdefer gpa.free(participant);
        const reducer_arena = try gpa.create(std.heap.ArenaAllocator);
        errdefer gpa.destroy(reducer_arena);
        reducer_arena.* = std.heap.ArenaAllocator.init(gpa);
        errdefer reducer_arena.deinit();
        const resume_thread_id: []const u8 = if (request.reopen) try reducer_arena.allocator().dupe(u8, request.native_session_id) else "";
        const settings = try codexSettings(arena, request, refusal);
        var source_arena = std.heap.ArenaAllocator.init(gpa);
        errdefer source_arena.deinit();
        const sources = try publicSources(source_arena.allocator(), request.private_tool_sources);
        const argv = try std.mem.concat(arena, []const u8, &.{ config.args, try serverArgs(arena, config) });
        const transport = process.Transport.open(gpa, .{
            .executable = config.executable,
            .args = argv,
            .environment = config.environment,
            .stderr_redaction = config.stderr_redaction,
            .discard_stderr = sources.len > 0,
            .working_directory = config.working_directory,
            .frame_limit = config.frame_limit,
            .exit_grace_ns = config.exit_grace_ns,
        }) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            const message = try std.fmt.allocPrint(arena, "the codex app-server could not start: {s}", .{@errorName(err)});
            return refusal.fail(error.BackendFailed, message);
        };
        self.* = .{
            .owner = owner,
            .gpa = gpa,
            .id = id,
            .participant = participant,
            .reducer_arena = reducer_arena,
            .transport = transport,
            .source_arena = source_arena,
            .catalog_arena = std.heap.ArenaAllocator.init(gpa),
            .skill_arena = std.heap.ArenaAllocator.init(gpa),
            .sources = sources,
            .reducer = session.Reducer.init(reducer_arena, .{
                .session_id = id,
                .participant = participant,
                .model = config.model,
                .working_directory = config.working_directory orelse "",
                .approval_policy = config.approval_policy,
                .sandbox = config.sandbox,
                .resume_thread_id = resume_thread_id,
                .reopen = request.reopen,
                .settings = settings.native,
                .compaction_auto = settings.auto,
                .revision = owner.routeDescriptor().capability_revision,
                .counter = &owner.ids,
                .tagged = owner.config.ids,
                .now_ms = wallClock,
            }),
        };
        return self;
    }

    const Chosen = struct { native: native.Settings = .{}, auto: bool = false };

    fn codexSettings(arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!Chosen {
        var chosen = Chosen{};
        if (request.reasoning_level) |level| {
            chosen.native.reasoning_effort = effortFor(level) orelse return refusal.unsupportedField(contract.feature_session_reasoning, contract.reason_unsatisfiable, "reasoning_level");
        }
        const raw = request.compaction_policy_json orelse return chosen;
        const parsed = std.json.parseFromSliceLeaky(std.json.Value, arena, raw, .{}) catch return refusal.unsupportedField(contract.feature_compaction_policy, contract.reason_unsatisfiable, "compaction_policy");
        const kind = if (parsed == .object) (if (parsed.object.get("kind")) |value| (if (value == .string) value.string else "") else "") else "";
        if (std.mem.eql(u8, kind, "auto")) {
            chosen.auto = true;
            return chosen;
        }
        if (std.mem.eql(u8, kind, "tokens")) {
            const tokens = parsed.object.get("tokens") orelse return refusal.unsupportedField(contract.feature_compaction_policy, contract.reason_unsatisfiable, "compaction_policy");
            if (tokens != .integer) return refusal.unsupportedField(contract.feature_compaction_policy, contract.reason_unsatisfiable, "compaction_policy");
            chosen.native.auto_compact_token_limit = tokens.integer;
            return chosen;
        }
        return refusal.unsupportedField(contract.feature_compaction_policy, contract.reason_unsatisfiable, "compaction_policy");
    }

    fn mint(owner: *Adapter, allocator: std.mem.Allocator, kind: []const u8) ![]u8 {
        if (owner.config.ids) |ids| return ids.mint(allocator, kind);
        owner.ids += 1;
        return std.fmt.allocPrint(allocator, "{s}-{d}", .{ kind, owner.ids });
    }

    fn handle(self: *Session) contract.Session {
        return .{ .ptr = self, .vtable = &vtable };
    }

    const vtable = contract.Session.VTable{
        .id = idOf,
        .state = state,
        .submit = submit,
        .compact = requestCompact,
        .resolve = resolve,
        .cancel = cancel,
        .pump = pump,
        .drain = drain,
        .drain_mixed = drain,
        .readable = readable,
        .activity = activity,
        .live_work = liveWork,
        .close = close,
        .native_id = nativeId,
        .update_settings = updateSettings,
        .tools = tools,
        .skills = skills,
        .tool_attribution = toolAttribution,
    };

    fn lessTool(_: void, left: oxap_types.ToolDefinition, right: oxap_types.ToolDefinition) bool {
        return std.mem.lessThan(u8, left.name, right.name);
    }

    fn toolAttribution(ptr: *anyopaque) ?contract.ToolAttribution {
        return cast(ptr).reducer.served_tools;
    }

    fn awaitMcpStatus(self: *Session, deadline: u64, refusal: *contract.Refusal) contract.Failure!std.json.Value {
        while (self.reducer.settled.items.len == 0 and !self.ended) {
            const remaining = deadline -| monotonic();
            if (remaining == 0) {
                self.reducer.expireMcpStatus();
                return refusal.fail(error.BackendFailed, "Codex MCP tool catalog timed out");
            }
            _ = try self.step(@min(self.owner.config.poll_ns, remaining));
        }
        if (self.reducer.settled.items.len > 0) {
            const settled = self.reducer.settled.orderedRemove(0);
            if (settled == .mcp_status) return settled.mcp_status;
        }
        return refusal.fail(error.BackendFailed, "Codex could not list the thread's MCP tools");
    }

    fn tools(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.ToolsListRequest, refusal: *contract.Refusal) contract.Failure!contract.ToolSet {
        const self = cast(ptr);
        if (self.ended or self.reducer.closed) return error.SessionClosed;
        const scoped = request.session_id orelse "";
        if (scoped.len > 0 and !std.mem.eql(u8, scoped, self.id)) return error.RunNotFound;
        if (!request.allowsDegraded(contract.feature_tools_list)) return refusal.degraded(contract.feature_tools_list);
        var result: contract.ToolSet = .{
            .revision = self.reducer.options.revision,
            .response = .{ .session_id = request.session_id },
        };
        if (scoped.len == 0) return result;

        var sources = std.ArrayList(oxap_types.ToolSourceDescriptor).empty;
        try sources.appendSlice(arena, self.sources);
        var definitions = std.ArrayList(oxap_types.ToolDefinition).empty;
        var attribution: contract.ToolAttribution = .empty;
        const keep = self.owned();
        const rows = if (!self.config_loaded or self.selection.len != 0)
            self.catalog
        else
            try self.readMcp(arena, self.reducer.thread_id, refusal);
        for (rows) |server| {
            const id = native.text(server, &.{"name"});
            const entries = native.pointer(server, &.{"tools"}) orelse return error.BackendFailed;
            if (id.len == 0 or entries != .object) return error.BackendFailed;
            for (sources.items) |source| {
                if (std.mem.eql(u8, id, source.id)) break;
            } else {
                const copied_id = try arena.dupe(u8, id);
                const kind = if (native.text(server, &.{"httpOrigin"}).len > 0) "remote" else "process";
                try sources.append(arena, .{ .id = copied_id, .kind = kind, .protocol = "mcp" });
            }
            for (entries.object.values()) |tool| {
                const raw_name = native.text(tool, &.{"name"});
                const schema = native.pointer(tool, &.{"inputSchema"}) orelse return error.BackendFailed;
                if (raw_name.len == 0 or schema != .object) return error.BackendFailed;
                const name = try session.Reducer.mcpToolName(keep, id, raw_name);
                const entry = try attribution.getOrPut(keep, name);
                if (entry.found_existing) return error.BackendFailed;
                entry.value_ptr.* = try keep.dupe(u8, id);
                const description = native.text(tool, &.{"description"});
                const schema_json = try rpc.encodeValue(arena, schema);
                const public_name = try arena.dupe(u8, name);
                const public_id = try arena.dupe(u8, id);
                const public_description = if (description.len > 0) try arena.dupe(u8, description) else null;
                try definitions.append(arena, .{
                    .name = public_name,
                    .description = public_description,
                    .input_schema_json = schema_json,
                    .execution_owner = session.execution_owner,
                    .source = public_id,
                });
            }
        }
        result.response.sources = try sources.toOwnedSlice(arena);
        std.mem.sort(oxap_types.ToolDefinition, definitions.items, {}, lessTool);
        result.response.tools = try definitions.toOwnedSlice(arena);
        self.reducer.served_tools = attribution;
        return result;
    }

    fn updateSettings(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.SessionSettingsUpdateRequest, refusal: *contract.Refusal) contract.Failure!contract.Updated {
        const self = cast(ptr);
        try contract.refuseUnadvertisedLiveSettings(descriptor, request, refusal);
        if (self.reducer.closed or self.reducer.transport_closed) return error.SessionClosed;
        if (!std.mem.eql(u8, request.session_id, self.id)) return error.RunNotFound;
        if (self.reducer.active != null) return error.RunActive;
        var response = oxap_types.SessionSettingsUpdateResponse{ .session_id = self.id };
        if (request.reasoning_level) |level| {
            const effort = effortFor(level) orelse return refusal.unsupportedField(contract.feature_session_reasoning, contract.reason_unsatisfiable, "reasoning_level");
            response.previous_reasoning_level = reportedLevel(self.reducer.options.settings.reasoning_effort);
            self.reducer.options.settings.reasoning_effort = effort;
            self.pending_effort = effort;
            response.reasoning_level = reportedLevel(effort);
        }
        self.reducer.state.updated_at_ms = self.reducer.now();
        return .{ .response = response, .state = try state(ptr, arena, refusal) };
    }

    fn nativeId(ptr: *anyopaque) []const u8 {
        return cast(ptr).reducer.thread_id;
    }

    fn cast(ptr: *anyopaque) *Session {
        return @ptrCast(@alignCast(ptr));
    }

    fn owned(self: *Session) std.mem.Allocator {
        return self.reducer_arena.allocator();
    }

    fn destroy(self: *Session) void {
        const gpa = self.gpa;
        self.reap();
        self.transport.deinit();
        self.reducer_arena.deinit();
        gpa.destroy(self.reducer_arena);
        self.source_arena.deinit();
        self.catalog_arena.deinit();
        self.skill_arena.deinit();
        gpa.free(self.id);
        gpa.free(self.participant);
        gpa.destroy(self);
    }

    fn reap(self: *Session) void {
        if (self.reaped) return;
        self.reaped = true;
        self.transport.close();
    }

    fn fail(self: *Session, detail: []const u8) contract.Failure!void {
        if (self.ended) return;
        self.ended = true;
        self.reap();
        self.reducer.transportFailed(detail) catch |err| return lift(err);
    }

    fn write(self: *Session, arena: std.mem.Allocator, frame: []const u8, what: []const u8, refusal: *contract.Refusal) contract.Failure!void {
        self.transport.write(frame) catch |err| {
            self.reap();
            const departed = self.transport.departed().departure != .running;
            try self.fail(@errorName(err));
            const message = if (departed)
                try std.fmt.allocPrint(arena, "the codex app-server exited before answering {s}", .{what})
            else
                try std.fmt.allocPrint(arena, "the codex app-server did not take {s}: {s}", .{ what, @errorName(err) });
            return refusal.fail(error.BackendFailed, message);
        };
    }

    fn flush(self: *Session) contract.Failure!void {
        var index: usize = 0;
        while (index < self.reducer.writes.items.len and !self.ended) : (index += 1) {
            self.transport.write(self.reducer.writes.items[index]) catch |err| try self.fail(@errorName(err));
        }
        self.reducer.writes.clearRetainingCapacity();
    }

    fn receive(self: *Session, wait_ns: u64) contract.Failure!?rpc.Message {
        if (self.ended) return null;
        const polled = self.transport.poll(wait_ns) catch |err| {
            try self.fail(@errorName(err));
            return null;
        };
        switch (polled) {
            .quiet => return null,
            .ended => {
                self.reap();
                try self.fail(self.transport.departed().text(self.owned()));
                return null;
            },
            .frame => |bytes| {
                const held = try self.owned().dupe(u8, bytes);
                return rpc.parseMessage(self.owned(), held) catch |err| {
                    if (err == error.OutOfMemory) return error.OutOfMemory;
                    const detail = try std.fmt.allocPrint(self.owned(), "codex app-server rpc: {s}", .{@errorName(err)});
                    try self.fail(detail);
                    return null;
                };
            },
        }
    }

    fn step(self: *Session, wait_ns: u64) contract.Failure!bool {
        const was_ended = self.ended;
        const message = try self.receive(wait_ns) orelse return self.ended != was_ended;
        if (self.watch_close and message.kind == .notification and
            std.mem.eql(u8, message.method, "thread/closed") and
            std.mem.eql(u8, native.text(message.params orelse .null, &.{"threadId"}), self.reducer.thread_id))
        {
            self.saw_close = true;
        }
        const previous = self.reducer.context_usage;
        self.reducer.observe(message) catch |err| return lift(err);
        if (!std.meta.eql(previous, self.reducer.context_usage)) try self.queueContextUpdate();
        try self.flush();
        return true;
    }

    fn queueContextUpdate(self: *Session) contract.Failure!void {
        const arena = self.owned();
        var refusal = contract.Refusal{};
        const snapshot = try state(self, arena, &refusal);
        const id = try mint(self.owner, arena, "context");
        const line = oxap_envelope.serializeEnvelope(.{
            .id = id,
            .session_id = self.id,
            .capability_revision = self.reducer.options.revision,
            .payload = .{ .session_state_updated = snapshot },
        }, arena) catch |err| return lift(err);
        try self.context_updates.append(arena, .{ .after_run_events = self.reducer.envelopes.items.len, .line = line });
    }

    fn handshake(self: *Session, arena: std.mem.Allocator, refusal: *contract.Refusal) contract.Failure!void {
        const params = try native.initializeParams(self.owned(), session.client_name, session.client_version);
        const request = rpc.encode(self.owned(), .{ .request = .{ .id = 0, .method = native.method_initialize, .params = params } }) catch |err| return lift(err);
        try self.write(arena, request, native.method_initialize, refusal);
        const started = monotonic();
        while (true) {
            if (self.ended) return refusal.fail(error.BackendFailed, "the codex app-server exited before answering initialize");
            if (monotonic() -| started > self.owner.config.request_timeout_ns) {
                try self.fail("the codex app-server did not answer initialize in time");
                const message = try std.fmt.allocPrint(arena, "the codex app-server did not answer initialize within {d} ms", .{self.owner.config.request_timeout_ns / std.time.ns_per_ms});
                return refusal.fail(error.BackendFailed, message);
            }
            const message = try self.receive(self.owner.config.poll_ns) orelse continue;
            const answers_initialize = (message.kind == .response or message.kind == .failure) and message.id != null and message.id.?.eql(.{ .integer = 0 });
            if (!answers_initialize) {
                self.reducer.observe(message) catch |err| return lift(err);
                continue;
            }
            if (message.failure) |failure| {
                const detail = try std.fmt.allocPrint(arena, "codex rpc error for initialize: {s}", .{failure.message});
                return refusal.fail(error.BackendFailed, detail);
            }
            if (!native.decodes(message.result.?, native.initialize_response)) return refusal.fail(error.BackendFailed, "the codex app-server answered initialize with a response that does not decode into the pinned native type");
            break;
        }
        const initialized = rpc.encode(self.owned(), .{ .notification = .{ .method = native.method_initialized } }) catch |err| return lift(err);
        try self.write(arena, initialized, native.method_initialized, refusal);
    }

    fn awaitSettled(self: *Session, arena: std.mem.Allocator, method: []const u8, refusal: *contract.Refusal) contract.Failure!session.Settled {
        const started = monotonic();
        while (self.reducer.settled.items.len == 0) {
            if (self.ended) {
                const message = try std.fmt.allocPrint(arena, "the codex app-server exited before answering {s}", .{method});
                return refusal.fail(error.BackendFailed, message);
            }
            if (monotonic() -| started > self.owner.config.request_timeout_ns) {
                try self.fail("the codex app-server stopped answering");
                self.reducer.settled.clearRetainingCapacity();
                const message = try std.fmt.allocPrint(arena, "the codex app-server did not answer {s} within {d} ms", .{ method, self.owner.config.request_timeout_ns / std.time.ns_per_ms });
                return refusal.fail(error.BackendFailed, message);
            }
            _ = try self.step(self.owner.config.poll_ns);
        }
        return self.reducer.settled.orderedRemove(0);
    }

    fn idOf(ptr: *anyopaque) []const u8 {
        return cast(ptr).id;
    }

    fn state(ptr: *anyopaque, arena: std.mem.Allocator, refusal: *contract.Refusal) contract.Failure!oxap_types.SessionState {
        _ = refusal;
        const self = cast(ptr);
        if (self.reducer.closed or self.reducer.transport_closed) return error.SessionClosed;
        const current = self.reducer.state;
        const active_run_id: ?[]const u8 = if (current.active_run_id.len > 0) try arena.dupe(u8, current.active_run_id) else null;
        const current_model_id: ?[]const u8 = if (current.current_model_id.len > 0) try arena.dupe(u8, current.current_model_id) else null;
        const transcript_cursor: ?[]const u8 = if (current.transcript_cursor.len > 0) try arena.dupe(u8, current.transcript_cursor) else null;
        return .{
            .session_id = self.id,
            .status = std.meta.stringToEnum(oxap_types.SessionStatus, current.status) orelse .running,
            .active_run_id = active_run_id,
            .active_runs = try self.reducer.steerState(arena),
            .current_model_id = current_model_id,
            .transcript_cursor = transcript_cursor,
            .updated_at_ms = if (current.updated_at_ms > 0) current.updated_at_ms else null,
            .recovered = current.recovered,
            .sources = self.sources,
            .context_usage = self.reducer.context_usage,
            .reasoning_level = reportedLevel(self.reducer.options.settings.reasoning_effort),
            .compaction_policy_json = try reportedPolicy(arena, self.reducer.options),
        };
    }

    fn inlineImage(self: *Session, arena: std.mem.Allocator, image: oxap_types.ImagePart, total: *usize, refusal: *contract.Refusal) contract.Failure!native.TurnInput {
        const data = image.data orelse "";
        const mime = image.media_type orelse "";
        const types = [_][]const u8{ "image/png", "image/jpeg", "image/gif", "image/webp" };
        for (types) |allowed| {
            if (std.mem.eql(u8, mime, allowed)) break;
        } else return refusal.fail(error.InvalidSubmission, "inline images require PNG, JPEG, GIF or WebP media_type");
        if (image.url != null or data.len == 0) return refusal.fail(error.InvalidSubmission, "image input requires inline base64 data");
        if (data.len > max_encoded_images - total.*) return refusal.fail(error.InvalidSubmission, "inline images exceed 6 MiB of base64 per submission");
        const decoder = std.base64.standard.Decoder;
        const invalid = "image input requires valid standard base64";
        const size = decoder.calcSizeForSlice(data) catch return refusal.fail(error.InvalidSubmission, invalid);
        if (size > max_decoded_image) return refusal.fail(error.InvalidSubmission, "an inline image exceeds 4 MiB decoded");
        const decoded = try self.gpa.alloc(u8, size);
        defer self.gpa.free(decoded);
        decoder.decode(decoded, data) catch return refusal.fail(error.InvalidSubmission, invalid);
        total.* += data.len;
        return .{ .image_url = try std.fmt.allocPrint(arena, "data:{s};base64,{s}", .{ mime, data }) };
    }

    fn invalidSteer(refusal: *contract.Refusal, reason: []const u8) contract.Failure {
        refusal.reason = reason;
        return error.InvalidSteerTarget;
    }

    fn steerTarget(self: *Session, target: ?[]const u8, refusal: *contract.Refusal) contract.Failure!usize {
        if (self.reducer.closed or self.reducer.transport_closed) return error.SessionClosed;
        const index = if (target) |run_id|
            self.reducer.admittedRun(run_id) orelse return invalidSteer(refusal, "unknown_target")
        else
            self.reducer.active orelse return invalidSteer(refusal, "no_active_run");
        const run = self.reducer.runs.items[index];
        if (run.terminal) return invalidSteer(refusal, "terminal");
        if (run.compact != .none) return invalidSteer(refusal, "no_model_turn");
        if (!run.started) return invalidSteer(refusal, if (target != null) "queued" else "no_active_run");
        if (run.cancel_in_flight or run.cancel_pending) return invalidSteer(refusal, "not_steerable");
        return index;
    }

    fn requestCompact(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.SessionCompactRequest, _: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
        const self = cast(ptr);
        if (!std.mem.eql(u8, request.session_id, self.id)) return error.InvalidSubmission;
        switch (request.delivery) {
            .auto => {},
            .queue => return refusal.unsupported("session.message.delivery.queue", contract.reason_unadvertised),
            .steer, .btw => return refusal.unsupportedField(contract.feature_session_compact, contract.reason_unsatisfiable, "delivery"),
        }
        if (request.continue_run) return refusal.unsupportedField(contract.feature_session_compact, contract.reason_unsatisfiable, "continue");
        if (request.focus != null and !request.allowsDegraded(contract.feature_session_compact)) return refusal.degraded(contract.feature_session_compact);
        self.reducer.requestCompact() catch |err| return switch (err) {
            error.SessionClosed => error.SessionClosed,
            error.RunActive => error.RunActive,
            else => lift(err),
        };
        return self.awaitAdmission(arena, native.method_compact, .auto, null, refusal);
    }

    fn submit(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
        const self = cast(ptr);
        const steering = request.delivery == .steer;
        const route = self.owner.routeDescriptor();
        if (steering) try contract.refuseSteerControls(route, request, refusal) else try contract.refuseUnadvertisedControls(route, request, refusal);
        if (request.model_id) |model| {
            if (model.len == 0) return refusal.missingModel("");
        }
        if (request.output_schema_json) |schema| {
            if (try session.outputSchemaDefect(arena, schema)) |detail| {
                refusal.* = .{ .feature = "run.structured_output", .reason = contract.reason_unsatisfiable, .field = "output_schema", .detail = detail };
                return error.UnsupportedFeature;
            }
        }
        if (!std.mem.eql(u8, request.session_id, self.id) or request.messages.len == 0) return error.InvalidSubmission;
        if (!steering and request.delivery != .auto) return error.InvalidSubmission;
        for (request.allow_degraded_features) |key| {
            if (!std.mem.eql(u8, key, "run.tool_selection") and !std.mem.eql(u8, key, contract.feature_skill_selection)) return error.InvalidSubmission;
        }
        const target = if (steering) try self.steerTarget(request.target_run_id, refusal) else null;
        if (steering and envelope_id.len == 0) return error.InvalidSubmission;
        const inputs = try arena.alloc(session.InputMessage, request.messages.len);
        var encoded: usize = 0;
        for (request.messages, inputs) |message, *input| {
            if (message.role != .user) return error.InvalidSubmission;
            input.* = .{ .id = message.id orelse "" };
            switch (message.content) {
                .text => |content| input.text = content,
                .parts => |parts| {
                    if (parts.len == 0) return error.InvalidSubmission;
                    const items = try arena.alloc(native.TurnInput, parts.len);
                    for (parts, items) |part, *item| item.* = switch (part) {
                        .text => |content| .{ .text = content },
                        .image => |image| try self.inlineImage(arena, image, &encoded, refusal),
                        else => return error.InvalidSubmission,
                    };
                    input.parts = items;
                },
            }
        }
        var model_id = request.model_id;
        if (encoded > 0) {
            const current = self.reducer.state.current_model_id;
            const active_model = if (target) |index| self.reducer.runs.items[index].model else "";
            const model = model_id orelse if (active_model.len > 0) active_model else if (current.len > 0) current else self.owner.default_model;
            if (!self.owner.supportsImages(model)) {
                refusal.* = .{ .feature = image_feature, .reason = contract.reason_unsatisfiable, .model_id = model, .detail = "the effective Codex model does not support inline images" };
                return error.UnsupportedFeature;
            }
            model_id = model;
        }
        const submission: session.Submission = .{
            .messages = inputs,
            .model_id = model_id,
            .effort = self.pending_effort,
            .output_schema = request.output_schema_json,
            .scratch = arena,
            .frame_limit = if (encoded > 0) @min(self.owner.config.frame_limit, max_image_turn_frame) else self.owner.config.frame_limit,
        };
        if (!steering) try self.applyRunPolicy(arena, request, refusal);
        const send = if (target) |index| self.reducer.steer(index, submission, envelope_id) else self.reducer.submit(submission);
        send catch |err| return switch (err) {
            error.ModelNotFound => refusal.missingModel(request.model_id orelse ""),
            error.FrameTooLarge => refusal.fail(error.InvalidSubmission, "the Codex turn exceeds the native frame limit"),
            error.InvalidSubmission, error.UnsupportedInput => error.InvalidSubmission,
            error.SessionClosed, error.NotOpen => error.SessionClosed,
            error.RunActive => error.RunActive,
            else => lift(err),
        };
        const method = if (steering) native.method_turn_steer else native.method_turn_start;
        return self.awaitAdmission(arena, method, request.delivery, target, refusal);
    }

    fn awaitAdmission(self: *Session, arena: std.mem.Allocator, method: []const u8, delivery: oxap_types.RequestedDelivery, target: ?usize, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
        try self.flush();
        const steering = target != null;
        switch (try self.awaitSettled(arena, method, refusal)) {
            .admitted => |admission| {
                if (std.mem.eql(u8, method, native.method_turn_start)) self.pending_effort = "";
                const message_ids = try arena.alloc([]const u8, admission.message_ids.len);
                for (admission.message_ids, message_ids) |source, *slot| slot.* = try arena.dupe(u8, source);
                const submission_id = try arena.dupe(u8, admission.submission_id);
                const run_id = try arena.dupe(u8, admission.run_id);
                const admitted_model: ?[]const u8 = if (admission.model_id.len > 0) try arena.dupe(u8, admission.model_id) else null;
                return .{
                    .session_id = self.id,
                    .accepted = true,
                    .submission_id = submission_id,
                    .requested_delivery = delivery,
                    .effective_delivery = if (steering) .steer else .start,
                    .delivery_resolution = if (steering) null else "session_idle",
                    .admission = if (steering) .steered else .started,
                    .run_id = run_id,
                    .status = admission.status,
                    .target_sequence = admission.target_sequence,
                    .model_id = admitted_model,
                    .message_ids = message_ids,
                };
            },
            .refused => |refused| {
                if (target) |index| {
                    if (self.reducer.runs.items[index].terminal and !self.reducer.transport_closed)
                        return invalidSteer(refusal, "terminal");
                    if (std.mem.eql(u8, refused.message, "no active turn to steer") or
                        std.mem.startsWith(u8, refused.message, "expected active turn id `") or
                        std.mem.startsWith(u8, refused.message, "cannot steer a "))
                        return invalidSteer(refusal, "not_steerable");
                }
                return refusal.fail(error.BackendFailed, try describe(arena, refused));
            },
            else => return refusal.fail(error.BackendFailed, "the codex app-server answered the turn request with an unrelated settlement"),
        }
    }

    fn resolve(ptr: *anyopaque, arena: std.mem.Allocator, resolution: contract.Resolution, refusal: *contract.Refusal) contract.Failure!void {
        _ = arena;
        _ = refusal;
        const self = cast(ptr);
        const translated = switch (resolution) {
            .permission => |request| try ownPermission(self.owned(), request),
            .input => |request| try ownInput(self.owned(), request),
        };
        self.reducer.resolve(translated) catch |err| return switch (err) {
            error.InteractionNotFound, error.InteractionResolved => error.InteractionNotFound,
            error.WrongResponder, error.InvalidResolution => error.InvalidResolution,
            else => lift(err),
        };
        try self.flush();
    }

    fn cancel(ptr: *anyopaque, arena: std.mem.Allocator, run_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.RunCancelResponse {
        const self = cast(ptr);
        const immediate = self.reducer.cancel(run_id) catch |err| return switch (err) {
            error.RunNotFound => error.RunNotFound,
            error.SessionClosed => error.SessionClosed,
            else => lift(err),
        };
        const result = immediate orelse settled: {
            try self.flush();
            break :settled switch (try self.awaitSettled(arena, native.method_turn_interrupt, refusal)) {
                .cancel => |answered| answered,
                .refused => |refused| return refusal.fail(error.BackendFailed, try describe(arena, refused)),
                else => return refusal.fail(error.BackendFailed, "the codex app-server answered turn/interrupt with an unrelated settlement"),
            };
        };
        return .{
            .session_id = self.id,
            .run_id = try arena.dupe(u8, run_id),
            .accepted = result.accepted,
            .status = std.meta.stringToEnum(oxap_types.RunStatus, result.status) orelse .cancelling,
        };
    }

    fn compact(self: *Session) contract.Failure!bool {
        if (self.ended or self.reducer.closed or self.reducer.transport_closed) return false;
        if (self.reducer.active != null) return false;
        if (self.reducer.envelopes.items.len != 0 or self.reducer.writes.items.len != 0 or self.context_updates.items.len != 0) return false;
        if (self.reducer_arena.queryCapacity() <= self.retained +| self.compact_above) return false;
        var fresh = std.heap.ArenaAllocator.init(self.gpa);
        errdefer fresh.deinit();
        var kept = self.reducer.compactInto(&fresh) catch |err| return lift(err);
        self.reducer_arena.deinit();
        self.reducer_arena.* = fresh;
        kept.arena = self.reducer_arena;
        self.reducer = kept;
        self.context_updates = .empty;
        self.retained = self.reducer_arena.queryCapacity();
        return true;
    }

    fn readable(ptr: *anyopaque) ?std.Io.File.Handle {
        const self = cast(ptr);
        return self.transport.readable();
    }

    fn pump(ptr: *anyopaque, wait_ns: u64) contract.Failure!bool {
        const self = cast(ptr);
        _ = try self.compact();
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
        const start = out.items.len;
        errdefer {
            for (out.items[start..]) |event| {
                allocator.free(event.line);
                allocator.free(event.run_id);
            }
            out.shrinkRetainingCapacity(start);
        }
        const runs = self.reducer.envelopes.items;
        const updates = self.context_updates.items;
        try out.ensureUnusedCapacity(allocator, runs.len + updates.len);
        var position: usize = 0;
        for (updates) |update| {
            try appendRunEvents(allocator, runs[position..update.after_run_events], out);
            out.appendAssumeCapacity(.{ .line = try allocator.dupe(u8, update.line), .run_id = "", .sequence = 0 });
            position = update.after_run_events;
        }
        try appendRunEvents(allocator, runs[position..], out);
        self.reducer.envelopes.clearRetainingCapacity();
        self.context_updates.clearRetainingCapacity();
    }

    fn liveWork(ptr: *anyopaque) bool {
        return cast(ptr).reducer.holdsWork();
    }

    fn activity(ptr: *anyopaque) contract.Activity {
        const self = cast(ptr);
        if (self.reducer.active == null) return .idle;
        if (self.reducer.pendingInteraction() != null) return .waiting;
        return .running;
    }

    fn close(ptr: *anyopaque, force: bool) contract.Failure!void {
        _ = force;
        cast(ptr).destroy();
    }
};

fn ownPermission(own: std.mem.Allocator, request: *const oxap_types.PermissionResolveRequest) std.mem.Allocator.Error!session.Resolution {
    const interaction_id = try own.dupe(u8, request.interaction_id);
    const requested_by = try own.dupe(u8, request.requested_by);
    const responded_by = try own.dupe(u8, request.responded_by);
    const session_id = try own.dupe(u8, request.session_id);
    const run_id = try own.dupe(u8, request.run_id);
    const choice_id = try own.dupe(u8, request.choice_id orelse "");
    return .{ .run_id = run_id, .responded_by = responded_by, .permission = .{
        .interaction_id = interaction_id,
        .requested_by = requested_by,
        .responded_by = responded_by,
        .session_id = session_id,
        .run_id = run_id,
        .choice_id = choice_id,
        .granted = request.granted,
        .updates_arguments = request.updated_arguments_json != null,
    } };
}

fn ownInput(own: std.mem.Allocator, request: *const oxap_types.UserInputResolveRequest) std.mem.Allocator.Error!session.Resolution {
    const answers = try own.alloc(session.Answer, request.answers.len);
    for (request.answers, answers) |answer, *slot| {
        const selected = try own.alloc([]const u8, answer.selected_option_ids.len);
        for (answer.selected_option_ids, selected) |option, *copy| copy.* = try own.dupe(u8, option);
        const question_id = try own.dupe(u8, answer.question_id);
        const text = try own.dupe(u8, answer.text orelse "");
        slot.* = .{ .question_id = question_id, .text = text, .selected_option_ids = selected };
    }
    const interaction_id = try own.dupe(u8, request.interaction_id);
    const requested_by = try own.dupe(u8, request.requested_by);
    const responded_by = try own.dupe(u8, request.responded_by);
    const session_id = try own.dupe(u8, request.session_id);
    const run_id = try own.dupe(u8, request.run_id);
    return .{ .run_id = run_id, .responded_by = responded_by, .input = .{
        .interaction_id = interaction_id,
        .requested_by = requested_by,
        .responded_by = responded_by,
        .session_id = session_id,
        .run_id = run_id,
        .answers = answers,
    } };
}

fn describe(arena: std.mem.Allocator, refused: session.Refusal) ![]const u8 {
    if (refused.code) |code| return std.fmt.allocPrint(arena, "codex rpc error for {s} ({d}): {s}", .{ refused.method, code, refused.message });
    return std.fmt.allocPrint(arena, "codex {s}: {s}", .{ refused.method, refused.message });
}

fn appendRunEvents(allocator: std.mem.Allocator, emitted: []const std.json.Value, out: *std.ArrayList(contract.Event)) contract.Failure!void {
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

const efforts = [_]struct { level: []const u8, effort: []const u8 }{
    .{ .level = "off", .effort = "none" },
    .{ .level = "minimal", .effort = "minimal" },
    .{ .level = "low", .effort = "low" },
    .{ .level = "medium", .effort = "medium" },
    .{ .level = "high", .effort = "high" },
    .{ .level = "xhigh", .effort = "xhigh" },
    .{ .level = "max", .effort = "max" },
    .{ .level = "ultra", .effort = "ultra" },
};

fn effortFor(level: []const u8) ?[]const u8 {
    for (efforts) |entry| {
        if (std.mem.eql(u8, entry.level, level)) return entry.effort;
    }
    return null;
}

fn reportedLevel(effort: []const u8) ?[]const u8 {
    for (efforts) |entry| {
        if (std.mem.eql(u8, entry.effort, effort)) return entry.level;
    }
    return null;
}

fn reportedPolicy(arena: std.mem.Allocator, options: session.Options) !?[]const u8 {
    if (options.settings.auto_compact_token_limit) |limit| return try std.fmt.allocPrint(arena, "{{\"kind\":\"tokens\",\"tokens\":{d}}}", .{limit});
    if (options.compaction_auto) return "{\"kind\":\"auto\"}";
    return null;
}

const testing = std.testing;

pub const FakeCodex = struct {
    tmp: std.testing.TmpDir,
    path: []u8,

    pub fn init(allocator: std.mem.Allocator, script: []const u8) !FakeCodex {
        if (builtin.os.tag == .windows) return error.SkipZigTest;
        var tmp = std.testing.tmpDir(.{});
        errdefer tmp.cleanup();
        try tmp.dir.writeFile(testing.io, .{ .sub_path = "codex", .data = script, .flags = .{ .permissions = .executable_file } });
        const cwd = try std.process.currentPathAlloc(testing.io, allocator);
        defer allocator.free(cwd);
        const path = try std.Io.Dir.path.join(allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..], "codex" });
        return .{ .tmp = tmp, .path = path };
    }

    pub fn deinit(self: *FakeCodex, allocator: std.mem.Allocator) void {
        allocator.free(self.path);
        self.tmp.cleanup();
    }

    pub fn written(self: *FakeCodex, allocator: std.mem.Allocator) ![]u8 {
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

    pub fn config(self: *const FakeCodex) Config {
        return .{
            .executable = self.path,
            .environment = &.{"PATH=/usr/bin:/bin"},
            .model = "glm-test",
            .approval_policy = "on-request",
            .sandbox = "workspace-write",
            .exit_grace_ns = 2 * std.time.ns_per_s,
            .request_timeout_ns = 10 * std.time.ns_per_s,
            .poll_ns = 2 * std.time.ns_per_ms,
        };
    }
};

pub const fake_prelude =
    \\#!/bin/sh
    \\exec 3>>"$(dirname "$0")/stdin.log"
    \\take() { IFS= read -r line || exit 0; printf '%s\n' "$line" >&3; }
    \\take; printf '{"id":0,"result":{"userAgent":"codex-fake","codexHome":"/codex","platformFamily":"unix","platformOs":"linux"}}\n'
    \\take
    \\take; printf '{"id":1,"result":{"thread":{"id":"native-thread"}}}\n'
    \\
;

const fake_turn_admitted =
    \\take; printf '{"id":2,"result":{"turn":{"id":"native-turn","status":"inProgress"}}}\n'
    \\printf '{"method":"turn/started","params":{"threadId":"native-thread","turn":{"id":"native-turn","status":"inProgress"}}}\n'
    \\
;

pub const fake_text_turn = fake_turn_admitted ++
    \\printf '{"method":"item/agentMessage/delta","params":{"delta":"fixture-ok","itemId":"message-native","threadId":"native-thread","turnId":"native-turn"}}\n'
    \\printf '{"method":"turn/completed","params":{"threadId":"native-thread","turn":{"id":"native-turn","status":"completed"}}}\n'
    \\
;

pub const fake_approval_turn = fake_turn_admitted ++
    \\printf '{"method":"item/started","params":{"threadId":"native-thread","turnId":"native-turn","item":{"type":"commandExecution","id":"native-item","command":"true","status":"inProgress"}}}\n'
    \\printf '{"id":7,"method":"item/commandExecution/requestApproval","params":{"threadId":"native-thread","turnId":"native-turn","itemId":"native-item","kind":"command","startedAtMs":10,"reason":"needs approval","availableDecisions":["accept","decline","cancel"]}}\n'
    \\take
    \\printf '{"method":"item/completed","params":{"threadId":"native-thread","turnId":"native-turn","item":{"type":"commandExecution","id":"native-item","command":"true","status":"completed","aggregatedOutput":"ok"}}}\n'
    \\printf '{"method":"turn/completed","params":{"threadId":"native-thread","turn":{"id":"native-turn","status":"completed"}}}\n'
    \\
;

pub const fake_interrupted_turn = fake_turn_admitted ++
    \\take; printf '{"id":3,"result":{}}\n'
    \\printf '{"method":"turn/completed","params":{"threadId":"native-thread","turn":{"id":"native-turn","status":"interrupted"}}}\n'
    \\
;

pub const fake_idle = "while take; do :; done\n";

const Probe = struct {
    fake: FakeCodex,
    adapter: Adapter,
    arena: std.heap.ArenaAllocator,
    handle: ?contract.Session = null,

    fn init(self: *Probe, script: []const u8) !void {
        self.fake = try FakeCodex.init(testing.allocator, script);
        self.adapter = Adapter.init(testing.allocator, self.fake.config());
        self.arena = std.heap.ArenaAllocator.init(testing.allocator);
        self.handle = null;
    }

    fn deinit(self: *Probe) void {
        if (self.handle) |opened| opened.teardown();
        self.adapter.deinit();
        self.arena.deinit();
        self.fake.deinit(testing.allocator);
    }

    fn open(self: *Probe, refusal: *contract.Refusal) !contract.Session {
        return self.openWith(.{ .session_id = "s1", .participant = "user" }, refusal);
    }

    fn openWith(self: *Probe, request: contract.OpenRequest, refusal: *contract.Refusal) !contract.Session {
        const opened = try self.adapter.adapter().vtable.open(&self.adapter, self.arena.allocator(), request, refusal);
        self.handle = opened;
        return opened;
    }

    fn submit(self: *Probe, text: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
        const messages = try self.arena.allocator().dupe(oxap_types.Message, &.{.{ .role = .user, .content = .{ .text = text } }});
        const request = oxap_types.MessageSubmitRequest{ .session_id = "s1", .messages = messages, .delivery = .auto };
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

    fn waitWritten(self: *Probe, needle: []const u8) ![]u8 {
        var rounds: usize = 0;
        while (rounds < 400) : (rounds += 1) {
            const written = try self.fake.written(self.arena.allocator());
            if (std.mem.indexOf(u8, written, needle) != null) return written;
            _ = try self.handle.?.pump(5 * std.time.ns_per_ms);
        }
        return error.FrameNeverWritten;
    }

    fn payloadOf(self: *Probe, event: contract.Event) !std.json.ObjectMap {
        const parsed = try std.json.parseFromSliceLeaky(std.json.Value, self.arena.allocator(), event.line, .{});
        return parsed.object.get("payload").?.object;
    }
};

fn kinds(allocator: std.mem.Allocator, events: []const contract.Event) ![]const []const u8 {
    const names = try allocator.alloc([]const u8, events.len);
    for (events, names) |event, *name| {
        const parsed = try std.json.parseFromSliceLeaky(std.json.Value, allocator, event.line, .{});
        name.* = parsed.object.get("type").?.string;
    }
    return names;
}

test "the live descriptor extends the pinned features with steer and manual compaction" {
    try testing.expectEqual(.degraded, descriptor.level("session.compact"));
    try testing.expectEqual(.native, descriptor.level("run.compaction"));
    try testing.expectEqual(.native, descriptor.level("session.message.delivery.steer"));
    try testing.expectEqual(session.features.len + session.compact_features.len + 1, descriptor.features.len);
    var index: usize = 0;
    for (descriptor.features) |served| {
        if (std.mem.eql(u8, served.key, "session.message.delivery.steer")) continue;
        const pinned = (session.features ++ session.compact_features)[index];
        index += 1;
        try testing.expectEqualStrings(pinned.name, served.key);
        try testing.expectEqualStrings(pinned.level, @tagName(served.level));
        try testing.expectEqualStrings(pinned.reason, served.reason orelse "");
        try testing.expectEqualStrings(pinned.scope, served.scope orelse "");
    }
}

test "an open writes the pinned initialize, initialized and thread/start frames before handing the session out" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);

    const scratch = probe.arena.allocator();
    const conversation = try std.json.parseFromSliceLeaky(std.json.Value, scratch, @embedFile("codex_conversation"), .{});
    var pinned = std.ArrayList([]const u8).empty;
    for (conversation.object.get("frames").?.array.items) |frame| {
        if (std.mem.eql(u8, frame.object.get("direction").?.string, "client_to_server")) try pinned.append(scratch, frame.object.get("frame").?.string);
    }
    const written = try probe.fake.written(scratch);
    var lines = std.mem.splitScalar(u8, std.mem.trimEnd(u8, written, "\n"), '\n');
    for (pinned.items[0..3]) |want| try testing.expectEqualStrings(want, lines.next().?);
    try testing.expect(lines.next() == null);
}

test "a turn is admitted on its turn/start answer and settles on turn/completed" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_text_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);

    const admitted = try probe.submit("hello", &refusal);
    try testing.expect(admitted.accepted);
    try testing.expectEqualStrings("s1", admitted.session_id);
    try testing.expectEqualStrings("glm-test", admitted.model_id.?);
    try testing.expectEqual(@as(usize, 1), admitted.message_ids.len);

    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.pumpUntil("run.completed", &seen);
    const names = try kinds(probe.arena.allocator(), seen.items);
    try testing.expectEqualStrings("run.started", names[0]);
    try testing.expectEqualStrings("run.completed", names[names.len - 1]);
    for (seen.items, 1..) |event, sequence| {
        try testing.expectEqualStrings(admitted.run_id.?, event.run_id);
        try testing.expectEqual(@as(u64, sequence), event.sequence);
        try testing.expect(std.mem.indexOf(u8, event.line, "\"capability_revision\":\"" ++ capability_revision ++ "\"") != null);
    }
    try testing.expectEqual(contract.Activity.idle, probe.handle.?.activity());
}

test "native steer settles on the original run or drops before its terminal" {
    const script = fake_prelude ++ fake_turn_admitted ++
        \\take
        \\printf '{"method":"item/completed","params":{"threadId":"native-thread","turnId":"native-turn","item":{"type":"userMessage","id":"native-message","clientId":"apply-steer"}}}\n'
        \\printf '{"id":3,"result":{"turnId":"native-turn"}}\n'
        \\take
        \\printf '{"method":"turn/completed","params":{"threadId":"native-thread","turn":{"id":"native-turn","status":"completed"}}}\n'
        \\printf '{"id":4,"result":{"turnId":"native-turn"}}\n'
        \\
    ++ fake_idle;
    var probe: Probe = undefined;
    try probe.init(script);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const handle = try probe.open(&refusal);
    const admitted = try probe.submit("first", &refusal);
    const arena = probe.arena.allocator();
    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.pumpUntil("run.started", &seen);
    var messages = [_]oxap_types.Message{.{ .role = .user, .content = .{ .text = "adjust" } }};
    var request = oxap_types.MessageSubmitRequest{
        .session_id = "s1",
        .messages = &messages,
        .delivery = .steer,
        .target_run_id = "stale",
    };
    try testing.expectError(error.InvalidSteerTarget, handle.submit(arena, &request, "stale-steer", &refusal));
    request.target_run_id = admitted.run_id;
    for ([_][]const u8{ "apply-steer", "drop-steer" }, 1..) |id, sequence| {
        const steered = try handle.submit(arena, &request, id, &refusal);
        try testing.expectEqual(oxap_types.Admission.steered, steered.admission);
        try testing.expectEqualStrings(admitted.run_id.?, steered.run_id.?);
        try testing.expectEqual(@as(?u64, sequence), steered.target_sequence);
    }
    _ = try probe.pumpUntil("run.completed", &seen);
    try testing.expectEqual(@as(usize, 4), seen.items.len);
    try testing.expectEqualStrings("run.steer.applied", (try kinds(arena, seen.items))[1]);
    try testing.expectEqualStrings("run.steer.dropped", (try kinds(arena, seen.items))[2]);
    try testing.expect(std.mem.indexOf(u8, seen.items[1].line, "\"request_id\":\"apply-steer\"") != null);
    try testing.expect(std.mem.indexOf(u8, seen.items[2].line, "\"request_id\":\"drop-steer\"") != null);
    try testing.expectEqualStrings("run_terminated", (try probe.payloadOf(seen.items[2])).get("reason").?.object.get("code").?.string);
    try testing.expectError(error.InvalidSteerTarget, handle.submit(arena, &request, "late-steer", &refusal));
    const written = try probe.fake.written(arena);
    try testing.expectEqual(@as(usize, 1), std.mem.count(u8, written, "\"method\":\"turn/start\""));
    try testing.expectEqual(@as(usize, 2), std.mem.count(u8, written, "\"method\":\"turn/steer\""));
    try testing.expectEqual(@as(usize, 2), std.mem.count(u8, written, "\"expectedTurnId\":\"native-turn\""));
}

test "state reports the settled run's last sequence as its transcript cursor" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_text_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    const fresh = try probe.handle.?.state(probe.arena.allocator(), &refusal);
    try testing.expect(fresh.transcript_cursor == null);
    _ = try probe.submit("hello", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    const completed = try probe.pumpUntil("run.completed", &seen);
    const settled = try probe.handle.?.state(probe.arena.allocator(), &refusal);
    try testing.expectEqualStrings(try std.fmt.allocPrint(probe.arena.allocator(), "{d}", .{completed.sequence}), settled.transcript_cursor.?);
}

test "a second submission while a run is live is refused run_active" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_interrupted_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submit("first", &refusal);
    try testing.expectError(error.RunActive, probe.submit("second", &refusal));
}

test "an approval raises a permission interaction and the operator's choice reaches the child" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_approval_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submit("run true", &refusal);

    var seen = std.ArrayList(contract.Event).empty;
    const asked = try probe.pumpUntil("action.permission.requested", &seen);
    try testing.expectEqual(contract.Activity.waiting, probe.handle.?.activity());
    const payload = try probe.payloadOf(asked);
    const request = oxap_types.PermissionResolveRequest{
        .interaction_id = payload.get("interaction_id").?.string,
        .requested_by = payload.get("requested_by").?.string,
        .responded_by = payload.get("responded_by").?.string,
        .session_id = payload.get("session_id").?.string,
        .run_id = payload.get("run_id").?.string,
        .granted = true,
        .choice_id = "accept",
    };
    try probe.handle.?.resolve(probe.arena.allocator(), .{ .permission = &request }, &refusal);
    _ = try probe.waitWritten("{\"id\":7,\"result\":{\"decision\":\"accept\"}}");
    _ = try probe.pumpUntil("run.completed", &seen);
    try testing.expectError(error.InteractionNotFound, probe.handle.?.resolve(probe.arena.allocator(), .{ .permission = &request }, &refusal));
}

test "a cancel interrupts the exact turn, answers cancelling, and the run settles cancelled" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_interrupted_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    const admitted = try probe.submit("long", &refusal);

    const cancelled = try probe.handle.?.cancel(probe.arena.allocator(), admitted.run_id.?, &refusal);
    try testing.expect(cancelled.accepted);
    try testing.expectEqual(oxap_types.RunStatus.cancelling, cancelled.status);
    _ = try probe.waitWritten("{\"id\":3,\"method\":\"turn/interrupt\",\"params\":{\"threadId\":\"native-thread\",\"turnId\":\"native-turn\"}}");
    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.pumpUntil("run.cancelled", &seen);
    try testing.expectError(error.RunNotFound, probe.handle.?.cancel(probe.arena.allocator(), "run-unknown", &refusal));
}

const fake_resume_prelude =
    \\#!/bin/sh
    \\exec 3>>"$(dirname "$0")/stdin.log"
    \\take() { IFS= read -r line || exit 0; printf '%s\n' "$line" >&3; }
    \\take; printf '{"id":0,"result":{"userAgent":"codex-fake","codexHome":"/codex","platformFamily":"unix","platformOs":"linux"}}\n'
    \\take
    \\
;

test "a reopen resumes the bound thread and reports the model it resumed under" {
    var probe: Probe = undefined;
    try probe.init(fake_resume_prelude ++
        \\take; printf '{"id":1,"result":{"thread":{"id":"native-thread"},"model":"gpt-resumed","modelProvider":"openai","cwd":"/work","approvalPolicy":"on-request","approvalsReviewer":"user","sandbox":{"type":"workspaceWrite"}}}\n'
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.openWith(.{ .session_id = "s1", .participant = "user", .reopen = true, .native_session_id = "native-thread" }, &refusal);
    try testing.expectEqualStrings("native-thread", opened.nativeId());
    _ = try probe.waitWritten("{\"id\":1,\"method\":\"thread/resume\",\"params\":{\"threadId\":\"native-thread\",\"approvalPolicy\":\"on-request\",\"sandbox\":\"workspace-write\"}}");
    const reopened = try opened.state(probe.arena.allocator(), &refusal);
    try testing.expect(reopened.recovered);
    try testing.expectEqualStrings("gpt-resumed", reopened.current_model_id.?);
}

test "state serializes the renewed source after the first turn of a reopened session" {
    var probe: Probe = undefined;
    try probe.init(fake_resume_prelude ++
        \\take; printf '{"id":1,"result":{"thread":{"id":"native-thread"},"model":"gpt-resumed","modelProvider":"openai","cwd":"/work","approvalPolicy":"on-request","approvalsReviewer":"user","sandbox":{"type":"workspaceWrite"}}}\n'
        \\
    ++ fake_text_turn ++ fake_idle);
    defer probe.deinit();
    const arena = probe.arena.allocator();
    var refusal = contract.Refusal{};
    var sources_at_open = [_]contract.ConfiguredSource{.{ .id = "tools", .kind = "remote", .endpoint = "https://original.example" }};
    var request = contract.OpenRequest{ .session_id = "s1", .participant = "user", .private_tool_sources = &sources_at_open };
    const original = try probe.openWith(request, &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.submit("before close", &refusal);
    _ = try probe.pumpUntil("run.completed", &seen);
    request.native_session_id = try arena.dupe(u8, original.nativeId());
    try original.close();
    probe.handle = null;

    request.reopen = true;
    sources_at_open[0].endpoint = "https://renewed.example";
    sources_at_open[0].display_name = "Renewed tools";
    const reopened = try probe.openWith(request, &refusal);
    const live = Session.cast(reopened.ptr);
    live.compact_above = 0;
    _ = try probe.submit("after reopen", &refusal);
    _ = try probe.pumpUntil("run.completed", &seen);
    _ = try reopened.pump(0);

    const state_response = try reopened.state(arena, &refusal);
    const line = try oxap_envelope.serializeEnvelope(.{
        .id = "state",
        .in_reply_to = "read",
        .session_id = "s1",
        .payload = .{ .session_state_response = state_response },
    }, arena);
    const payload = (try std.json.parseFromSliceLeaky(std.json.Value, arena, line, .{})).object.get("payload").?.object;
    const sources = payload.get("sources").?.array.items;
    try testing.expectEqual(@as(usize, 1), sources.len);
    try testing.expectEqualStrings("tools", sources[0].object.get("id").?.string);
    try testing.expectEqualStrings("Renewed tools", sources[0].object.get("display_name").?.string);
    try testing.expectEqualStrings("https://renewed.example", sources[0].object.get("endpoint").?.string);
}

fn reopenedLevel(comptime effort: []const u8, requested: ?[]const u8) !?[]const u8 {
    var probe: Probe = undefined;
    try probe.init(fake_resume_prelude ++
        \\take; printf '{"id":1,"result":{"thread":{"id":"native-thread"},"model":"gpt-resumed","modelProvider":"openai","cwd":"/work","approvalPolicy":"on-request","approvalsReviewer":"user","sandbox":{"type":"workspaceWrite"},"reasoningEffort":"
    ++ effort ++
        \\"}}\n'
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.openWith(.{ .session_id = "s1", .participant = "user", .reopen = true, .native_session_id = "native-thread", .reasoning_level = requested }, &refusal);
    _ = try probe.waitWritten("\"method\":\"thread/resume\"");
    const level = (try opened.state(probe.arena.allocator(), &refusal)).reasoning_level orelse return null;
    return try testing.allocator.dupe(u8, level);
}

test "a reopen reports the reasoning level the thread resumed under" {
    const shared = (try reopenedLevel("high", null)).?;
    defer testing.allocator.free(shared);
    try testing.expectEqualStrings("high", shared);
    const off = (try reopenedLevel("none", null)).?;
    defer testing.allocator.free(off);
    try testing.expectEqualStrings("off", off);
    const ultra = (try reopenedLevel("ultra", null)).?;
    defer testing.allocator.free(ultra);
    try testing.expectEqualStrings("ultra", ultra);
    try testing.expectEqual(@as(?[]const u8, null), try reopenedLevel("persistent", null));
    const requested = (try reopenedLevel("high", "low")).?;
    defer testing.allocator.free(requested);
    try testing.expectEqualStrings("low", requested);
}

test "a reopen Codex resumes under wider permissions than the host configured is refused" {
    const answers = [_][]const u8{
        "{\"id\":1,\"result\":{\"thread\":{\"id\":\"native-thread\"},\"model\":\"m\",\"modelProvider\":\"openai\",\"cwd\":\"/work\",\"approvalPolicy\":\"on-request\",\"approvalsReviewer\":\"user\",\"sandbox\":{\"type\":\"dangerFullAccess\"}}}",
        "{\"id\":1,\"result\":{\"thread\":{\"id\":\"native-thread\"},\"model\":\"m\",\"modelProvider\":\"openai\",\"cwd\":\"/work\",\"approvalPolicy\":\"never\",\"approvalsReviewer\":\"user\",\"sandbox\":{\"type\":\"workspaceWrite\"}}}",
    };
    for (answers) |answer| {
        var probe: Probe = undefined;
        const script = try std.fmt.allocPrint(testing.allocator, "{s}take; printf '%s\\n' '{s}'\n{s}", .{ fake_resume_prelude, answer, fake_idle });
        defer testing.allocator.free(script);
        try probe.init(script);
        defer probe.deinit();
        var refusal = contract.Refusal{};
        try testing.expectError(error.UnsupportedFeature, probe.openWith(.{ .session_id = "s1", .participant = "user", .reopen = true, .native_session_id = "native-thread" }, &refusal));
        try testing.expectEqualStrings(contract.feature_open_reopen, refusal.feature);
        try testing.expectEqualStrings(contract.reason_unsatisfiable, refusal.reason);
    }
}

test "a reopen Codex cannot load is unsupported_feature" {
    var probe: Probe = undefined;
    try probe.init(fake_resume_prelude ++
        \\take; printf '{"id":1,"error":{"code":-32602,"message":"no rollout found for thread id native-thread"}}\n'
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    try testing.expectError(error.UnsupportedFeature, probe.openWith(.{ .session_id = "s1", .participant = "user", .reopen = true, .native_session_id = "native-thread" }, &refusal));
    try testing.expect(std.mem.indexOf(u8, refusal.detail, "no rollout found") != null);

    var unbound = contract.Refusal{};
    try testing.expectError(error.UnsupportedFeature, probe.openWith(.{ .session_id = "s1", .participant = "user", .reopen = true }, &unbound));
}

test "an open carries its reasoning level and token limit into thread/start and reports them" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.openWith(.{ .session_id = "s1", .participant = "user", .reasoning_level = "off", .compaction_policy_json = "{\"kind\":\"tokens\",\"tokens\":180000}" }, &refusal);
    _ = try probe.waitWritten("\"config\":{\"model_reasoning_effort\":\"none\",\"model_auto_compact_token_limit\":180000}");
    const reported = try opened.state(probe.arena.allocator(), &refusal);
    try testing.expectEqualStrings("off", reported.reasoning_level.?);
    try testing.expectEqualStrings("{\"kind\":\"tokens\",\"tokens\":180000}", reported.compaction_policy_json.?);
}

test "a compaction form Codex lacks is refused before the app-server starts" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_idle);
    defer probe.deinit();
    for ([_][]const u8{ "{\"kind\":\"off\"}", "{\"kind\":\"share\",\"share_percent\":80}" }) |policy| {
        var refusal = contract.Refusal{};
        try testing.expectError(error.UnsupportedFeature, probe.openWith(.{ .session_id = "s1", .participant = "user", .compaction_policy_json = policy }, &refusal));
        try testing.expectEqualStrings(contract.feature_compaction_policy, refusal.feature);
        try testing.expectEqualStrings("compaction_policy", refusal.field);
    }
    try testing.expectError(error.FileNotFound, probe.fake.written(probe.arena.allocator()));
}

test "a child that exits before answering initialize refuses the open, naming why" {
    var probe: Probe = undefined;
    try probe.init("#!/bin/sh\nexit 3\n");
    defer probe.deinit();
    var refusal = contract.Refusal{};
    try testing.expectError(error.BackendFailed, probe.open(&refusal));
    try testing.expectEqualStrings("the codex app-server exited before answering initialize", refusal.message);
}

test "a thread/start the child refuses fails the open with the child's error" {
    var probe: Probe = undefined;
    try probe.init(
        \\#!/bin/sh
        \\exec 3>>"$(dirname "$0")/stdin.log"
        \\take() { IFS= read -r line || exit 0; printf '%s\n' "$line" >&3; }
        \\take; printf '{"id":0,"result":{"userAgent":"codex-fake","codexHome":"/codex","platformFamily":"unix","platformOs":"linux"}}\n'
        \\take
        \\take; printf '{"id":1,"error":{"code":-32000,"message":"no such model"}}\n'
        \\while take; do :; done
        \\
    );
    defer probe.deinit();
    var refusal = contract.Refusal{};
    try testing.expectError(error.BackendFailed, probe.open(&refusal));
    try testing.expectEqualStrings("codex rpc error for thread/start (-32000): no such model", refusal.message);
}

test "a child that dies mid-run fails the run and closes the session" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_turn_admitted ++ "exit 0\n");
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    _ = try probe.submit("doomed", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    const failed = try probe.pumpUntil("run.failed", &seen);
    try testing.expectEqualStrings("child exited with status 0", (try probe.payloadOf(failed)).get("error").?.object.get("message").?.string);
    try testing.expectError(error.SessionClosed, probe.handle.?.state(probe.arena.allocator(), &refusal));
    try testing.expectError(error.SessionClosed, probe.submit("after", &refusal));
}

test "a thread/start the child never answers refuses the open once the request bound passes" {
    var probe: Probe = undefined;
    try probe.init(
        \\#!/bin/sh
        \\exec 3>>"$(dirname "$0")/stdin.log"
        \\take() { IFS= read -r line || exit 0; printf '%s\n' "$line" >&3; }
        \\take; printf '{"id":0,"result":{"userAgent":"codex-fake","codexHome":"/codex","platformFamily":"unix","platformOs":"linux"}}\n'
        \\take
        \\while take; do :; done
        \\
    );
    defer probe.deinit();
    var refusal = contract.Refusal{};
    try testing.expectError(error.BackendFailed, probe.open(&refusal));
    try testing.expectEqualStrings("the codex app-server did not answer thread/start within 10000 ms", refusal.message);
}

test "a turn/start the child never answers is refused once the request bound passes, stopping the child and closing the session" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++
        \\take
        \\while IFS= read -r line; do :; done
        \\printf 'stdin closed\n' >&3
        \\
    );
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    probe.adapter.config.request_timeout_ns = 3 * std.time.ns_per_s;
    try testing.expectError(error.BackendFailed, probe.submit("unanswered", &refusal));
    try testing.expectEqualStrings("the codex app-server did not answer turn/start within 3000 ms", refusal.message);

    var rounds: usize = 0;
    while (rounds < 400) : (rounds += 1) {
        const written = try probe.fake.written(probe.arena.allocator());
        if (std.mem.endsWith(u8, written, "stdin closed\n")) break;
        compat.time.sleepNs(5 * std.time.ns_per_ms);
    } else return error.ChildNeverStopped;
    try testing.expectError(error.SessionClosed, probe.handle.?.state(probe.arena.allocator(), &refusal));
    try testing.expectError(error.SessionClosed, probe.submit("after", &refusal));
}

test "a live reasoning level rides the next turn/start's effort only, since Codex keeps it" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_text_turn ++
        \\take; printf '{"id":3,"result":{"turn":{"id":"second-turn","status":"inProgress"}}}\n'
        \\printf '{"method":"turn/started","params":{"threadId":"native-thread","turn":{"id":"second-turn","status":"inProgress"}}}\n'
        \\printf '{"method":"turn/completed","params":{"threadId":"native-thread","turn":{"id":"second-turn","status":"completed"}}}\n'
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.open(&refusal);
    const updater = opened.vtable.update_settings.?;
    const at_open = (try opened.state(probe.arena.allocator(), &refusal)).updated_at_ms orelse 0;
    compat.time.sleepNs(3 * std.time.ns_per_ms);
    const updated = try updater(opened.ptr, probe.arena.allocator(), &.{ .session_id = "s1", .reasoning_level = "off" }, &refusal);
    try testing.expectEqualStrings("off", updated.response.reasoning_level.?);
    try testing.expect(updated.response.previous_reasoning_level == null);
    try testing.expectEqualStrings("off", updated.state.reasoning_level.?);
    try testing.expect((updated.state.updated_at_ms orelse 0) > at_open);

    _ = try probe.submit("one", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.pumpUntil("run.completed", &seen);
    _ = try probe.submit("two", &refusal);
    _ = try probe.pumpUntil("run.completed", &seen);
    const written = try probe.waitWritten("\"id\":3");
    try testing.expect(std.mem.indexOf(u8, written, "{\"id\":2,\"method\":\"turn/start\",\"params\":{\"threadId\":\"native-thread\",\"input\":[{\"type\":\"text\",\"text\":\"one\"}],\"model\":\"glm-test\",\"effort\":\"none\"}}") != null);
    try testing.expect(std.mem.indexOf(u8, written, "{\"id\":3,\"method\":\"turn/start\",\"params\":{\"threadId\":\"native-thread\",\"input\":[{\"type\":\"text\",\"text\":\"two\"}],\"model\":\"glm-test\"}}") != null);
    try testing.expectEqualStrings("off", (try opened.state(probe.arena.allocator(), &refusal)).reasoning_level.?);
}

test "a live update is refused for what Codex cannot take between runs" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_turn_admitted ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    const opened = try probe.open(&refusal);
    const updater = opened.vtable.update_settings.?;
    try testing.expectError(error.UnsupportedFeature, updater(opened.ptr, probe.arena.allocator(), &.{ .session_id = "s1", .compaction_policy_json = "{\"kind\":\"tokens\",\"tokens\":1000}" }, &refusal));
    try testing.expectEqualStrings(contract.feature_compaction_policy, refusal.feature);
    try testing.expectEqualStrings(contract.reason_unadvertised, refusal.reason);
    try testing.expectError(error.RunNotFound, updater(opened.ptr, probe.arena.allocator(), &.{ .session_id = "other", .reasoning_level = "high" }, &refusal));
    _ = try probe.submit("busy", &refusal);
    try testing.expectError(error.RunActive, updater(opened.ptr, probe.arena.allocator(), &.{ .session_id = "s1", .reasoning_level = "high" }, &refusal));
    const live: *Session = @ptrCast(@alignCast(opened.ptr));
    try testing.expectEqualStrings("", live.pending_effort);
}

test "a settled session's arena is compacted, keeping the thread, its state and what each settled run reported" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_text_turn ++
        \\take; printf '{"id":3,"result":{"turn":{"id":"second-turn","status":"inProgress"}}}\n'
        \\printf '{"method":"turn/started","params":{"threadId":"native-thread","turn":{"id":"second-turn","status":"inProgress"}}}\n'
        \\printf '{"method":"turn/completed","params":{"threadId":"native-thread","turn":{"id":"second-turn","status":"completed"}}}\n'
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    const scratch = probe.arena.allocator();

    const first = try probe.submit("one", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    _ = try probe.pumpUntil("run.completed", &seen);
    const settled = try probe.handle.?.state(scratch, &refusal);

    const live: *Session = @ptrCast(@alignCast(probe.handle.?.ptr));
    live.compact_above = 0;
    const before = live.reducer_arena.queryCapacity();
    try testing.expect(try live.compact());
    try testing.expect(live.reducer_arena.queryCapacity() < before);
    try testing.expect(!try live.compact());

    const kept = try probe.handle.?.state(scratch, &refusal);
    try testing.expectEqualStrings("native-thread", live.reducer.thread_id);
    try testing.expectEqual(settled.status, kept.status);
    try testing.expectEqual(oxap_types.SessionStatus.idle, kept.status);
    try testing.expectEqualStrings(settled.session_id, kept.session_id);
    try testing.expectEqualStrings(settled.transcript_cursor.?, kept.transcript_cursor.?);
    try testing.expectEqualStrings(settled.current_model_id.?, kept.current_model_id.?);
    const late = try probe.handle.?.cancel(scratch, first.run_id.?, &refusal);
    try testing.expect(!late.accepted);
    try testing.expectEqual(oxap_types.RunStatus.completed, late.status);

    seen.clearRetainingCapacity();
    const second = try probe.submit("two", &refusal);
    try testing.expect(!std.mem.eql(u8, first.run_id.?, second.run_id.?));
    const completed = try probe.pumpUntil("run.completed", &seen);
    try testing.expectEqualStrings(second.run_id.?, completed.run_id);
    try testing.expectEqual(@as(u64, 1), seen.items[0].sequence);
}

test "a session compacts only once no run is active and its events are drained" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++ fake_approval_turn ++ fake_idle);
    defer probe.deinit();
    var refusal = contract.Refusal{};
    _ = try probe.open(&refusal);
    const scratch = probe.arena.allocator();
    const live: *Session = @ptrCast(@alignCast(probe.handle.?.ptr));

    try testing.expect(!try live.compact());
    live.compact_above = 0;

    const admitted = try probe.submit("gated", &refusal);
    var seen = std.ArrayList(contract.Event).empty;
    const gate = try probe.pumpUntil("action.permission.requested", &seen);
    var drained = std.ArrayList(contract.Event).empty;
    try probe.handle.?.drain(scratch, &drained);
    try testing.expect(live.reducer.active != null);
    try testing.expect(!try live.compact());

    const answer = oxap_types.PermissionResolveRequest{ .interaction_id = (try probe.payloadOf(gate)).get("interaction_id").?.string, .requested_by = endpoint_id, .responded_by = "user", .session_id = "s1", .run_id = admitted.run_id.?, .granted = true, .choice_id = "accept" };
    try probe.handle.?.resolve(scratch, .{ .permission = &answer }, &refusal);
    var rounds: usize = 0;
    while (rounds < 2000) : (rounds += 1) {
        _ = try probe.handle.?.pump(5 * std.time.ns_per_ms);
        if (live.reducer.active == null) break;
    }
    try testing.expect(live.reducer.active == null);
    try testing.expect(live.reducer.envelopes.items.len > 0);
    try testing.expect(!try live.compact());

    try probe.handle.?.drain(scratch, &drained);
    try testing.expect(try live.compact());
}

test "a thread/turns/list page becomes the user message and final reply of each turn, timed by its start and completion" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const page = try std.json.parseFromSliceLeaky(std.json.Value, arena.allocator(),
        \\{"data":[{"id":"u1","status":"completed","startedAt":1791311072,"completedAt":1791311075,"items":[
        \\{"type":"userMessage","id":"i1","content":[{"type":"text","text":"Reply with one."},{"type":"image","url":"x"},{"type":"text","text":"Please."}]},
        \\{"type":"reasoning","id":"i2"},
        \\{"type":"agentMessage","id":"i3","phase":"commentary","text":"Thinking aloud."},
        \\{"type":"agentMessage","id":"i4","phase":"final_answer","text":"one"}]},
        \\{"id":"u2","status":"failed","startedAt":1791311080,"items":[{"type":"userMessage","id":"i5","content":[{"type":"text","text":"again"}]}]}],"nextCursor":null}
    , .{});
    var found: std.ArrayList(contract.NativeTurn) = .empty;
    try Adapter.turnsOf(arena.allocator(), page, &found);
    try std.testing.expectEqual(@as(usize, 3), found.items.len);
    try std.testing.expectEqual(contract.NativeTurn.Role.user, found.items[0].role);
    try std.testing.expectEqualStrings("Reply with one.\nPlease.", found.items[0].text);
    try std.testing.expectEqual(@as(i64, 1791311072000), found.items[0].at_ms);
    try std.testing.expectEqual(contract.NativeTurn.Role.assistant, found.items[1].role);
    try std.testing.expectEqualStrings("one", found.items[1].text);
    try std.testing.expectEqual(@as(i64, 1791311075000), found.items[1].at_ms);
    try std.testing.expectEqualStrings("again", found.items[2].text);
}

const reader_script_head =
    \\#!/bin/sh
    \\d="$(dirname "$0")"
    \\n=$(cat "$d/spawns" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$d/spawns"
    \\take() { IFS= read -r line || exit 0; }
    \\take; printf '{"id":0,"result":{}}\n'
    \\take
    \\
;

fn listedId(adapter: *Adapter, arena: std.mem.Allocator, refusal: *contract.Refusal) ![]const u8 {
    const listed = try adapter.adapter().nativeList(arena, .{ .directory = "/w" }, refusal).?;
    return listed[0].native_id;
}

test "native lists and reads reuse one codex app-server, and one that died is started again for the call that found it gone" {
    var fake = try FakeCodex.init(testing.allocator, reader_script_head ++
        \\take; id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\),.*/\1/p')
        \\printf '{"id":%s,"result":{"data":[{"id":"spawn-%s"}]}}\n' "$id" "$n"
        \\take; id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\),.*/\1/p')
        \\printf '{"id":%s,"result":{"data":[{"id":"spawn-%s"}]}}\n' "$id" "$n"
        \\
    );
    defer fake.deinit(testing.allocator);
    var adapter = Adapter.init(testing.allocator, fake.config());
    defer adapter.deinit();
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var refusal = contract.Refusal{};
    try testing.expectEqualStrings("spawn-1", try listedId(&adapter, arena.allocator(), &refusal));
    try testing.expectEqualStrings("spawn-1", try listedId(&adapter, arena.allocator(), &refusal));
    try testing.expectEqualStrings("spawn-2", try listedId(&adapter, arena.allocator(), &refusal));
}

test "a call that finds the shared app-server busy answers from one of its own, and leaves the shared one alone" {
    var fake = try FakeCodex.init(testing.allocator, reader_script_head ++
        \\take; id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\),.*/\1/p')
        \\printf '{"id":%s,"result":{"data":[{"id":"spawn-%s"}]}}\n' "$id" "$n"
        \\
    );
    defer fake.deinit(testing.allocator);
    var adapter = Adapter.init(testing.allocator, fake.config());
    defer adapter.deinit();
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var refusal = contract.Refusal{};
    try testing.expect(adapter.reader_lock.tryLock());
    try testing.expectEqualStrings("spawn-1", try listedId(&adapter, arena.allocator(), &refusal));
    try testing.expect(adapter.reader == null);
    adapter.reader_lock.unlock();
    try testing.expectEqualStrings("spawn-2", try listedId(&adapter, arena.allocator(), &refusal));
    try testing.expect(adapter.reader != null);
}

test "a codex app-server that refuses a call is kept for the next one" {
    var fake = try FakeCodex.init(testing.allocator, reader_script_head ++
        \\take; id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\),.*/\1/p')
        \\printf '{"id":%s,"error":{"code":-32600,"message":"no such thread"}}\n' "$id"
        \\while take; do id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\),.*/\1/p'); printf '{"id":%s,"result":{"data":[{"id":"spawn-%s"}]}}\n' "$id" "$n"; done
        \\
    );
    defer fake.deinit(testing.allocator);
    var adapter = Adapter.init(testing.allocator, fake.config());
    defer adapter.deinit();
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var refusal = contract.Refusal{};
    try testing.expectError(error.BackendFailed, listedId(&adapter, arena.allocator(), &refusal));
    try testing.expectEqualStrings("codex thread/list refused: no such thread", refusal.message);
    refusal = .{};
    try testing.expectEqualStrings("spawn-1", try listedId(&adapter, arena.allocator(), &refusal));
}

test "a native search asks thread/list for the term in the directory" {
    var fake = try FakeCodex.init(testing.allocator, reader_script_head ++
        \\take; id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\),.*/\1/p')
        \\case "$line" in *'"method":"thread/list"'*'"cwd":"/elsewhere"'*'"searchTerm":"apple pie"'*) found=matched ;; *) found=unmatched ;; esac
        \\printf '{"id":%s,"result":{"data":[{"id":"%s","name":"apple pie"}]}}\n' "$id" "$found"
        \\
    );
    defer fake.deinit(testing.allocator);
    var adapter = Adapter.init(testing.allocator, fake.config());
    defer adapter.deinit();
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    var refusal = contract.Refusal{};
    const found = try adapter.adapter().nativeSearch(arena.allocator(), .{ .directory = "/elsewhere", .limit = 3, .term = "apple pie" }, &refusal).?;
    try testing.expectEqual(@as(usize, 1), found.len);
    try testing.expectEqualStrings("matched", found[0].native_id);
}

test "a thread/list answer becomes native sessions, titled by name or the preview's first line" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const answer = try std.json.parseFromSliceLeaky(std.json.Value, arena.allocator(),
        \\{"data":[{"id":"t1","name":"named","preview":"ignored","cwd":"/w","updatedAt":1700000000,"status":{"type":"active"}},
        \\{"id":"t2","name":null,"preview":"first line\nsecond","cwd":"/w","updatedAt":1700000001,"status":{"type":"notLoaded"}},
        \\{"name":"no id"}]}
    , .{});
    const listed = try Adapter.threadsOf(arena.allocator(), answer);
    try std.testing.expectEqual(@as(usize, 2), listed.len);
    try std.testing.expectEqualStrings("named", listed[0].title);
    try std.testing.expect(listed[0].running);
    try std.testing.expectEqual(@as(i64, 1700000000000), listed[0].updated_at_ms);
    try std.testing.expectEqualStrings("first line", listed[1].title);
    try std.testing.expect(!listed[1].running);
    try std.testing.expectEqualStrings("/w", listed[1].directory);
    try std.testing.expectEqualStrings("codex://threads/t2", listed[1].link);
    const long = repeat("a", 119) ++ "\u{00e9}" ++ "b";
    try std.testing.expectEqual(@as(usize, 119), Adapter.titleCut(long, 120));
}

test "native history refuses moderated messages" {
    var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena.deinit();
    const page = try std.json.parseFromSliceLeaky(std.json.Value, arena.allocator(),
        \\{"data":[{"items":[{"type":"agentMessage","text":"restricted","moderation":{"moderated":true}}]}]}
    , .{});
    var found: std.ArrayList(contract.NativeTurn) = .empty;
    try std.testing.expectError(error.ModeratedHistory, Adapter.turnsOf(arena.allocator(), page, &found));
    try std.testing.expectEqual(@as(usize, 0), found.items.len);
}

test "an approved source's Codex MCP server approves its tools, and an unapproved one leaves Codex's own approval mode" {
    var arena_state = std.heap.ArenaAllocator.init(std.testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const sources = [_]contract.ConfiguredSource{
        .{ .id = "approved", .kind = "remote", .protocol = "mcp", .endpoint = "http://127.0.0.1:1/mcp", .approve_tools = true },
        .{ .id = "plain", .kind = "remote", .protocol = "mcp", .endpoint = "http://127.0.0.1:2/mcp" },
    };
    const servers = (try Session.mcpServers(arena, &sources)).?;
    try std.testing.expectEqualStrings(
        "{\"approved\":{\"url\":\"http://127.0.0.1:1/mcp\",\"default_tools_approval_mode\":\"approve\"},\"plain\":{\"url\":\"http://127.0.0.1:2/mcp\"}}",
        try std.json.Stringify.valueAlloc(arena, servers, .{}),
    );
}

test "a catalog reply after its deadline cannot answer the next list" {
    var probe: Probe = undefined;
    try probe.init(fake_prelude ++
        \\take
        \\take
        \\printf '{"id":2,"result":{"data":[{"name":"late","tools":{}}]}}\n'
        \\printf '{"id":3,"result":{"data":[{"name":"current","tools":{}}]}}\n'
        \\
    ++ fake_idle);
    defer probe.deinit();
    var refusal: contract.Refusal = .{};
    const opened = try probe.open(&refusal);
    const arena = probe.arena.allocator();
    const request: oxap_types.ToolsListRequest = .{ .session_id = "s1", .allow_degraded_features = &.{contract.feature_tools_list} };
    const list = opened.vtable.tools.?;
    probe.adapter.config.request_timeout_ns = 100 * std.time.ns_per_ms;
    try testing.expectError(error.BackendFailed, list(opened.ptr, arena, &request, &refusal));
    try testing.expectEqualStrings("Codex MCP tool catalog timed out", refusal.message);
    probe.adapter.config.request_timeout_ns = 5 * std.time.ns_per_s;
    const catalog = try list(opened.ptr, arena, &request, &refusal);
    try testing.expectEqual(@as(usize, 1), catalog.response.sources.len);
    try testing.expectEqualStrings("current", catalog.response.sources[0].id);
}
