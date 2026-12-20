const std = @import("std");
const compat = @import("compat");
const catalog = @import("provider_catalog");
const base_url = @import("provider_base_url");
const auth = @import("auth_resolver");
const RateLimits = @import("ai_types").RateLimits;
const Allocator = std.mem.Allocator;

const Window = struct {
    status: enum { ok, @"rate-limited" },
    percent: u8,
    resetsAt: []const u8,
};

const Response = struct {
    usage: struct { rolling: Window, weekly: Window, monthly: Window },
};

const Meter = struct {
    id: []const u8,
    kind: []const u8 = "window",
    unit: []const u8 = "percent",
    used_percent: ?u8 = null,
    limit: ?[]const u8 = null,
    remaining: ?[]const u8 = null,
    status: enum { ok, exhausted },
    source: []const u8 = "endpoint",
    resets_at: ?[]const u8 = null,
    observed_at: []const u8,
    stale: bool,
};

pub const Reading = struct {
    provider_id: []const u8,
    usage_status: enum { ok, unsupported, unavailable, @"error" },
    meters: []const Meter = &.{},

    pub fn print(self: Reading, arena: Allocator, stdout: std.Io.File) !void {
        if (self.meters.len == 0) try compat.stdio.writeLine(stdout, try std.fmt.allocPrint(arena, "{s} {s}", .{ self.provider_id, @tagName(self.usage_status) }));
        for (self.meters) |meter| {
            const age = if (meter.stale) try std.fmt.allocPrint(arena, " stale {d}s", .{@max(0, compat.time.nowSeconds() - @divFloor(compat.time.isoMillis(meter.observed_at).?, 1000))}) else "";
            const quantity = if (meter.used_percent) |pct|
                try std.fmt.allocPrint(arena, "{d}% used", .{pct})
            else
                try std.fmt.allocPrint(arena, "{s}/{s} remaining", .{ meter.remaining orelse "?", meter.limit orelse "?" });
            const reset = if (meter.resets_at) |stamp| try std.fmt.allocPrint(arena, " resets {s}", .{stamp}) else "";
            try compat.stdio.writeLine(stdout, try std.fmt.allocPrint(arena, "{s} {s} {s} {s} {s}{s}{s}", .{ self.provider_id, @tagName(self.usage_status), meter.id, quantity, @tagName(meter.status), reset, age }));
        }
    }
};

fn timestamp(seconds: u64) [20]u8 {
    const epoch = std.time.epoch.EpochSeconds{ .secs = seconds };
    const day = epoch.getEpochDay().calculateYearDay();
    const month = day.calculateMonthDay();
    const clock = epoch.getDaySeconds();
    var buffer: [20]u8 = undefined;
    _ = std.fmt.bufPrint(&buffer, "{d:0>4}-{d:0>2}-{d:0>2}T{d:0>2}:{d:0>2}:{d:0>2}Z", .{
        day.year,                @backingInt(month.month),   @as(u16, month.day_index) + 1,
        clock.getHoursIntoDay(), clock.getMinutesIntoHour(), clock.getSecondsIntoMinute(),
    }) catch @panic("invalid timestamp");
    return buffer;
}

const Snapshot = struct {
    next: i64 = 0,
    observed: [20]u8 = undefined,
    last: ?std.json.Parsed(Response) = null,
    failed: bool = false,

    fn refresh(self: *Snapshot, allocator: Allocator, body: []const u8) !void {
        var parsed = try std.json.parseFromSlice(Response, allocator, body, .{ .allocate = .alloc_always, .ignore_unknown_fields = true });
        errdefer parsed.deinit();
        const usage = parsed.value.usage;
        for ([_]Window{ usage.rolling, usage.weekly, usage.monthly }) |window| {
            const reset = window.resetsAt;
            if (window.percent > 100 or (reset.len != 24 and reset.len != 20) or reset[reset.len - 1] != 'Z') return error.InvalidWindow;
            if (reset.len == 24 and (reset[19] != '.' or std.mem.findNone(u8, reset[20..23], "0123456789") != null)) return error.InvalidWindow;
            const ms = compat.time.isoMillis(reset) orelse return error.InvalidWindow;
            if (ms < 0 or ms >= 253402300800000 or !std.mem.eql(u8, reset[0..19], timestamp(@intCast(@divFloor(ms, 1000)))[0..19])) return error.InvalidWindow;
        }
        if (self.last) |old| old.deinit();
        self.last = parsed;
        self.observed = timestamp(@intCast(compat.time.nowSeconds()));
        self.failed = false;
    }
};

