const repeat = @import("repeat").repeat;
const std = @import("std");
const json_encode = @import("json_encode");
const oxap_types = @import("oxap_types");
const oxap_envelope = @import("oxap_envelope");
const json_writer = @import("json_writer");
const contract = @import("contract");

pub const default_frame_limit: usize = 1 << 20;
pub const default_participant = "user";
pub const default_settle_window_ns: u64 = 10 * std.time.ns_per_s;

pub const Error = error{
    MalformedLine,
    UnaddressableEnvelope,
    FrameTooLarge,
};

const base_members = [_][]const u8{ "protocol", "version", "profile", "type", "id", "payload" };
const scope_members = [_][]const u8{ "in_reply_to", "session_id", "run_id", "turn_id", "tool_call_id", "capability_revision" };

const Denial = struct {
    code: []const u8,
    message: []const u8,
    details: []const oxap_types.DetailEntry = &.{},
};

const Cursor = struct {
    run_id: []u8,
    delivered: u64 = 0,
    latest: u64 = 0,
    lost: bool = false,
};

const Journaled = struct {
    line: []u8,
    cursor: usize,
    sequence: u64,
};

const Entry = struct {
    session: contract.Session,
    cursors: std.ArrayList(Cursor) = .empty,
    journal: std.ArrayList(Journaled) = .empty,
    state_sequence: u64 = 0,

    fn deinit(self: *Entry, allocator: std.mem.Allocator) void {
        for (self.cursors.items) |cursor| allocator.free(cursor.run_id);
        self.cursors.deinit(allocator);
        for (self.journal.items) |kept| allocator.free(kept.line);
        self.journal.deinit(allocator);
        self.session.teardown();
    }
};

pub const default_journal_capacity = 256;

pub const Options = struct {
    frame_limit: usize = default_frame_limit,
    journal_capacity: usize = default_journal_capacity,
    tool_sources: []const contract.ConfiguredSource = &.{},
};

const Served = (contract.Failure || error{ Denied, FrameTooLarge, EventStreamFailed });

pub const ShutdownMode = enum { graceful, force };

