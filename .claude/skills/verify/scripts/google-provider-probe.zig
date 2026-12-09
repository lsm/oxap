const std = @import("std");
const compat = @import("compat");
const ai_types = @import("ai_types");
const google = @import("google_generative_api");

const Case = enum { retry, cancel_retry, cancel_stream };
const model_id = "gemini-2.5-flash";
const request_line = "POST /v1beta/models/" ++ model_id ++ ":streamGenerateContent?alt=sse HTTP/1.1";
const thinking = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"checking\",\"thought\":true,\"thoughtSignature\":\"c2ln\"}]}}]}\n\n";
const reply = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"found it\",\"thoughtSignature\":\"dGV4dA==\"},{\"functionCall\":{\"id\":\"lookup-1\",\"name\":\"lookup\",\"args\":{\"path\":\"a\"}}}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":3,\"candidatesTokenCount\":4,\"thoughtsTokenCount\":2,\"totalTokenCount\":9}}\n\n";
const sse_head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";

const Fixture = struct {
    listener: compat.net.Server,
    scenario: Case,
    release: std.atomic.Value(bool) = .init(false),
    throttled: std.atomic.Value(bool) = .init(false),
    posts: usize = 0,
    result: anyerror!void = {},

    fn serve(self: *Fixture) void {
        self.result = self.respond();
    }

    fn accept(self: *Fixture) !compat.net.Stream {
        if (!try compat.net.readableWithin(compat.net.serverHandle(&self.listener), 5_000)) return error.MissingRequest;
        const conn = try compat.net.accept(&self.listener);
        return conn.stream;
    }

    fn respond(self: *Fixture) !void {
        var first_body: [4096]u8 = undefined;
        var first_len: usize = 0;
        if (self.scenario != .cancel_stream) {
            var conn = try self.accept();
            defer conn.close();
            first_len = try readRequest(&conn, &first_body);
            self.posts += 1;
            const delay = if (self.scenario == .retry) "0" else "10";
            var head: [128]u8 = undefined;
            try conn.writeAll(try std.fmt.bufPrint(&head, "HTTP/1.1 429 Too Many Requests\r\nRetry-After: {s}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", .{delay}));
            self.throttled.store(true, .release);
        }
        if (self.scenario == .cancel_retry) return;

        var second_body: [4096]u8 = undefined;
        var conn = try self.accept();
        defer conn.close();
        const second_len = try readRequest(&conn, &second_body);
        self.posts += 1;
        if (self.scenario == .retry and !std.mem.eql(u8, first_body[0..first_len], second_body[0..second_len])) return error.RequestChangedOnRetry;
        try conn.writeAll(sse_head);
        try writeChunk(&conn, if (self.scenario == .retry) thinking ++ reply[0..13] else thinking);
        if (!waitForFlag(&self.release, 5_000)) return error.MissingRelease;
        if (self.scenario == .cancel_stream) {
            try conn.writeAll("a\r\n: resume\n\n\r\n0\r\n\r\n");
            return;
        }
        try writeChunk(&conn, reply[13..]);
        try conn.writeAll("0\r\n\r\n");
    }
};

fn readRequest(conn: *compat.net.Stream, body: []u8) !usize {
    var head: [4096]u8 = undefined;
    var len: usize = 0;
    while (len < head.len) {
        if (try conn.read(head[len .. len + 1]) != 1) return error.ShortRequest;
        len += 1;
        if (std.mem.endsWith(u8, head[0..len], "\r\n\r\n")) break;
    }
    var lines = std.mem.splitSequence(u8, head[0..len], "\r\n");
    if (!std.mem.eql(u8, lines.next() orelse "", request_line)) return error.WrongRequestTarget;
    var content_length: ?usize = null;
    var saw_content_type = false;
    var saw_fixture_header = false;
    while (lines.next()) |line| {
        const colon = std.mem.indexOfScalar(u8, line, ':') orelse continue;
        const name = line[0..colon];
        const value = std.mem.trim(u8, line[colon + 1 ..], " \t");
        if (std.ascii.eqlIgnoreCase(name, "content-length")) content_length = try std.fmt.parseInt(usize, value, 10);
        if (std.ascii.eqlIgnoreCase(name, "content-type")) saw_content_type = std.mem.eql(u8, value, "application/json");
        if (std.ascii.eqlIgnoreCase(name, "x-goog-api-key")) saw_fixture_header = std.mem.eql(u8, value, "loopback-fixture");
    }
    if (!saw_content_type or !saw_fixture_header) return error.WrongRequestHeaders;
    const size = content_length orelse return error.MissingContentLength;
    if (size > body.len or try conn.read(body[0..size]) != size) return error.ShortRequest;
    if (std.mem.indexOf(u8, body[0..size], "look up a") == null) return error.MissingPrompt;
    return size;
}

fn writeChunk(conn: *compat.net.Stream, content: []const u8) !void {
    var chunk: [1024]u8 = undefined;
    try conn.writeAll(try std.fmt.bufPrint(&chunk, "{x}\r\n{s}\r\n", .{ content.len, content }));
}

fn waitForFlag(flag: *const std.atomic.Value(bool), limit_ms: usize) bool {
    for (0..limit_ms) |_| {
        if (flag.load(.acquire)) return true;
        compat.time.sleepNs(std.time.ns_per_ms);
    }
    return flag.load(.acquire);
}

