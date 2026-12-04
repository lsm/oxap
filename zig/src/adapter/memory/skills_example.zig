const std = @import("std");
const contract = @import("contract");
const memory = @import("memory");
const wire = @import("oxap_types");

pub fn main() !void {
    const gpa = std.heap.page_allocator;
    var scratch = std.heap.ArenaAllocator.init(gpa);
    defer scratch.deinit();
    const arena = scratch.allocator();

    var memory_adapter = memory.Adapter.init(gpa);
    defer memory_adapter.deinit();
    const adapter = memory_adapter.adapter();
    var refusal: contract.Refusal = .{};
    const descriptor = try adapter.probe(&refusal);
    if (descriptor.level(contract.feature_skills_list) != .emulated or
        descriptor.level(contract.feature_skill_selection) != .emulated)
        return error.MissingSkillCapabilities;

    const session = try adapter.open(arena, .{ .session_id = "verify-skills", .participant = "verify" }, &refusal);
    defer session.teardown();
    try checkCatalog(arena, session, descriptor.capability_revision, "idle", true);

    var messages = [_]wire.Message{.{ .role = .user, .content = .{ .text = "verify skills" } }};
    var request: wire.MessageSubmitRequest = .{ .session_id = session.id(), .delivery = .auto, .messages = &messages };
    const started = try session.submit(arena, &request, "started", &refusal);
    request.delivery = .queue;
    request.skill_choice_json = "{\"disallowed\":[\"scripted_skill\",\"unknown\"]}";
    const queued = try session.submit(arena, &request, "queued", &refusal);
    if (queued.admission != .queued) return error.ExpectedQueuedAdmission;
    try checkCatalog(arena, session, descriptor.capability_revision, "queued", true);

    _ = try session.cancel(arena, started.run_id orelse return error.MissingStartedRun, &refusal);
    try checkCatalog(arena, session, descriptor.capability_revision, "started", false);
    const selected = queued.run_id orelse return error.MissingQueuedRun;
    request.delivery = .steer;
    request.target_run_id = selected;
    if (session.submit(arena, &request, "steer", &refusal)) |_| {
        return error.ExpectedSteerRefusal;
    } else |err| {
        if (err != error.UnsupportedFeature or
            !std.mem.eql(u8, refusal.feature, contract.feature_skill_selection) or
            !std.mem.eql(u8, refusal.reason, contract.reason_unsatisfiable)) return err;
    }
    std.debug.print("steer: {s} {s}\n", .{ refusal.feature, refusal.reason });
    _ = try session.cancel(arena, selected, &refusal);
    try checkCatalog(arena, session, descriptor.capability_revision, "settled", true);
    std.debug.print("PASS memory skills: 4 catalogs, 1 refusal\n", .{});
}

fn checkCatalog(arena: std.mem.Allocator, session: contract.Session, revision: []const u8, stage: []const u8, enabled: bool) !void {
    const skills = session.vtable.skills orelse return error.MissingSkillLister;
    var refusal: contract.Refusal = .{};
    const catalog = try skills(session.ptr, arena, &.{ .session_id = session.id() }, &refusal);
    const entries = catalog.response.skills;
    if (!std.mem.eql(u8, catalog.revision, revision) or !std.mem.eql(u8, catalog.response.session_id, session.id()) or
        entries.len != 2 or !std.mem.eql(u8, entries[0].name, "scripted_skill") or entries[0].enabled != enabled or
        !std.mem.eql(u8, entries[1].name, "inactive_skill") or entries[1].enabled) return error.UnexpectedCatalog;
    std.debug.print("{s}: {s}={} {s}={} {s}\n", .{
        stage, entries[0].name, entries[0].enabled, entries[1].name, entries[1].enabled, catalog.revision,
    });
}
