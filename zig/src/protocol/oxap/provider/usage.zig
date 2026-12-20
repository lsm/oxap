const std = @import("std");
const compat = @import("compat");
const catalog = @import("provider_catalog");
const base_url = @import("provider_base_url");
const auth = @import("auth_resolver");
const RateLimits = @import("ai_types").RateLimits;
const Allocator = std.mem.Allocator;

pub const json_options: std.json.Stringify.Options = .{ .emit_null_optional_fields = false };
const parse_options: std.json.ParseOptions = .{ .allocate = .alloc_always, .ignore_unknown_fields = true, .parse_numbers = false };

pub const Meter = struct {
    id: []const u8,
    kind: enum { window, rate, spend, balance } = .window,
    unit: enum { requests, tokens, usd, cny, percent } = .percent,
    used: ?[]const u8 = null,
    limit: ?[]const u8 = null,
    remaining: ?[]const u8 = null,
    used_percent: ?f64 = null,
    resets_at: ?[]const u8 = null,
    status: enum { ok, exhausted, unlimited },
    source: []const u8 = "endpoint",
    observed_at: []const u8 = "",
    stale: bool = false,
};

pub const Reading = struct {
    provider_id: []const u8,
    usage_status: enum { ok, unsupported, unavailable, @"error" },
    meters: []const Meter = &.{},

    pub fn summary(self: Reading) []const u8 {
        return if (self.usage_status == .ok and self.meters.len == 0 and catalog.offering(self.provider_id) == .coding_plan) "no plan" else @tagName(self.usage_status);
    }

    pub fn print(self: Reading, arena: Allocator, stdout: std.Io.File) !void {
        if (self.meters.len == 0) try compat.stdio.writeLine(stdout, try std.fmt.allocPrint(arena, "{s} {s}", .{ self.provider_id, self.summary() }));
        for (self.meters) |meter| {
            var line: std.ArrayList(u8) = .empty;
            try line.print(arena, "{s} {s} {s}", .{ self.provider_id, @tagName(self.usage_status), meter.id });
            if (meter.used_percent) |percent| try line.print(arena, " {d}% used", .{percent});
            const unit = @tagName(meter.unit);
            if (meter.used) |used| try line.print(arena, " {s}", .{used});
            if (meter.limit) |limit| try line.print(arena, "{s}{s}", .{ if (meter.used == null) " limit " else "/", limit });
            if (meter.used != null or meter.limit != null) try line.print(arena, " {s}", .{unit});
            if (meter.remaining) |remaining| try line.print(arena, " {s} {s} left", .{ remaining, unit });
            try line.print(arena, " {s}", .{@tagName(meter.status)});
            if (meter.resets_at) |reset| try line.print(arena, " resets {s}", .{reset});
            if (meter.stale) try line.print(arena, " stale {d}s", .{@max(0, compat.time.nowSeconds() - @divFloor(compat.time.isoMillis(meter.observed_at).?, 1000))});
            try compat.stdio.writeLine(stdout, line.items);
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

fn millisStamp(arena: Allocator, ms: i64) ![]const u8 {
    if (ms < 0 or ms >= 253402300800000) return error.InvalidWindow;
    return stampMillis(arena, ms);
}

fn stampMillis(arena: Allocator, ms: i64) ![]const u8 {
    const seconds = timestamp(@intCast(@divFloor(ms, 1000)));
    return std.fmt.allocPrint(arena, "{s}.{d:0>3}Z", .{ seconds[0..19], @as(u64, @intCast(@mod(ms, 1000))) });
}

fn isDecimal(text: []const u8) bool {
    const digits = if (std.mem.startsWith(u8, text, "-")) text[1..] else text;
    const point = std.mem.findScalar(u8, digits, '.') orelse digits.len;
    if (point == 0 or point + 1 == digits.len) return false;
    return std.mem.findNone(u8, digits[0..point], "0123456789") == null and (point == digits.len or std.mem.findNone(u8, digits[point + 1 ..], "0123456789") == null);
}

fn isZero(text: []const u8) bool {
    return std.mem.findNone(u8, text, "-0.") == null;
}

fn amount(arena: Allocator, value: ?std.json.Value) ![]const u8 {
    const text = switch (value orelse return error.InvalidAmount) {
        .number_string => |number| number,
        else => return error.InvalidAmount,
    };
    const split = std.mem.findAny(u8, text, "eE") orelse text.len;
    const mantissa = text[0..split];
    if (!isDecimal(mantissa)) return error.InvalidAmount;
    if (split == text.len) return text;
    const exponent = try std.fmt.parseInt(i8, text[split + 1 ..], 10);
    if (@abs(exponent) > 30) return error.InvalidAmount;
    const negative = mantissa[0] == '-';
    const unsigned = mantissa[@intFromBool(negative)..];
    const point = std.mem.findScalar(u8, unsigned, '.') orelse unsigned.len;
    const digits = try std.mem.concat(arena, u8, &.{ unsigned[0..point], if (point < unsigned.len) unsigned[point + 1 ..] else "" });
    const shifted = @as(isize, @intCast(point)) + exponent;
    const sign = if (negative) "-" else "";
    const zeros = try arena.alloc(u8, @abs(shifted));
    @memset(zeros, '0');
    if (shifted <= 0) return std.mem.concat(arena, u8, &.{ sign, "0.", zeros, digits });
    const at: usize = @intCast(shifted);
    if (at >= digits.len) return std.mem.concat(arena, u8, &.{ sign, digits, zeros[0 .. at - digits.len] });
    return std.mem.concat(arena, u8, &.{ sign, digits[0..at], ".", digits[at..] });
}

fn openCodeGo(arena: Allocator, body: []const u8) ![]Meter {
    const Window = struct { status: enum { ok, @"rate-limited" }, percent: u8, resetsAt: []const u8 };
    const usage = (try std.json.parseFromSliceLeaky(struct { usage: struct { rolling: Window, weekly: Window, monthly: Window } }, arena, body, parse_options)).usage;
    const meters = try arena.alloc(Meter, 3);
    for (meters, [_]Window{ usage.rolling, usage.weekly, usage.monthly }, [_][]const u8{ "five_hour", "weekly", "monthly" }) |*meter, window, id| {
        const reset = window.resetsAt;
        if (window.percent > 100 or (reset.len != 24 and reset.len != 20) or reset[reset.len - 1] != 'Z') return error.InvalidWindow;
        if (reset.len == 24 and (reset[19] != '.' or std.mem.findNone(u8, reset[20..23], "0123456789") != null)) return error.InvalidWindow;
        const ms = compat.time.isoMillis(reset) orelse return error.InvalidWindow;
        if (ms < 0 or ms >= 253402300800000 or !std.mem.eql(u8, reset[0..19], timestamp(@intCast(@divFloor(ms, 1000)))[0..19])) return error.InvalidWindow;
        meter.* = .{ .id = id, .used_percent = @floatFromInt(window.percent), .status = if (window.status == .ok) .ok else .exhausted, .resets_at = reset };
    }
    return meters;
}

fn miniMaxWindow(arena: Allocator, id: []const u8, status: u8, used: []const u8, end: i64) !Meter {
    if (status == 3) return .{ .id = id, .status = .unlimited };
    if ((status != 1 and status != 2) or !std.mem.endsWith(u8, used, "%") or !isDecimal(used[0 .. used.len - 1])) return error.InvalidWindow;
    const percent = try std.fmt.parseFloat(f64, used[0 .. used.len - 1]);
    if (percent < 0 or percent > 100) return error.InvalidWindow;
    return .{ .id = id, .used_percent = percent, .status = if (status == 2) .exhausted else .ok, .resets_at = try millisStamp(arena, end) };
}

fn miniMax(arena: Allocator, body: []const u8) ![]Meter {
    const response = try std.json.parseFromSliceLeaky(struct {
        model_remains: ?[]const struct {
            model_name: []const u8,
            current_interval_used_percent: []const u8,
            current_interval_status: u8,
            end_time: i64,
            current_weekly_used_percent: []const u8,
            current_weekly_status: u8,
            weekly_end_time: i64,
        } = null,
        base_resp: struct { status_code: i64 },
    }, arena, body, parse_options);
    if (response.base_resp.status_code != 0) return error.Refused;
    for (response.model_remains orelse return &.{}) |pool| {
        if (!std.mem.eql(u8, pool.model_name, "general")) continue;
        const meters = try arena.alloc(Meter, 2);
        meters[0] = try miniMaxWindow(arena, "five_hour", pool.current_interval_status, pool.current_interval_used_percent, pool.end_time);
        meters[1] = try miniMaxWindow(arena, "weekly", pool.current_weekly_status, pool.current_weekly_used_percent, pool.weekly_end_time);
        return meters;
    }
    return error.InvalidWindow;
}

fn openRouter(arena: Allocator, body: []const u8) ![]Meter {
    const key = (try std.json.parseFromSliceLeaky(struct { data: struct {
        limit: ?std.json.Value = null,
        limit_remaining: ?std.json.Value = null,
        limit_reset: ?[]const u8 = null,
        include_byok_in_limit: bool = false,
        usage: std.json.Value,
        usage_daily: ?std.json.Value = null,
        usage_weekly: ?std.json.Value = null,
        usage_monthly: ?std.json.Value = null,
    } }, arena, body, parse_options)).data;
    const reset = key.limit_reset orelse "";
    const spent = for ([_][]const u8{ "", "daily", "weekly", "monthly" }, [_]?std.json.Value{ key.usage, key.usage_daily, key.usage_weekly, key.usage_monthly }) |name, value| {
        if (std.mem.eql(u8, reset, name)) break value;
    } else null;
    const meters = try arena.alloc(Meter, 1);
    const remaining = if (key.limit_remaining) |value| try amount(arena, value) else null;
    meters[0] = .{
        .id = "key",
        .kind = .spend,
        .unit = .usd,
        .used = if (key.include_byok_in_limit or spent == null) null else try amount(arena, spent),
        .limit = if (key.limit) |value| try amount(arena, value) else null,
        .remaining = remaining,
        .status = if (key.limit == null) .unlimited else if (remaining != null and isZero(remaining.?)) .exhausted else .ok,
    };
    return meters;
}

fn deepSeek(arena: Allocator, body: []const u8) ![]Meter {
    const balance = try std.json.parseFromSliceLeaky(struct {
        is_available: bool,
        balance_infos: []const struct { currency: enum { CNY, USD }, total_balance: []const u8 },
    }, arena, body, parse_options);
    const meters = try arena.alloc(Meter, balance.balance_infos.len);
    for (meters, balance.balance_infos, 0..) |*meter, info, index| {
        for (balance.balance_infos[0..index]) |prior| if (prior.currency == info.currency) return error.InvalidAmount;
        if (!isDecimal(info.total_balance)) return error.InvalidAmount;
        meter.* = .{
            .id = if (info.currency == .CNY) "balance_cny" else "balance_usd",
            .kind = .balance,
            .unit = if (info.currency == .CNY) .cny else .usd,
            .remaining = info.total_balance,
            .status = if (!balance.is_available or isZero(info.total_balance)) .exhausted else .ok,
        };
    }
    return meters;
}

fn zai(arena: Allocator, body: []const u8) ![]Meter {
    const limits = (try std.json.parseFromSliceLeaky(struct { data: struct { limits: []const struct {
        type: []const u8,
        unit: u8 = 3,
        number: u8 = 5,
        percentage: f64,
        currentValue: ?std.json.Value = null,
        usage: ?std.json.Value = null,
        nextResetTime: ?i64 = null,
    } } }, arena, body, parse_options)).data.limits;
    var meters: std.ArrayList(Meter) = .empty;
    for (limits) |limit| {
        const tools = std.mem.eql(u8, limit.type, "TIME_LIMIT");
        if (!tools and !std.mem.eql(u8, limit.type, "TOKENS_LIMIT") and !std.mem.eql(u8, limit.type, "CREDIT_LIMIT")) continue;
        const id = if (tools) "mcp_monthly" else if (limit.unit == 3 and limit.number == 5) "five_hour" else if (limit.unit == 6 and limit.number == 1) "weekly" else return error.InvalidWindow;
        for (meters.items) |prior| if (std.mem.eql(u8, prior.id, id)) return error.InvalidWindow;
        if (!(limit.percentage >= 0 and limit.percentage <= 100)) return error.InvalidWindow;
        try meters.append(arena, .{
            .id = id,
            .unit = if (tools) .requests else .percent,
            .used = if (tools and limit.currentValue != null) try amount(arena, limit.currentValue) else null,
            .limit = if (tools and limit.usage != null) try amount(arena, limit.usage) else null,
            .used_percent = limit.percentage,
            .status = if (limit.percentage >= 100) .exhausted else .ok,
            .resets_at = if (limit.nextResetTime) |reset| try millisStamp(arena, reset) else null,
        });
    }
    if (meters.items.len == 0) return error.InvalidWindow;
    return meters.items;
}

fn decode(arena: Allocator, shape: catalog.UsageShape, body: []const u8) ![]Meter {
    return switch (shape) {
        .opencode_go => openCodeGo(arena, body),
        .minimax_remains => miniMax(arena, body),
        .openrouter_key => openRouter(arena, body),
        .deepseek_balance => deepSeek(arena, body),
        .zai_quota_limit => zai(arena, body),
    };
}

const Snapshot = struct {
    next: i64 = 0,
    decoded: ?std.heap.ArenaAllocator = null,
    meters: []const Meter = &.{},
    failed: bool = false,

    fn refresh(self: *Snapshot, allocator: Allocator, shape: catalog.UsageShape, body: []const u8) !void {
        var decoded = std.heap.ArenaAllocator.init(allocator);
        errdefer decoded.deinit();
        const meters = try decode(decoded.allocator(), shape, body);
        const observed = try decoded.allocator().dupe(u8, &timestamp(@intCast(compat.time.nowSeconds())));
        for (meters) |*meter| meter.observed_at = observed;
        if (self.decoded) |*old| old.deinit();
        self.decoded = decoded;
        self.meters = meters;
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
        while (iter.next()) |entry| if (entry.decoded) |*decoded| decoded.deinit();
        self.entries.deinit(allocator);
        self.* = undefined;
    }

    pub fn read(self: *Cache, allocator: Allocator, arena: Allocator, id: []const u8) !Reading {
        const row = catalog.provider(id);
        const source = if (row) |r| r.usage else null;
        const endpoint = source != null;
        const native_headers = std.mem.eql(u8, id, "anthropic") or std.mem.eql(u8, id, "openai");
        const empty = Reading{ .provider_id = id, .usage_status = if (source != null or native_headers) .unavailable else .unsupported };
        if (!endpoint and self.headers.load(.acquire) == null) return empty;
        const env_key = try hasEnvironmentKey(arena, id);
        if (!env_key and row != null) {
            const lookup = try auth.overrideLookup(arena, id);
            if (lookup == .endpoint and lookup.endpoint.base_url.len != 0) {
                const url = base_url.defaultBaseUrlForRefWithFile(arena, id, "", null, lookup.endpoint.base_url) catch lookup.endpoint.base_url;
                if (auth.storedCredentialWithheld(arena, lookup, id, url)) return self.withHeaders(arena, empty, "");
            }
        }
        var storage = if (env_key) null else auth.AuthStorage.loadDefaultStoredOnly(arena) catch null;
        const resolved = auth.resolveApiKeyOfKind(arena, if (storage) |*s| s else null, id, null, if (endpoint) .api_key_only else .any) catch |err| {
            if (err == error.OutOfMemory) return error.OutOfMemory;
            if (row == null) {
                const config = try auth.loadOverrides(arena);
                for (config.providers) |provider| {
                    if (provider.auth_none and std.mem.eql(u8, provider.id, id)) return self.withHeaders(arena, empty, "");
                }
            }
            return empty;
        };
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
                .kind = .rate,
                .unit = if (std.mem.eql(u8, id, "requests")) .requests else .tokens,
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
        if (!try usageOriginAllowed(arena, row)) return self.withHeaders(arena, .{ .provider_id = row.id, .usage_status = .unavailable }, key);
        const slot = try self.entries.getOrPut(allocator, RateLimits.digest(row.id, key));
        const snapshot = slot.value_ptr;
        if (!slot.found_existing) snapshot.* = .{};
        if (now >= snapshot.next) {
            if (std.mem.findAny(u8, key, "\r\n") != null or key.len == 0) return .{ .provider_id = row.id, .usage_status = .@"error" };
            const authorization = if (row.usage.?.shape == .zai_quota_limit) key else try std.fmt.allocPrint(arena, "Bearer {s}", .{key});
            snapshot.next = now + 60_000;
            snapshot.failed = true;
            if (fetch(allocator, row.usage.?.url, .{
                .extra_headers = &.{.{ .name = "Authorization", .value = authorization }},
                .no_redirect = true,
                .timeout_ms = 5000,
                .max_response_bytes = 65536,
            })) |result| {
                var response = result;
                defer response.deinit(allocator);
                if (response.status == 200) snapshot.refresh(allocator, row.usage.?.shape, response.body) catch |err| if (err == error.OutOfMemory) return error.OutOfMemory;
            } else |err| if (err == error.OutOfMemory) return error.OutOfMemory;
        }
        const meters = try arena.alloc(Meter, snapshot.meters.len);
        for (meters, snapshot.meters) |*meter, kept| {
            meter.* = kept;
            meter.stale = snapshot.failed;
            meter.id = try arena.dupe(u8, kept.id);
            meter.observed_at = try arena.dupe(u8, kept.observed_at);
            inline for (.{ "used", "limit", "remaining", "resets_at" }) |name| {
                if (@field(kept, name)) |text| @field(meter, name) = try arena.dupe(u8, text);
            }
        }
        return self.withHeaders(arena, .{ .provider_id = row.id, .usage_status = if (snapshot.failed) .@"error" else .ok, .meters = meters }, key);
    }
};
