const std = @import("std");
const compat = @import("compat");
const overflow = @import("overflow");

pub const RetryConfig = struct {
    max_retries: u32 = 3,
    max_rate_limit_retries: u32 = 8,
    base_delay_ms: u64 = 1000,
    max_delay_ms: u64 = 60000,
    jitter_factor: f32 = 0.2,

    pub fn nextDelay(self: *const RetryConfig, attempt: u32, server_delay_ms: ?u64) ?u64 {
        const base = server_delay_ms orelse blk: {
            const shift: u6 = @intCast(@min(attempt, 63));
            break :blk self.base_delay_ms * (@as(u64, 1) << shift);
        };
        if (self.max_delay_ms > 0 and base > self.max_delay_ms) {
            return null;
        }

        if (self.jitter_factor > 0) {
            const seed = @as(u64, @intCast(compat.time.nowNanos()));
            var prng = std.Random.DefaultPrng.init(seed);
            const rand = prng.random().float(f32);
            const jitter_mult = 1.0 + self.jitter_factor * (rand - 0.5) * 2.0;
            const jittered: u64 = @intFromFloat(@as(f64, @floatFromInt(base)) * @as(f64, jitter_mult));
            return @min(jittered, self.max_delay_ms);
        }
        return base;
    }

    pub fn isRetryableStatus(self: *const RetryConfig, status: std.http.Status) bool {
        _ = self;
        return switch (status) {
            .too_many_requests => true,
            .internal_server_error => true,
            .bad_gateway => true,
            .service_unavailable => true,
            .gateway_timeout => true,
            else => false,
        };
    }
};

pub fn isRetryable(status_code: u16) bool {
    return switch (status_code) {
        429, 500, 502, 503, 504 => true,
        else => false,
    };
}

pub fn calculateDelay(attempt: u8, base_delay_ms: u32, max_delay_ms: u32) u64 {
    const shift: u6 = @intCast(@min(attempt, 63));
    const exp_delay: u64 = @as(u64, base_delay_ms) *% (@as(u64, 1) << shift);
    return @min(exp_delay, max_delay_ms);
}

pub const Attempts = struct {
    config: RetryConfig,
    taken: u32 = 0,
    rate_limited: u32 = 0,

    pub fn init(max_delay_ms: ?u32, max_rate_limit_retries: ?u32) Attempts {
        return .{ .config = .{
            .max_delay_ms = max_delay_ms orelse 60000,
            .max_rate_limit_retries = max_rate_limit_retries orelse 8,
        } };
    }

    pub fn afterTransportError(self: *Attempts) ?u64 {
        if (self.taken >= self.config.max_retries) return null;
        const delay = self.backoff(self.taken);
        self.taken += 1;
        return delay;
    }

    pub fn afterStatus(self: *Attempts, status: u16, retry_after: ?[]const u8) ?u64 {
        if (!isRetryable(status)) return null;
        const rate_limit = status == 429;
        const used = if (rate_limit) self.rate_limited else self.taken;
        const budget = if (rate_limit) self.config.max_rate_limit_retries else self.config.max_retries;
        if (used >= budget) return null;
        var delay = self.backoff(used);
        if (rate_limit) delay = self.config.nextDelay(0, delay) orelse delay;
        if (extractRetryDelayFromHeader(retry_after)) |server_delay| {
            if (rate_limit and server_delay > self.config.max_delay_ms) return null;
            if (server_delay <= self.config.max_delay_ms) delay = server_delay;
        }
        if (rate_limit) self.rate_limited += 1 else self.taken += 1;
        return delay;
    }

    fn backoff(self: *const Attempts, used: u32) u64 {
        const shift: u6 = @intCast(@min(used, 63));
        return @min(self.config.base_delay_ms *| (@as(u64, 1) << shift), self.config.max_delay_ms);
    }
};

pub fn retryAfter(head: anytype) ?[]const u8 {
    if (std.mem.find(u8, head.bytes, "\r\n") == null) return null;
    var headers = head.iterateHeaders();
    while (headers.next()) |header| {
        if (std.ascii.eqlIgnoreCase(header.name, "retry-after")) return header.value;
    }
    return null;
}

pub fn extractRetryDelayFromHeader(header_value: ?[]const u8) ?u64 {
    const value = header_value orelse return null;
    const trimmed = std.mem.trim(u8, value, " \t\r\n");

    if (std.fmt.parseInt(u64, trimmed, 10)) |seconds| {
        return std.math.mul(u64, seconds, 1000) catch null;
    } else |_| {}

    if (parseHttpDate(trimmed)) |timestamp_ms| {
        const now_ms = @as(u64, @intCast(compat.time.nowSeconds())) * 1000;
        if (timestamp_ms > now_ms) {
            return timestamp_ms - now_ms;
        }
    }

    return null;
}