pub const Endpoint = struct {
    allocator: std.mem.Allocator,
    adapter: contract.Adapter,
    frame_limit: usize,
    journal_capacity: usize,
    tool_sources: []const contract.ConfiguredSource,
    participant: ?[]u8 = null,
    ids: u64 = 0,
    entries: std.ArrayList(Entry) = .empty,
    outbound: std.ArrayList([]u8) = .empty,
    denial: Denial = .{ .code = "internal", .message = "" },
    shutdown: ?ShutdownMode = null,
    withdrawn: std.ArrayList([]u8) = .empty,
    notices: ?Notice = null,
    signals_seen: u32 = 0,

    pub fn init(allocator: std.mem.Allocator, adapter: contract.Adapter, options: Options) Endpoint {
        return .{ .allocator = allocator, .adapter = adapter, .frame_limit = options.frame_limit, .journal_capacity = options.journal_capacity, .tool_sources = options.tool_sources };
    }

    pub fn deinit(self: *Endpoint) void {
        self.closeSessions();
        self.entries.deinit(self.allocator);
        for (self.outbound.items) |line| self.allocator.free(line);
        self.outbound.deinit(self.allocator);
        if (self.participant) |owned| self.allocator.free(owned);
        for (self.withdrawn.items) |run_id| self.allocator.free(run_id);
        self.withdrawn.deinit(self.allocator);
        self.* = undefined;
    }

    pub fn popOutbound(self: *Endpoint) ?[]u8 {
        if (self.outbound.items.len == 0) return null;
        return self.outbound.orderedRemove(0);
    }

    pub fn sessionCount(self: *const Endpoint) usize {
        return self.entries.items.len;
    }

    pub fn handleLine(self: *Endpoint, line: []const u8) !void {
        return self.handleAgentLine(line, false);
    }

    pub fn handleAgentLine(self: *Endpoint, line: []const u8, composed: bool) !void {
        if (line.len > self.frame_limit) return Error.FrameTooLarge;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const arena = scratch.allocator();

        const parsed = std.json.parseFromSliceLeaky(std.json.Value, arena, line, .{}) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            return Error.MalformedLine;
        };
        if (parsed != .object) return Error.MalformedLine;
        const root = parsed.object;

        const declared = try declaredString(root, "protocol");
        if (declared == null or declared.?.len == 0) {
            const control = try declaredString(root, "control") orelse return Error.MalformedLine;
            if (control.len == 0) return Error.MalformedLine;
            try self.drainAll();
            try self.answerControl(arena, root, control);
            return self.drainAll();
        }
        const id = (declaredString(root, "id") catch return Error.UnaddressableEnvelope) orelse return Error.UnaddressableEnvelope;
        if (id.len == 0) return Error.UnaddressableEnvelope;

        try self.drainAll();
        if (oxap_types.isRetired(root)) {
            return self.writeError(root, id, .{ .code = "unsupported_version", .message = oxap_types.RETIRED_MESSAGE });
        }
        if (composed) {
            const profile = root.get("profile");
            if (profile == null or profile.? != .string or !std.mem.eql(u8, profile.?.string, oxap_types.PROFILE)) {
                return self.writeError(root, id, .{
                    .code = "invalid_request",
                    .message = "a composed connection requires a served profile",
                    .details = &.{.{ .key = "feature", .value = "profile" }},
                });
            }
        }
        self.serve(arena, root, line) catch |err| switch (err) {
            error.Denied => try self.writeError(root, id, self.denial),
            else => |failure| return failure,
        };
        try self.drainAll();
    }

    pub fn pump(self: *Endpoint, wait_ns: u64) !bool {
        var progressed = false;
        const count = self.entries.items.len;
        if (count == 0) return false;
        const share = @max(wait_ns / count, std.time.ns_per_ms);
        for (self.entries.items) |*entry| {
            if (try entry.session.pump(share)) progressed = true;
        }
        try self.drainAll();
        return progressed;
    }

    pub fn finish(self: *Endpoint, window_ns: u64, clock: *const fn () u64) !void {
        const started = clock();
        while (self.running() and clock() -| started < window_ns) {
            _ = try self.pump(10 * std.time.ns_per_ms);
        }
        try self.drainAll();
        for (self.entries.items) |*entry| {
            if (entry.session.vtable.prepare_close == null) continue;
            try entry.session.prepareClose(true);
            try self.drainEntry(entry);
        }
        self.closeSessions();
    }

    fn running(self: *Endpoint) bool {
        for (self.entries.items) |*entry| {
            if (entry.session.activity() == .running) return true;
        }
        return false;
    }

    pub fn closeSession(self: *Endpoint, session_id: []const u8) bool {
        for (self.entries.items, 0..) |*entry, index| {
            if (!std.mem.eql(u8, entry.session.id(), session_id)) continue;
            if (entry.session.vtable.prepare_close != null) {
                entry.session.prepareClose(true) catch return false;
                self.drainEntry(entry) catch return false;
            }
            entry.deinit(self.allocator);
            _ = self.entries.orderedRemove(index);
            return true;
        }
        return false;
    }

    fn closeSessions(self: *Endpoint) void {
        for (self.entries.items) |*entry| entry.deinit(self.allocator);
        self.entries.clearRetainingCapacity();
    }

    fn nextId(self: *Endpoint, arena: std.mem.Allocator, kind: []const u8) ![]const u8 {
        self.ids += 1;
        return std.fmt.allocPrint(arena, "oapx-{s}-{d}", .{ kind, self.ids });
    }

    fn controlParticipant(self: *const Endpoint) []const u8 {
        return self.participant orelse default_participant;
    }

    fn find(self: *Endpoint, session_id: []const u8) ?*Entry {
        for (self.entries.items) |*entry| {
            if (std.mem.eql(u8, entry.session.id(), session_id)) return entry;
        }
        return null;
    }

    fn deny(self: *Endpoint, code: []const u8, message: []const u8, details: []const oxap_types.DetailEntry) error{Denied} {
        self.denial = .{ .code = code, .message = message, .details = details };
        return error.Denied;
    }

    fn openMetadata(root: std.json.ObjectMap) ?std.json.Value {
        const payload = root.get("payload") orelse return null;
        if (payload != .object) return null;
        const metadata = payload.object.get("metadata") orelse return null;
        return if (metadata == .null) null else metadata;
    }

    fn serve(self: *Endpoint, arena: std.mem.Allocator, root: std.json.ObjectMap, line: []const u8) Served!void {
        var refusal = contract.Refusal{};
        self.dispatch(arena, root, line, &refusal) catch |err| switch (err) {
            error.Denied, error.OutOfMemory, error.FrameTooLarge, error.EventStreamFailed => |passed| return passed,
            else => |failure| return self.refuse(arena, failure, refusal),
        };
    }

    fn dispatch(self: *Endpoint, arena: std.mem.Allocator, root: std.json.ObjectMap, line: []const u8, refusal: *contract.Refusal) Served!void {
        var missing = std.ArrayList(u8).empty;
        for (base_members) |member| {
            const value = root.get(member);
            if (value != null and value.? != .null) continue;
            if (missing.items.len > 0) try missing.appendSlice(arena, ", ");
            try missing.appendSlice(arena, member);
        }
        if (missing.items.len > 0) {
            const message = try std.fmt.allocPrint(arena, "the envelope omits required member(s): {s}", .{missing.items});
            return self.deny("invalid_request", message, &.{});
        }
        for (base_members[0..4]) |member| {
            if (root.get(member).? != .string) {
                const message = try std.fmt.allocPrint(arena, "the envelope member {s} is not a string", .{member});
                return self.deny("invalid_request", message, &.{});
            }
        }
        for (scope_members) |member| {
            const value = root.get(member) orelse continue;
            if (value != .string) {
                const message = try std.fmt.allocPrint(arena, "the envelope member {s} is not a string", .{member});
                return self.deny("invalid_request", message, &.{});
            }
        }

        const descriptor = try self.adapter.probe(refusal);
        const declared_type = root.get("type").?.string;
        if (root.get("capability_revision")) |revision| {
            const exempt = std.mem.eql(u8, declared_type, "protocol.initialize.request") or
                std.mem.eql(u8, declared_type, "capabilities.request");
            if (!exempt and revision.string.len > 0 and !std.mem.eql(u8, revision.string, descriptor.capability_revision)) {
                const message = try std.fmt.allocPrint(arena, "capability revision \"{s}\" is not the current \"{s}\"", .{ revision.string, descriptor.capability_revision });
                const details = try arena.dupe(oxap_types.DetailEntry, &.{
                    .{ .key = "expected_revision", .value = revision.string },
                    .{ .key = "current_revision", .value = descriptor.capability_revision },
                });
                return self.deny("stale_capabilities", message, details);
            }
        }

        const request = oxap_envelope.deserializeEnvelope(line, arena) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            oxap_envelope.DecodeError.UnknownEnvelopeType => {
                if (std.mem.eql(u8, declared_type, "endpoint.shutdown.request")) return self.shutdownRequest(arena, root);
                if (std.mem.eql(u8, declared_type, "session.list.request")) {
                    const details = try arena.dupe(oxap_types.DetailEntry, &.{
                        .{ .key = "feature", .value = "session.list" },
                        .{ .key = "reason", .value = "unadvertised" },
                    });
                    return self.deny("unsupported_feature", "this endpoint keeps no session history", details);
                }
                const message = try std.fmt.allocPrint(arena, "this endpoint serves no {s}", .{declared_type});
                return self.deny("unsupported_request", message, &.{});
            },
            oxap_envelope.DecodeError.ProtocolMismatch => return self.deny("invalid_request", "envelope protocol is not " ++ oxap_types.PROTOCOL, &.{}),
            oxap_envelope.DecodeError.VersionMismatch => return self.deny("unsupported_version", "envelope version is not " ++ oxap_types.VERSION, &.{}),
            oxap_envelope.DecodeError.ProfileMismatch => return self.deny("invalid_request", "envelope profile is not the agent-control core", &.{}),
            else => return self.deny("invalid_payload", "the payload does not decode as this request type", &.{}),
        };

        if (self.shutdown != null) switch (request.payload) {
            .session_open_request, .message_submit_request, .session_compact_request => return self.deny("shutting_down", "the endpoint is shutting down and admits no new work", &.{}),
            else => {},
        };
        switch (request.payload) {
            .initialize_request => |*payload| try self.initialize(arena, &request, payload, descriptor),
            .capabilities_request => try self.capabilities(arena, &request, descriptor),
            .session_open_request => |*payload| {
                const body = root.get("payload").?.object;
                if (body.get("message")) |message| {
                    if (message == .object and message.object.contains("skill_choice")) {
                        return refusal.unsupported(contract.feature_skill_selection, contract.reason_unadvertised);
                    }
                }
                try self.open(arena, &request, payload, openMetadata(root), descriptor, refusal);
            },
            .session_state_request => try self.state(arena, &request, refusal),
            .session_model_switch_request => |*payload| try self.switchModel(arena, &request, payload, refusal),
            .session_settings_update_request => |*payload| try self.updateSettings(arena, &request, payload, descriptor, refusal),
            .message_submit_request => |*payload| try self.submit(arena, &request, payload, descriptor, refusal),
            .session_compact_request => |*payload| try self.compact(arena, &request, payload, refusal),
            .run_cancel_request => |*payload| try self.cancel(arena, &request, payload, refusal),
            .task_cancel_request => |*payload| try self.cancelTask(arena, &request, payload, refusal),
            .task_output_request => |*payload| try self.taskOutput(arena, &request, payload, refusal),
            .user_input_resolve_request => |*payload| try self.resolveInput(arena, &request, payload, refusal),
            .permission_resolve_request => |*payload| try self.resolvePermission(arena, &request, payload, refusal),
            .call_resolve_request => |*payload| try self.resolveCall(arena, &request, payload, refusal),
            .models_request => |*payload| try self.models(arena, &request, payload, refusal),
            .skills_list_request => return refusal.unsupported(contract.feature_skills_list, contract.reason_unadvertised),
            .tools_list_request => |*payload| try self.tools(arena, &request, payload, refusal),
            else => {
                const message = try std.fmt.allocPrint(arena, "this endpoint serves no {s}", .{declared_type});
                return self.deny("unsupported_request", message, &.{});
            },
        }
    }

    const Nonterminal = struct { session_id: []const u8, run: oxap_types.ActiveRun };

    fn nonterminalRuns(self: *Endpoint, arena: std.mem.Allocator) Served![]Nonterminal {
        var runs: std.ArrayList(Nonterminal) = .empty;
        for (self.entries.items) |*entry| {
            var refusal = contract.Refusal{};
            const current = entry.session.state(arena, &refusal) catch |err| {
                if (err == error.OutOfMemory) return error.OutOfMemory;
                continue;
            };
            for (current.active_runs) |run| try runs.append(arena, .{ .session_id = entry.session.id(), .run = run });
            const pointer = current.active_run_id orelse continue;
            if (current.active_runs.len > 0) continue;
            try runs.append(arena, .{ .session_id = entry.session.id(), .run = .{
                .run_id = pointer,
                .status = switch (current.status) {
                    .queued => .queued,
                    .waiting_for_input => .waiting_for_input,
                    else => .running,
                },
                .relationship = "primary",
            } });
        }
        return runs.items;
    }

    fn shutdownRequest(self: *Endpoint, arena: std.mem.Allocator, root: std.json.ObjectMap) Served!void {
        const payload = root.get("payload").?;
        var asked: ?ShutdownMode = null;
        if (payload != .object) return self.deny("invalid_payload", "the payload does not decode as endpoint.shutdown.request", &.{});
        var members = payload.object.iterator();
        while (members.next()) |member| {
            if (!std.mem.eql(u8, member.key_ptr.*, "mode")) return self.deny("invalid_payload", "endpoint.shutdown.request carries only mode", &.{});
            if (member.value_ptr.* == .null) continue;
            if (member.value_ptr.* != .string) return self.deny("invalid_payload", "mode is graceful or force", &.{});
            asked = std.meta.stringToEnum(ShutdownMode, member.value_ptr.string) orelse return self.deny("invalid_payload", "mode is graceful or force", &.{});
        }
        const applied = try self.applyShutdown(arena, asked);
        var answer = try std.json.ObjectMap.init(arena, &.{}, &.{});
        try answer.put(arena, "outcome", .{ .string = applied.outcome });
        try answer.put(arena, "active_runs", try shutdownRuns(arena, applied.runs, true));
        if (applied.lost.len > 0) try answer.put(arena, "lost", try shutdownRuns(arena, applied.lost, false));
        var envelope = try std.json.ObjectMap.init(arena, &.{}, &.{});
        try envelope.put(arena, "protocol", .{ .string = oxap_types.PROTOCOL });
        try envelope.put(arena, "version", .{ .string = oxap_types.VERSION });
        try envelope.put(arena, "profile", .{ .string = oxap_types.PROFILE });
        try envelope.put(arena, "type", .{ .string = "endpoint.shutdown.response" });
        try envelope.put(arena, "id", .{ .string = try self.nextId(arena, "response") });
        try envelope.put(arena, "in_reply_to", root.get("id").?);
        if (root.get("capability_revision")) |revision| try envelope.put(arena, "capability_revision", revision);
        try envelope.put(arena, "payload", .{ .object = answer });
        const line = try json_encode.valueAlloc(self.allocator, .{ .object = envelope });
        errdefer self.allocator.free(line);
        if (line.len + 1 > self.frame_limit) return error.FrameTooLarge;
        try self.outbound.append(self.allocator, line);
        if (applied.began) try self.announceShutdown(arena, applied);
    }

    fn announceShutdown(self: *Endpoint, arena: std.mem.Allocator, applied: Applied) Served!void {
        var payload = try std.json.ObjectMap.init(arena, &.{}, &.{});
        try payload.put(arena, "mode", .{ .string = @tagName(self.shutdown.?) });
        if (applied.lost.len > 0) try payload.put(arena, "lost", try shutdownRuns(arena, applied.lost, false));
        var envelope = try std.json.ObjectMap.init(arena, &.{}, &.{});
        try envelope.put(arena, "protocol", .{ .string = oxap_types.PROTOCOL });
        try envelope.put(arena, "version", .{ .string = oxap_types.VERSION });
        try envelope.put(arena, "profile", .{ .string = oxap_types.PROFILE });
        try envelope.put(arena, "type", .{ .string = "endpoint.shutdown.started" });
        try envelope.put(arena, "id", .{ .string = try self.nextId(arena, "shutdown") });
        try envelope.put(arena, "payload", .{ .object = payload });
        const line = try json_encode.valueAlloc(self.allocator, .{ .object = envelope });
        errdefer self.allocator.free(line);
        if (line.len + 1 > self.frame_limit) return error.FrameTooLarge;
        try self.outbound.append(self.allocator, line);
    }

    const Applied = struct { outcome: []const u8, runs: []const Nonterminal, lost: []const Nonterminal, began: bool = false };

    fn applyShutdown(self: *Endpoint, arena: std.mem.Allocator, asked: ?ShutdownMode) Served!Applied {
        var runs = try self.nonterminalRuns(arena);
        var outcome: []const u8 = "stopping";
        var lost: std.ArrayList(Nonterminal) = .empty;
        var began = false;
        const mode = asked orelse self.shutdown orelse if (runs.len > 0) null else ShutdownMode.graceful;
        if (mode) |chosen| {
            began = self.shutdown != .force and self.shutdown != chosen;
            if (began) self.shutdown = chosen;
            if (self.shutdown == .graceful) {
                var kept: std.ArrayList(Nonterminal) = .empty;
                for (runs) |entry| {
                    if (entry.run.status == .queued) {
                        if (self.find(entry.session_id)) |held| {
                            var refusal = contract.Refusal{};
                            if (held.session.cancel(arena, entry.run.run_id, &refusal)) |_| {
                                try self.withdraw(entry.run.run_id);
                                try lost.append(arena, entry);
                                continue;
                            } else |err| if (err == error.OutOfMemory) return error.OutOfMemory;
                        }
                    }
                    try kept.append(arena, entry);
                }
                runs = kept.items;
                if (runs.len > 0) outcome = "draining";
            }
        } else outcome = "choose";
        return .{ .outcome = outcome, .runs = runs, .lost = lost.items, .began = began };
    }

    pub const Notice = struct {
        context: *anyopaque,
        write: *const fn (context: *anyopaque, line: []const u8) void,
    };

    pub fn takeSignals(self: *Endpoint, seen: u32) Served!void {
        if (seen <= self.signals_seen) return;
        const wanted: ShutdownMode = if (seen >= 2 or self.shutdown == .force) .force else .graceful;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const arena = scratch.allocator();
        const applied = try self.applyShutdown(arena, wanted);
        self.signals_seen = seen;
        if (applied.began) try self.announceShutdown(arena, applied);
        const notice = self.notices orelse return;
        var active: std.ArrayList(u8) = .empty;
        for (applied.runs, 0..) |entry, index| {
            if (index > 0) try active.appendSlice(arena, ", ");
            try active.print(arena, "{s}/{s}", .{ entry.session_id, entry.run.run_id });
        }
        const named = if (active.items.len > 0) active.items else "none";
        const line = if (wanted == .force)
            try std.fmt.allocPrint(arena, "oxap: forced shutdown; cut off: {s}", .{named})
        else
            try std.fmt.allocPrint(arena, "oxap: shutting down gracefully; still active: {s}; {d} queued run(s) lost; signal again to force", .{ named, applied.lost.len });
        notice.write(notice.context, line);
    }

    fn shutdownRuns(arena: std.mem.Allocator, runs: []const Nonterminal, detailed: bool) !std.json.Value {
        var list = std.json.Array.init(arena);
        for (runs) |entry| {
            var run = try std.json.ObjectMap.init(arena, &.{}, &.{});
            try run.put(arena, "session_id", .{ .string = entry.session_id });
            try run.put(arena, "run_id", .{ .string = entry.run.run_id });
            if (detailed) {
                try run.put(arena, "status", .{ .string = @tagName(entry.run.status) });
                if (entry.run.pending_interactions.len > 0) {
                    var pending = std.json.Array.init(arena);
                    for (entry.run.pending_interactions) |id| try pending.append(.{ .string = id });
                    try run.put(arena, "pending_interactions", .{ .array = pending });
                }
            }
            try list.append(.{ .object = run });
        }
        return .{ .array = list };
    }

    pub fn shutdownComplete(self: *Endpoint) !bool {
        const mode = self.shutdown orelse return false;
        if (mode == .force) return true;
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const arena = scratch.allocator();
        var left: usize = 0;
        for (try self.nonterminalRuns(arena)) |entry| {
            if (self.withdrew(entry.run.run_id)) continue;
            left += 1;
            if (entry.run.status != .queued) continue;
            const held = self.find(entry.session_id) orelse continue;
            var refusal = contract.Refusal{};
            if (held.session.cancel(arena, entry.run.run_id, &refusal)) |_| {
                try self.withdraw(entry.run.run_id);
                left -= 1;
            } else |err| if (err == error.OutOfMemory) return error.OutOfMemory;
        }
        return left == 0;
    }

    fn withdraw(self: *Endpoint, run_id: []const u8) !void {
        if (self.withdrew(run_id)) return;
        const owned = try self.allocator.dupe(u8, run_id);
        errdefer self.allocator.free(owned);
        try self.withdrawn.append(self.allocator, owned);
    }

    fn withdrew(self: *const Endpoint, run_id: []const u8) bool {
        for (self.withdrawn.items) |known| {
            if (std.mem.eql(u8, known, run_id)) return true;
        }
        return false;
    }

    fn respond(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, answer: oxap_types.Envelope) Served!void {
        var envelope = answer;
        envelope.id = try self.nextId(arena, "response");
        envelope.in_reply_to = request.id;
        const line = try oxap_envelope.serializeEnvelope(envelope, self.allocator);
        errdefer self.allocator.free(line);
        if (line.len + 1 > self.frame_limit) return error.FrameTooLarge;
        try self.outbound.append(self.allocator, line);
    }

    fn entryFor(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope) Served!*Entry {
        const addressed = request.session_id orelse return self.deny("invalid_request", "this request must name its session", &.{});
        return self.find(addressed) orelse self.deny("unknown_session", try std.fmt.allocPrint(arena, "no session \"{s}\"", .{addressed}), &.{});
    }

    fn requireScope(self: *Endpoint, arena: std.mem.Allocator, payload_session: []const u8, entry: *Entry) Served!void {
        if (std.mem.eql(u8, payload_session, entry.session.id())) return;
        const message = try std.fmt.allocPrint(arena, "payload session_id \"{s}\" does not match the addressed session \"{s}\"", .{ payload_session, entry.session.id() });
        return self.deny("scope_mismatch", message, &.{});
    }

    fn initialize(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.InitializeRequest, descriptor: contract.Descriptor) Served!void {
        if (!listed(payload.protocol_versions, oxap_types.VERSION) or !listed(payload.profiles, oxap_types.PROFILE)) {
            const details = try arena.dupe(oxap_types.DetailEntry, &.{
                .{ .key = "feature", .value = "protocol.initialize" },
                .{ .key = "reason", .value = contract.reason_unsatisfiable },
            });
            return self.deny("unsupported_feature", "this endpoint serves " ++ oxap_types.PROTOCOL ++ " " ++ oxap_types.VERSION ++ " agent-control-core only", details);
        }
        if (payload.participant) |participant| {
            if (participant.id.len > 0) {
                const owned = try self.allocator.dupe(u8, participant.id);
                if (self.participant) |previous| self.allocator.free(previous);
                self.participant = owned;
            }
        }
        try self.respond(arena, request, .{
            .id = "",
            .capability_revision = descriptor.capability_revision,
            .payload = .{ .initialize_response = .{
                .protocol_version = oxap_types.VERSION,
                .profile = oxap_types.PROFILE,
                .endpoint = descriptor.endpoint,
            } },
        });
    }

    fn capabilities(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, descriptor: contract.Descriptor) Served!void {
        const features = try contract.servedFeatures(arena, descriptor.features, false);
        const bindings = try arena.dupe(oxap_types.Binding, &.{.{ .kind = "stdio", .serialization = "jsonl" }});
        const sources = try arena.dupe(oxap_types.ToolSourceDescriptor, descriptor.sources);
        const catalog = try arena.dupe(oxap_types.ToolDefinition, descriptor.tools);
        try self.respond(arena, request, .{
            .id = "",
            .capability_revision = descriptor.capability_revision,
            .payload = .{ .capabilities_response = .{
                .endpoint = descriptor.endpoint,
                .protocol_versions = &.{oxap_types.VERSION},
                .profiles = &.{oxap_types.PROFILE},
                .bindings = bindings,
                .features = features,
                .tools = catalog,
                .sources = sources,
                .limits = descriptor.limits,
            } },
        });
    }

    fn open(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.SessionOpenRequest, metadata: ?std.json.Value, descriptor: contract.Descriptor, refusal: *contract.Refusal) Served!void {
        if (metadata) |value| {
            if (value != .object) {
                const message = try std.fmt.allocPrint(arena, "decode session.open.request payload: json: cannot unmarshal {s} into Go struct field SessionOpenRequest.metadata of type map[string]jsontext.Value", .{goKind(value)});
                return self.deny("invalid_payload", message, &.{});
            }
        }
        if (payload.tools_json) |text| {
            if (try toolsDecodeDefect(arena, text)) |defect| {
                const message = try std.fmt.allocPrint(arena, "decode session.open.request payload: json: {s}", .{defect});
                return self.deny("invalid_payload", message, &.{});
            }
        }
        if (payload.tool_sources_json) |text| {
            if (try attachmentDecodeDefect(arena, text)) |defect| {
                const message = try std.fmt.allocPrint(arena, "decode session.open.request payload: json: {s}", .{defect});
                return self.deny("invalid_payload", message, &.{});
            }
        }
        if (payload.withdraw_held.len > 0) {
            const message = try std.fmt.allocPrint(arena, "withdraw_held names \"{s}\", which carries no prompt this endpoint would re-deliver", .{payload.withdraw_held[0]});
            return self.deny("invalid_request", message, &.{});
        }
        try contract.refuseUnadvertisedOpen(descriptor, payload, refusal);
        try contract.refuseCredentialReferences(arena, payload.tool_sources_json, refusal);
        const tool_sources_json = try self.resolveAttachments(arena, payload.tool_sources_json, refusal);
        if (payload.session_id) |named| {
            if ((payload.reopen or contract.carriesEntries(payload.tool_sources_json)) and named.len > 0 and self.find(named) != null) {
                const message = try std.fmt.allocPrint(arena, "session \"{s}\" already exists", .{named});
                return self.deny("session_exists", message, &.{});
            }
        }
        try self.entries.ensureUnusedCapacity(self.allocator, 1);
        const session = try self.adapter.open(arena, .{
            .session_id = payload.session_id orelse "",
            .participant = self.controlParticipant(),
            .metadata = metadata,
            .allow_degraded_features = payload.allow_degraded_features,
            .tools_json = payload.tools_json,
            .tool_sources_json = tool_sources_json,
            .reopen = payload.reopen,
            .reasoning_level = payload.reasoning_level,
            .compaction_policy_json = payload.compaction_policy_json,
            .tool_choice_json = payload.tool_choice_json,
            .skill_choice_json = payload.skill_choice_json,
        }, refusal);
        const state_now = session.state(arena, refusal) catch |failure| {
            session.teardown();
            return failure;
        };
        if (self.find(session.id()) != null) {
            const message = try std.fmt.allocPrint(arena, "session \"{s}\" already exists", .{session.id()});
            session.teardown();
            return self.deny("session_exists", message, &.{});
        }
        self.entries.appendAssumeCapacity(.{ .session = session });
        try self.respond(arena, request, .{
            .id = "",
            .session_id = state_now.session_id,
            .capability_revision = request.capability_revision,
            .payload = .{ .session_open_response = state_now },
        });
    }

    fn state(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        const current = try entry.session.state(arena, refusal);
        try self.respond(arena, request, .{
            .id = "",
            .session_id = entry.session.id(),
            .capability_revision = request.capability_revision,
            .payload = .{ .session_state_response = current },
        });
    }

    fn switchModel(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.SessionModelSwitchRequest, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        const switcher = entry.session.vtable.switch_model orelse
            return refusal.unsupported(contract.feature_model_switch, contract.reason_unadvertised);
        const switched = try switcher(entry.session.ptr, arena, payload, refusal);
        try self.respond(arena, request, .{
            .id = "",
            .session_id = entry.session.id(),
            .capability_revision = request.capability_revision,
            .payload = .{ .session_model_switch_response = switched.response },
        });
        self.drainEntry(entry) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            error.FrameTooLarge => return error.FrameTooLarge,
            else => return error.EventStreamFailed,
        };
        const previous = switched.response.previous_model_id orelse "";
        if (std.mem.eql(u8, previous, switched.response.model_id)) return;
        entry.state_sequence += 1;
        const updated = oxap_types.Envelope{
            .id = try self.nextId(arena, "event"),
            .sequence = entry.state_sequence,
            .session_id = entry.session.id(),
            .capability_revision = request.capability_revision,
            .payload = .{ .session_state_updated = switched.state },
        };
        const line = try oxap_envelope.serializeEnvelope(updated, self.allocator);
        errdefer self.allocator.free(line);
        try self.outbound.append(self.allocator, line);
    }

    fn updateSettings(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.SessionSettingsUpdateRequest, descriptor: contract.Descriptor, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        if (payload.reasoning_level == null and payload.compaction_policy_json == null) return error.InvalidSubmission;
        try contract.refuseUnadvertisedLiveSettings(descriptor, payload, refusal);
        const updater = entry.session.vtable.update_settings orelse {
            if (payload.reasoning_level != null) return refusal.unsupportedField(contract.feature_session_reasoning, contract.reason_unadvertised, "reasoning_level");
            return refusal.unsupportedField(contract.feature_compaction_policy, contract.reason_unadvertised, "compaction_policy");
        };
        var forwarded = payload.*;
        forwarded.extensions_json = request.extensions_json;
        const updated = try updater(entry.session.ptr, arena, &forwarded, refusal);
        try self.respond(arena, request, .{
            .id = "",
            .session_id = entry.session.id(),
            .capability_revision = request.capability_revision,
            .payload = .{ .session_settings_update_response = updated.response },
        });
        self.drainEntry(entry) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            error.FrameTooLarge => return error.FrameTooLarge,
            else => return error.EventStreamFailed,
        };
        entry.state_sequence += 1;
        const published = oxap_types.Envelope{
            .id = try self.nextId(arena, "event"),
            .sequence = entry.state_sequence,
            .session_id = entry.session.id(),
            .capability_revision = request.capability_revision,
            .payload = .{ .session_state_updated = updated.state },
        };
        const line = try oxap_envelope.serializeEnvelope(published, self.allocator);
        errdefer self.allocator.free(line);
        try self.outbound.append(self.allocator, line);
    }

    fn submit(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.MessageSubmitRequest, descriptor: contract.Descriptor, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        if (payload.skill_choice_json != null) return refusal.unsupported(contract.feature_skill_selection, contract.reason_unadvertised);
        try contract.refuseUnadvertisedControls(descriptor, payload, refusal);
        const admission = try entry.session.submit(arena, payload, request.id, refusal);
        try self.respond(arena, request, .{
            .id = "",
            .session_id = admission.session_id,
            .run_id = admission.run_id,
            .capability_revision = request.capability_revision,
            .payload = .{ .message_submit_response = admission },
        });
    }

    fn compact(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.SessionCompactRequest, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        const compactor = entry.session.vtable.compact orelse
            return refusal.unsupported(contract.feature_session_compact, contract.reason_unadvertised);
        const admission = try compactor(entry.session.ptr, arena, payload, request.id, refusal);
        try self.respond(arena, request, .{
            .id = "",
            .session_id = admission.session_id,
            .run_id = admission.run_id,
            .capability_revision = request.capability_revision,
            .payload = .{ .session_compact_response = admission },
        });
    }

    fn taskOutput(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.TaskOutputRequest, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        const output = entry.session.vtable.task_output orelse return refusal.unsupported(contract.feature_task_output, contract.reason_unadvertised);
        const result = try output(entry.session.ptr, arena, payload.task_id, payload.from, refusal);
        try self.respond(arena, request, .{
            .id = "",
            .session_id = entry.session.id(),
            .capability_revision = request.capability_revision,
            .payload = .{ .task_output_response = result },
        });
    }

    fn cancelTask(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.TaskCancelRequest, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        const cancel_task = entry.session.vtable.cancel_task orelse return refusal.unsupported(contract.feature_task_cancel, contract.reason_unadvertised);
        const result = try cancel_task(entry.session.ptr, payload.task_id, refusal);
        try self.respond(arena, request, .{ .id = "", .session_id = entry.session.id(), .capability_revision = request.capability_revision, .payload = .{ .task_cancel_response = result } });
        self.drainEntry(entry) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            error.FrameTooLarge => return error.FrameTooLarge,
            else => return error.EventStreamFailed,
        };
    }

    fn cancel(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.RunCancelRequest, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        const acknowledged = try entry.session.cancel(arena, payload.run_id, refusal);
        try self.respond(arena, request, .{
            .id = "",
            .session_id = entry.session.id(),
            .run_id = payload.run_id,
            .capability_revision = request.capability_revision,
            .payload = .{ .run_cancel_response = acknowledged },
        });
        self.drainEntry(entry) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            error.FrameTooLarge => return error.FrameTooLarge,
            else => return error.EventStreamFailed,
        };
    }

    fn resolveInput(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.UserInputResolveRequest, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        try entry.session.resolve(arena, .{ .input = payload }, refusal);
        try self.respond(arena, request, .{
            .id = "",
            .session_id = entry.session.id(),
            .run_id = payload.run_id,
            .capability_revision = request.capability_revision,
            .payload = .{ .user_input_resolve_response = .{
                .interaction_id = payload.interaction_id,
                .session_id = payload.session_id,
                .run_id = payload.run_id,
                .accepted = true,
            } },
        });
    }

    fn resolvePermission(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.PermissionResolveRequest, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        try entry.session.resolve(arena, .{ .permission = payload }, refusal);
        try self.respond(arena, request, .{
            .id = "",
            .session_id = entry.session.id(),
            .run_id = payload.run_id,
            .capability_revision = request.capability_revision,
            .payload = .{ .permission_resolve_response = .{
                .interaction_id = payload.interaction_id,
                .session_id = payload.session_id,
                .run_id = payload.run_id,
                .accepted = true,
            } },
        });
    }

    fn resolveCall(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.CallResolveRequest, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        const resolver = entry.session.vtable.resolve_call orelse
            return refusal.unsupported(contract.feature_tools_provide, contract.reason_unadvertised);
        const result = try resolver(entry.session.ptr, arena, request.id, payload, refusal);
        try self.respond(arena, request, .{
            .id = "",
            .session_id = entry.session.id(),
            .run_id = payload.run_id,
            .capability_revision = request.capability_revision,
            .payload = .{ .call_resolve_response = result },
        });
    }

    fn models(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.ModelsRequest, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        try self.requireScope(arena, payload.session_id, entry);
        const lister = entry.session.vtable.models orelse
            return refusal.unsupported(contract.feature_models_list, contract.reason_unadvertised);
        const catalog = try lister(entry.session.ptr, arena, payload, refusal);
        if (catalog.revision.len == 0) return error.BackendFailed;
        try self.respond(arena, request, .{
            .id = "",
            .session_id = entry.session.id(),
            .capability_revision = catalog.revision,
            .payload = .{ .models_response = catalog.response },
        });
    }

    fn tools(self: *Endpoint, arena: std.mem.Allocator, request: *const oxap_types.Envelope, payload: *const oxap_types.ToolsListRequest, refusal: *contract.Refusal) Served!void {
        const entry = try self.entryFor(arena, request);
        if (payload.session_id) |scoped| try self.requireScope(arena, scoped, entry);
        const lister = entry.session.vtable.tools orelse
            return self.deny("tool_catalog_unavailable", "adapter: no portable tool catalog is served", &.{});
        var scoped = payload.*;
        scoped.session_id = payload.session_id orelse request.session_id;
        const catalog = try lister(entry.session.ptr, arena, &scoped, refusal);
        if (catalog.revision.len == 0) return error.BackendFailed;
        try self.respond(arena, request, .{
            .id = "",
            .session_id = entry.session.id(),
            .capability_revision = catalog.revision,
            .payload = .{ .tools_list_response = catalog.response },
        });
    }

    fn refuse(self: *Endpoint, arena: std.mem.Allocator, failure: contract.Failure, refusal: contract.Refusal) Served!void {
        var details = std.ArrayList(oxap_types.DetailEntry).empty;
        const mapped = codeFor(failure);
        const code = mapped.code;
        const fallback = mapped.fallback;
        if (refusal.feature.len > 0) try details.append(arena, .{ .key = "feature", .value = refusal.feature });
        if (refusal.reason.len > 0) try details.append(arena, .{ .key = "reason", .value = refusal.reason });
        if (refusal.tool.len > 0) try details.append(arena, .{ .key = "tool", .value = refusal.tool });
        if (refusal.field.len > 0) try details.append(arena, .{ .key = "field", .value = refusal.field });
        if (refusal.source.len > 0) try details.append(arena, .{ .key = "source", .value = refusal.source });
        if (refusal.model_id.len > 0) try details.append(arena, .{ .key = "model_id", .value = refusal.model_id });
        if (refusal.backend.len > 0) try details.append(arena, .{ .key = "backend", .value = refusal.backend });
        var message = if (refusal.message.len > 0) refusal.message else fallback;
        if (failure == error.UnsupportedFeature and refusal.message.len == 0 and refusal.feature.len > 0) {
            message = if (refusal.detail.len > 0)
                try std.fmt.allocPrint(arena, "adapter: unsupported input: {s} ({s}): {s}", .{ refusal.feature, refusal.reason, refusal.detail })
            else
                try std.fmt.allocPrint(arena, "adapter: unsupported input: {s} ({s})", .{ refusal.feature, refusal.reason });
        }
        if (failure == error.ModelNotFound and refusal.message.len == 0 and refusal.model_id.len > 0) {
            message = try std.fmt.allocPrint(arena, "adapter: model is not in the effective catalog: \"{s}\"", .{refusal.model_id});
        }
        if (failure == error.CapabilityDegraded and refusal.message.len == 0) {
            message = try std.fmt.allocPrint(arena, "adapter: unsupported input: {s} is degraded and was not opted into", .{refusal.feature});
        }
        return self.deny(code, message, details.items);
    }

    fn writeError(self: *Endpoint, root: std.json.ObjectMap, request_id: []const u8, denial: Denial) !void {
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        const envelope = oxap_types.Envelope{
            .id = try self.nextId(scratch.allocator(), "error"),
            .in_reply_to = request_id,
            .session_id = scopeString(root, "session_id"),
            .run_id = scopeString(root, "run_id"),
            .payload = .{ .error_response = .{
                .code = denial.code,
                .message = denial.message,
                .details = denial.details,
            } },
        };
        const line = try oxap_envelope.serializeEnvelope(envelope, self.allocator);
        errdefer self.allocator.free(line);
        if (line.len + 1 > self.frame_limit) return Error.FrameTooLarge;
        try self.outbound.append(self.allocator, line);
    }

    fn answerControl(self: *Endpoint, arena: std.mem.Allocator, root: std.json.ObjectMap, control: []const u8) !void {
        const id = try declaredString(root, "id");
        const session_id = try declaredString(root, "session_id");
        const run_id = try declaredString(root, "run_id");
        var after: u64 = 0;
        if (root.get("after")) |declared| {
            if (declared != .integer or declared.integer < 0) return Error.MalformedLine;
            after = @intCast(declared.integer);
        }
        if (!std.mem.eql(u8, control, "replay")) {
            const message = try std.fmt.allocPrint(arena, "this endpoint serves no \"{s}\" control", .{control});
            return self.writeControl(.{ .control = "replay.error", .id = id, .code = "unsupported_control", .message = message });
        }
        const addressed = session_id orelse "";
        if (addressed.len == 0) {
            return self.writeControl(.{ .control = "replay.error", .id = id, .code = "invalid_request", .message = "a replay must name its session" });
        }
        const entry = self.find(addressed) orelse {
            return self.writeControl(.{ .control = "replay.error", .id = id, .session_id = addressed, .run_id = run_id, .code = "unknown_session", .message = "no session is open under that session_id" });
        };
        var refusal = contract.Refusal{};
        const replaying = if (entry.session.vtable.replay) |replayer|
            replayer(entry.session.ptr, arena, run_id orelse "", after, &refusal)
        else
            self.replayJournal(entry, arena, run_id orelse "", after);
        const replayed = replaying catch |failure| {
            if (failure == error.OutOfMemory) return error.OutOfMemory;
            const code: []const u8 = switch (failure) {
                error.RunNotFound => "run_not_found",
                error.ReplayCursorFuture => "replay_cursor_future",
                error.SessionClosed => "session_closed",
                else => "internal",
            };
            return self.writeControl(.{ .control = "replay.error", .id = id, .session_id = addressed, .run_id = run_id, .code = code, .message = if (refusal.message.len > 0) refusal.message else @errorName(failure) });
        };
        switch (replayed) {
            .gap => |gap| try self.writeControl(.{
                .control = "replay.gap",
                .id = id,
                .session_id = addressed,
                .run_id = run_id,
                .requested_after = gap.requested_after,
                .oldest_available = gap.oldest_available,
                .latest_available = gap.latest_available,
                .message = "the requested replay cursor is no longer retained; ask again from oldest_available - 1",
            }),
            .events => |events| {
                const resolved = if (events.len > 0) events[0].run_id else if (run_id) |named| named else if (entry.cursors.items.len > 0) entry.cursors.items[entry.cursors.items.len - 1].run_id else "";
                try self.writeControl(.{ .control = "replay.accepted", .id = id, .session_id = addressed, .run_id = resolved, .after = after });
                if (resolved.len > 0) (try self.cursorFor(entry, resolved)).lost = false;
                for (events) |event| try self.pushEvent(entry, event);
            },
        }
    }

    const ControlFrame = struct {
        control: []const u8,
        id: ?[]const u8 = null,
        session_id: ?[]const u8 = null,
        run_id: ?[]const u8 = null,
        after: ?u64 = null,
        requested_after: ?u64 = null,
        oldest_available: ?u64 = null,
        latest_available: ?u64 = null,
        code: ?[]const u8 = null,
        message: ?[]const u8 = null,
    };

    fn writeControl(self: *Endpoint, frame: ControlFrame) !void {
        var buffer = std.ArrayList(u8).empty;
        defer buffer.deinit(self.allocator);
        var w = json_writer.JsonWriter.init(&buffer, self.allocator);
        try w.beginObject();
        try w.writeStringField("control", frame.control);
        if (frame.id) |value| try w.writeStringField("id", value);
        if (frame.session_id) |value| if (value.len > 0) try w.writeStringField("session_id", value);
        if (frame.run_id) |value| if (value.len > 0) try w.writeStringField("run_id", value);
        if (frame.after) |value| try w.writeIntField("after", value);
        if (frame.requested_after) |value| try w.writeIntField("requested_after", value);
        if (frame.oldest_available) |value| try w.writeIntField("oldest_available", value);
        if (frame.latest_available) |value| try w.writeIntField("latest_available", value);
        if (frame.code) |value| try w.writeStringField("code", value);
        if (frame.message) |value| try w.writeStringField("message", value);
        try w.endObject();
        const line = try self.allocator.dupe(u8, buffer.items);
        errdefer self.allocator.free(line);
        try self.outbound.append(self.allocator, line);
    }

    fn resolveAttachments(self: *Endpoint, arena: std.mem.Allocator, carried: ?[]const u8, refusal: *contract.Refusal) Served!?[]const u8 {
        const text = carried orelse return null;
        const document = std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{}) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            return text;
        };
        if (document != .array) return text;
        var resolved = std.json.Array.init(arena);
        for (document.array.items) |attachment| {
            if (attachment != .object) return text;
            const id = memberString(attachment, "id");
            const kind = memberString(attachment, "kind");
            const args = attachment.object.get("args");
            if (memberString(attachment, "command").len > 0 or (args != null and args.? == .array and args.?.array.items.len > 0)) {
                return refuseAttachment(arena, refusal, id, "the daemon does not accept a command or arguments from the wire; name an operator-configured source by id");
            }
            const environment = attachment.object.get("environment");
            if (environment) |listed_environment| {
                if (listed_environment == .array) {
                    for (listed_environment.array.items) |entry| {
                        if (entry == .string and std.mem.indexOfScalar(u8, entry.string, '=') != null) {
                            return refuseAttachment(arena, refusal, id, "the daemon accepts only the bare NAME allowlist form in environment");
                        }
                    }
                }
            }
            const configured = self.configuredSource(id) orelse {
                if (std.mem.eql(u8, kind, "process")) return refuseAttachment(arena, refusal, id, "no tool source of that id is configured on this daemon");
                try resolved.append(attachment);
                continue;
            };
            const members = [_]struct { name: []const u8, operator: []const u8 }{
                .{ .name = "kind", .operator = configured.kind },
                .{ .name = "display_name", .operator = configured.display_name },
                .{ .name = "protocol", .operator = configured.protocol },
                .{ .name = "endpoint", .operator = configured.endpoint },
            };
            for (members) |member| {
                const wire = memberString(attachment, member.name);
                if (wire.len > 0 and !std.mem.eql(u8, wire, member.operator)) {
                    const reason = try std.fmt.allocPrint(arena, "the daemon does not accept {s} from the wire for a configured source; name it by id", .{member.name});
                    return refuseAttachment(arena, refusal, id, reason);
                }
            }
            try resolved.append(try configuredValue(arena, configured, environment));
        }
        return try json_encode.valueAlloc(arena, .{ .array = resolved });
    }

    fn configuredSource(self: *Endpoint, id: []const u8) ?contract.ConfiguredSource {
        for (self.tool_sources) |source| {
            if (std.mem.eql(u8, source.id, id)) return source;
        }
        return null;
    }

    fn drainAll(self: *Endpoint) !void {
        for (self.entries.items) |*entry| try self.drainEntry(entry);
    }

    fn drainEntry(self: *Endpoint, entry: *Entry) !void {
        var scratch = std.heap.ArenaAllocator.init(self.allocator);
        defer scratch.deinit();
        var events = std.ArrayList(contract.Event).empty;
        try entry.session.drain(scratch.allocator(), &events);
        for (events.items) |event| {
            if (event.run_id.len == 0) {
                if (entry.session.vtable.drain_mixed == null) return error.BackendFailed;
                const sequence = entry.state_sequence + 1;
                const line = try contract.sequenceSessionEvent(self.allocator, event.line, entry.session.id(), sequence);
                errdefer self.allocator.free(line);
                if (line.len + 1 > self.frame_limit) return error.FrameTooLarge;
                try self.outbound.append(self.allocator, @constCast(line));
                entry.state_sequence = sequence;
            } else {
                try self.remember(entry, event);
                try self.pushEvent(entry, event);
            }
        }
    }

    fn remember(self: *Endpoint, entry: *Entry, event: contract.Event) !void {
        _ = try self.cursorFor(entry, event.run_id);
        const index = self.cursorIndex(entry, event.run_id).?;
        const cursor = &entry.cursors.items[index];
        cursor.latest = @max(cursor.latest, event.sequence);
        if (self.journal_capacity == 0) return;
        const line = try self.allocator.dupe(u8, event.line);
        errdefer self.allocator.free(line);
        try entry.journal.ensureUnusedCapacity(self.allocator, 1);
        if (entry.journal.items.len == self.journal_capacity) self.allocator.free(entry.journal.orderedRemove(0).line);
        entry.journal.appendAssumeCapacity(.{ .line = line, .cursor = index, .sequence = event.sequence });
    }

    fn cursorIndex(self: *Endpoint, entry: *Entry, run_id: []const u8) ?usize {
        _ = self;
        for (entry.cursors.items, 0..) |cursor, index| {
            if (std.mem.eql(u8, cursor.run_id, run_id)) return index;
        }
        return null;
    }

    fn replayJournal(self: *Endpoint, entry: *Entry, arena: std.mem.Allocator, run_id: []const u8, after: u64) contract.Failure!contract.Replay {
        const index = if (run_id.len > 0) self.cursorIndex(entry, run_id) orelse return error.RunNotFound else if (entry.cursors.items.len > 0) entry.cursors.items.len - 1 else return error.RunNotFound;
        const latest = entry.cursors.items[index].latest;
        if (after > latest) return error.ReplayCursorFuture;
        var oldest: u64 = 0;
        var suffix = std.ArrayList(contract.Event).empty;
        for (entry.journal.items) |kept| {
            if (kept.cursor != index) continue;
            if (oldest == 0) oldest = kept.sequence;
            if (kept.sequence > after) try suffix.append(arena, .{ .line = kept.line, .run_id = entry.cursors.items[index].run_id, .sequence = kept.sequence });
        }
        if (after < latest and (oldest == 0 or after + 1 < oldest)) {
            return .{ .gap = .{ .requested_after = after, .oldest_available = oldest, .latest_available = latest } };
        }
        return .{ .events = suffix.items };
    }

    fn cursorFor(self: *Endpoint, entry: *Entry, run_id: []const u8) !*Cursor {
        for (entry.cursors.items) |*cursor| {
            if (std.mem.eql(u8, cursor.run_id, run_id)) return cursor;
        }
        try entry.cursors.ensureUnusedCapacity(self.allocator, 1);
        const owned = try self.allocator.dupe(u8, run_id);
        entry.cursors.appendAssumeCapacity(.{ .run_id = owned });
        return &entry.cursors.items[entry.cursors.items.len - 1];
    }

    fn pushEvent(self: *Endpoint, entry: *Entry, event: contract.Event) !void {
        const cursor = try self.cursorFor(entry, event.run_id);
        const fits = event.line.len + 1 <= self.frame_limit;
        if (cursor.lost) {
            if (fits and try settlesRun(self.allocator, event.line)) try self.deliver(cursor, event);
            return;
        }
        if (!fits) {
            cursor.lost = true;
            return self.writeControl(.{
                .control = "stream.lost",
                .run_id = cursor.run_id,
                .after = cursor.delivered,
                .code = "frame_limit",
                .message = "this run's events stopped reaching the host; replay from after to continue",
            });
        }
        try self.deliver(cursor, event);
    }

    fn deliver(self: *Endpoint, cursor: *Cursor, event: contract.Event) !void {
        const line = try self.allocator.dupe(u8, event.line);
        errdefer self.allocator.free(line);
        try self.outbound.append(self.allocator, line);
        cursor.delivered = event.sequence;
    }
};

