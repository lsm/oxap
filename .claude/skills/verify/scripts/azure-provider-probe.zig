const std = @import("std");
const compat = @import("compat");
const ai_types = @import("ai_types");
const azure = @import("azure_openai_responses_api");

const Case = enum { stream, http_error };
const model_id = "fixture-deployment";
const prompt = "summarize the fixture";
const expected_error = "azure request failed: HTTP 429 (rate_limit: deployment is busy)";
const error_body = "{\"error\":{\"type\":\"rate_limit\",\"message\":\"deployment is busy\"}}";
const stream_body = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"read\"}\r\n\r\n" ++
    "data: " ++ @as([8192]u8, @splat(' ')) ++ "{\"type\":\"response.output_text.delta\",\"delta\":\"y\"}\r\n\r\n" ++
    "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"incomplete\",\"usage\":{\"input_tokens\":5,\"output_tokens\":2}}}\r\n\r\n" ++
    "data: [DONE]\r\n\r\n";

const Fixture = struct {
    listener: compat.net.Server,
    scenario: Case,
    result: anyerror!void = {},

    fn serve(self: *Fixture) void {
        self.result = self.respond();
    }

    fn respond(self: *Fixture) !void {
        if (!try compat.net.readableWithin(compat.net.serverHandle(&self.listener), 5_000)) return error.MissingRequest;
        var conn = try compat.net.acceptStream(&self.listener);
        defer conn.close();
        try expectRequest(&conn);

        const status, const content_type, const body = switch (self.scenario) {
            .stream => .{ "200 OK", "text/event-stream", stream_body },
            .http_error => .{ "429 Too Many Requests", "application/json", error_body },
        };
        var head: [256]u8 = undefined;
        try conn.writeAll(try std.fmt.bufPrint(&head, "HTTP/1.1 {s}\r\nContent-Type: {s}\r\nContent-Length: {d}\r\nConnection: close\r\n\r\n", .{
            status, content_type, body.len,
        }));
        try conn.writeAll(body);
    }
};

fn expectRequest(conn: *compat.net.Stream) !void {
    var head: [4096]u8 = undefined;
    var len: usize = 0;
    while (len < head.len) {
        if (try conn.read(head[len .. len + 1]) != 1) return error.ShortHead;
        len += 1;
        if (std.mem.endsWith(u8, head[0..len], "\r\n\r\n")) break;
    } else return error.OversizedHead;

    var lines = std.mem.splitSequence(u8, head[0..len], "\r\n");
    if (!std.mem.eql(u8, lines.next() orelse "", "POST /gateway/openai/v1/responses HTTP/1.1")) return error.WrongTarget;
    var content_length: ?usize = null;
    var checked_headers: usize = 0;
    const expected_headers = [_]struct { name: []const u8, value: []const u8 }{
        .{ .name = "api-key", .value = "loopback-fixture" },
        .{ .name = "content-type", .value = "application/json" },
        .{ .name = "x-fixture-route", .value = "deployment" },
    };
    var seen: [expected_headers.len]bool = @splat(false);
    while (lines.next()) |line| {
        const colon = std.mem.indexOfScalar(u8, line, ':') orelse continue;
        const name = line[0..colon];
        const value = std.mem.trim(u8, line[colon + 1 ..], " \t");
        if (std.ascii.eqlIgnoreCase(name, "content-length")) content_length = try std.fmt.parseInt(usize, value, 10);
        for (expected_headers, &seen) |header, *found| {
            if (!std.ascii.eqlIgnoreCase(name, header.name)) continue;
            if (found.* or !std.mem.eql(u8, value, header.value)) return error.WrongRequestHeader;
            found.* = true;
            checked_headers += 1;
        }
    }
    if (checked_headers != expected_headers.len) return error.MissingRequestHeader;

    var body: [4096]u8 = undefined;
    const size = content_length orelse return error.MissingContentLength;
    if (size > body.len or try conn.read(body[0..size]) != size) return error.ShortRequestBody;
    for ([_][]const u8{ model_id, prompt, "\"stream\":true", "\"max_output_tokens\":16" }) |field| {
        if (std.mem.indexOf(u8, body[0..size], field) == null) return error.WrongRequestBody;
    }
}

fn runCase(allocator: std.mem.Allocator, scenario: Case) !void {
    const address = try compat.net.resolveAddress(allocator, "127.0.0.1", 0);
    var fixture = Fixture{ .listener = try compat.net.tcpListen(address, .{}), .scenario = scenario };
    defer compat.net.closeServer(&fixture.listener);
    const url = try std.fmt.allocPrint(allocator, "http://127.0.0.1:{d}/gateway", .{compat.net.listenAddress(&fixture.listener).getPort()});
    defer allocator.free(url);

    const thread = try std.Thread.spawn(.{}, Fixture.serve, .{&fixture});
    const stream = azure.streamAzureOpenAIResponses(.{
        .id = model_id,
        .name = "Azure fixture",
        .api = "azure-openai-responses",
        .provider = "azure",
        .base_url = url,
        .reasoning = false,
        .input = &.{"text"},
        .cost = .{ .input = 0, .output = 0, .cache_read = 0, .cache_write = 0 },
        .context_window = 1024,
        .max_tokens = 32,
        .headers = &.{
            .{ .name = "x-fixture-route", .value = "deployment" },
            .{ .name = "API-Key", .value = "ignored" },
        },
    }, .{
        .messages = &.{.{ .user = .{ .content = .{ .text = prompt }, .timestamp = 0 } }},
    }, .{
        .api_key = ai_types.OwnedSlice(u8).initBorrowed("loopback-fixture"),
        .max_tokens = 16,
        .retry = .{ .max_rate_limit_retries = 1 },
    }, allocator) catch |err| {
        thread.join();
        return err;
    };
    defer _ = stream.deinitAndDestroy();
    thread.join();
    try fixture.result;
    if (!stream.waitForThread(5_000) or !stream.isDone()) return error.StreamDidNotSettle;
    if (try compat.net.readableWithin(compat.net.serverHandle(&fixture.listener), 0)) return error.UnexpectedRetry;

    switch (scenario) {
        .stream => {
            if (stream.getError() != null) return error.UnexpectedFailure;
            const result = stream.getResult() orelse return error.MissingResult;
            if (result.stop_reason != .length or result.usage.input != 5 or result.usage.output != 2 or result.usage.total_tokens != 7) return error.UnexpectedTerminal;
            if (result.content.len != 1 or result.content[0] != .text or !std.mem.eql(u8, result.content[0].text.text, "ready")) return error.WrongText;
            std.debug.print("stream: POSTs=1 text=ready terminal=length input=5 output=2 total=7\n", .{});
        },
        .http_error => {
            const message = stream.getError() orelse return error.MissingFailure;
            if (stream.getResult() != null or !std.mem.eql(u8, message, expected_error)) return error.WrongFailure;
            std.debug.print("http_error: POSTs=1 terminal={s}\n", .{message});
        },
    }
}

pub fn main(init: std.process.Init) !void {
    for ([_]Case{ .stream, .http_error }) |scenario| try runCase(init.gpa, scenario);
    std.debug.print("PASS: 2 Azure provider scenarios\n", .{});
}