fn expectCompleted(result: ai_types.AssistantMessage) !void {
    if (result.stop_reason != .stop or result.usage.input != 3 or result.usage.output != 6 or result.usage.total_tokens != 9) return error.UnexpectedTerminal;
    if (result.content.len != 3) return error.UnexpectedParts;
    const thought, const text, const call = result.content[0..3].*;
    if (thought != .thinking or text != .text or call != .tool_call) return error.UnexpectedPartOrder;
    if (!std.mem.eql(u8, thought.thinking.thinking, "checking") or !std.mem.eql(u8, thought.thinking.thinking_signature orelse "", "c2ln")) return error.WrongThinkingPart;
    if (!std.mem.eql(u8, text.text.text, "found it") or !std.mem.eql(u8, text.text.text_signature orelse "", "dGV4dA==")) return error.WrongTextPart;
    if (!std.mem.eql(u8, call.tool_call.id, "lookup-1") or !std.mem.eql(u8, call.tool_call.name, "lookup") or
        !std.mem.eql(u8, call.tool_call.arguments_json, "{\"path\":\"a\"}")) return error.WrongToolCall;
}

fn runCase(allocator: std.mem.Allocator, scenario: Case) !void {
    const address = try compat.net.resolveAddress(allocator, "127.0.0.1", 0);
    var mock = Fixture{ .listener = try compat.net.tcpListen(address, .{ .reuse_address = true }), .scenario = scenario };
    defer compat.net.closeServer(&mock.listener);
    const url = try std.fmt.allocPrint(allocator, "http://127.0.0.1:{d}", .{compat.net.listenAddress(&mock.listener).getPort()});
    defer allocator.free(url);

    const thread = try std.Thread.spawn(.{}, Fixture.serve, .{&mock});
    var joined = false;
    defer if (!joined) {
        mock.release.store(true, .release);
        thread.join();
    };
    var cancelled = std.atomic.Value(bool).init(false);
    const stream = try google.streamGoogleGenerativeAI(.{
        .id = model_id,
        .name = "Gemini fixture",
        .api = "google-generative-ai",
        .provider = "fixture",
        .base_url = url,
        .reasoning = true,
        .input = &.{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 1024,
        .max_tokens = 32,
    }, .{
        .messages = &.{.{ .user = .{ .content = .{ .text = "look up a" }, .timestamp = 0 } }},
    }, .{
        .api_key = ai_types.OwnedSlice(u8).initBorrowed("loopback-fixture"),
        .cancel_token = .{ .cancelled = &cancelled },
        .retry = .{ .max_rate_limit_retries = 1 },
    }, allocator);
    defer {
        mock.release.store(true, .release);
        _ = stream.deinitAndDestroy();
    }

    if (scenario == .cancel_retry) {
        if (!waitForFlag(&mock.throttled, 5_000)) return error.MissingThrottle;
        compat.time.sleepNs(200 * std.time.ns_per_ms);
        cancelled.store(true, .release);
    }

    var event_count: usize = 0;
    const order = [_]std.meta.Tag(ai_types.AssistantMessageEvent){
        .start,    .thinking_start, .thinking_delta, .thinking_end, .text_start, .text_delta,
        .text_end, .toolcall_start, .toolcall_delta, .toolcall_end,
    };
    const io = std.Io.Threaded.global_single_threaded.io();
    const deadline = std.Io.Clock.boot.now(io).toMilliseconds() + 5_000;
    while (std.Io.Clock.boot.now(io).toMilliseconds() < deadline) {
        const seen = stream.activity();
        if (stream.poll()) |event| {
            defer stream.releaseEvent(event);
            if (event_count >= order.len or std.meta.activeTag(event) != order[event_count]) return error.UnexpectedEventOrder;
            event_count += 1;
            if (event == .thinking_delta) {
                if (!std.mem.eql(u8, event.thinking_delta.delta, "checking")) return error.WrongThinkingDelta;
                if (scenario == .cancel_stream) cancelled.store(true, .release);
                mock.release.store(true, .release);
            }
            if (event == .thinking_end) {
                const part = event.thinking_end.partial.content[event.thinking_end.content_index];
                if (!std.mem.eql(u8, part.thinking.thinking_signature orelse "", "c2ln")) return error.MissingThinkingCarry;
            }
            continue;
        }
        if (stream.isDone()) break;
        stream.waitForActivity(seen, 100);
    }
    if (!stream.isDone() or !stream.waitForThread(5_000)) return error.StreamDidNotSettle;

    const expected_count: usize = switch (scenario) {
        .retry => order.len,
        .cancel_retry => 0,
        .cancel_stream => 3,
    };
    if (event_count != expected_count) return error.UnexpectedEventCount;
    if (scenario == .retry) {
        if (stream.getError() != null) return error.UnexpectedFailure;
        try expectCompleted(stream.getResult() orelse return error.MissingResult);
    } else {
        if (stream.getResult() != null or !std.mem.eql(u8, stream.getError() orelse "", "request cancelled")) return error.CancellationDidNotSettle;
    }

    thread.join();
    joined = true;
    try mock.result;
    if (mock.posts != @as(usize, if (scenario == .retry) 2 else 1)) return error.UnexpectedRequestCount;
    if (try compat.net.readableWithin(compat.net.serverHandle(&mock.listener), 0)) return error.UnexpectedRetry;
    std.debug.print("{s}: POSTs={d} events={d} terminal={s}\n", .{ @tagName(scenario), mock.posts, event_count, stream.getError() orelse "stop" });
}

pub fn main(init: std.process.Init) !void {
    for ([_]Case{ .retry, .cancel_retry, .cancel_stream }) |scenario| try runCase(init.gpa, scenario);
    std.debug.print("PASS: 3 Google provider scenarios\n", .{});
}