fn settlesRun(allocator: std.mem.Allocator, line: []const u8) !bool {
    var parsed = std.json.parseFromSlice(std.json.Value, allocator, line, .{}) catch |err| switch (err) {
        error.OutOfMemory => return err,
        else => return false,
    };
    defer parsed.deinit();
    if (parsed.value != .object) return false;
    const kind = parsed.value.object.get("type") orelse return false;
    if (kind != .string) return false;
    return listed(&.{ "run.completed", "run.failed", "run.cancelled" }, kind.string);
}

const Mapped = struct { code: []const u8, fallback: []const u8 };

fn memberString(value: std.json.Value, key: []const u8) []const u8 {
    const carried = value.object.get(key) orelse return "";
    return if (carried == .string) carried.string else "";
}

fn refuseAttachment(arena: std.mem.Allocator, refusal: *contract.Refusal, source: []const u8, reason: []const u8) Served {
    const message = try std.fmt.allocPrint(arena, "tool source \"{s}\": {s}", .{ source, reason });
    refusal.* = .{ .feature = contract.feature_tool_sources_attach, .reason = contract.reason_unsatisfiable, .source = source, .message = message };
    return error.UnsupportedFeature;
}

fn attachmentDecodeDefect(arena: std.mem.Allocator, text: []const u8) !?[]const u8 {
    const document = std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{}) catch |err| {
        if (err == error.OutOfMemory) return error.OutOfMemory;
        return null;
    };
    if (document == .null) return null;
    if (document != .array) return try std.fmt.allocPrint(arena, "cannot unmarshal {s} into Go struct field SessionOpenRequest.tool_sources of type []protocol.ToolSourceAttachment", .{goKind(document)});
    const texts = [_][]const u8{ "id", "kind", "display_name", "protocol", "endpoint", "command" };
    const lists = [_][]const u8{ "args", "environment" };
    for (document.array.items, 0..) |attachment, index| {
        if (attachment == .null) continue;
        if (attachment != .object) return try std.fmt.allocPrint(arena, "cannot unmarshal {s} into SessionOpenRequest.tool_sources.{d} of type protocol.ToolSourceAttachment", .{ goKind(attachment), index });
        var members = attachment.object.iterator();
        while (members.next()) |member| {
            const name = member.key_ptr.*;
            const value = member.value_ptr.*;
            if (value == .null) continue;
            for (texts) |field_name| {
                if (std.mem.eql(u8, name, field_name) and value != .string) {
                    return try std.fmt.allocPrint(arena, "cannot unmarshal {s} into Go struct field SessionOpenRequest.tool_sources.{d}.{s} of type string", .{ goKind(value), index, name });
                }
            }
            for (lists) |field_name| {
                if (!std.mem.eql(u8, name, field_name)) continue;
                if (value != .array) return try std.fmt.allocPrint(arena, "cannot unmarshal {s} into Go struct field SessionOpenRequest.tool_sources.{d}.{s} of type []string", .{ goKind(value), index, name });
                for (value.array.items, 0..) |item, position| {
                    if (item != .string and item != .null) return try std.fmt.allocPrint(arena, "cannot unmarshal {s} into SessionOpenRequest.tool_sources.{d}.{s}.{d} of type string", .{ goKind(item), index, name, position });
                }
            }
        }
    }
    return null;
}

