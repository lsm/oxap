const std = @import("std");
const compat = @import("compat");
const usage = @import("server").provider_usage;

pub const openai = "HTTP/1.1 200 OK\r\n" ++
    "X-RateLimit-Limit-Requests: 60\r\n" ++
    "x-ratelimit-remaining-requests: 59\r\n" ++
    "x-ratelimit-reset-requests: 1s500ms\r\n" ++
    "x-ratelimit-limit-tokens: 150000\r\n" ++
    "x-ratelimit-remaining-tokens: 149984\r\n" ++
    "x-ratelimit-reset-tokens: 1m2s\r\n\r\n";

const anthropic = "HTTP/1.1 429 Too Many Requests\r\n" ++
    "anthropic-ratelimit-requests-limit: 50\r\n" ++
    "anthropic-ratelimit-requests-remaining: 0\r\n" ++
    "anthropic-ratelimit-requests-reset: 2026-01-01T00:00:05Z\r\n" ++
    "anthropic-ratelimit-input-tokens-limit: 40000\r\n" ++
    "anthropic-ratelimit-input-tokens-remaining: 39000\r\n" ++
    "anthropic-ratelimit-output-tokens-remaining: 7000\r\n\r\n";

var elapsed: i64 = 0;

pub fn clock() i64 {
    return compat.time.isoMillis("2026-01-01T00:00:00Z").? + elapsed;
}

pub fn replay(cache: *usage.Cache, allocator: std.mem.Allocator, arena: std.mem.Allocator) !void {
    const limits = try cache.limits(allocator);
    limits.now = clock;
    limits.observe("anthropic", "first", .init(anthropic));
    limits.observe("openai", "first", .init(openai));
    const stdout = compat.stdio.stdout();
    const a = usage.Reading{ .provider_id = "anthropic", .usage_status = .unavailable };
    const o = usage.Reading{ .provider_id = "openai", .usage_status = .unavailable };
    if ((try cache.withHeaders(arena, a, "second")).meters.len != 0) return error.CrossedCredentials;
    for ([_]i64{ 0, 1499, 1500, 4999, 5000, 59999, 60000, 62000 }, [_]usize{ 3, 3, 3, 3, 2, 2, 0, 0 }, [_]usize{ 2, 2, 1, 1, 1, 1, 1, 0 }) |ms, ac, oc| {
        elapsed = ms;
        const left = try cache.withHeaders(arena, a, "first");
        const right = try cache.withHeaders(arena, o, "first");
        if (left.meters.len != ac or right.meters.len != oc) return error.BadExpiry;
        if (ms == 0) {
            if (left.meters[0].status != .exhausted or left.meters[2].limit != null or left.meters[1].resets_at != null) return error.BadAnthropic;
            if (!std.mem.eql(u8, right.meters[0].resets_at.?, "2026-01-01T00:00:01.500Z") or !std.mem.eql(u8, right.meters[1].remaining.?, "149984")) return error.BadOpenAI;
        }
        try compat.stdio.writeLine(stdout, try std.fmt.allocPrint(arena, "+{d}ms: {d} Anthropic, {d} OpenAI", .{ ms, ac, oc }));
        try left.print(arena, stdout);
        try right.print(arena, stdout);
    }
    if (limits.entries.count() != 0) return error.RetainedExpiredReadings;
    for (0..64) |i| {
        limits.observe("openai", try std.fmt.allocPrint(arena, "grant-{d}", .{i}), .init(openai));
    }
    if (limits.entries.count() != 64) return error.MissingObservations;
    elapsed += 62000;
    limits.observe("openai", "active", .init(openai));
    if (limits.entries.count() != 1) return error.RetainedUnusedCredentials;
    try compat.stdio.writeLine(stdout, "64 expired credentials pruned, 1 active");
}
