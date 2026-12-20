const std = @import("std");
const compat = @import("compat");
const server_mod = @import("server");
const usage = server_mod.provider_usage;
const catalog = @import("provider_catalog");

const Case = struct { id: []const u8, body: []const u8, authorization: []const u8 };
var current: Case = undefined;
var calls: usize = 0;

fn replay(allocator: std.mem.Allocator, url: []const u8, options: compat.http.FetchOptions) compat.http.FetchError!compat.http.Fetched {
    const row = catalog.provider(current.id).?;
    if (!std.mem.eql(u8, url, row.usage.?.url) or !options.no_redirect or options.method != .GET) return error.RequestFailed;
    if (options.extra_headers.len != 1 or !std.mem.eql(u8, options.extra_headers[0].name, "Authorization") or !std.mem.eql(u8, options.extra_headers[0].value, current.authorization)) return error.RequestFailed;
    calls += 1;
    return .{ .status = 200, .body = try allocator.dupe(u8, current.body) };
}

fn expectMeter(meter: anytype, id: []const u8, percent: ?f64, used: ?[]const u8, limit: ?[]const u8, remaining: ?[]const u8, status: []const u8, reset: ?[]const u8) !void {
    if (!std.mem.eql(u8, meter.id, id) or !std.mem.eql(u8, @tagName(meter.status), status)) return error.BadMeter;
    if ((meter.used_percent == null) != (percent == null) or (percent != null and meter.used_percent.? != percent.?)) return error.BadPercent;
    for ([_]?[]const u8{ meter.used, meter.limit, meter.remaining, meter.resets_at }, [_]?[]const u8{ used, limit, remaining, reset }) |got, want| {
        if ((got == null) != (want == null) or (want != null and !std.mem.eql(u8, got.?, want.?))) return error.BadAmount;
    }
}

pub fn main(init: std.process.Init) !void {
    const arena = init.arena.allocator();
    const stdout = compat.stdio.stdout();
    const args = try init.minimal.args.toSlice(arena);
    var server = server_mod.Server.init(init.gpa, .{ .resolves_own_credentials = true });
    defer server.deinit();
    var trace: std.ArrayList(u8) = .empty;
    try trace.appendSlice(arena, "[");
    const cases = [_]Case{
        .{ .id = "minimax-coding-plan", .body = @embedFile("minimax-usage.json"), .authorization = "Bearer recorded" },
        .{ .id = "openrouter", .body = @embedFile("openrouter-usage.json"), .authorization = "Bearer recorded" },
        .{ .id = "deepseek", .body = @embedFile("deepseek-usage.json"), .authorization = "Bearer recorded" },
        .{ .id = "zai-coding-plan", .body = @embedFile("zai-usage.json"), .authorization = "recorded" },
        .{ .id = "zai-coding-plan", .body = "{\"data\":{\"limits\":[{\"type\":\"TOKENS_LIMIT\",\"percentage\":7}]}}", .authorization = "bare" },
        .{ .id = "openrouter", .body = "{\"data\":{\"limit\":null,\"limit_remaining\":null,\"limit_reset\":null,\"usage\":2.5e-7}}", .authorization = "Bearer unlimited" },
        .{ .id = "minimax-coding-plan", .body = "{\"base_resp\":{\"status_code\":0,\"status_msg\":\"success\"}}", .authorization = "Bearer planless" },
    };
    for (cases, 0..) |case, index| {
        current = case;
        const key = if (std.mem.startsWith(u8, case.authorization, "Bearer ")) case.authorization[7..] else case.authorization;
        const reading = try cache(&server).query(init.gpa, arena, catalog.provider(case.id).?, key, 0, replay);
        try reading.print(arena, stdout);
        if (calls != index + 1 or reading.usage_status != .ok) return error.NotRead;
        const meters = reading.meters;
        switch (index) {
            0 => {
                if (meters.len != 2) return error.BadReading;
                try expectMeter(meters[0], "five_hour", 8, null, null, null, "ok", "2026-12-08T12:00:15.319Z");
                try expectMeter(meters[1], "weekly", 19, null, null, null, "ok", "2026-12-14T18:52:32.477Z");
            },
            1 => {
                if (meters.len != 1) return error.BadReading;
                try expectMeter(meters[0], "key", null, "25.5", "100", "74.5", "ok", null);
            },
            2 => {
                if (meters.len != 1) return error.BadReading;
                try expectMeter(meters[0], "balance_cny", null, null, null, "110.00", "ok", null);
            },
            3 => {
                if (meters.len != 3) return error.BadReading;
                try expectMeter(meters[0], "mcp_monthly", 100, "1000", "1000", null, "exhausted", "2026-10-03T04:00:00.000Z");
                try expectMeter(meters[1], "weekly", 25, null, null, null, "ok", "2026-09-21T14:13:20.000Z");
                try expectMeter(meters[2], "five_hour", 42, null, null, null, "ok", "2026-09-10T00:26:40.000Z");
            },
            4 => {
                if (meters.len != 1) return error.BadReading;
                try expectMeter(meters[0], "five_hour", 7, null, null, null, "ok", null);
            },
            5 => {
                if (meters.len != 1) return error.BadReading;
                try expectMeter(meters[0], "key", null, "0.00000025", null, null, "unlimited", null);
            },
            else => if (meters.len != 0 or !std.mem.eql(u8, reading.summary(), "no plan")) return error.BadReading,
        }
        const request_id = try std.fmt.allocPrint(arena, "query-{d}", .{index});
        if (index != 0) try trace.appendSlice(arena, ",");
        try trace.print(arena,
            \\{{"protocol":"oxap","version":"0.2","profile":"oxap.model-provider-core","type":"provider.usage.request","id":"{s}","payload":{{"provider_id":"{s}"}}}},
        , .{ request_id, case.id });
        const job = try server.usageJob(request_id, .{ .provider_id = case.id });
        defer job.destroy();
        job.result = &.{reading};
        try server.finishUsage(job);
        const line = server.popOutbound() orelse return error.MissingResponse;
        defer init.gpa.free(line);
        try trace.appendSlice(arena, line);
    }
    current = .{ .id = "minimax-coding-plan", .body = "{\"model_remains\":[],\"base_resp\":{\"status_code\":1016,\"status_msg\":\"invalid api key\"}}", .authorization = "Bearer recorded" };
    const refused = try cache(&server).query(init.gpa, arena, catalog.provider("minimax-coding-plan").?, "recorded", 60000, replay);
    try refused.print(arena, stdout);
    if (calls != cases.len + 1 or refused.usage_status != .@"error" or refused.meters.len != 2 or !refused.meters[0].stale or refused.meters[0].used_percent.? != 8) return error.LostReading;
    current = cases[0];
    current.body = try std.mem.replaceOwned(u8, arena, current.body, "\"8%\"", "\"-1%\"");
    const negative = try cache(&server).query(init.gpa, arena, catalog.provider(current.id).?, "recorded", 120000, replay);
    try negative.print(arena, stdout);
    if (calls != cases.len + 2 or negative.usage_status != .@"error" or negative.meters.len != 2 or !negative.meters[0].stale or negative.meters[0].used_percent != 8) return error.BadNegativeReading;
    try trace.appendSlice(arena, "]\n");
    if (args.len == 2) try compat.fs.writeFile(compat.fs.getCwd(), args[1], trace.items);
    try compat.stdio.writeLine(stdout, try std.fmt.allocPrint(arena, "{d} responses decoded, 1 refusal kept stale meters", .{cases.len}));
}

fn cache(server: *server_mod.Server) *usage.Cache {
    return &server.usage_cache;
}