fn toolsDecodeDefect(arena: std.mem.Allocator, text: []const u8) !?[]const u8 {
    const document = std.json.parseFromSliceLeaky(std.json.Value, arena, text, .{}) catch |err| {
        if (err == error.OutOfMemory) return error.OutOfMemory;
        return null;
    };
    if (document == .null) return null;
    if (document != .array) return try std.fmt.allocPrint(arena, "cannot unmarshal {s} into Go struct field SessionOpenRequest.tools of type []protocol.ToolDefinition", .{goKind(document)});
    for (document.array.items, 0..) |tool, index| {
        if (tool == .null) continue;
        if (tool != .object) return try std.fmt.allocPrint(arena, "cannot unmarshal {s} into SessionOpenRequest.tools.{d} of type protocol.ToolDefinition", .{ goKind(tool), index });
        const path = try std.fmt.allocPrint(arena, "SessionOpenRequest.tools.{d}", .{index});
        var members = tool.object.iterator();
        while (members.next()) |member| {
            const name = member.key_ptr.*;
            const value = member.value_ptr.*;
            if (value == .null) continue;
            if (std.mem.eql(u8, name, "name") or std.mem.eql(u8, name, "description") or std.mem.eql(u8, name, "source")) {
                if (value != .string) return try fieldDefect(arena, value, path, name, "string");
            } else if (std.mem.eql(u8, name, "execution_owner")) {
                if (value != .string) return try fieldDefect(arena, value, path, name, "protocol.ParticipantID");
            } else if (std.mem.eql(u8, name, "annotations")) {
                if (value != .object) return try fieldDefect(arena, value, path, name, "map[string]jsontext.Value");
            } else if (std.mem.eql(u8, name, "features")) {
                if (value != .object) return try fieldDefect(arena, value, path, name, "map[string]protocol.FeatureSupport");
                if (try featuresDefect(arena, value, try std.fmt.allocPrint(arena, "{s}.features", .{path}))) |defect| return defect;
            }
        }
    }
    return null;
}

fn featuresDefect(arena: std.mem.Allocator, features: std.json.Value, path: []const u8) !?[]const u8 {
    var declared = features.object.iterator();
    while (declared.next()) |entry| {
        const support = entry.value_ptr.*;
        if (support == .null) continue;
        if (support != .object) return try fieldDefect(arena, support, path, entry.key_ptr.*, "protocol.FeatureSupport");
        const at = try std.fmt.allocPrint(arena, "{s}.{s}", .{ path, entry.key_ptr.* });
        var members = support.object.iterator();
        while (members.next()) |member| {
            const name = member.key_ptr.*;
            const value = member.value_ptr.*;
            if (value == .null) continue;
            if (std.mem.eql(u8, name, "level")) {
                if (value != .string) return try fieldDefect(arena, value, at, name, "protocol.SupportLevel");
            } else if (std.mem.eql(u8, name, "reason") or std.mem.eql(u8, name, "scope")) {
                if (value != .string) return try fieldDefect(arena, value, at, name, "string");
            } else if (std.mem.eql(u8, name, "modes")) {
                if (value != .array) return try fieldDefect(arena, value, at, name, "[]string");
                for (value.array.items, 0..) |item, position| {
                    if (item != .string and item != .null) return try std.fmt.allocPrint(arena, "cannot unmarshal {s} into {s}.modes.{d} of type string", .{ goKind(item), at, position });
                }
            } else if (std.mem.eql(u8, name, "constraints") or std.mem.eql(u8, name, "limits")) {
                if (value != .object) return try fieldDefect(arena, value, at, name, "map[string]jsontext.Value");
            }
        }
    }
    return null;
}