pub fn known(arena: Allocator, id: []const u8) !bool {
    if (catalog.provider(id) != null) return true;
    const config = try auth.loadOverrides(arena);
    for (config.providers) |provider| if (std.mem.eql(u8, provider.id, id)) return true;
    return false;
}

fn hasEnvironmentKey(arena: Allocator, id: []const u8) Allocator.Error!bool {
    return catalog.credentialEnvIsSet(arena, id) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => false,
    };
}

pub fn configured(arena: Allocator, ids: *std.StringArrayHashMapUnmanaged(void)) !void {
    const storage = auth.AuthStorage.loadDefaultStoredOnly(arena) catch null;
    for (catalog.all) |row| {
        const stored = if (storage) |store| store.resolvedCredential(catalog.credentialKey(row.id)) != null or store.resolvedCredential(row.id) != null else false;
        if (stored or try hasEnvironmentKey(arena, row.id)) try ids.put(arena, row.id, {});
    }
    const config = try auth.loadOverrides(arena);
    for (config.providers) |provider| try ids.put(arena, provider.id, {});
    for (config.overrides) |override| try ids.put(arena, override.id, {});
}

fn usageOriginAllowed(arena: Allocator, row: catalog.Provider) Allocator.Error!bool {
    const source = row.usage orelse return false;
    const lookup = try auth.overrideLookup(arena, row.id);
    if (lookup == .unreadable) return false;
    for ([_][]const []const u8{ &.{"OXAP_BASE_URL"}, row.base_url_env }) |names| {
        for (names) |name| {
            const url = compat.getEnvVarOwned(arena, name) catch |err| switch (err) {
                error.EnvironmentVariableMissing => continue,
                error.OutOfMemory => return error.OutOfMemory,
                else => return false,
            };
            if (url.len != 0) return base_url.sameOrigin(url, source.url);
        }
    }
    return lookup != .endpoint or lookup.endpoint.base_url.len == 0 or base_url.sameOrigin(lookup.endpoint.base_url, source.url);
}

fn stampMillis(arena: Allocator, ms: i64) ![]const u8 {
    const stamp = timestamp(@intCast(@divFloor(ms, 1000)));
    return std.fmt.allocPrint(arena, "{s}.{d:0>3}Z", .{ stamp[0..19], @as(u16, @intCast(@mod(ms, 1000))) });
}

