const std = @import("std");
const compat = @import("compat");
const usage = @import("server").provider_usage;
const row = @import("provider_catalog").provider("opencode-go").?;
var calls: usize = 0;

fn replay(allocator: std.mem.Allocator, url: []const u8, options: compat.http.FetchOptions) compat.http.FetchError!compat.http.Fetched {
    if (!std.mem.eql(u8, url, row.usage.?.url) or !options.no_redirect or options.method != .GET) return error.RequestFailed;
    calls += 1;
    const body = if (calls == 3) "{}" else @embedFile("opencode-go-usage.json");
    return .{ .status = if (calls == 2) 302 else 200, .body = try allocator.dupe(u8, body) };
}

fn finishUsage(server: *@import("server").Server) !void {
    const deadline = compat.time.nowMillis() + 5000;
    while (server.usage_jobs.items.len > 0) {
        if (compat.time.nowMillis() > deadline) return error.UsageTimeout;
        try server.pumpUsage();
        std.Thread.yield() catch {};
    }
}

pub fn main(init: std.process.Init) !void {
    const arena = init.arena.allocator();
    var cache: usage.Cache = .{};
    defer cache.deinit(init.gpa);
    const stdout = compat.stdio.stdout();
    const args = try init.minimal.args.toSlice(arena);
    if (args.len == 2) {
        const blocked = try cache.query(init.gpa, arena, row, "first", 0, replay);
        if (calls != 0 or blocked.usage_status != .unavailable or blocked.meters.len != 0) return error.UnsafeUsageRoute;
        try compat.stdio.writeLine(stdout, try std.fmt.allocPrint(arena, "{s}: unavailable, 0 fetches", .{args[1]}));
        return;
    }
    var server = @import("server").Server.init(init.gpa, .{ .resolves_own_credentials = true });
    defer server.deinit();
    try server.handleLine(
        \\{"protocol":"oxap","version":"0.2","profile":"oxap.model-provider-core","type":"provider.usage.request","id":"query","payload":{"provider_id":"kimi"}}
    );
    try server.pumpUsage();
    try server.handleLine(
        \\{"protocol":"oxap","version":"0.2","profile":"oxap.model-provider-core","type":"provider.describe.request","id":"discovery","payload":{}}
    );
    const discovery = server.popOutbound() orelse return error.MissingDiscovery;
    defer init.gpa.free(discovery);
    if (std.mem.indexOf(u8, discovery, "provider.describe.response") == null) return error.UsageHeldDispatch;
    try compat.stdio.writeLine(stdout, "discovery delivered before usage");
    try finishUsage(&server);
    const line = server.popOutbound() orelse return error.MissingResponse;
    defer init.gpa.free(line);
    try compat.stdio.writeLine(stdout, line);
    const reply = try std.json.parseFromSliceLeaky(struct {
        type: []const u8,
        in_reply_to: []const u8,
        payload: struct { providers: []const usage.Reading },
    }, arena, line, .{ .ignore_unknown_fields = true });
    if (!std.mem.eql(u8, reply.type, "provider.usage.response") or !std.mem.eql(u8, reply.in_reply_to, "query") or reply.payload.providers.len != 1 or reply.payload.providers[0].usage_status != .unsupported) return error.BadResponse;
    try server.handleLine(
        \\{"protocol":"oxap","version":"0.2","profile":"oxap.model-provider-core","type":"provider.usage.request","id":"typo","payload":{"provider_id":"opencode-typo"}}
    );
    try finishUsage(&server);
    const refusal = server.popOutbound() orelse return error.MissingRefusal;
    defer init.gpa.free(refusal);
    try compat.stdio.writeLine(stdout, refusal);
    const failure = try std.json.parseFromSliceLeaky(struct {
        in_reply_to: []const u8,
        payload: struct { @"error": struct { code: []const u8 } },
    }, arena, refusal, .{ .ignore_unknown_fields = true });
    if (!std.mem.eql(u8, failure.in_reply_to, "typo") or !std.mem.eql(u8, failure.payload.@"error".code, "model_not_found")) return error.BadRefusal;
    const fresh = try cache.query(init.gpa, arena, row, "first", 0, replay);
    try fresh.print(arena, stdout);
    if (fresh.usage_status != .ok or fresh.meters.len != 3 or fresh.meters[0].used_percent.? != 30 or fresh.meters[1].status != .exhausted or fresh.meters[2].used_percent.? != 50) return error.BadReading;
    const cached = try cache.query(init.gpa, arena, row, "first", 59999, replay);
    if (calls != 1 or cached.usage_status != .ok) return error.Refetched;
    const rotated = try cache.query(init.gpa, arena, row, "second", 59999, replay);
    try rotated.print(arena, stdout);
    if (rotated.usage_status != .@"error" or rotated.meters.len != 0) return error.CrossedCredentials;
    const stale = try cache.query(init.gpa, arena, row, "first", 60000, replay);
    try stale.print(arena, stdout);
    if (calls != 3 or stale.usage_status != .@"error" or stale.meters.len != 3) return error.LostReading;
    for (fresh.meters, stale.meters) |before, after| {
        if (!after.stale or !std.mem.eql(u8, before.observed_at, after.observed_at) or before.used_percent.? != after.used_percent.?) return error.ChangedReading;
    }
    const retry = try cache.query(init.gpa, arena, row, "first", 119999, replay);
    if (calls != 3 or retry.usage_status != .@"error") return error.RetriedEarly;
    const recovered = try cache.query(init.gpa, arena, row, "first", 120000, replay);
    if (calls != 4 or recovered.usage_status != .ok or recovered.meters[0].stale) return error.DidNotRecover;
    try compat.stdio.writeLine(stdout, "6 queries, 4 fetches, 3 recovered windows");
    const headers = @import("header-usage.zig");
    try headers.replay(&cache, init.gpa, arena);
    const limits = try cache.limits(init.gpa);
    limits.observe(row.id, "first", .init(headers.openai));
    const merged = try cache.query(init.gpa, arena, row, "first", 120001, replay);
    if (calls != 4 or merged.meters.len != 5) return error.BadMerge;
    try merged.print(arena, stdout);
}