fn fieldDefect(arena: std.mem.Allocator, value: std.json.Value, path: []const u8, name: []const u8, type_name: []const u8) ![]const u8 {
    return std.fmt.allocPrint(arena, "cannot unmarshal {s} into Go struct field {s}.{s} of type {s}", .{ goKind(value), path, name, type_name });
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

fn configuredValue(arena: std.mem.Allocator, configured: contract.ConfiguredSource, caller: ?std.json.Value) !std.json.Value {
    var map: std.json.ObjectMap = .empty;
    try map.put(arena, "id", .{ .string = configured.id });
    try map.put(arena, "kind", .{ .string = configured.kind });
    if (configured.display_name.len > 0) try map.put(arena, "display_name", .{ .string = configured.display_name });
    if (configured.protocol.len > 0) try map.put(arena, "protocol", .{ .string = configured.protocol });
    if (configured.endpoint.len > 0) try map.put(arena, "endpoint", .{ .string = configured.endpoint });
    if (configured.command.len > 0) try map.put(arena, "command", .{ .string = configured.command });
    if (configured.args.len > 0) {
        var args = std.json.Array.init(arena);
        for (configured.args) |arg| try args.append(.{ .string = arg });
        try map.put(arena, "args", .{ .array = args });
    }
    var environment = std.json.Array.init(arena);
    for (configured.environment) |entry| try environment.append(.{ .string = entry });
    if (caller) |carried| {
        if (carried == .array) {
            for (carried.array.items) |entry| {
                if (entry != .string) continue;
                const name = envName(entry.string);
                var present = false;
                for (environment.items) |existing| {
                    if (std.mem.eql(u8, envName(existing.string), name)) present = true;
                }
                if (!present) try environment.append(entry);
            }
        }
    }
    if (environment.items.len > 0) try map.put(arena, "environment", .{ .array = environment });
    return .{ .object = map };
}

fn envName(entry: []const u8) []const u8 {
    const cut = std.mem.indexOfScalar(u8, entry, '=') orelse return entry;
    return entry[0..cut];
}

fn codeFor(failure: contract.Failure) Mapped {
    return switch (failure) {
        error.UnsupportedFeature => .{ .code = "unsupported_feature", .fallback = "adapter: unsupported input" },
        error.CapabilityDegraded => .{ .code = "capability_degraded", .fallback = "adapter: unsupported input: the feature is degraded and was not opted into" },
        error.ModelNotFound => .{ .code = "model_not_found", .fallback = "adapter: model is not in the effective catalog" },
        error.InvalidSteerTarget => .{ .code = "invalid_steer_target", .fallback = "adapter: steer target cannot take guidance" },
        error.SessionClosed => .{ .code = "session_closed", .fallback = "adapter: session closed" },
        error.UnknownSession => .{ .code = "unknown_session", .fallback = "serve: unknown session" },
        error.RunActive => .{ .code = "run_active", .fallback = "adapter: a run is already active" },
        error.InvalidSubmission => .{ .code = "invalid_submission", .fallback = "adapter: invalid submission" },
        error.InvalidRequest => .{ .code = "invalid_request", .fallback = "adapter: invalid request" },
        error.RunNotFound => .{ .code = "run_not_found", .fallback = "adapter: run not found" },
        error.RunTerminal => .{ .code = "run_terminal", .fallback = "adapter: run already completed or failed" },
        error.InteractionNotFound => .{ .code = "resolution_rejected", .fallback = "adapter: interaction not found" },
        error.InvalidResolution => .{ .code = "resolution_rejected", .fallback = "adapter: invalid interaction resolution" },
        error.ToolCatalogUnavailable => .{ .code = "tool_catalog_unavailable", .fallback = "adapter: no portable tool catalog is served" },
        error.Unavailable => .{ .code = "unavailable", .fallback = "this backend is unavailable" },
        error.ReplayCursorFuture => .{ .code = "replay_cursor_future", .fallback = "adapter: replay cursor is newer than the run" },
        error.InvalidCursor => .{ .code = "invalid_cursor", .fallback = "adapter: a cursor this endpoint did not mint" },
        error.BackendFailed, error.OutOfMemory => .{ .code = "internal", .fallback = "the backend failed" },
    };
}

fn listed(values: []const []const u8, wanted: []const u8) bool {
    for (values) |value| {
        if (std.mem.eql(u8, value, wanted)) return true;
    }
    return false;
}

fn declaredString(root: std.json.ObjectMap, key: []const u8) Error!?[]const u8 {
    const value = root.get(key) orelse return null;
    return switch (value) {
        .string => |text| text,
        .null => null,
        else => Error.MalformedLine,
    };
}

fn scopeString(root: std.json.ObjectMap, key: []const u8) ?[]const u8 {
    const value = root.get(key) orelse return null;
    if (value != .string or value.string.len == 0) return null;
    return value.string;
}

const testing = std.testing;

const fake_features = [_]contract.Feature{
    .{ .key = "session.message.submit", .level = .degraded, .reason = "scripted" },
    .{ .key = "run.cancel", .level = .degraded },
    .{ .key = "run.instructions", .level = .native },
    .{ .key = "user_input", .level = .native },
};

const fake_sources = [_]oxap_types.ToolSourceDescriptor{.{ .id = "fake-native", .kind = "native", .display_name = "Fake tools" }};

const fake_descriptor = contract.Descriptor{
    .endpoint = .{ .id = "fake.endpoint", .name = "Fake Endpoint", .version = "1" },
    .capability_revision = "fake-v1",
    .features = &fake_features,
    .sources = &fake_sources,
};

const Fake = struct {
    allocator: std.mem.Allocator,
    opened: usize = 0,
    closed: usize = 0,
    participant: [32]u8 = undefined,
    participant_len: usize = 0,
    label: [32]u8 = undefined,
    label_len: ?usize = null,
    submit_failure: ?contract.Failure = null,
    submit_refusal: contract.Refusal = .{},
    offers_models: bool = false,
    offers_switch: bool = false,
    offers_tools: bool = false,
    oversized_event: bool = false,
    oversized_session_event_on_switch: bool = false,
    oversized_session_event_on_cancel: bool = false,
    invalid_session_event_on_switch: bool = false,

    fn adapter(self: *Fake) contract.Adapter {
        return .{ .ptr = self, .vtable = &.{ .probe = probe, .open = open } };
    }

    fn probe(ptr: *anyopaque, refusal: *contract.Refusal) contract.Failure!contract.Descriptor {
        _ = ptr;
        _ = refusal;
        return fake_descriptor;
    }

    fn open(ptr: *anyopaque, arena: std.mem.Allocator, request: contract.OpenRequest, refusal: *contract.Refusal) contract.Failure!contract.Session {
        _ = arena;
        _ = refusal;
        const self: *Fake = @ptrCast(@alignCast(ptr));
        self.opened += 1;
        @memcpy(self.participant[0..request.participant.len], request.participant);
        self.participant_len = request.participant.len;
        self.label_len = null;
        if (request.metadata) |metadata| {
            if (metadata.object.get("label")) |label| {
                const text = label.string[0..@min(label.string.len, self.label.len)];
                @memcpy(self.label[0..text.len], text);
                self.label_len = text.len;
            }
        }
        const session = try self.allocator.create(FakeSession);
        errdefer self.allocator.destroy(session);
        const minted = if (request.session_id.len > 0)
            try self.allocator.dupe(u8, request.session_id)
        else
            try std.fmt.allocPrint(self.allocator, "fake-session-{d}", .{self.opened});
        session.* = .{ .fake = self, .id_text = minted };
        return session.session();
    }

    fn lastParticipant(self: *const Fake) []const u8 {
        return self.participant[0..self.participant_len];
    }

    fn lastLabel(self: *const Fake) ?[]const u8 {
        const len = self.label_len orelse return null;
        return self.label[0..len];
    }
};

const FakeSession = struct {
    fake: *Fake,
    id_text: []u8,
    pending: std.ArrayList([]u8) = .empty,
    runs: usize = 0,
    active: bool = false,
    settles_on_pump: bool = false,

    fn session(self: *FakeSession) contract.Session {
        return .{ .ptr = self, .vtable = &vtable };
    }

    fn cast(ptr: *anyopaque) *FakeSession {
        return @ptrCast(@alignCast(ptr));
    }

    fn queue(self: *FakeSession, comptime format: []const u8, args: anytype) !void {
        const line = try std.fmt.allocPrint(self.fake.allocator, format, args);
        errdefer self.fake.allocator.free(line);
        try self.pending.append(self.fake.allocator, line);
    }

    fn idOf(ptr: *anyopaque) []const u8 {
        return cast(ptr).id_text;
    }

    fn stateOf(ptr: *anyopaque, arena: std.mem.Allocator, refusal: *contract.Refusal) contract.Failure!oxap_types.SessionState {
        _ = refusal;
        const self = cast(ptr);
        const run_id: ?[]const u8 = if (self.active) try std.fmt.allocPrint(arena, "run-{d}", .{self.runs}) else null;
        return .{ .session_id = self.id_text, .status = if (self.active) .running else .idle, .active_run_id = run_id };
    }

    fn submit(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.MessageSubmitRequest, envelope_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.MessageSubmitResponse {
        _ = envelope_id;
        const self = cast(ptr);
        if (self.fake.submit_failure) |failure| {
            refusal.* = self.fake.submit_refusal;
            return failure;
        }
        if (self.active) return error.RunActive;
        self.runs += 1;
        self.active = true;
        const run_id = try std.fmt.allocPrint(arena, "run-{d}", .{self.runs});
        try self.queue("{{\"type\":\"run.started\",\"run_id\":\"run-{d}\",\"sequence\":1}}", .{self.runs});
        if (self.fake.oversized_event) {
            try self.queue("{{\"type\":\"content.delta\",\"run_id\":\"run-{d}\",\"sequence\":2,\"text\":\"{s}\"}}", .{ self.runs, repeat("x", 1024) });
            try self.queue("{{\"type\":\"run.completed\",\"run_id\":\"run-{d}\",\"sequence\":3}}", .{self.runs});
        }
        return .{
            .session_id = request.session_id,
            .accepted = true,
            .submission_id = "submission-1",
            .requested_delivery = .auto,
            .effective_delivery = .start,
            .admission = .started,
            .run_id = run_id,
            .status = .running,
        };
    }

    fn resolve(ptr: *anyopaque, arena: std.mem.Allocator, resolution: contract.Resolution, refusal: *contract.Refusal) contract.Failure!void {
        _ = arena;
        _ = refusal;
        const self = cast(ptr);
        switch (resolution) {
            .input => |request| try self.queue("{{\"type\":\"user.input.resolved\",\"run_id\":\"{s}\",\"sequence\":2}}", .{request.run_id}),
            .permission => return error.InteractionNotFound,
        }
    }

    fn cancel(ptr: *anyopaque, arena: std.mem.Allocator, run_id: []const u8, refusal: *contract.Refusal) contract.Failure!oxap_types.RunCancelResponse {
        _ = arena;
        _ = refusal;
        const self = cast(ptr);
        if (!self.active) return error.RunNotFound;
        if (self.fake.oversized_session_event_on_cancel) {
            const text: [1024]u8 = @splat('x');
            try self.queue("{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"id\":\"e\",\"type\":\"session.task.ended\",\"session_id\":\"s1\",\"payload\":{{\"summary\":\"{s}\"}}}}", .{&text});
        }
        self.active = false;
        try self.queue("{{\"type\":\"run.cancelled\",\"run_id\":\"{s}\",\"sequence\":2}}", .{run_id});
        return .{ .session_id = self.id_text, .run_id = run_id, .accepted = true, .status = .cancelling };
    }

    fn pump(ptr: *anyopaque, wait_ns: u64) contract.Failure!bool {
        _ = wait_ns;
        const self = cast(ptr);
        if (!self.settles_on_pump or !self.active) return false;
        self.active = false;
        try self.queue("{{\"type\":\"run.completed\",\"run_id\":\"run-{d}\",\"sequence\":2}}", .{self.runs});
        return true;
    }

    fn drain(ptr: *anyopaque, allocator: std.mem.Allocator, out: *std.ArrayList(contract.Event)) contract.Failure!void {
        const self = cast(ptr);
        for (self.pending.items) |line| {
            const copy = try allocator.dupe(u8, line);
            const sequence: u64 = if (std.mem.indexOf(u8, line, "\"sequence\":1") != null) 1 else if (std.mem.indexOf(u8, line, "\"sequence\":2") != null) 2 else 3;
            try out.append(allocator, .{ .line = copy, .run_id = runOf(copy), .sequence = sequence });
        }
        for (self.pending.items) |line| self.fake.allocator.free(line);
        self.pending.clearRetainingCapacity();
    }

    fn runOf(line: []const u8) []const u8 {
        const start = (std.mem.indexOf(u8, line, "\"run_id\":\"") orelse return "") + "\"run_id\":\"".len;
        const end = std.mem.indexOfScalarPos(u8, line, start, '"') orelse return "";
        return line[start..end];
    }

    fn activityOf(ptr: *anyopaque) contract.Activity {
        return if (cast(ptr).active) .running else .idle;
    }

    fn close(ptr: *anyopaque, force: bool) contract.Failure!void {
        _ = force;
        const self = cast(ptr);
        const allocator = self.fake.allocator;
        self.fake.closed += 1;
        for (self.pending.items) |line| allocator.free(line);
        self.pending.deinit(allocator);
        allocator.free(self.id_text);
        allocator.destroy(self);
    }

    fn models(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.ModelsRequest, refusal: *contract.Refusal) contract.Failure!contract.Catalog {
        _ = ptr;
        _ = refusal;
        const listed_models = try arena.dupe(oxap_types.ModelDescriptor, &.{.{ .id = "fake-model", .default = true }});
        return .{ .revision = "fake-lister-v2", .response = .{
            .session_id = request.session_id,
            .current_model_id = "fake-model",
            .models = listed_models,
        } };
    }

    fn switchModel(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.SessionModelSwitchRequest, refusal: *contract.Refusal) contract.Failure!contract.Switched {
        _ = arena;
        _ = refusal;
        const self = cast(ptr);
        if (self.fake.invalid_session_event_on_switch) {
            try self.queue("{{\"type\":\"session.task.started\",\"session_id\":\"s1\",\"payload\":{{}}}}", .{});
        }
        if (self.fake.oversized_session_event_on_switch) {
            const text: [1024]u8 = @splat('x');
            try self.queue("{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"id\":\"e\",\"type\":\"session.task.started\",\"session_id\":\"s1\",\"payload\":{{\"label\":\"{s}\"}}}}", .{&text});
        }
        if (self.active) {
            self.active = false;
            try self.queue("{{\"type\":\"run.completed\",\"run_id\":\"run-{d}\",\"sequence\":2}}", .{self.runs});
        }
        return .{
            .response = .{ .session_id = self.id_text, .model_id = request.model_id, .previous_model_id = "fake-model" },
            .state = .{ .session_id = self.id_text, .status = .idle, .current_model_id = request.model_id },
        };
    }

    fn tools(ptr: *anyopaque, arena: std.mem.Allocator, request: *const oxap_types.ToolsListRequest, refusal: *contract.Refusal) contract.Failure!contract.ToolSet {
        _ = ptr;
        _ = arena;
        if (!request.allowsDegraded(contract.feature_tools_list)) return refusal.degraded(contract.feature_tools_list);
        return .{ .revision = "fake-lister-v2", .response = .{ .session_id = request.session_id } };
    }

    const vtable = contract.Session.VTable{
        .id = idOf,
        .state = stateOf,
        .submit = submit,
        .resolve = resolve,
        .cancel = cancel,
        .pump = pump,
        .drain = drain,
        .drain_mixed = drain,
        .activity = activityOf,
        .close = close,
    };

    fn taskOutput(ptr: *anyopaque, arena: std.mem.Allocator, task_id: []const u8, from: ?u64, refusal: *contract.Refusal) contract.Failure!oxap_types.TaskOutputResponse {
        _ = ptr;
        _ = refusal;
        if (!std.mem.eql(u8, task_id, "t1") or from == null or from.? != 2) return error.InvalidSubmission;
        return .{ .output = try arena.dupe(u8, "é!"), .next = 5, .truncated = false, .ended = true };
    }

    const offering = contract.Session.VTable{
        .id = idOf,
        .state = stateOf,
        .submit = submit,
        .resolve = resolve,
        .cancel = cancel,
        .pump = pump,
        .drain = drain,
        .drain_mixed = drain,
        .activity = activityOf,
        .close = close,
        .models = models,
        .task_output = taskOutput,
        .switch_model = switchModel,
        .tools = tools,
    };
};

const Harness = struct {
    fake: Fake,
    endpoint: Endpoint,
    arena: std.heap.ArenaAllocator,

    fn init(self: *Harness, allocator: std.mem.Allocator, options: Options) void {
        self.fake = .{ .allocator = allocator };
        self.endpoint = Endpoint.init(allocator, self.fake.adapter(), options);
        self.arena = std.heap.ArenaAllocator.init(allocator);
    }

    fn deinit(self: *Harness) void {
        self.endpoint.deinit();
        self.arena.deinit();
    }

    fn send(self: *Harness, line: []const u8) ![]std.json.Value {
        try self.endpoint.handleLine(line);
        return self.collect();
    }

    fn collect(self: *Harness) ![]std.json.Value {
        var answers = std.ArrayList(std.json.Value).empty;
        while (self.endpoint.popOutbound()) |line| {
            defer self.endpoint.allocator.free(line);
            try answers.append(self.arena.allocator(), try std.json.parseFromSliceLeaky(std.json.Value, self.arena.allocator(), line, .{}));
        }
        return answers.items;
    }

    fn offerEverything(self: *Harness) void {
        for (self.endpoint.entries.items) |*entry| entry.session.vtable = &FakeSession.offering;
    }
};

fn framed(comptime kind: []const u8, comptime id: []const u8, comptime scope: []const u8, comptime payload: []const u8) []const u8 {
    return "{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\"," ++
        "\"type\":\"" ++ kind ++ "\",\"id\":\"" ++ id ++ "\"" ++ scope ++ ",\"payload\":" ++ payload ++ "}";
}

fn field(value: std.json.Value, comptime path: []const []const u8) []const u8 {
    var current = value;
    inline for (path) |key| {
        current = current.object.get(key) orelse return "";
    }
    return if (current == .string) current.string else "";
}

const open_line = framed("session.open.request", "open-1", "", "{\"session_id\":\"s1\"}");
const submit_line = framed("session.message.submit.request", "submit-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"delivery\":\"auto\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}");

const shutdown_asked = framed("endpoint.shutdown.request", "sd-1", "", "{}");
const shutdown_graceful = framed("endpoint.shutdown.request", "sd-2", "", "{\"mode\":\"graceful\"}");
const shutdown_force = framed("endpoint.shutdown.request", "sd-3", "", "{\"mode\":\"force\"}");

test "an endpoint shutdown with nothing running stops at once" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    const answered = try harness.send(shutdown_asked);
    try testing.expectEqualStrings("endpoint.shutdown.response", field(answered[0], &.{"type"}));
    try testing.expectEqualStrings("sd-1", field(answered[0], &.{"in_reply_to"}));
    try testing.expectEqualStrings("stopping", field(answered[0], &.{ "payload", "outcome" }));
    try testing.expect(try harness.endpoint.shutdownComplete());
}

test "an endpoint shutdown asks while a run is active, then graceful drains and refuses new work, and force stops it" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    _ = try harness.send(submit_line);
    const asked = try harness.send(shutdown_asked);
    try testing.expectEqualStrings("choose", field(asked[0], &.{ "payload", "outcome" }));
    try testing.expectEqual(@as(usize, 1), asked[0].object.get("payload").?.object.get("active_runs").?.array.items.len);
    try testing.expectEqual(@as(?ShutdownMode, null), harness.endpoint.shutdown);

    const graceful = try harness.send(shutdown_graceful);
    try testing.expectEqualStrings("draining", field(graceful[0], &.{ "payload", "outcome" }));
    try testing.expect(!try harness.endpoint.shutdownComplete());
    const refused = try harness.send(framed("session.open.request", "open-2", "", "{\"session_id\":\"s2\"}"));
    try testing.expectEqualStrings("shutting_down", field(refused[0], &.{ "payload", "error", "code" }));

    const forced = try harness.send(shutdown_force);
    try testing.expectEqualStrings("stopping", field(forced[0], &.{ "payload", "outcome" }));
    try testing.expect(try harness.endpoint.shutdownComplete());
}