pub const Cache = struct {
    entries: std.AutoHashMapUnmanaged([32]u8, Snapshot) = .empty,
    headers: std.atomic.Value(?*RateLimits) = .init(null),

    pub fn limits(self: *Cache, allocator: Allocator) !*RateLimits {
        if (self.headers.load(.acquire)) |store| return store;
        const store = try allocator.create(RateLimits);
        store.* = .{ .allocator = allocator };
        if (self.headers.cmpxchgStrong(null, store, .acq_rel, .acquire)) |existing| {
            allocator.destroy(store);
            return existing.?;
        }
        return store;
    }

    pub fn deinit(self: *Cache, allocator: Allocator) void {
        if (self.headers.load(.acquire)) |store| store.release();
        var iter = self.entries.valueIterator();
        while (iter.next()) |entry| if (entry.last) |last| last.deinit();
        self.entries.deinit(allocator);
        self.* = undefined;
    }

    pub fn read(self: *Cache, allocator: Allocator, arena: Allocator, id: []const u8) !Reading {
        const row = catalog.provider(id);
        const source = if (row) |r| r.usage else null;
        const endpoint = source != null and source.?.shape == .opencode_go;
        const native_headers = std.mem.eql(u8, id, "anthropic") or std.mem.eql(u8, id, "openai");
        const empty = Reading{ .provider_id = id, .usage_status = if (source != null or native_headers) .unavailable else .unsupported };
        if (!endpoint and self.headers.load(.acquire) == null) return empty;
        if (row == null) {
            const config = try auth.loadOverrides(arena);
            for (config.providers) |provider| {
                if (provider.auth_none and std.mem.eql(u8, provider.id, id)) return self.withHeaders(arena, empty, "");
            }
        }
        var storage = if (try hasEnvironmentKey(arena, id)) null else auth.AuthStorage.loadDefaultStoredOnly(arena) catch null;
        const resolved = auth.resolveApiKeyOfKind(arena, if (storage) |*s| s else null, id, null, if (endpoint) .api_key_only else .any) catch return empty;
        if (!endpoint) return self.withHeaders(arena, empty, resolved.api_key);
        return self.query(allocator, arena, row.?, resolved.api_key, try compat.time.monotonicMillis(), compat.http.fetch);
    }

    pub fn withHeaders(self: *Cache, arena: Allocator, base: Reading, key: []const u8) !Reading {
        return self.withDigest(arena, base, RateLimits.digest(base.provider_id, key));
    }

    pub fn withDigest(self: *Cache, arena: Allocator, base: Reading, digest: [32]u8) !Reading {
        const store = self.headers.load(.acquire) orelse return base;
        const rates = store.current(digest);
        var result = base;
        var meters: std.ArrayList(Meter) = .empty;
        for (rates, RateLimits.names) |item, id| {
            const rate = item orelse continue;
            if (meters.items.len == 0) try meters.appendSlice(arena, base.meters);
            const limit = if (rate.limit) |n| try std.fmt.allocPrint(arena, "{d}", .{n}) else null;
            const remaining = if (rate.remaining) |n| try std.fmt.allocPrint(arena, "{d}", .{n}) else null;
            const reset = if (rate.reset) |ms| try stampMillis(arena, ms) else null;
            const observed = try stampMillis(arena, rate.observed);
            try meters.append(arena, .{
                .id = id,
                .kind = "rate",
                .unit = if (std.mem.eql(u8, id, "requests")) "requests" else "tokens",
                .source = "headers",
                .limit = limit,
                .remaining = remaining,
                .status = if (rate.remaining == 0) .exhausted else .ok,
                .resets_at = reset,
                .observed_at = observed,
                .stale = base.usage_status == .@"error",
            });
        }
        if (meters.items.len != 0) {
            result.meters = meters.items;
            if (result.usage_status != .@"error") result.usage_status = .ok;
        }
        return result;
    }

    pub fn query(self: *Cache, allocator: Allocator, arena: Allocator, row: catalog.Provider, key: []const u8, now: i64, fetch: *const @TypeOf(compat.http.fetch)) !Reading {
        if (!try usageOriginAllowed(arena, row)) return .{ .provider_id = row.id, .usage_status = .unavailable };
        const slot = try self.entries.getOrPut(allocator, RateLimits.digest(row.id, key));
        const snapshot = slot.value_ptr;
        if (!slot.found_existing) snapshot.* = .{};
        if (now >= snapshot.next) {
            if (std.mem.findAny(u8, key, "\r\n") != null or key.len == 0) return .{ .provider_id = row.id, .usage_status = .@"error" };
            const bearer = try std.fmt.allocPrint(arena, "Bearer {s}", .{key});
            snapshot.next = now + 60_000;
            snapshot.failed = true;
            if (fetch(allocator, row.usage.?.url, .{
                .extra_headers = &.{.{ .name = "Authorization", .value = bearer }},
                .no_redirect = true,
                .timeout_ms = 5000,
                .max_response_bytes = 65536,
            })) |result| {
                var response = result;
                defer response.deinit(allocator);
                if (response.status == 200) snapshot.refresh(allocator, response.body) catch |err| if (err == error.OutOfMemory) return error.OutOfMemory;
            } else |err| if (err == error.OutOfMemory) return error.OutOfMemory;
        }
        var reading = Reading{ .provider_id = row.id, .usage_status = if (snapshot.failed) .@"error" else .ok };
        const usage = (snapshot.last orelse return self.withHeaders(arena, reading, key)).value.usage;
        const meters = try arena.alloc(Meter, 3);
        const observed = try arena.dupe(u8, &snapshot.observed);
        for (meters, [_]Window{ usage.rolling, usage.weekly, usage.monthly }, [_][]const u8{ "five_hour", "weekly", "monthly" }) |*meter, window, id| {
            meter.* = .{
                .id = id,
                .used_percent = window.percent,
                .status = if (window.status == .ok) .ok else .exhausted,
                .resets_at = try arena.dupe(u8, window.resetsAt),
                .observed_at = observed,
                .stale = snapshot.failed,
            };
        }
        reading.meters = meters;
        return self.withHeaders(arena, reading, key);
    }
};