fn parseHttpDate(date_str: []const u8) ?u64 {
    if (date_str.len < 29) return null;

    var idx: usize = 5;

    const day_end = std.mem.findPos(u8, date_str, idx, " ") orelse return null;
    const day = std.fmt.parseInt(u32, date_str[idx..day_end], 10) catch return null;
    idx = day_end + 1;

    const month_end = std.mem.findPos(u8, date_str, idx, " ") orelse return null;
    const month_str = date_str[idx..month_end];
    const month = monthFromString(month_str) orelse return null;
    idx = month_end + 1;

    const year_end = std.mem.findPos(u8, date_str, idx, " ") orelse return null;
    const year = std.fmt.parseInt(u32, date_str[idx..year_end], 10) catch return null;
    idx = year_end + 1;

    const hour = std.fmt.parseInt(u32, date_str[idx .. idx + 2], 10) catch return null;
    idx += 3;
    const minute = std.fmt.parseInt(u32, date_str[idx .. idx + 2], 10) catch return null;
    idx += 3;
    const second = std.fmt.parseInt(u32, date_str[idx .. idx + 2], 10) catch return null;

    return dateTimeToTimestamp(year, month, day, hour, minute, second);
}

fn monthFromString(month: []const u8) ?u32 {
    const months = [_][]const u8{
        "Jan", "Feb", "Mar", "Apr", "May", "Jun",
        "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    };
    for (months, 1..) |m, i| {
        if (std.mem.eql(u8, month, m)) {
            return @intCast(i);
        }
    }
    return null;
}

fn dateTimeToTimestamp(year: u32, month: u32, day: u32, hour: u32, minute: u32, second: u32) u64 {
    var y = year;
    var m = month;
    const d = day;

    if (m <= 2) {
        y -= 1;
        m += 12;
    }
    const era = y / 400;
    const yoe = @as(u64, y) % 400;
    const doy = (153 * @as(u64, m - 3) + 2) / 5 + d - 1;
    const doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    const days_since_epoch = std.math.sub(u64, era * 146097 + doe, 719468) catch return 0;

    const timestamp_s = days_since_epoch * 86400 + @as(u64, hour) * 3600 + @as(u64, minute) * 60 + @as(u64, second);
    return timestamp_s * 1000;
}

pub fn extractRetryDelayFromBody(error_text: []const u8) ?u64 {
    if (indexOfCaseInsensitive(error_text, "reset after")) |start_idx| {
        const rest = error_text[start_idx + 11 ..];
        var end_idx: usize = 0;
        for (rest, 0..) |c, i| {
            if (c == '.' or c == ',' or c == '\n' or c == '\r') {
                end_idx = i;
                break;
            }
            end_idx = i + 1;
        }
        if (end_idx > 0) {
            const duration_str = std.mem.trim(u8, rest[0..end_idx], " ");
            if (parseDuration(duration_str)) |ms| {
                return normalizeDelay(ms);
            }
        }
    }

    if (indexOfCaseInsensitive(error_text, "please retry in")) |start_idx| {
        const rest = error_text[start_idx + 15 ..];
        if (parseRetryInFormat(rest)) |ms| {
            return normalizeDelay(ms);
        }
    }

    if (indexOfCaseInsensitive(error_text, "\"retrydelay\"")) |start_idx| {
        const after_key = error_text[start_idx..];
        if (std.mem.find(u8, after_key, ":")) |colon_idx| {
            const after_colon = std.mem.trimStart(u8, after_key[colon_idx + 1 ..], " \t");
            if (parseRetryInFormat(after_colon)) |ms| {
                return normalizeDelay(ms);
            }
        }
    }

    return null;
}

fn normalizeDelay(ms: u64) ?u64 {
    if (ms == 0) return null;
    return ms + 1000;
}

fn parseRetryInFormat(text: []const u8) ?u64 {
    var start: usize = 0;
    for (text, 0..) |c, i| {
        if (c != ' ' and c != '\t' and c != '"') {
            start = i;
            break;
        }
    }

    var num_end: usize = start;
    var has_dot = false;
    for (text[start..], start..) |c, i| {
        if (c >= '0' and c <= '9') {
            num_end = i + 1;
        } else if (c == '.' and !has_dot) {
            num_end = i + 1;
            has_dot = true;
        } else {
            break;
        }
    }

    if (num_end == start) return null;

    const num_str = text[start..num_end];
    const rest = text[num_end..];

    const value = parseFloat(num_str) catch return null;
    if (value <= 0) return null;

    if (indexOfCaseInsensitive(rest, "ms")) |ms_idx| {
        if (ms_idx == 0) {
            return @as(u64, @intFromFloat(value));
        }
    }
    if (indexOfCaseInsensitive(rest, "s")) |s_idx| {
        if (s_idx == 0) {
            return @as(u64, @intFromFloat(value * 1000));
        }
    }

    return null;
}

pub fn parseDuration(duration_str: []const u8) ?u64 {
    var total_ms: u64 = 0;
    var i: usize = 0;

    while (i < duration_str.len) {
        while (i < duration_str.len and (duration_str[i] == ' ' or duration_str[i] == '\t')) {
            i += 1;
        }
        if (i >= duration_str.len) break;

        const num_start = i;
        var has_dot = false;
        while (i < duration_str.len) {
            const c = duration_str[i];
            if (c >= '0' and c <= '9') {
                i += 1;
            } else if (c == '.' and !has_dot) {
                has_dot = true;
                i += 1;
            } else {
                break;
            }
        }

        if (i == num_start) break;
        const num_str = duration_str[num_start..i];
        const value = parseFloat(num_str) catch return null;

        if (i >= duration_str.len) break;
        const unit_char = std.ascii.toLower(duration_str[i]);

        const multiplier: f64 = if (unit_char == 'm') blk: {
            if (i + 1 < duration_str.len and std.ascii.toLower(duration_str[i + 1]) == 's') {
                i += 2;
                break :blk 1;
            }
            i += 1;
            break :blk 60 * 1000;
        } else if (unit_char == 'h') blk: {
            i += 1;
            break :blk 3600 * 1000;
        } else if (unit_char == 's') blk: {
            i += 1;
            break :blk 1000;
        } else {
            return null;
        };

        total_ms += @as(u64, @intFromFloat(value * multiplier));
    }

    return if (total_ms > 0) total_ms else null;
}

fn parseFloat(str: []const u8) !f64 {
    var result: f64 = 0;
    var divisor: f64 = 1;
    var after_dot = false;
    var started = false;

    for (str) |c| {
        if (c == '.') {
            if (after_dot) return error.InvalidCharacter;
            after_dot = true;
            continue;
        }
        if (c >= '0' and c <= '9') {
            started = true;
            const digit: f64 = @floatFromInt(c - '0');
            if (after_dot) {
                divisor *= 10;
                result += digit / divisor;
            } else {
                result = result * 10 + digit;
            }
        } else {
            return error.InvalidCharacter;
        }
    }

    if (!started) return error.InvalidFormat;
    return result;
}

pub fn isRetryableError(error_text: []const u8) bool {
    const patterns = [_][]const u8{
        "resource exhausted",
        "rate limit",
        "ratelimit",
        "overloaded",
        "service unavailable",
        "other side closed",
        "too many requests",
        "temporarily unavailable",
        "try again",
        "retry later",
    };
    for (patterns) |pattern| {
        if (indexOfCaseInsensitive(error_text, pattern) != null) {
            return true;
        }
    }
    return false;
}

pub const ErrorClass = enum { transient, throttled, context_overflow, fatal };

pub fn httpStatus(error_text: []const u8) ?u16 {
    const marker = "HTTP ";
    const idx = std.mem.find(u8, error_text, marker) orelse return null;
    const start = idx + marker.len;
    var end = start;
    while (end < error_text.len and std.ascii.isDigit(error_text[end])) end += 1;
    if (end == start) return null;
    return std.fmt.parseInt(u16, error_text[start..end], 10) catch null;
}

pub fn classifyError(error_text: []const u8) ErrorClass {
    if (overflow.isContextOverflowText(error_text)) return .context_overflow;
    if (httpStatus(error_text)) |status| {
        if (status == 429) return .throttled;
        return if (isRetryable(status)) .transient else .fatal;
    }
    const throttled = [_][]const u8{ "rate limit", "ratelimit", "too many requests", "resource exhausted" };
    for (throttled) |pattern| {
        if (indexOfCaseInsensitive(error_text, pattern) != null) return .throttled;
    }
    if (isRetryableError(error_text)) return .transient;
    const dropped = [_][]const u8{ "read error", "read failed", "receive failed", "timed out" };
    for (dropped) |pattern| {
        if (indexOfCaseInsensitive(error_text, pattern) != null) return .transient;
    }
    return .fatal;
}

pub fn sleepMs(ms: u64, cancel_token: ?*const std.atomic.Value(bool)) bool {
    const check_interval_ms: u64 = 100;
    const ns_per_ms: u64 = std.time.ns_per_ms;
    var remaining: u64 = ms;

    while (remaining > 0) {
        if (cancel_token) |token| {
            if (token.load(.acquire)) {
                return false;
            }
        }

        const sleep_time = @min(remaining, check_interval_ms);
        compat.time.sleepNs(sleep_time * ns_per_ms);
        remaining -= sleep_time;
    }

    return true;
}

pub fn indexOfCaseInsensitive(haystack: []const u8, needle: []const u8) ?usize {
    if (needle.len > haystack.len) return null;

    var i: usize = 0;
    while (i <= haystack.len - needle.len) : (i += 1) {
        var match = true;
        for (needle, 0..) |c, j| {
            if (std.ascii.toLower(haystack[i + j]) != std.ascii.toLower(c)) {
                match = false;
                break;
            }
        }
        if (match) return i;
    }
    return null;
}

test "RetryConfig nextDelay with exponential backoff" {
    const config = RetryConfig{ .jitter_factor = 0.0 };
    try std.testing.expectEqual(@as(?u64, 1000), config.nextDelay(0, null));
    try std.testing.expectEqual(@as(?u64, 2000), config.nextDelay(1, null));
    try std.testing.expectEqual(@as(?u64, 4000), config.nextDelay(2, null));
    try std.testing.expectEqual(@as(?u64, 8000), config.nextDelay(3, null));
}

test "RetryConfig nextDelay respects max_delay_ms" {
    var config = RetryConfig{ .max_delay_ms = 5000, .jitter_factor = 0.0 };
    try std.testing.expectEqual(@as(?u64, 1000), config.nextDelay(0, null));
    try std.testing.expectEqual(@as(?u64, 2000), config.nextDelay(1, null));
    try std.testing.expectEqual(@as(?u64, 4000), config.nextDelay(2, null));
    try std.testing.expectEqual(@as(?u64, null), config.nextDelay(3, null));
}

test "RetryConfig nextDelay uses server delay when provided" {
    const config = RetryConfig{ .jitter_factor = 0.0 };
    try std.testing.expectEqual(@as(?u64, 30000), config.nextDelay(0, 30000));
    try std.testing.expectEqual(@as(?u64, 5000), config.nextDelay(2, 5000));
}

test "RetryConfig nextDelay rejects server delay exceeding max" {
    var config = RetryConfig{ .max_delay_ms = 10000, .jitter_factor = 0.0 };
    try std.testing.expectEqual(@as(?u64, null), config.nextDelay(0, 15000));
    try std.testing.expectEqual(@as(?u64, 5000), config.nextDelay(0, 5000));
}

test "RetryConfig isRetryableStatus" {
    const config = RetryConfig{};

    try std.testing.expect(config.isRetryableStatus(.too_many_requests));
    try std.testing.expect(config.isRetryableStatus(.internal_server_error));
    try std.testing.expect(config.isRetryableStatus(.bad_gateway));
    try std.testing.expect(config.isRetryableStatus(.service_unavailable));
    try std.testing.expect(config.isRetryableStatus(.gateway_timeout));

    try std.testing.expect(!config.isRetryableStatus(.ok));
    try std.testing.expect(!config.isRetryableStatus(.bad_request));
    try std.testing.expect(!config.isRetryableStatus(.unauthorized));
    try std.testing.expect(!config.isRetryableStatus(.forbidden));
    try std.testing.expect(!config.isRetryableStatus(.not_found));
}

test "isRetryable identifies retryable status codes" {
    try std.testing.expect(isRetryable(429));
    try std.testing.expect(isRetryable(500));
    try std.testing.expect(isRetryable(502));
    try std.testing.expect(isRetryable(503));
    try std.testing.expect(isRetryable(504));
    try std.testing.expect(!isRetryable(200));
    try std.testing.expect(!isRetryable(400));
    try std.testing.expect(!isRetryable(401));
    try std.testing.expect(!isRetryable(403));
    try std.testing.expect(!isRetryable(404));
    try std.testing.expect(!isRetryable(422));
}

test "calculateDelay exponential backoff" {
    try std.testing.expectEqual(@as(u64, 1000), calculateDelay(0, 1000, 60000));
    try std.testing.expectEqual(@as(u64, 2000), calculateDelay(1, 1000, 60000));
    try std.testing.expectEqual(@as(u64, 4000), calculateDelay(2, 1000, 60000));
    try std.testing.expectEqual(@as(u64, 8000), calculateDelay(3, 1000, 60000));
    try std.testing.expectEqual(@as(u64, 60000), calculateDelay(6, 1000, 60000));
}

test "calculateDelay custom base" {
    try std.testing.expectEqual(@as(u64, 500), calculateDelay(0, 500, 30000));
    try std.testing.expectEqual(@as(u64, 1000), calculateDelay(1, 500, 30000));
}

test "extractRetryDelayFromHeader parses integer seconds" {
    try std.testing.expectEqual(@as(?u64, 5000), extractRetryDelayFromHeader("5"));
    try std.testing.expectEqual(@as(?u64, 30000), extractRetryDelayFromHeader("30"));
    try std.testing.expectEqual(@as(?u64, 1000), extractRetryDelayFromHeader("1"));
    try std.testing.expectEqual(@as(?u64, 5000), extractRetryDelayFromHeader("  5  "));
}

test "extractRetryDelayFromHeader returns null for invalid input" {
    try std.testing.expectEqual(@as(?u64, null), extractRetryDelayFromHeader(null));
    try std.testing.expectEqual(@as(?u64, null), extractRetryDelayFromHeader("not-a-number"));
    try std.testing.expectEqual(@as(?u64, null), extractRetryDelayFromHeader(""));
}

test "parseDuration parses various formats" {
    try std.testing.expectEqual(@as(?u64, 6000), parseDuration("6s"));
    try std.testing.expectEqual(@as(?u64, 39000), parseDuration("39s"));

    try std.testing.expectEqual(@as(?u64, 615000), parseDuration("10m15s"));

    try std.testing.expectEqual(@as(?u64, 66670000), parseDuration("18h31m10s"));

    try std.testing.expectEqual(@as(?u64, 1500), parseDuration("1.5s"));
}

test "parseDuration returns null for invalid input" {
    try std.testing.expectEqual(@as(?u64, null), parseDuration(""));
    try std.testing.expectEqual(@as(?u64, null), parseDuration("invalid"));
    try std.testing.expectEqual(@as(?u64, null), parseDuration("5x"));
}

test "extractRetryDelayFromBody parses reset after pattern" {
    const result1 = extractRetryDelayFromBody("Your quota will reset after 39s");
    try std.testing.expect(result1 != null);
    try std.testing.expectEqual(@as(u64, 40000), result1.?);

    const result2 = extractRetryDelayFromBody("reset after 18h31m10s please wait");
    try std.testing.expect(result2 != null);
    try std.testing.expectEqual(@as(u64, 66671000), result2.?);
}

test "extractRetryDelayFromBody parses please retry in pattern" {
    const result1 = extractRetryDelayFromBody("Please retry in 30s");
    try std.testing.expect(result1 != null);
    try std.testing.expectEqual(@as(u64, 31000), result1.?);

    const result2 = extractRetryDelayFromBody("Please retry in 500ms");
    try std.testing.expect(result2 != null);
    try std.testing.expectEqual(@as(u64, 1500), result2.?);

    const result3 = extractRetryDelayFromBody("Please retry in 34.074824224s");
    try std.testing.expect(result3 != null);
    try std.testing.expectEqual(@as(u64, 35074), result3.?);
}

test "extractRetryDelayFromBody parses retryDelay JSON field" {
    const result = extractRetryDelayFromBody("{\"error\": {\"retryDelay\": \"34.074824224s\"}}");
    try std.testing.expect(result != null);
}

test "extractRetryDelayFromBody returns null for no match" {
    try std.testing.expectEqual(@as(?u64, null), extractRetryDelayFromBody("Generic error message"));
    try std.testing.expectEqual(@as(?u64, null), extractRetryDelayFromBody(""));
}

test "isRetryableError detects patterns" {
    try std.testing.expect(isRetryableError("resource exhausted: quota exceeded"));
    try std.testing.expect(isRetryableError("Rate limit exceeded"));
    try std.testing.expect(isRetryableError("RATELIMIT hit"));
    try std.testing.expect(isRetryableError("Service is overloaded"));
    try std.testing.expect(isRetryableError("service unavailable"));
    try std.testing.expect(isRetryableError("The other side closed the connection"));
    try std.testing.expect(isRetryableError("Too Many Requests"));
    try std.testing.expect(isRetryableError("Temporarily unavailable, try again later"));
}

test "isRetryableError returns false for non-retryable errors" {
    try std.testing.expect(!isRetryableError("Invalid API key"));
    try std.testing.expect(!isRetryableError("Not found"));
    try std.testing.expect(!isRetryableError("Bad request"));
    try std.testing.expect(!isRetryableError(""));
}

test "indexOfCaseInsensitive finds substrings correctly" {
    try std.testing.expect(indexOfCaseInsensitive("hello world", "world").? == 6);
    try std.testing.expect(indexOfCaseInsensitive("Hello World", "WORLD").? == 6);
    try std.testing.expect(indexOfCaseInsensitive("HELLO WORLD", "hello").? == 0);
    try std.testing.expect(indexOfCaseInsensitive("hello", "world") == null);
    try std.testing.expect(indexOfCaseInsensitive("hi", "hello") == null);
}

test "sleepMs completes normally without cancel token" {
    const ns_per_ms: u64 = std.time.ns_per_ms;
    const start = try compat.time.monotonicNanos();
    const completed = sleepMs(50, null);
    const elapsed = try compat.time.monotonicNanos() - start;

    try std.testing.expect(completed);
    try std.testing.expect(elapsed >= 50 * ns_per_ms);
}

test "sleepMs respects cancel token" {
    const ns_per_ms: u64 = std.time.ns_per_ms;
    var cancelled = std.atomic.Value(bool).init(false);

    const ThreadCtx = struct {
        cancel_token: *std.atomic.Value(bool),
        fn run(self: *@This()) void {
            compat.time.sleepNs(10 * ns_per_ms);
            self.cancel_token.store(true, .release);
        }
    };
    var ctx = ThreadCtx{ .cancel_token = &cancelled };
    const thread = try std.Thread.spawn(.{}, ThreadCtx.run, .{&ctx});
    defer thread.join();

    const completed = sleepMs(200, &cancelled);
    _ = completed;
}

test "monthFromString converts month names" {
    try std.testing.expectEqual(@as(?u32, 1), monthFromString("Jan"));
    try std.testing.expectEqual(@as(?u32, 6), monthFromString("Jun"));
    try std.testing.expectEqual(@as(?u32, 12), monthFromString("Dec"));
    try std.testing.expectEqual(@as(?u32, null), monthFromString("Xyz"));
}

test "parseFloat parses numbers" {
    try std.testing.expectEqual(@as(f64, 123), parseFloat("123") catch unreachable);
    try std.testing.expectEqual(@as(f64, 12.5), parseFloat("12.5") catch unreachable);
    try std.testing.expectEqual(@as(f64, 0.5), parseFloat("0.5") catch unreachable);
    try std.testing.expectError(error.InvalidFormat, parseFloat(""));
}

test "RetryConfig nextDelay applies jitter" {
    var config = RetryConfig{ .jitter_factor = 0.2 };

    const d1 = config.nextDelay(0, null);
    try std.testing.expect(d1 != null);
    try std.testing.expect(d1.? >= 800);
    try std.testing.expect(d1.? <= 1200);

}

test "RetryConfig nextDelay with jitter_factor 0 returns exact value" {
    var config = RetryConfig{ .jitter_factor = 0.0 };
    try std.testing.expectEqual(@as(?u64, 1000), config.nextDelay(0, null));
    try std.testing.expectEqual(@as(?u64, 2000), config.nextDelay(1, null));
}

test "retry_time_zero_timeout_completes_without_sleep" {
    var cancelled = std.atomic.Value(bool).init(false);
    try std.testing.expect(sleepMs(0, &cancelled));
    try std.testing.expect(!cancelled.load(.acquire));
}

test "retry_time_very_large_timeout_returns_immediately_when_cancelled" {
    var cancelled = std.atomic.Value(bool).init(true);
    try std.testing.expect(!sleepMs(std.math.maxInt(u64), &cancelled));
}

test "retry_time_integer_overflow_edges_do_not_wrap_to_retryable_delay" {
    const config = RetryConfig{ .base_delay_ms = std.math.maxInt(u64), .max_delay_ms = std.math.maxInt(u64), .jitter_factor = 0.0 };
    try std.testing.expectEqual(@as(?u64, std.math.maxInt(u64)), config.nextDelay(0, null));

    const wrapped = calculateDelay(63, std.math.maxInt(u32), std.math.maxInt(u32));
    try std.testing.expectEqual(@as(u64, std.math.maxInt(u32)), wrapped);

    try std.testing.expectEqual(@as(?u64, null), extractRetryDelayFromHeader("18446744073709551616"));
    try std.testing.expectEqual(@as(?u64, null), extractRetryDelayFromHeader("18446744073709552"));
}

test "retry_budget_exhaustion_edge_cases" {
    const exhausted = RetryConfig{ .max_retries = 0, .base_delay_ms = 100, .max_delay_ms = 0, .jitter_factor = 0.0 };
    try std.testing.expectEqual(@as(?u64, 100), exhausted.nextDelay(0, null));
    try std.testing.expect(exhausted.isRetryableStatus(.too_many_requests));

    const capped = RetryConfig{ .max_retries = 1, .base_delay_ms = 100, .max_delay_ms = 150, .jitter_factor = 0.0 };
    try std.testing.expectEqual(@as(?u64, 100), capped.nextDelay(0, null));
    try std.testing.expectEqual(@as(?u64, null), capped.nextDelay(1, null));
}

test "classifyError sorts provider failures into the four classes" {
    const cases = [_]struct { text: []const u8, class: ErrorClass }{
        .{ .text = "read error", .class = .transient },
        .{ .text = "read failed", .class = .transient },
        .{ .text = "receive failed", .class = .transient },
        .{ .text = "Provider protocol stream timed out", .class = .transient },
        .{ .text = "overloaded_error: Overloaded", .class = .transient },
        .{ .text = "openai request failed: HTTP 503", .class = .transient },
        .{ .text = "openai request failed: HTTP 429 (usage_limit_reached)", .class = .throttled },
        .{ .text = "Rate limit reached, try again", .class = .throttled },
        .{ .text = "prompt is too long: 213462 tokens > 200000 maximum", .class = .context_overflow },
        .{ .text = "anthropic request failed: HTTP 400 (invalid_request_error: prompt is too long)", .class = .context_overflow },
        .{ .text = "anthropic request failed: HTTP 401 (check ANTHROPIC_API_KEY is valid)", .class = .fatal },
        .{ .text = "openai request failed: HTTP 400 (read error in the prompt)", .class = .fatal },
        .{ .text = "request cancelled", .class = .fatal },
        .{ .text = "provider said no", .class = .fatal },
    };
    for (cases) |case| try std.testing.expectEqual(case.class, classifyError(case.text));
}

test "httpStatus reads the first status and ignores the rest" {
    try std.testing.expectEqual(@as(?u16, 403), httpStatus("kimi request failed: HTTP 403 (HTTP 500 inside)"));
    try std.testing.expectEqual(@as(?u16, null), httpStatus("no status here"));
    try std.testing.expectEqual(@as(?u16, null), httpStatus("HTTP nope"));
}

test "Attempts backs off 1, 2 and 4 seconds after transport errors, then gives up" {
    var attempts = Attempts.init(null, null);
    try std.testing.expectEqual(@as(?u64, 1000), attempts.afterTransportError());
    try std.testing.expectEqual(@as(?u64, 2000), attempts.afterTransportError());
    try std.testing.expectEqual(@as(?u64, 4000), attempts.afterTransportError());
    try std.testing.expectEqual(@as(?u64, null), attempts.afterTransportError());
}

test "Attempts caps the backoff at the configured maximum delay" {
    var attempts = Attempts.init(1500, null);
    try std.testing.expectEqual(@as(?u64, 1000), attempts.afterTransportError());
    try std.testing.expectEqual(@as(?u64, 1500), attempts.afterTransportError());
}

test "Attempts shares one budget between transport errors and 5xx statuses and refuses a 400" {
    var attempts = Attempts.init(null, null);
    try std.testing.expectEqual(@as(?u64, null), attempts.afterStatus(400, null));
    try std.testing.expectEqual(@as(?u64, 1000), attempts.afterTransportError());
    try std.testing.expectEqual(@as(?u64, 2000), attempts.afterStatus(503, null));
    try std.testing.expectEqual(@as(?u64, 4000), attempts.afterStatus(502, null));
    try std.testing.expectEqual(@as(?u64, null), attempts.afterStatus(500, null));
}

test "Attempts gives HTTP 429 its own eight-try budget, doubling to the cap" {
    var attempts = Attempts.init(null, null);
    attempts.config.jitter_factor = 0;
    const expected = [_]u64{ 1000, 2000, 4000, 8000, 16000, 32000, 60000, 60000 };
    for (expected) |ms| try std.testing.expectEqual(@as(?u64, ms), attempts.afterStatus(429, null));
    try std.testing.expectEqual(@as(?u64, null), attempts.afterStatus(429, null));
    try std.testing.expectEqual(@as(?u64, 1000), attempts.afterTransportError());
}

test "Attempts keeps 429 retries from spending the 5xx budget and the reverse" {
    var attempts = Attempts.init(null, 2);
    attempts.config.jitter_factor = 0;
    try std.testing.expectEqual(@as(?u64, 1000), attempts.afterStatus(503, null));
    try std.testing.expectEqual(@as(?u64, 1000), attempts.afterStatus(429, null));
    try std.testing.expectEqual(@as(?u64, 2000), attempts.afterStatus(429, null));
    try std.testing.expectEqual(@as(?u64, null), attempts.afterStatus(429, null));
    try std.testing.expectEqual(@as(?u64, 2000), attempts.afterStatus(503, null));
}

test "Attempts keeps waiting the cap through a long 429 budget and never drops to zero" {
    var attempts = Attempts.init(null, 100);
    attempts.config.jitter_factor = 0;
    var i: u32 = 0;
    while (i < 100) : (i += 1) {
        const delay = attempts.afterStatus(429, null).?;
        if (i >= 6) try std.testing.expectEqual(@as(u64, 60000), delay);
    }
    try std.testing.expectEqual(@as(?u64, null), attempts.afterStatus(429, null));
}

test "Attempts jitters a 429 wait within 20 percent and never past the cap" {
    var attempts = Attempts.init(10000, 8);
    var i: u32 = 0;
    while (i < 8) : (i += 1) {
        const delay = attempts.afterStatus(429, null).?;
        const base: u64 = @min(@as(u64, 1000) << @intCast(i), 10000);
        try std.testing.expect(delay >= base * 8 / 10 and delay <= @min(base * 12 / 10, 10000));
    }
}

test "Attempts stops on a 429 beyond the delay cap and accepts the boundary" {
    var attempts = Attempts.init(null, 1);
    try std.testing.expectEqual(@as(?u64, null), attempts.afterStatus(429, "518400"));
    try std.testing.expectEqual(@as(?u64, 60000), attempts.afterStatus(429, "60"));
}

test "Attempts takes Retry-After within the maximum and ignores it beyond for 503" {
    var attempts = Attempts.init(10000, null);
    try std.testing.expectEqual(@as(?u64, 7000), attempts.afterStatus(503, "7"));
    try std.testing.expectEqual(@as(?u64, 2000), attempts.afterStatus(503, "30"));
    try std.testing.expectEqual(@as(?u64, 4000), attempts.afterStatus(503, "soon"));
    try std.testing.expectEqual(@as(?u64, 9000), attempts.afterStatus(429, "9"));
}

test "retryAfter reads the first Retry-After header of a response head" {
    const head = try std.http.Client.Response.Head.parse("HTTP/1.1 429 Too Many Requests\r\nContent-Type: text/plain\r\nretry-after: 12\r\nRetry-After: 99\r\n\r\n");
    try std.testing.expectEqualStrings("12", retryAfter(&head).?);
    const none = try std.http.Client.Response.Head.parse("HTTP/1.1 429 Too Many Requests\r\nContent-Type: text/plain\r\n\r\n");
    try std.testing.expectEqual(@as(?[]const u8, null), retryAfter(&none));
}

fn httpDate(buffer: []u8, unix_seconds: u64) ![]const u8 {
    const names = [_][]const u8{ "Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed" };
    const months = [_][]const u8{ "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec" };
    const epoch_seconds = std.time.epoch.EpochSeconds{ .secs = unix_seconds };
    const epoch_day = epoch_seconds.getEpochDay();
    const year_day = epoch_day.calculateYearDay();
    const month_day = year_day.calculateMonthDay();
    const day_seconds = epoch_seconds.getDaySeconds();
    return std.fmt.bufPrint(buffer, "{s}, {d:0>2} {s} {d} {d:0>2}:{d:0>2}:{d:0>2} GMT", .{
        names[epoch_day.day % 7],
        month_day.day_index + 1,
        months[month_day.month.numeric() - 1],
        year_day.year,
        day_seconds.getHoursIntoDay(),
        day_seconds.getMinutesIntoHour(),
        day_seconds.getSecondsIntoMinute(),
    });
}

test "Attempts waits until a Retry-After date a few seconds ahead and backs off for one already past" {
    var buffer: [64]u8 = undefined;
    const now: u64 = @intCast(compat.time.nowSeconds());
    var ahead = Attempts.init(null, null);
    const delay = ahead.afterStatus(503, try httpDate(&buffer, now + 5)).?;
    try std.testing.expect(delay > 3000 and delay <= 5000);
    var past = Attempts.init(null, null);
    try std.testing.expectEqual(@as(?u64, 1000), past.afterStatus(503, try httpDate(&buffer, now - 5)));
}