test "an endpoint shutdown is announced once after the answer that began it, and again when a signal forces it" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    _ = try harness.send(submit_line);

    const graceful = try harness.send(shutdown_graceful);
    try testing.expectEqual(@as(usize, 2), graceful.len);
    try testing.expectEqualStrings("endpoint.shutdown.response", field(graceful[0], &.{"type"}));
    try testing.expectEqualStrings("endpoint.shutdown.started", field(graceful[1], &.{"type"}));
    try testing.expectEqualStrings("graceful", field(graceful[1], &.{ "payload", "mode" }));

    try testing.expectEqual(@as(usize, 1), (try harness.send(shutdown_graceful)).len);
    try testing.expectEqual(@as(usize, 1), (try harness.send(shutdown_asked)).len);

    try harness.endpoint.takeSignals(2);
    const signalled = try harness.collect();
    try testing.expectEqual(@as(usize, 1), signalled.len);
    try testing.expectEqualStrings("endpoint.shutdown.started", field(signalled[0], &.{"type"}));
    try testing.expectEqualStrings("force", field(signalled[0], &.{ "payload", "mode" }));

    try testing.expectEqual(@as(usize, 1), (try harness.send(shutdown_force)).len);
    for ([_]std.json.Value{ graceful[1], signalled[0] }) |started| {
        try testing.expect(started.object.get("session_id") == null);
        try testing.expect(started.object.get("run_id") == null);
        try testing.expect(started.object.get("sequence") == null);
        try testing.expectEqual(@as(usize, 1), started.object.get("payload").?.object.count());
    }
}

test "an endpoint shutdown answer repeats the request's capability revision" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    const answered = try harness.send(framed("endpoint.shutdown.request", "sd-4", ",\"capability_revision\":\"fake-v1\"", "{}"));
    try testing.expectEqualStrings("endpoint.shutdown.response", field(answered[0], &.{"type"}));
    try testing.expectEqualStrings("fake-v1", field(answered[0], &.{"capability_revision"}));
}

test "an endpoint shutdown mode other than graceful or force is refused and changes nothing" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    const refused = try harness.send(framed("endpoint.shutdown.request", "sd-9", "", "{\"mode\":\"later\"}"));
    try testing.expectEqualStrings("invalid_payload", field(refused[0], &.{ "payload", "error", "code" }));
    try testing.expectEqual(@as(?ShutdownMode, null), harness.endpoint.shutdown);
}

const Noticed = struct {
    lines: std.ArrayList([]u8) = .empty,

    fn write(context: *anyopaque, line: []const u8) void {
        const self: *Noticed = @ptrCast(@alignCast(context));
        const copy = testing.allocator.dupe(u8, line) catch return;
        self.lines.append(testing.allocator, copy) catch testing.allocator.free(copy);
    }

    fn deinit(self: *Noticed) void {
        for (self.lines.items) |line| testing.allocator.free(line);
        self.lines.deinit(testing.allocator);
    }
};

test "a first signal drains gracefully naming the active run, a repeated count changes nothing, and a second forces" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    var noticed = Noticed{};
    defer noticed.deinit();
    harness.endpoint.notices = .{ .context = &noticed, .write = Noticed.write };
    _ = try harness.send(open_line);
    _ = try harness.send(submit_line);

    try harness.endpoint.takeSignals(1);
    try testing.expectEqual(@as(?ShutdownMode, .graceful), harness.endpoint.shutdown);
    try testing.expect(!try harness.endpoint.shutdownComplete());
    try testing.expectEqual(@as(usize, 1), noticed.lines.items.len);
    try testing.expect(std.mem.startsWith(u8, noticed.lines.items[0], "oxap: shutting down gracefully; still active: s1/"));
    try testing.expect(std.mem.endsWith(u8, noticed.lines.items[0], "; 0 queued run(s) lost; signal again to force"));

    try harness.endpoint.takeSignals(1);
    try testing.expectEqual(@as(usize, 1), noticed.lines.items.len);

    try harness.endpoint.takeSignals(2);
    try testing.expectEqual(@as(?ShutdownMode, .force), harness.endpoint.shutdown);
    try testing.expect(try harness.endpoint.shutdownComplete());
    try testing.expectEqual(@as(usize, 2), noticed.lines.items.len);
    try testing.expect(std.mem.startsWith(u8, noticed.lines.items[1], "oxap: forced shutdown; cut off: s1/"));
}

test "a line that is not one JSON object is a framing defect" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    try testing.expectError(Error.MalformedLine, harness.endpoint.handleLine("not json"));
    try testing.expectError(Error.MalformedLine, harness.endpoint.handleLine("[1,2]"));
    try testing.expectError(Error.MalformedLine, harness.endpoint.handleLine("{\"hello\":1}"));
    try testing.expectError(Error.MalformedLine, harness.endpoint.handleLine("{\"protocol\":7,\"id\":\"a\"}"));
}

test "an envelope carrying no id is unaddressable, whatever else it says" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    try testing.expectError(Error.UnaddressableEnvelope, harness.endpoint.handleLine("{\"protocol\":\"oxap\",\"type\":\"capabilities.request\"}"));
    try testing.expectError(Error.UnaddressableEnvelope, harness.endpoint.handleLine("{\"protocol\":\"oxap\",\"id\":\"\"}"));
    try testing.expectError(Error.UnaddressableEnvelope, harness.endpoint.handleLine("{\"protocol\":\"oxap\",\"id\":4}"));
}

test "a line over the frame limit is refused before it is parsed" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{ .frame_limit = 16 });
    defer harness.deinit();
    try testing.expectError(Error.FrameTooLarge, harness.endpoint.handleLine("{\"control\":\"replay\",\"id\":\"r1\"}"));
}

test "a control this endpoint does not serve is answered, and the stream carries on" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const answered = try harness.send("{\"control\":\"rewind\",\"id\":\"c1\"}");
    try testing.expectEqual(@as(usize, 1), answered.len);
    try testing.expectEqualStrings("replay.error", field(answered[0], &.{"control"}));
    try testing.expectEqualStrings("c1", field(answered[0], &.{"id"}));
    try testing.expectEqualStrings("unsupported_control", field(answered[0], &.{"code"}));

    const capabilities = try harness.send(framed("capabilities.request", "cap-1", "", "{}"));
    try testing.expectEqualStrings("capabilities.response", field(capabilities[0], &.{"type"}));
}

test "a retired 0.1 request is refused with unsupported_version whatever its profile, and the stream carries on" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    for ([_][]const u8{
        "{\"protocol\":\"open-agent-protocol\",\"version\":\"0.1\",\"profile\":\"open-agent-protocol.agent-control-core\",\"type\":\"capabilities.request\",\"id\":\"old-1\",\"payload\":{}}",
        "{\"protocol\":\"open-agent-protocol\",\"version\":\"0.1\",\"type\":\"capabilities.request\",\"id\":\"old-1\"}",
    }) |line| {
        const answered = try harness.send(line);
        try testing.expectEqual(@as(usize, 1), answered.len);
        try testing.expectEqualStrings("oxap", field(answered[0], &.{"protocol"}));
        try testing.expectEqualStrings("0.2", field(answered[0], &.{"version"}));
        try testing.expectEqualStrings("error.response", field(answered[0], &.{"type"}));
        try testing.expectEqualStrings("old-1", field(answered[0], &.{"in_reply_to"}));
        try testing.expectEqualStrings("unsupported_version", field(answered[0], &.{ "payload", "error", "code" }));
    }

    const capabilities = try harness.send(framed("capabilities.request", "cap-1", "", "{}"));
    try testing.expectEqualStrings("capabilities.response", field(capabilities[0], &.{"type"}));
}

test "a replay re-delivers a run's journalled suffix, refuses a future or unknown cursor, and reports a gap past capacity" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{ .journal_capacity = 2 });
    defer harness.deinit();
    _ = try harness.send(open_line);
    harness.fake.oversized_event = true;
    const submitted = try harness.send(framed("session.message.submit.request", "s-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"delivery\":\"auto\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}"));
    const run_id = field(submitted[1], &.{"run_id"});
    const events = submitted.len - 1;
    try testing.expect(events >= 3);

    const tail = try harness.send(try std.fmt.allocPrint(harness.arena.allocator(), "{{\"control\":\"replay\",\"id\":\"r1\",\"session_id\":\"s1\",\"run_id\":\"{s}\",\"after\":{d}}}", .{ run_id, events - 1 }));
    try testing.expectEqualStrings("replay.accepted", field(tail[0], &.{"control"}));
    try testing.expectEqual(@as(usize, 2), tail.len);
    try testing.expectEqual(@as(i64, @intCast(events)), tail[1].object.get("sequence").?.integer);

    const gap = try harness.send(try std.fmt.allocPrint(harness.arena.allocator(), "{{\"control\":\"replay\",\"id\":\"r2\",\"session_id\":\"s1\",\"run_id\":\"{s}\",\"after\":0}}", .{run_id}));
    try testing.expectEqualStrings("replay.gap", field(gap[0], &.{"control"}));
    try testing.expectEqual(@as(i64, @intCast(events - 1)), gap[0].object.get("oldest_available").?.integer);

    const future = try harness.send(try std.fmt.allocPrint(harness.arena.allocator(), "{{\"control\":\"replay\",\"id\":\"r3\",\"session_id\":\"s1\",\"run_id\":\"{s}\",\"after\":99}}", .{run_id}));
    try testing.expectEqualStrings("replay_cursor_future", field(future[0], &.{"code"}));
    const unknown_run = try harness.send("{\"control\":\"replay\",\"id\":\"r4\",\"session_id\":\"s1\",\"run_id\":\"nope\",\"after\":0}");
    try testing.expectEqualStrings("run_not_found", field(unknown_run[0], &.{"code"}));

    const unnamed = try harness.send("{\"control\":\"replay\",\"id\":\"r5\"}");
    try testing.expectEqualStrings("invalid_request", field(unnamed[0], &.{"code"}));
    const unknown = try harness.send("{\"control\":\"replay\",\"id\":\"r6\",\"session_id\":\"nope\"}");
    try testing.expectEqualStrings("unknown_session", field(unknown[0], &.{"code"}));
}

test "a replay after a lost frame delivers the run again from the cursor" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{ .frame_limit = 800 });
    defer harness.deinit();
    _ = try harness.send(open_line);
    harness.fake.oversized_event = true;
    const answered = try harness.send(framed("session.message.submit.request", "s-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"delivery\":\"auto\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}"));
    const run_id = field(answered[1], &.{"run_id"});
    const replayed = try harness.send(try std.fmt.allocPrint(harness.arena.allocator(), "{{\"control\":\"replay\",\"id\":\"r1\",\"session_id\":\"s1\",\"run_id\":\"{s}\",\"after\":2}}", .{run_id}));
    try testing.expectEqualStrings("replay.accepted", field(replayed[0], &.{"control"}));
    try testing.expectEqualStrings("run.completed", field(replayed[replayed.len - 1], &.{"type"}));
}

test "an envelope missing a base member draws a correlated invalid_request naming it" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const answered = try harness.send("{\"protocol\":\"oxap\",\"id\":\"bare-1\",\"type\":\"capabilities.request\"}");
    try testing.expectEqualStrings("error.response", field(answered[0], &.{"type"}));
    try testing.expectEqualStrings("bare-1", field(answered[0], &.{"in_reply_to"}));
    try testing.expectEqualStrings("invalid_request", field(answered[0], &.{ "payload", "error", "code" }));
    try testing.expect(std.mem.indexOf(u8, field(answered[0], &.{ "payload", "error", "message" }), "version, profile, payload") != null);
}

