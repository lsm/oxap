const std = @import("std");
const compat = @import("compat");
const Self = @This();

allocator: std.mem.Allocator,
refs: std.atomic.Value(usize) = .init(1),
mutex: std.Io.Mutex = .init,
entries: std.AutoHashMapUnmanaged([32]u8, Snapshot) = .empty,
next_expiry: i64 = std.math.maxInt(i64),
now: *const fn () i64 = compat.time.nowMillis,

pub const names = [_][]const u8{ "requests", "tokens", "input_tokens", "output_tokens" };
pub const Snapshot = [names.len]?Rate;
const Rate = struct {
    limit: ?u64 = null,
    remaining: ?u64 = null,
    reset: ?i64 = null,
    observed: i64 = 0,

    fn expires(self: Rate) i64 {
        return self.reset orelse self.observed + 60000;
    }
};

fn io() std.Io {
    return if (@import("builtin").is_test) std.testing.io else std.Io.Threaded.global_single_threaded.io();
}

pub fn retain(self: *Self) void {
    _ = self.refs.fetchAdd(1, .monotonic);
}

pub fn release(self: *Self) void {
    if (self.refs.fetchSub(1, .acq_rel) != 1) return;
    self.entries.deinit(self.allocator);
    self.allocator.destroy(self);
}

pub fn digest(id: []const u8, key: []const u8) [32]u8 {
    var hash = std.crypto.hash.sha2.Sha256.init(.{});
    hash.update(id);
    hash.update(&.{0});
    hash.update(key);
    return hash.finalResult();
}

fn amount(value: []const u8) ?u64 {
    if (std.mem.findNone(u8, value, "0123456789") != null) return null;
    return std.fmt.parseInt(u64, value, 10) catch null;
}

fn absoluteReset(value: []const u8) ?i64 {
    const ms = compat.time.isoMillis(value) orelse return null;
    const month = amount(value[5..7]) orelse return null;
    const day = amount(value[8..10]) orelse return null;
    const year = amount(value[0..4]) orelse return null;
    if (month < 1 or month > 12 or day < 1 or day > std.time.epoch.getDaysInMonth(@intCast(year), @fromBackingInt(@intCast(month)))) return null;
    if ((amount(value[11..13]) orelse return null) > 23 or (amount(value[14..16]) orelse return null) > 59 or (amount(value[17..19]) orelse return null) > 59) return null;
    var zone = value[19..];
    if (zone[0] == '.') {
        const end = std.mem.findNone(u8, zone[1..], "0123456789") orelse return null;
        if (end == 0) return null;
        zone = zone[end + 1 ..];
    }
    if (std.mem.eql(u8, zone, "Z")) return ms;
    if (zone.len != 6 or (zone[0] != '+' and zone[0] != '-')) return null;
    if ((amount(zone[1..3]) orelse return null) > 23 or (amount(zone[4..]) orelse return null) > 59) return null;
    return ms;
}

fn relative(value: []const u8, now: i64) ?i64 {
    var rest = value;
    var ms: f64 = 0;
    if (rest.len == 0) return null;
    while (rest.len > 0) {
        const end = std.mem.findNone(u8, rest, "0123456789.") orelse return null;
        const n = std.fmt.parseFloat(f64, rest[0..end]) catch return null;
        rest = rest[end..];
        if (std.mem.startsWith(u8, rest, "ms")) {
            ms += n;
            rest = rest[2..];
        } else {
            ms += n * @as(f64, switch (rest[0]) {
                's' => 1000,
                'm' => 60000,
                'h' => 3600000,
                'd' => 86400000,
                else => return null,
            });
            rest = rest[1..];
        }
    }
    if (ms >= 253402300800000) return null;
    return now + @as(i64, @intFromFloat(@round(ms)));
}

pub fn observe(self: *Self, provider: []const u8, key: []const u8, head: std.http.HeaderIterator) void {
    var headers = head;
    var rates: [names.len]Rate = @splat(.{});
    const now = self.now();
    while (headers.next()) |h| {
        inline for (.{ "requests", "tokens", "input-tokens", "output-tokens" }, 0..) |name, i| {
            const rate = &rates[i];
            inline for (.{ "limit", "remaining", "reset" }) |field| {
                const absolute = i != 1 and std.ascii.eqlIgnoreCase(h.name, "anthropic-ratelimit-" ++ name ++ "-" ++ field);
                const duration = i < 2 and std.ascii.eqlIgnoreCase(h.name, "x-ratelimit-" ++ field ++ "-" ++ name);
                if (absolute or duration) {
                    if (comptime std.mem.eql(u8, field, "reset")) {
                        const reset = if (absolute) absoluteReset(h.value) else relative(h.value, now);
                        if (reset) |ms| {
                            if (ms >= 0 and ms < 253402300800000) rate.reset = ms;
                        }
                    } else @field(rate, field) = amount(h.value);
                }
            }
        }
    }
    const slot = digest(provider, key);
    self.mutex.lockUncancelable(io());
    defer self.mutex.unlock(io());
    defer self.prune(now);
    for (rates, 0..) |rate, i| {
        if (rate.limit == null and rate.remaining == null) continue;
        const entry = self.entries.getOrPut(self.allocator, slot) catch return;
        if (!entry.found_existing) entry.value_ptr.* = @splat(null);
        const previous = &entry.value_ptr[i];
        if (previous.* == null or previous.*.?.observed <= now) {
            previous.* = rate;
            previous.*.?.observed = now;
            self.next_expiry = @min(self.next_expiry, previous.*.?.expires());
        }
    }
}

pub fn current(self: *Self, slot: [32]u8) Snapshot {
    self.mutex.lockUncancelable(io());
    defer self.mutex.unlock(io());
    self.prune(self.now());
    return self.entries.get(slot) orelse @splat(null);
}

fn prune(self: *Self, now: i64) void {
    if (now < self.next_expiry) return;
    self.next_expiry = std.math.maxInt(i64);
    var iter = self.entries.iterator();
    while (iter.next()) |entry| {
        var live = false;
        for (entry.value_ptr) |*item| {
            const rate = item.* orelse continue;
            if (now >= rate.expires()) {
                item.* = null;
            } else {
                live = true;
                self.next_expiry = @min(self.next_expiry, rate.expires());
            }
        }
        if (!live) self.entries.removeByPtr(entry.key_ptr);
    }
}