test "a request type this endpoint does not serve draws unsupported_request" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const unknown = try harness.send(framed("session.rename.request", "x-1", "", "{}"));
    try testing.expectEqualStrings("unsupported_request", field(unknown[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("x-1", field(unknown[0], &.{"in_reply_to"}));

    const event = try harness.send(framed("run.status.updated", "x-2", "", "{\"session_id\":\"s\",\"run_id\":\"r\",\"status\":\"running\"}"));
    try testing.expectEqualStrings("unsupported_request", field(event[0], &.{ "payload", "error", "code" }));

    const undecodable = try harness.send(framed("session.message.submit.request", "x-3", "", "{\"session_id\":\"s\"}"));
    try testing.expectEqualStrings("invalid_payload", field(undecodable[0], &.{ "payload", "error", "code" }));
}

test "a session list draws unsupported_feature naming session.list, unadvertised" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const refused = try harness.send(framed("session.list.request", "l-1", "", "{}"));
    try testing.expectEqualStrings("unsupported_feature", field(refused[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("session.list", field(refused[0], &.{ "payload", "error", "details", "feature" }));
    try testing.expectEqualStrings("unadvertised", field(refused[0], &.{ "payload", "error", "details", "reason" }));
}

test "initialize declares the backend's endpoint and revision, and names the control participant for later opens" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const initialized = try harness.send(framed("protocol.initialize.request", "init-1", "", "{\"protocol_versions\":[\"0.2\"],\"profiles\":[\"oxap.agent-control-core\"],\"participant\":{\"id\":\"operator\"}}"));
    try testing.expectEqualStrings("protocol.initialize.response", field(initialized[0], &.{"type"}));
    try testing.expectEqualStrings("fake.endpoint", field(initialized[0], &.{ "payload", "endpoint", "id" }));
    try testing.expectEqualStrings("fake-v1", field(initialized[0], &.{"capability_revision"}));

    _ = try harness.send(open_line);
    try testing.expectEqualStrings("operator", harness.fake.lastParticipant());
}

test "an open before any initialize names the default control participant" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    try testing.expectEqualStrings(default_participant, harness.fake.lastParticipant());
}

test "an open's metadata reaches the adapter through the endpoint, and one that is not an object is invalid_payload" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const opened = try harness.send(framed("session.open.request", "open-1", "", "{\"session_id\":\"s1\",\"metadata\":{\"label\":\"nightly\"}}"));
    try testing.expectEqualStrings("session.open.response", field(opened[0], &.{"type"}));
    try testing.expectEqualStrings("nightly", harness.fake.lastLabel().?);

    _ = try harness.send(framed("session.open.request", "open-2", "", "{\"session_id\":\"s2\"}"));
    try testing.expectEqual(@as(?[]const u8, null), harness.fake.lastLabel());

    const refused = try harness.send(framed("session.open.request", "open-3", "", "{\"session_id\":\"s3\",\"metadata\":\"x\"}"));
    try testing.expectEqualStrings("invalid_payload", field(refused[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("decode session.open.request payload: json: cannot unmarshal string into Go struct field SessionOpenRequest.metadata of type map[string]jsontext.Value", field(refused[0], &.{ "payload", "error", "message" }));
    try testing.expectEqual(@as(usize, 2), harness.fake.opened);
}

test "initialize refuses a peer offering no version or profile this endpoint serves" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const refused = try harness.send(framed("protocol.initialize.request", "init-1", "", "{\"protocol_versions\":[\"9.9\"],\"profiles\":[\"oxap.agent-control-core\"]}"));
    try testing.expectEqualStrings("unsupported_feature", field(refused[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("protocol.initialize", field(refused[0], &.{ "payload", "error", "details", "feature" }));
}

test "capabilities carry the descriptor's features, sources and revision over a stdio binding" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const answered = try harness.send(framed("capabilities.request", "cap-1", "", "{}"));
    const payload = answered[0].object.get("payload").?;
    try testing.expectEqualStrings("fake-v1", field(answered[0], &.{"capability_revision"}));
    try testing.expectEqualStrings("degraded", field(payload, &.{ "features", "run.cancel", "level" }));
    try testing.expectEqualStrings("scripted", field(payload, &.{ "features", "session.message.submit", "reason" }));
    try testing.expectEqualStrings("fake-native", field(payload.object.get("sources").?.array.items[0], &.{"id"}));
    try testing.expectEqualStrings("stdio", field(payload.object.get("bindings").?.array.items[0], &.{"kind"}));
}

test "a stale revision is refused on every request but initialize and capabilities" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const stale = try harness.send(framed("session.open.request", "open-1", ",\"capability_revision\":\"fake-v0\"", "{\"session_id\":\"s1\"}"));
    try testing.expectEqualStrings("stale_capabilities", field(stale[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("fake-v0", field(stale[0], &.{ "payload", "error", "details", "expected_revision" }));
    try testing.expectEqualStrings("fake-v1", field(stale[0], &.{ "payload", "error", "details", "current_revision" }));
    try testing.expectEqual(@as(usize, 0), harness.fake.opened);

    const discovery = try harness.send(framed("capabilities.request", "cap-1", ",\"capability_revision\":\"fake-v0\"", "{}"));
    try testing.expectEqualStrings("capabilities.response", field(discovery[0], &.{"type"}));

    const current = try harness.send(framed("session.open.request", "open-2", ",\"capability_revision\":\"fake-v1\"", "{\"session_id\":\"s1\"}"));
    try testing.expectEqualStrings("session.open.response", field(current[0], &.{"type"}));
    try testing.expectEqualStrings("fake-v1", field(current[0], &.{"capability_revision"}));
}

test "a session-scoped request must name a session this endpoint opened" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const unnamed = try harness.send(framed("session.state.request", "state-1", "", "{\"session_id\":\"s1\"}"));
    try testing.expectEqualStrings("invalid_request", field(unnamed[0], &.{ "payload", "error", "code" }));
    const unknown = try harness.send(framed("session.state.request", "state-2", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\"}"));
    try testing.expectEqualStrings("unknown_session", field(unknown[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("no session \"s1\"", field(unknown[0], &.{ "payload", "error", "message" }));
    try testing.expectEqualStrings("s1", field(unknown[0], &.{"session_id"}));
}

test "a second open under an id already open reaches the backend as goxap's hub does, then is refused session_exists and the duplicate closed" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    _ = try harness.send(open_line);
    const again = try harness.send(framed("session.open.request", "open-2", "", "{\"session_id\":\"s1\"}"));
    try testing.expectEqualStrings("session_exists", field(again[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("session \"s1\" already exists", field(again[0], &.{ "payload", "error", "message" }));
    try testing.expectEqual(@as(usize, 2), harness.fake.opened);
    try testing.expectEqual(@as(usize, 1), harness.fake.closed);
}

test "an open electing a feature the descriptor lacks is refused before any session exists" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const refused = try harness.send(framed("session.open.request", "open-1", "", "{\"session_id\":\"s1\",\"tools\":[{\"name\":\"t\"}]}"));
    try testing.expectEqualStrings("unsupported_feature", field(refused[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("action.tools.provide", field(refused[0], &.{ "payload", "error", "details", "feature" }));
    try testing.expectEqualStrings("unadvertised", field(refused[0], &.{ "payload", "error", "details", "reason" }));
    try testing.expectEqual(@as(usize, 0), harness.fake.opened);
    try testing.expectEqual(@as(usize, 0), harness.endpoint.sessionCount());
}

test "a reopen withdrawing a prompt the endpoint does not hold is refused naming it before the backend opens" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();

    const refused = try harness.send(framed("session.open.request", "open-1", "", "{\"session_id\":\"s1\",\"reopen\":true,\"withdraw_held\":[\"run-held\"]}"));
    try testing.expectEqualStrings("invalid_request", field(refused[0], &.{ "payload", "error", "code" }));
    try testing.expect(std.mem.indexOf(u8, field(refused[0], &.{ "payload", "error", "message" }), "\"run-held\"") != null);
    try testing.expectEqual(@as(usize, 0), harness.fake.opened);
    try testing.expectEqual(@as(usize, 0), harness.endpoint.sessionCount());
}

test "a payload scoped to another session is refused scope_mismatch" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);

    const crossed = try harness.send(framed("session.message.submit.request", "submit-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s2\",\"delivery\":\"auto\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}"));
    try testing.expectEqualStrings("scope_mismatch", field(crossed[0], &.{ "payload", "error", "code" }));
}

test "the admission is written before the run's first event" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);

    const answered = try harness.send(submit_line);
    try testing.expectEqual(@as(usize, 2), answered.len);
    try testing.expectEqualStrings("session.message.submit.response", field(answered[0], &.{"type"}));
    try testing.expectEqualStrings("run-1", field(answered[0], &.{"run_id"}));
    try testing.expectEqualStrings("run.started", field(answered[1], &.{"type"}));
}

test "events already produced are written before the next answer" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    _ = try harness.send(submit_line);

    const session: *FakeSession = @ptrCast(@alignCast(harness.endpoint.entries.items[0].session.ptr));
    try session.queue("{{\"type\":\"content.delta\",\"run_id\":\"run-1\",\"sequence\":2}}", .{});
    const answered = try harness.send(framed("session.state.request", "state-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\"}"));
    try testing.expectEqual(@as(usize, 2), answered.len);
    try testing.expectEqualStrings("content.delta", field(answered[0], &.{"type"}));
    try testing.expectEqualStrings("session.state.response", field(answered[1], &.{"type"}));
    try testing.expectEqualStrings("running", field(answered[1], &.{ "payload", "status" }));
}

test "a cancel acknowledges intent before publishing the adapter cancellation terminal" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    _ = try harness.send(submit_line);

    const answered = try harness.send(framed("run.cancel.request", "cancel-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"run_id\":\"run-1\"}"));
    try testing.expectEqual(@as(usize, 2), answered.len);
    try testing.expectEqualStrings("run.cancel.response", field(answered[0], &.{"type"}));
    try testing.expectEqualStrings("run.cancelled", field(answered[1], &.{"type"}));
    try testing.expectEqualStrings("cancelling", field(answered[0], &.{ "payload", "status" }));

    const late = try harness.send(framed("run.cancel.request", "cancel-2", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"run_id\":\"run-1\"}"));
    try testing.expectEqualStrings("run_not_found", field(late[0], &.{ "payload", "error", "code" }));
}

test "a resolution is acknowledged under the type its request named" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);

    const input = try harness.send(framed("user.input.resolve.request", "resolve-1", ",\"session_id\":\"s1\"", "{\"interaction_id\":\"i\",\"requested_by\":\"e\",\"responded_by\":\"user\",\"session_id\":\"s1\",\"run_id\":\"run-9\",\"answers\":[{\"question_id\":\"q\",\"text\":\"ok\"}]}"));
    try testing.expectEqualStrings("user.input.resolve.response", field(input[0], &.{"type"}));
    try testing.expectEqualStrings("run-9", field(input[0], &.{"run_id"}));
    try testing.expectEqualStrings("user.input.resolved", field(input[1], &.{"type"}));

    const permission = try harness.send(framed("action.permission.resolve.request", "resolve-2", ",\"session_id\":\"s1\"", "{\"interaction_id\":\"i\",\"requested_by\":\"e\",\"responded_by\":\"user\",\"session_id\":\"s1\",\"run_id\":\"run-9\",\"granted\":true}"));
    try testing.expectEqualStrings("resolution_rejected", field(permission[0], &.{ "payload", "error", "code" }));
}

test "each backend refusal reaches the host under its typed code and details" {
    const cases = [_]struct { failure: contract.Failure, refusal: contract.Refusal, code: []const u8, detail: []const u8, value: []const u8, message: []const u8 = "" }{
        .{ .failure = error.UnsupportedFeature, .refusal = .{ .feature = "run.tool_selection", .reason = "unadvertised" }, .code = "unsupported_feature", .detail = "feature", .value = "run.tool_selection", .message = "adapter: unsupported input: run.tool_selection (unadvertised)" },
        .{ .failure = error.CapabilityDegraded, .refusal = .{ .feature = "run.instructions" }, .code = "capability_degraded", .detail = "feature", .value = "run.instructions", .message = "adapter: unsupported input: run.instructions is degraded and was not opted into" },
        .{ .failure = error.ModelNotFound, .refusal = .{ .model_id = "ghost" }, .code = "model_not_found", .detail = "model_id", .value = "ghost" },
        .{ .failure = error.SessionClosed, .refusal = .{}, .code = "session_closed", .detail = "", .value = "" },
        .{ .failure = error.RunActive, .refusal = .{}, .code = "run_active", .detail = "", .value = "" },
        .{ .failure = error.InvalidSubmission, .refusal = .{}, .code = "invalid_submission", .detail = "", .value = "" },
        .{ .failure = error.BackendFailed, .refusal = .{ .message = "the child exited" }, .code = "internal", .detail = "", .value = "" },
        .{ .failure = error.Unavailable, .refusal = .{ .backend = "hermes" }, .code = "unavailable", .detail = "backend", .value = "hermes" },
    };
    for (cases) |case| {
        var harness: Harness = undefined;
        harness.init(testing.allocator, .{});
        defer harness.deinit();
        _ = try harness.send(open_line);
        harness.fake.submit_failure = case.failure;
        harness.fake.submit_refusal = case.refusal;

        const refused = try harness.send(submit_line);
        try testing.expectEqual(@as(usize, 1), refused.len);
        try testing.expectEqualStrings(case.code, field(refused[0], &.{ "payload", "error", "code" }));
        try testing.expectEqualStrings("submit-1", field(refused[0], &.{"in_reply_to"}));
        if (case.detail.len > 0) {
            const details = refused[0].object.get("payload").?.object.get("error").?.object.get("details").?;
            try testing.expectEqualStrings(case.value, details.object.get(case.detail).?.string);
        }
        if (case.refusal.message.len > 0) {
            try testing.expectEqualStrings(case.refusal.message, field(refused[0], &.{ "payload", "error", "message" }));
        }
        if (case.message.len > 0) {
            try testing.expectEqualStrings(case.message, field(refused[0], &.{ "payload", "error", "message" }));
        }
    }
}

test "an unadvertised run control is refused before the backend sees the submission" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);

    const refused = try harness.send(framed("session.message.submit.request", "submit-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"delivery\":\"auto\",\"model_id\":\"m\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}"));
    try testing.expectEqualStrings("unsupported_feature", field(refused[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("run.model_selection", field(refused[0], &.{ "payload", "error", "details", "feature" }));
    const session: *FakeSession = @ptrCast(@alignCast(harness.endpoint.entries.items[0].session.ptr));
    try testing.expectEqual(@as(usize, 0), session.runs);
}

test "an explicit queue the backend does not advertise is refused naming the key before the backend sees it" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);

    const refused = try harness.send(framed("session.message.submit.request", "submit-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"delivery\":\"queue\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}"));
    try testing.expectEqualStrings("unsupported_feature", field(refused[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("session.message.delivery.queue", field(refused[0], &.{ "payload", "error", "details", "feature" }));
    try testing.expectEqualStrings("unadvertised", field(refused[0], &.{ "payload", "error", "details", "reason" }));
    const session: *FakeSession = @ptrCast(@alignCast(harness.endpoint.entries.items[0].session.ptr));
    try testing.expectEqual(@as(usize, 0), session.runs);
}

test "models, model switch, tools and call resolution are refused when the backend offers none" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);

    const models = try harness.send(framed("models.request", "models-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\"}"));
    try testing.expectEqualStrings("unsupported_feature", field(models[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("models.list", field(models[0], &.{ "payload", "error", "details", "feature" }));
    try testing.expectEqualStrings("adapter: unsupported input: models.list (unadvertised)", field(models[0], &.{ "payload", "error", "message" }));

    const switched = try harness.send(framed("session.model.switch.request", "switch-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"model_id\":\"m\"}"));
    try testing.expectEqualStrings("session.model.switch", field(switched[0], &.{ "payload", "error", "details", "feature" }));

    const tools = try harness.send(framed("action.tools.list.request", "tools-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\"}"));
    try testing.expectEqualStrings("tool_catalog_unavailable", field(tools[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("adapter: no portable tool catalog is served", field(tools[0], &.{ "payload", "error", "message" }));

    const call = try harness.send(framed("action.call.resolve.request", "call-1", ",\"session_id\":\"s1\"", "{\"interaction_id\":\"i\",\"session_id\":\"s1\",\"run_id\":\"r\",\"tool_call_id\":\"t\",\"requested_by\":\"e\",\"responded_by\":\"u\",\"started\":{}}"));
    try testing.expectEqualStrings("action.tools.provide", field(call[0], &.{ "payload", "error", "details", "feature" }));
}

test "a settings update the descriptor does not take live is refused naming the key and field before the backend sees it" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    harness.offerEverything();

    const level = try harness.send(framed("session.settings.update.request", "update-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"reasoning_level\":\"high\"}"));
    try testing.expectEqual(@as(usize, 1), level.len);
    try testing.expectEqualStrings("unsupported_feature", field(level[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("session.reasoning", field(level[0], &.{ "payload", "error", "details", "feature" }));
    try testing.expectEqualStrings("reasoning_level", field(level[0], &.{ "payload", "error", "details", "field" }));

    const empty = try harness.send(framed("session.settings.update.request", "update-2", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\"}"));
    try testing.expectEqualStrings("invalid_submission", field(empty[0], &.{ "payload", "error", "code" }));
}

test "a backend that offers models, switching and tools is answered through them" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    harness.offerEverything();

    const models = try harness.send(framed("models.request", "models-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\"}"));
    try testing.expectEqualStrings("models.response", field(models[0], &.{"type"}));
    try testing.expectEqualStrings("fake-lister-v2", field(models[0], &.{"capability_revision"}));

    const switched = try harness.send(framed("session.model.switch.request", "switch-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"model_id\":\"other\"}"));
    try testing.expectEqual(@as(usize, 2), switched.len);
    try testing.expectEqualStrings("session.model.switch.response", field(switched[0], &.{"type"}));
    try testing.expectEqualStrings("session.state.updated", field(switched[1], &.{"type"}));
    try testing.expectEqualStrings("other", field(switched[1], &.{ "payload", "current_model_id" }));
    try testing.expectEqual(@as(i64, 1), switched[1].object.get("sequence").?.integer);

    const degraded = try harness.send(framed("action.tools.list.request", "tools-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\"}"));
    try testing.expectEqualStrings("capability_degraded", field(degraded[0], &.{ "payload", "error", "code" }));
    const listed_tools = try harness.send(framed("action.tools.list.request", "tools-2", ",\"session_id\":\"s1\"", "{\"allow_degraded_features\":[\"action.tools.list\"]}"));
    try testing.expectEqualStrings("action.tools.list.response", field(listed_tools[0], &.{"type"}));
    try testing.expectEqualStrings("fake-lister-v2", field(listed_tools[0], &.{"capability_revision"}));
    try testing.expectEqualStrings("s1", field(listed_tools[0], &.{ "payload", "session_id" }));
}

test "session events and state updates share a sequence without entering the run journal" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    harness.offerEverything();
    const switched = try harness.send(framed("session.model.switch.request", "switch-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"model_id\":\"other\"}"));
    try testing.expectEqual(@as(i64, 1), switched[1].object.get("sequence").?.integer);
    const entry = &harness.endpoint.entries.items[0];
    const fake = FakeSession.cast(entry.session.ptr);
    try fake.queue("{{\"protocol\":\"oxap\",\"version\":\"0.2\",\"profile\":\"oxap.agent-control-core\",\"id\":\"e\",\"type\":\"session.task.started\",\"session_id\":\"s1\",\"payload\":{{}}}}", .{});
    const state = try harness.send(framed("session.state.request", "state-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\"}"));
    try testing.expectEqual(@as(usize, 2), state.len);
    try testing.expectEqualStrings("session.task.started", field(state[0], &.{"type"}));
    try testing.expectEqual(@as(i64, 2), state[0].object.get("sequence").?.integer);
    try testing.expectEqual(@as(usize, 0), entry.cursors.items.len);
    try testing.expectEqual(@as(usize, 0), entry.journal.items.len);
}

test "an oversized session event during a model switch fails the endpoint out loud" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{ .frame_limit = 800 });
    defer harness.deinit();
    _ = try harness.send(open_line);
    harness.offerEverything();
    harness.fake.oversized_session_event_on_switch = true;
    const request = framed("session.model.switch.request", "switch-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"model_id\":\"other\"}");
    try testing.expectError(error.FrameTooLarge, harness.endpoint.handleLine(request));
    const outbound = try harness.collect();
    try testing.expectEqual(@as(usize, 1), outbound.len);
    try testing.expectEqualStrings("session.model.switch.response", field(outbound[0], &.{"type"}));
}

test "an invalid session event during a model switch fails the endpoint out loud" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    harness.offerEverything();
    harness.fake.invalid_session_event_on_switch = true;
    const request = framed("session.model.switch.request", "switch-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"model_id\":\"other\"}");
    try testing.expectError(error.EventStreamFailed, harness.endpoint.handleLine(request));
    const outbound = try harness.collect();
    try testing.expectEqual(@as(usize, 1), outbound.len);
    try testing.expectEqualStrings("session.model.switch.response", field(outbound[0], &.{"type"}));
}

test "an oversized session event during cancel fails the endpoint out loud" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{ .frame_limit = 800 });
    defer harness.deinit();
    _ = try harness.send(open_line);
    _ = try harness.send(submit_line);
    harness.fake.oversized_session_event_on_cancel = true;
    const request = framed("run.cancel.request", "cancel-1", ",\"session_id\":\"s1\",\"run_id\":\"run-1\"", "{\"session_id\":\"s1\",\"run_id\":\"run-1\"}");
    try testing.expectError(error.FrameTooLarge, harness.endpoint.handleLine(request));
    const outbound = try harness.collect();
    try testing.expectEqual(@as(usize, 1), outbound.len);
    try testing.expectEqualStrings("run.cancel.response", field(outbound[0], &.{"type"}));
}

test "a run that ends while a model switch waits on its backend settles before the switched state" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    harness.offerEverything();
    _ = try harness.send(submit_line);

    const switched = try harness.send(framed("session.model.switch.request", "switch-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"model_id\":\"other\"}"));
    try testing.expectEqual(@as(usize, 3), switched.len);
    try testing.expectEqualStrings("session.model.switch.response", field(switched[0], &.{"type"}));
    try testing.expectEqualStrings("run.completed", field(switched[1], &.{"type"}));
    try testing.expectEqualStrings("session.state.updated", field(switched[2], &.{"type"}));
    try testing.expectEqualStrings("idle", field(switched[2], &.{ "payload", "status" }));
}

test "an event past the frame limit is reported lost once, later events are dropped, and the terminal still settles the run" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{ .frame_limit = 800 });
    defer harness.deinit();
    _ = try harness.send(open_line);
    harness.fake.oversized_event = true;

    const answered = try harness.send(framed("session.message.submit.request", "s-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"delivery\":\"auto\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}"));
    try testing.expectEqual(@as(usize, 4), answered.len);
    try testing.expectEqualStrings("run.started", field(answered[1], &.{"type"}));
    try testing.expectEqualStrings("stream.lost", field(answered[2], &.{"control"}));
    try testing.expectEqualStrings("frame_limit", field(answered[2], &.{"code"}));
    try testing.expectEqual(@as(i64, 1), answered[2].object.get("after").?.integer);
    try testing.expect(std.mem.indexOf(u8, field(answered[2], &.{"message"}), "replay from after") != null);
    try testing.expectEqualStrings("run.completed", field(answered[3], &.{"type"}));
}

test "an unavailable backend answers every request unavailable, naming itself" {
    var unavailable = contract.Unavailable{ .backend = "hermes", .message = "the hermes backend is not in this build" };
    var endpoint = Endpoint.init(testing.allocator, unavailable.adapter(), .{});
    defer endpoint.deinit();

    const requests = [_][]const u8{
        framed("protocol.initialize.request", "init-1", "", "{\"protocol_versions\":[\"0.2\"],\"profiles\":[\"oxap.agent-control-core\"]}"),
        framed("capabilities.request", "cap-1", "", "{}"),
        open_line,
    };
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    for (requests) |request| {
        try endpoint.handleLine(request);
        const line = endpoint.popOutbound().?;
        defer testing.allocator.free(line);
        const answer = try std.json.parseFromSliceLeaky(std.json.Value, arena.allocator(), line, .{});
        try testing.expectEqualStrings("unavailable", field(answer, &.{ "payload", "error", "code" }));
        try testing.expectEqualStrings("hermes", field(answer, &.{ "payload", "error", "details", "backend" }));
        try testing.expectEqualStrings("the hermes backend is not in this build", field(answer, &.{ "payload", "error", "message" }));
    }
}

var fake_clock: u64 = 0;

fn tick() u64 {
    fake_clock += std.time.ns_per_ms;
    return fake_clock;
}

test "finishing lets a running run settle before closing, and closes every session" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    _ = try harness.send(submit_line);
    const session: *FakeSession = @ptrCast(@alignCast(harness.endpoint.entries.items[0].session.ptr));
    session.settles_on_pump = true;

    try harness.endpoint.finish(default_settle_window_ns, tick);
    const settled = try harness.collect();
    try testing.expectEqualStrings("run.completed", field(settled[settled.len - 1], &.{"type"}));
    try testing.expectEqual(@as(usize, 1), harness.fake.closed);
    try testing.expectEqual(@as(usize, 0), harness.endpoint.sessionCount());
}

test "finishing does not wait on a run that never settles past its window" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    _ = try harness.send(submit_line);

    fake_clock = 0;
    try harness.endpoint.finish(50 * std.time.ns_per_ms, tick);
    try testing.expectEqual(@as(usize, 1), harness.fake.closed);
}

fn driveConversation(allocator: std.mem.Allocator) !void {
    var harness: Harness = undefined;
    harness.init(allocator, .{});
    defer harness.deinit();
    const lines = [_][]const u8{
        framed("protocol.initialize.request", "init-1", "", "{\"protocol_versions\":[\"0.2\"],\"profiles\":[\"oxap.agent-control-core\"],\"participant\":{\"id\":\"operator\"}}"),
        framed("capabilities.request", "cap-1", "", "{}"),
        open_line,
        submit_line,
        framed("run.cancel.request", "cancel-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"run_id\":\"run-1\"}"),
        framed("session.state.request", "state-1", ",\"capability_revision\":\"stale\"", "{\"session_id\":\"s1\"}"),
        "{\"control\":\"replay\",\"id\":\"r1\",\"session_id\":\"s1\"}",
    };
    for (lines) |line| {
        harness.endpoint.handleLine(line) catch |err| switch (err) {
            error.OutOfMemory => return error.OutOfMemory,
            else => return err,
        };
        while (harness.endpoint.popOutbound()) |out| allocator.free(out);
    }
}

test "a whole conversation frees everything it built when any allocation fails" {
    try testing.checkAllAllocationFailures(std.heap.smp_allocator, driveConversation, .{});
}

test "attachments resolve as the hub resolves them: configured by id, local passed through, wire commands and literal environment refused" {
    var arena_state = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    var unavailable = contract.Unavailable{ .backend = "x", .message = "x" };
    var endpoint = Endpoint.init(testing.allocator, unavailable.adapter(), .{ .tool_sources = &.{.{ .id = "fs", .kind = "process", .display_name = "Filesystem", .protocol = "mcp", .command = "/bin/fs", .environment = &.{"TOKEN"} }} });
    defer endpoint.deinit();
    var refusal = contract.Refusal{};

    const resolved = (try endpoint.resolveAttachments(arena, "[{\"id\":\"fs\",\"environment\":[\"EXTRA\"]},{\"id\":\"notes\",\"kind\":\"local\"}]", &refusal)).?;
    try testing.expectEqualStrings("[{\"id\":\"fs\",\"kind\":\"process\",\"display_name\":\"Filesystem\",\"protocol\":\"mcp\",\"command\":\"/bin/fs\",\"environment\":[\"TOKEN\",\"EXTRA\"]},{\"id\":\"notes\",\"kind\":\"local\"}]", resolved);

    const refused = [_]struct { json: []const u8, reason: []const u8 }{
        .{ .json = "[{\"id\":\"other\",\"kind\":\"process\"}]", .reason = "tool source \"other\": no tool source of that id is configured on this daemon" },
        .{ .json = "[{\"id\":\"notes\",\"kind\":\"local\",\"command\":\"/bin/sh\"}]", .reason = "tool source \"notes\": the daemon does not accept a command or arguments from the wire; name an operator-configured source by id" },
        .{ .json = "[{\"id\":\"notes\",\"kind\":\"local\",\"environment\":[\"A=1\"]}]", .reason = "tool source \"notes\": the daemon accepts only the bare NAME allowlist form in environment" },
        .{ .json = "[{\"id\":\"fs\",\"endpoint\":\"stdio:elsewhere\"}]", .reason = "tool source \"fs\": the daemon does not accept endpoint from the wire for a configured source; name it by id" },
    };
    for (refused) |case| {
        refusal = .{};
        try testing.expectError(error.UnsupportedFeature, endpoint.resolveAttachments(arena, case.json, &refusal));
        try testing.expectEqualStrings(case.reason, refusal.message);
        try testing.expectEqualStrings(contract.feature_tool_sources_attach, refusal.feature);
    }
}

test "a mistyped attachment member is worded as goxap's decoder words it, first defect in document order" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    try testing.expectEqualStrings("cannot unmarshal string into Go struct field SessionOpenRequest.tool_sources.0.environment of type []string", (try attachmentDecodeDefect(a, "[{\"id\":\"n\",\"kind\":\"local\",\"environment\":\"PATH\"}]")).?);
    try testing.expectEqualStrings("cannot unmarshal number into SessionOpenRequest.tool_sources.1.args.0 of type string", (try attachmentDecodeDefect(a, "[{\"id\":\"a\",\"kind\":\"local\"},{\"id\":\"n\",\"kind\":\"local\",\"args\":[1],\"command\":5}]")).?);
    try testing.expectEqualStrings("cannot unmarshal number into SessionOpenRequest.tool_sources.0 of type protocol.ToolSourceAttachment", (try attachmentDecodeDefect(a, "[5]")).?);
    try testing.expectEqualStrings("cannot unmarshal number into Go struct field SessionOpenRequest.tool_sources of type []protocol.ToolSourceAttachment", (try attachmentDecodeDefect(a, "5")).?);
    try testing.expect((try attachmentDecodeDefect(a, "[{\"id\":\"n\",\"kind\":\"local\",\"environment\":null,\"extra\":1}]")) == null);
}

test "a mistyped provided tool member is worded as goxap's decoder words it" {
    var arena = std.heap.ArenaAllocator.init(testing.allocator);
    defer arena.deinit();
    const a = arena.allocator();
    const cases = [_]struct { json: []const u8, want: []const u8 }{
        .{ .json = "5", .want = "cannot unmarshal number into Go struct field SessionOpenRequest.tools of type []protocol.ToolDefinition" },
        .{ .json = "[5]", .want = "cannot unmarshal number into SessionOpenRequest.tools.0 of type protocol.ToolDefinition" },
        .{ .json = "[{\"name\":\"a\",\"description\":5}]", .want = "cannot unmarshal number into Go struct field SessionOpenRequest.tools.0.description of type string" },
        .{ .json = "[{\"name\":\"a\",\"execution_owner\":5}]", .want = "cannot unmarshal number into Go struct field SessionOpenRequest.tools.0.execution_owner of type protocol.ParticipantID" },
        .{ .json = "[{\"name\":\"a\",\"features\":{\"x\":5}}]", .want = "cannot unmarshal number into Go struct field SessionOpenRequest.tools.0.features.x of type protocol.FeatureSupport" },
        .{ .json = "[{\"name\":\"a\",\"features\":{\"x\":{\"level\":5}}}]", .want = "cannot unmarshal number into Go struct field SessionOpenRequest.tools.0.features.x.level of type protocol.SupportLevel" },
        .{ .json = "[{\"name\":\"a\",\"features\":{\"x\":{\"modes\":[1]}}}]", .want = "cannot unmarshal number into SessionOpenRequest.tools.0.features.x.modes.0 of type string" },
        .{ .json = "[{\"name\":\"a\",\"features\":{\"x\":{\"constraints\":5}}}]", .want = "cannot unmarshal number into Go struct field SessionOpenRequest.tools.0.features.x.constraints of type map[string]jsontext.Value" },
        .{ .json = "[{\"name\":\"a\",\"annotations\":5}]", .want = "cannot unmarshal number into Go struct field SessionOpenRequest.tools.0.annotations of type map[string]jsontext.Value" },
    };
    for (cases) |case| try testing.expectEqualStrings(case.want, (try toolsDecodeDefect(a, case.json)).?);
    try testing.expect((try toolsDecodeDefect(a, "[{\"name\":\"a\",\"features\":{\"x\":null},\"extra\":1}]")) == null);
}

test "task output reaches an adapter and respects session scope" {
    var harness: Harness = undefined;
    harness.init(testing.allocator, .{});
    defer harness.deinit();
    _ = try harness.send(open_line);
    const request = framed("session.task.output.request", "output-1", ",\"session_id\":\"s1\"", "{\"session_id\":\"s1\",\"task_id\":\"t1\",\"from\":2}");
    const unsupported = try harness.send(request);
    try testing.expectEqualStrings("unsupported_feature", field(unsupported[0], &.{ "payload", "error", "code" }));
    try testing.expectEqualStrings("session.task.output", field(unsupported[0], &.{ "payload", "error", "details", "feature" }));
    harness.offerEverything();
    const crossed = try harness.send(framed("session.task.output.request", "wrong", ",\"session_id\":\"s1\"", "{\"session_id\":\"s2\",\"task_id\":\"t1\"}"));
    try testing.expectEqualStrings("scope_mismatch", field(crossed[0], &.{ "payload", "error", "code" }));
    const answer = try harness.send(request);
    try testing.expectEqualStrings("session.task.output.response", field(answer[0], &.{"type"}));
    try testing.expectEqualStrings("output-1", field(answer[0], &.{"in_reply_to"}));
    try testing.expectEqualStrings("é!", field(answer[0], &.{ "payload", "output" }));
    try testing.expectEqual(@as(i64, 5), answer[0].object.get("payload").?.object.get("next").?.integer);
}
