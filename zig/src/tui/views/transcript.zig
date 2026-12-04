const repeat = @import("repeat").repeat;
const std = @import("std");
const zz = @import("zigzag");
const tui_state = @import("tui_state");
const tui_theme = @import("tui_theme");
const tui_text = @import("tui_text");
const tui_shell_highlight = @import("tui_shell_highlight");

const AppState = tui_state.AppState;
const TranscriptKind = tui_state.TranscriptKind;
const TranscriptEntry = tui_state.TranscriptEntry;

pub const Options = struct {
    width: usize = 80,
    height: usize = 20,
    anim_tick: u64 = 0,
};

pub const EntryOptions = struct {
    live: bool = false,
    anim_tick: u64 = 0,
    awaiting_approval: bool = false,
    tool: ?*const tui_state.ToolEntry = null,
    verbosity: tui_state.Verbosity = .{},
};

const DisplayEntry = struct {
    kind: TranscriptKind,
    text: []const u8,
    timestamp_ms: i64,
    tool_name: []const u8 = "",
    title: []const u8 = "",
    args_json: []const u8 = "",
    tool_summary: bool = false,
    tool_status: ?ToolRowStatus = null,
    live: bool = false,
    anim_tick: u64 = 0,
    awaiting_approval: bool = false,
    verbosity: tui_state.Verbosity = .{},
    tool_output: []const u8 = "",
    notice: bool = false,
};

fn entryShown(kind: TranscriptKind, tool_summary: bool, notice: bool, verbosity: tui_state.Verbosity) bool {
    return switch (kind) {
        .system => !notice or verbosity.notices != .quiet,
        .tool => tool_summary or verbosity.output != .quiet,
        else => true,
    };
}

const gutter_left: usize = 1;
const body_indent: usize = 3;
const chat_max_column: usize = 108;
const max_result_rows: usize = 8;
const max_thinking_rows: usize = 10;
const max_live_thinking_rows: usize = 6;
const max_command_rows: usize = 12;
const max_description_width: usize = 512;
const summary_prefix = "\u{25c8} ";

pub fn render(allocator: std.mem.Allocator, state: *const AppState, options: Options) ![]const u8 {
    if (options.height == 0) return allocator.dupe(u8, "");

    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    var visible_entries = std.ArrayList(DisplayEntry).empty;
    defer visible_entries.deinit(allocator);
    try buildVisibleEntries(allocator, arena, state, &visible_entries);
    var kept: usize = 0;
    for (visible_entries.items) |entry| {
        if (!entryShown(entry.kind, entry.tool_summary, entry.notice, state.verbosity)) continue;
        visible_entries.items[kept] = entry;
        visible_entries.items[kept].verbosity = state.verbosity;
        kept += 1;
    }
    visible_entries.shrinkRetainingCapacity(kept);

    if (visible_entries.items.len == 0) {
        const ready_line = try tui_theme.muted().render(allocator, "oxap ready. Type message, /quit exits.");
        defer allocator.free(ready_line);
        return padTopToHeight(allocator, ready_line, options.height);
    }

    var all_rows: std.Io.Writer.Allocating = .init(allocator);
    defer all_rows.deinit();
    const all_writer = &all_rows.writer;
    var current_line: usize = 0;
    for (visible_entries.items, 0..) |*entry, i| {
        if (i > 0) {
            const attached = displayEntriesAttached(&visible_entries.items[i - 1], entry);
            try all_writer.writeAll(if (attached) "\n" else "\n\n");
            if (!attached) current_line += 1;
        }
        entry.anim_tick = options.anim_tick;
        const row = try renderEntry(allocator, entry, options.width);
        defer allocator.free(row);
        try all_writer.writeAll(row);
        current_line += tui_text.lineCount(row);
    }

    const all_text = all_rows.written();
    const total_lines = current_line;

    const show_indicator = state.transcript_scroll > 0 and total_lines > options.height and options.height >= 2;
    const view_height = if (show_indicator) options.height - 1 else options.height;
    const windowed = try lineWindow(allocator, all_text, view_height, state.transcript_scroll);
    defer allocator.free(windowed);

    if (!show_indicator) return padTopToHeight(allocator, windowed, options.height);

    const pct = scrollPercent(total_lines, view_height, state.transcript_scroll);
    const raw_indicator = try std.fmt.allocPrint(allocator, "\u{2191} SCROLL {d}%", .{pct});
    defer allocator.free(raw_indicator);
    const indicator = try tui_theme.muted().render(allocator, raw_indicator);
    defer allocator.free(indicator);

    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    try writer.writeAll(indicator);
    try writer.writeByte('\n');
    try writer.writeAll(windowed);
    const composed = try out.toOwnedSlice();
    defer allocator.free(composed);
    return padTopToHeight(allocator, composed, options.height);
}

pub fn renderTranscriptEntry(allocator: std.mem.Allocator, entry: *const TranscriptEntry, width: usize) ![]u8 {
    return renderTranscriptEntryWith(allocator, entry, width, .{});
}

pub fn renderTranscriptEntryWith(allocator: std.mem.Allocator, entry: *const TranscriptEntry, width: usize, options: EntryOptions) ![]u8 {
    const tool = if (entry.kind == .tool) options.tool else null;
    const summary = entry.tool_summary or parseToolSummary(entry.text.items) != null;
    if (!entryShown(entry.kind, summary, entry.notice, options.verbosity)) return allocator.dupe(u8, "");
    var display = DisplayEntry{
        .kind = entry.kind,
        .text = entry.text.items,
        .timestamp_ms = entry.timestamp_ms,
        .tool_name = if (tool) |found| found.name else if (entry.kind == .tool) inferredToolName(entry.text.items) else "",
        .title = if (tool) |found| found.label else if (entry.kind == .tool) inferredToolTitle(entry.text.items) else "",
        .args_json = if (tool) |found| found.args_json else "",
        .tool_summary = summary,
        .live = options.live,
        .anim_tick = options.anim_tick,
        .awaiting_approval = options.awaiting_approval,
        .verbosity = options.verbosity,
        .tool_output = if (tool) |found| (if (summary and found.status != .pending and found.status != .running) found.output.items else "") else "",
    };
    return renderEntry(allocator, &display, width);
}

pub fn entriesAttached(previous: *const TranscriptEntry, next: *const TranscriptEntry) bool {
    return previous.kind == .tool and next.kind == .tool;
}

pub fn renderWaitingLine(allocator: std.mem.Allocator, model: []const u8, anim_tick: u64, elapsed_ms: u64) ![]u8 {
    const glyph = try tui_theme.role(.assistant).render(allocator, tui_theme.glyph.assistant ++ " oxap");
    defer allocator.free(glyph);
    const spinner = try tui_theme.runningText().render(allocator, tui_theme.spinnerFrame(anim_tick));
    defer allocator.free(spinner);
    const label = if (elapsed_ms >= 1000)
        try std.fmt.allocPrint(allocator, "waiting for {s} · {d}s", .{ if (model.len > 0) model else "the model", elapsed_ms / 1000 })
    else
        try std.fmt.allocPrint(allocator, "waiting for {s}…", .{if (model.len > 0) model else "the model"});
    defer allocator.free(label);
    const styled_label = try tui_theme.muted().render(allocator, label);
    defer allocator.free(styled_label);
    return std.fmt.allocPrint(allocator, " {s} {s} {s}", .{ glyph, spinner, styled_label });
}

fn displayEntriesAttached(previous: *const DisplayEntry, next: *const DisplayEntry) bool {
    return previous.kind == .tool and next.kind == .tool;
}

fn buildVisibleEntries(allocator: std.mem.Allocator, arena: std.mem.Allocator, state: *const AppState, entries: *std.ArrayList(DisplayEntry)) !void {
    var tool_index = std.StringHashMap(*const tui_state.ToolEntry).init(arena);
    for (state.tools.items) |*tool| {
        try tool_index.put(tool.id, tool);
    }
    var i: usize = 0;
    while (i < state.transcript.items.len) {
        const entry = &state.transcript.items[i];
        if (entry.kind == .tool) {
            const cluster_start = i;
            while (i < state.transcript.items.len and state.transcript.items[i].kind == .tool) : (i += 1) {}
            try appendToolClusterRows(allocator, arena, entries, state, &tool_index, cluster_start, i);
            continue;
        }
        try appendOriginal(allocator, entries, entry, null);
        i += 1;
    }
}

fn appendToolClusterRows(
    allocator: std.mem.Allocator,
    arena: std.mem.Allocator,
    entries: *std.ArrayList(DisplayEntry),
    state: *const AppState,
    tool_index: *std.StringHashMap(*const tui_state.ToolEntry),
    start: usize,
    end: usize,
) !void {
    for (state.transcript.items[start..end]) |*entry| {
        const tool = if (entry.tool_call_id.len > 0) tool_index.get(entry.tool_call_id) else null;
        if (entry.tool_summary) {
            if (tool) |found| {
                try appendToolSummary(allocator, arena, entries, found.*);
                continue;
            }
            try appendOriginal(allocator, entries, entry, null);
            continue;
        }
        if (tool) |found| {
            if (found.status == .done) continue;
            if (found.status == .@"error" and found.error_detail_readable) continue;
            try appendOriginal(allocator, entries, entry, found.*);
            continue;
        }
        try appendOriginal(allocator, entries, entry, null);
    }
}

fn appendOriginal(allocator: std.mem.Allocator, entries: *std.ArrayList(DisplayEntry), entry: *const TranscriptEntry, tool: ?tui_state.ToolEntry) !void {
    try entries.append(allocator, .{
        .kind = entry.kind,
        .text = entry.text.items,
        .timestamp_ms = entry.timestamp_ms,
        .tool_name = if (entry.kind == .tool) (if (tool) |found| found.name else inferredToolName(entry.text.items)) else "",
        .title = if (entry.kind == .tool) (if (tool) |found| found.label else inferredToolTitle(entry.text.items)) else "",
        .tool_summary = entry.tool_summary or (entry.kind == .tool and parseToolSummary(entry.text.items) != null),
        .tool_status = if (tool) |found| toolRowStatus(found.status) else null,
        .notice = entry.notice,
    });
}

fn toolRowStatus(status: tui_state.ToolStatus) ToolRowStatus {
    return switch (status) {
        .pending, .running => .running,
        .done => .ok,
        .@"error" => .failed,
        .interrupted => .interrupted,
    };
}

fn appendToolSummary(
    allocator: std.mem.Allocator,
    arena: std.mem.Allocator,
    entries: *std.ArrayList(DisplayEntry),
    tool: tui_state.ToolEntry,
) !void {
    const intent = try invocationDescription(arena, tool.args_json);
    const status: []const u8 = switch (tool.status) {
        .pending, .running => "",
        .done => " ok",
        .@"error" => " failed",
        .interrupted => " interrupted",
    };

    var out: std.Io.Writer.Allocating = .init(arena);
    const writer = &out.writer;
    try writer.writeAll(summary_prefix);
    try writer.writeAll(tool.label);
    if (intent) |value| if (value.len > 0) try writer.print(" \"{s}\"", .{value});
    try writer.writeAll(status);
    if (tool.status == .done or tool.status == .@"error") {
        if (tool.raw_total_bytes > 0 or tool.returned_total_bytes > 0) {
            try writer.print(" raw={d}B returned={d}B", .{ tool.raw_total_bytes, tool.returned_total_bytes });
        } else if (tool.output.items.len > 0) {
            try writer.print(" output={d}B", .{tool.output.items.len});
        }
        if (tool.estimated_returned_tokens > 0) try writer.print(" ~{d} tok", .{tool.estimated_returned_tokens});
        if (tool.artifact_count > 0) try writer.print(" artifacts={d} on disk", .{tool.artifact_count});
        if (tool.raw_total_bytes > tool.returned_total_bytes or tool.artifact_count > 0) try writer.writeAll(" preview-capped");
    }

    try entries.append(allocator, .{
        .kind = .tool,
        .text = out.written(),
        .timestamp_ms = 0,
        .tool_name = tool.name,
        .title = tool.label,
        .args_json = tool.args_json,
        .tool_summary = true,
        .tool_status = toolRowStatus(tool.status),
        .tool_output = if (tool.status != .pending and tool.status != .running) tool.output.items else "",
    });
}

fn invocationDescription(allocator: std.mem.Allocator, args_json: []const u8) !?[]const u8 {
    if (args_json.len == 0) return null;
    var parsed = std.json.parseFromSlice(std.json.Value, allocator, args_json, .{}) catch return null;
    defer parsed.deinit();
    if (parsed.value != .object) return null;
    const value = parsed.value.object.get("description") orelse return null;
    if (value != .string or value.string.len == 0) return null;
    return try sanitizeAndClipToolDescription(allocator, value.string);
}

fn sanitizeAndClipToolDescription(allocator: std.mem.Allocator, text: []const u8) ![]u8 {
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    var width: usize = 0;
    var i: usize = 0;
    while (i < text.len and width < max_description_width) {
        const c = text[i];
        switch (c) {
            '\n', '\r', '\t' => {
                try writer.writeByte(' ');
                width += 1;
                i += 1;
                continue;
            },
            0x00...0x08, 0x0b, 0x0c, 0x0e...0x1f, 0x7f => {
                i += 1;
                continue;
            },
            else => {},
        }
        const len = std.unicode.utf8ByteSequenceLength(c) catch {
            i += 1;
            continue;
        };
        if (i + len > text.len) break;
        const codepoint = std.unicode.utf8Decode(text[i .. i + len]) catch {
            i += 1;
            continue;
        };
        if (codepoint < 0x20 or codepoint == 0x7f or (codepoint >= 0x80 and codepoint <= 0x9f)) {
            i += len;
            continue;
        }
        try writer.writeAll(text[i .. i + len]);
        width += 1;
        i += len;
    }
    if (i < text.len) try writer.writeAll("...");
    return out.toOwnedSlice();
}

fn padTopToHeight(allocator: std.mem.Allocator, text: []const u8, height: usize) ![]const u8 {
    if (height == 0) return allocator.dupe(u8, "");
    const lines = tui_text.lineCount(text);
    if (lines >= height) return allocator.dupe(u8, text);
    const pad = height - lines;
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    for (0..pad) |_| try writer.writeByte('\n');
    try writer.writeAll(text);
    return out.toOwnedSlice();
}

pub fn scrollPercent(total_lines: usize, view_height: usize, scroll: usize) usize {
    if (total_lines <= view_height) return 0;
    const max_scroll = total_lines - view_height;
    const clamped = @min(scroll, max_scroll);
    return clamped * 100 / max_scroll;
}

fn bodyWidth(width: usize) usize {
    if (width <= 24) return width;
    return @min(width -| (body_indent + 1), chat_max_column);
}

fn bodyIndent(width: usize) usize {
    return if (width <= 24) 0 else body_indent;
}

fn gutterFor(width: usize) usize {
    return if (width <= 24) 0 else gutter_left;
}

fn renderEntry(allocator: std.mem.Allocator, entry: *const DisplayEntry, width: usize) ![]u8 {
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    const body_w = bodyWidth(width);
    const indent = bodyIndent(width);

    const rendered: []const u8 = switch (entry.kind) {
        .welcome => try renderWelcome(arena, entry.text, width),
        .tool => if (entry.tool_summary)
            try renderToolSummaryWithOutput(arena, entry, width)
        else
            try indentBlock(arena, try renderToolResult(arena, entry.text, body_w, resultRows(entry.verbosity.output)), indent),
        .system => if (std.mem.indexOfScalar(u8, entry.text, '\n') == null and tui_text.visibleWidth(entry.text) <= systemLineBudget(width))
            try renderSystemLine(arena, entry.text, width)
        else
            try renderHeaderedBody(arena, entry, width, try renderSystemBody(arena, entry.text, body_w)),
        .@"error" => try renderHeaderedBody(arena, entry, width, try renderWrappedLines(arena, tui_theme.errorBody(), entry.text, body_w)),
        .thinking => try renderHeaderedBody(arena, entry, width, try renderThinkingBody(arena, entry, body_w)),
        .user => try renderHeaderedBody(arena, entry, width, try renderUserBlock(arena, entry.text, body_w)),
        .assistant => try renderHeaderedBody(arena, entry, width, try renderAssistantBody(arena, entry, body_w)),
    };
    return allocator.dupe(u8, rendered);
}

fn renderHeaderedBody(allocator: std.mem.Allocator, entry: *const DisplayEntry, width: usize, body_inner: []const u8) ![]u8 {
    const header = try renderHeader(allocator, entry, width);
    const body = try indentBlock(allocator, body_inner, bodyIndent(width));
    if (body.len == 0) return header;
    return std.fmt.allocPrint(allocator, "{s}\n{s}", .{ header, body });
}

fn renderHeader(allocator: std.mem.Allocator, entry: *const DisplayEntry, width: usize) ![]u8 {
    const name = roleName(entry.kind);
    const label = try std.fmt.allocPrint(allocator, "{s} {s}", .{ tui_theme.roleGlyph(entry.kind), name });
    const styled_label = try tui_theme.role(entry.kind).render(allocator, label);
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    for (0..gutterFor(width)) |_| try writer.writeByte(' ');
    try writer.writeAll(styled_label);
    if (entry.live and (entry.kind == .assistant or entry.kind == .thinking)) {
        const spinner = try tui_theme.runningText().render(allocator, tui_theme.spinnerFrame(entry.anim_tick));
        try writer.writeByte(' ');
        try writer.writeAll(spinner);
        return out.toOwnedSlice();
    }
    const clock = try formatTimestamp(allocator, entry.timestamp_ms);
    if (clock.len > 0) {
        const time = try std.fmt.allocPrint(allocator, " {s} {s}", .{ tui_theme.glyph.dot, clock });
        const styled_time = try tui_theme.dim().render(allocator, time);
        try writer.writeAll(styled_time);
    }
    return out.toOwnedSlice();
}

fn systemLineBudget(width: usize) usize {
    return width -| (gutterFor(width) + 2);
}

fn renderSystemLine(allocator: std.mem.Allocator, text: []const u8, width: usize) ![]u8 {
    const clipped = try tui_text.truncateLineToWidth(allocator, text, systemLineBudget(width));
    const glyph = try tui_theme.dim().render(allocator, tui_theme.glyph.system);
    const styled = try tui_theme.systemText().render(allocator, clipped);
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    for (0..gutterFor(width)) |_| try out.writer.writeByte(' ');
    try out.writer.writeAll(glyph);
    try out.writer.writeByte(' ');
    try out.writer.writeAll(styled);
    return out.toOwnedSlice();
}

fn renderSystemBody(allocator: std.mem.Allocator, text: []const u8, width: usize) ![]u8 {
    const max_width = @max(width, 8);
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    var first = true;
    var lines = std.mem.splitScalar(u8, text, '\n');
    while (lines.next()) |line| {
        if (!first) try out.writer.writeByte('\n');
        first = false;
        try writeWrappedSystemLine(allocator, &out.writer, line, max_width);
    }
    return out.toOwnedSlice();
}

fn writeWrappedSystemLine(allocator: std.mem.Allocator, writer: *std.Io.Writer, line: []const u8, max_width: usize) !void {
    var row_width: usize = 0;
    var words = std.mem.tokenizeAny(u8, line, " \t\r");
    while (words.next()) |word| {
        const url: ?[]const u8 = if (isUrl(word)) word else null;
        var remaining = word;
        while (remaining.len > 0) {
            const sep: usize = if (row_width > 0) 1 else 0;
            var available = max_width -| (row_width + sep);
            if (row_width > 0 and tui_text.visibleWidth(remaining) > available) {
                try writer.writeByte('\n');
                row_width = 0;
                available = max_width;
            }
            const take = prefixByWidth(remaining, available);
            const chunk = remaining[0..take];
            if (row_width > 0) {
                try writer.writeByte(' ');
                row_width += 1;
            }
            try writeSystemSegment(allocator, writer, chunk, url);
            row_width += tui_text.visibleWidth(chunk);
            remaining = remaining[take..];
        }
    }
}

fn writeSystemSegment(allocator: std.mem.Allocator, writer: *std.Io.Writer, chunk: []const u8, url: ?[]const u8) !void {
    if (url) |target| {
        const styled = try tui_theme.link().render(allocator, chunk);
        defer allocator.free(styled);
        try writer.print("\x1b]8;id=oxap-{x};{s}\x1b\\{s}\x1b]8;;\x1b\\", .{ std.hash.Wyhash.hash(0, target), target, styled });
        return;
    }
    const styled = try tui_theme.systemText().render(allocator, chunk);
    defer allocator.free(styled);
    try writer.writeAll(styled);
}

fn isUrl(word: []const u8) bool {
    inline for (.{ "https://", "http://" }) |scheme| {
        if (word.len > scheme.len and std.ascii.startsWithIgnoreCase(word, scheme)) return true;
    }
    return false;
}

fn prefixByWidth(text: []const u8, max_width: usize) usize {
    var i: usize = 0;
    var used: usize = 0;
    while (i < text.len) {
        const len = std.unicode.utf8ByteSequenceLength(text[i]) catch 1;
        const end = @min(text.len, i + len);
        const codepoint: u21 = std.unicode.utf8Decode(text[i..end]) catch text[i];
        const cell_width = zz.measure.charWidth(@intCast(codepoint));
        if (i > 0 and used + cell_width > max_width) break;
        used += cell_width;
        i = end;
    }
    return i;
}

fn renderWrappedLines(allocator: std.mem.Allocator, style: zz.Style, text: []const u8, width: usize) ![]u8 {
    const plain = try renderAssistantPlain(allocator, text, @max(width, 8));
    return styleEachLine(allocator, style, plain);
}

fn renderUserBlock(allocator: std.mem.Allocator, text: []const u8, width: usize) ![]u8 {
    const budget = @max(width -| 2, 8);
    const wrapped = try renderAssistantPlain(allocator, text, budget);
    if (wrapped.len == 0) return allocator.dupe(u8, "");
    var block_w: usize = 0;
    {
        var lines = std.mem.splitScalar(u8, wrapped, '\n');
        while (lines.next()) |line| block_w = @max(block_w, tui_text.visibleWidth(line));
    }
    block_w = @min(block_w, budget);
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    var lines = std.mem.splitScalar(u8, wrapped, '\n');
    var first = true;
    while (lines.next()) |line| {
        if (!first) try writer.writeByte('\n');
        first = false;
        const padded = try std.fmt.allocPrint(allocator, " {s}{s} ", .{ line, try spaces(allocator, block_w -| tui_text.visibleWidth(line)) });
        const styled = try tui_theme.userBlock().render(allocator, padded);
        try writer.writeAll(styled);
    }
    return out.toOwnedSlice();
}

fn spaces(allocator: std.mem.Allocator, count: usize) ![]u8 {
    const buf = try allocator.alloc(u8, count);
    @memset(buf, ' ');
    return buf;
}

fn renderThinkingBody(allocator: std.mem.Allocator, entry: *const DisplayEntry, width: usize) ![]u8 {
    const plain = try renderAssistantPlain(allocator, entry.text, @max(width, 8));
    if (entry.verbosity.thinking == .quiet) {
        const note = try std.fmt.allocPrint(allocator, "{d} line{s} of thinking hidden", .{ tui_text.lineCount(plain), if (tui_text.lineCount(plain) == 1) "" else "s" });
        return allocator.dupe(u8, try tui_theme.dim().render(allocator, note));
    }
    const cap: usize = if (entry.live) max_live_thinking_rows else if (entry.verbosity.thinking == .verbose) std.math.maxInt(usize) else max_thinking_rows;
    const clipped = if (entry.live) try tailRows(allocator, plain, cap) else try headRows(allocator, plain, cap);
    return styleEachLine(allocator, tui_theme.bodyStyle(.thinking), clipped);
}

fn renderAssistantBody(allocator: std.mem.Allocator, entry: *const DisplayEntry, width: usize) ![]u8 {
    const body = try renderAssistantStyled(allocator, entry.text, @max(width, 8));
    if (!entry.live) return body;
    const caret = try tui_theme.caret().render(allocator, tui_theme.glyph.caret);
    if (body.len == 0) return allocator.dupe(u8, caret);
    return std.fmt.allocPrint(allocator, "{s}{s}", .{ body, caret });
}

fn tailRows(allocator: std.mem.Allocator, text: []const u8, max_rows: usize) ![]u8 {
    const total = tui_text.lineCount(text);
    if (total <= max_rows) return allocator.dupe(u8, text);
    var skip = total - max_rows;
    var lines = std.mem.splitScalar(u8, text, '\n');
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const marker = try std.fmt.allocPrint(allocator, "… {d} earlier lines", .{skip});
    try out.writer.writeAll(marker);
    while (lines.next()) |line| {
        if (skip > 0) {
            skip -= 1;
            continue;
        }
        try out.writer.writeByte('\n');
        try out.writer.writeAll(line);
    }
    return out.toOwnedSlice();
}

fn headRows(allocator: std.mem.Allocator, text: []const u8, max_rows: usize) ![]u8 {
    const total = tui_text.lineCount(text);
    if (total <= max_rows) return allocator.dupe(u8, text);
    var lines = std.mem.splitScalar(u8, text, '\n');
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    var written: usize = 0;
    while (lines.next()) |line| {
        if (written >= max_rows) break;
        if (written > 0) try out.writer.writeByte('\n');
        try out.writer.writeAll(line);
        written += 1;
    }
    const marker = try std.fmt.allocPrint(allocator, "\n… +{d} more lines", .{total - max_rows});
    try out.writer.writeAll(marker);
    return out.toOwnedSlice();
}

fn resultRows(level: tui_state.VerbosityLevel) usize {
    return if (level == .verbose) std.math.maxInt(usize) else max_result_rows;
}

fn renderToolSummaryWithOutput(allocator: std.mem.Allocator, entry: *const DisplayEntry, width: usize) ![]u8 {
    const row = try renderToolSummaryRow(allocator, entry, width);
    var extra: std.ArrayList(u8) = .empty;
    if (entry.verbosity.tools == .verbose and entry.args_json.len > 0 and tui_theme.toolKindForName(entry.tool_name) != .shell) {
        const args = try renderWrappedLines(allocator, tui_theme.faint(), entry.args_json, bodyWidth(width));
        try extra.appendSlice(allocator, "\n");
        try extra.appendSlice(allocator, try indentBlock(allocator, args, bodyIndent(width)));
    }
    if (entry.verbosity.output == .verbose and entry.tool_output.len > 0) {
        const output = try renderToolResult(allocator, std.mem.trimEnd(u8, entry.tool_output, "\n"), bodyWidth(width), std.math.maxInt(usize));
        try extra.appendSlice(allocator, "\n");
        try extra.appendSlice(allocator, try indentBlock(allocator, output, bodyIndent(width)));
    }
    if (extra.items.len == 0) return row;
    return std.mem.concat(allocator, u8, &.{ row, extra.items });
}

fn renderToolResult(allocator: std.mem.Allocator, text: []const u8, width: usize, max_rows: usize) ![]u8 {
    const content_width = @max(width -| 2, 8);
    const capped = try headRows(allocator, text, max_rows);
    const truncated = try tui_text.truncateLinesToWidth(allocator, capped, content_width, std.math.maxInt(usize));
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    var lines = std.mem.splitScalar(u8, truncated, '\n');
    var first = true;
    while (lines.next()) |line| {
        if (!first) try writer.writeByte('\n');
        const prefix = if (first) tui_theme.glyph.result ++ " " else "  ";
        first = false;
        const styled_prefix = try tui_theme.faint().render(allocator, prefix);
        try writer.writeAll(styled_prefix);
        if (line.len == 0) continue;
        const styled = try tui_theme.muted().render(allocator, line);
        try writer.writeAll(styled);
    }
    return out.toOwnedSlice();
}

const ToolRowStatus = enum { running, ok, failed, interrupted };

const ToolSummary = struct {
    label: []const u8,
    arg: []const u8,
    status: ToolRowStatus,
    stats: []const u8,
};

pub const ToolTitle = struct {
    label: []const u8,
    arg: []const u8,
};

pub fn toolTitle(text: []const u8) ?ToolTitle {
    const summary = parseToolSummary(text) orelse return null;
    return .{ .label = summary.label, .arg = summary.arg };
}

fn parseToolSummary(text: []const u8) ?ToolSummary {
    return parseToolSummaryAfterLabel(text, "");
}

fn parseToolSummaryAfterLabel(text: []const u8, label: []const u8) ?ToolSummary {
    if (!std.mem.startsWith(u8, text, summary_prefix)) return null;
    const rest = text[summary_prefix.len..];
    if (rest.len == 0) return null;
    const words = [_]struct { word: []const u8, status: ToolRowStatus }{
        .{ .word = "ok", .status = .ok },
        .{ .word = "failed", .status = .failed },
        .{ .word = "interrupted", .status = .interrupted },
    };
    const anchored = label.len > 0 and std.mem.startsWith(u8, rest, label);
    const search_start: usize = if (anchored) label.len else 0;
    var best: ?usize = null;
    var best_status: ToolRowStatus = .running;
    var best_len: usize = 0;
    for (words) |candidate| {
        var search: usize = search_start;
        while (std.mem.indexOfPos(u8, rest, search, candidate.word)) |pos| {
            search = pos + 1;
            if (pos == 0 or rest[pos - 1] != ' ') continue;
            const end = pos + candidate.word.len;
            if (end < rest.len and rest[end] != ' ') continue;
            const head = rest[0 .. pos - 1];
            const quoted = std.mem.indexOfScalar(u8, head, '"') != null;
            if (quoted and (head.len == 0 or head[head.len - 1] != '"')) continue;
            if (best == null or pos < best.?) {
                best = pos;
                best_status = candidate.status;
                best_len = candidate.word.len;
            }
            break;
        }
    }
    var summary = ToolSummary{ .label = rest, .arg = "", .status = .running, .stats = "" };
    var head = rest;
    if (best) |pos| {
        head = rest[0 .. pos - 1];
        summary.status = best_status;
        summary.stats = std.mem.trim(u8, rest[pos + best_len ..], " ");
    }
    if (std.mem.indexOf(u8, head, " \"")) |quote| {
        summary.label = head[0..quote];
        var arg = head[quote + 2 ..];
        if (arg.len > 0 and arg[arg.len - 1] == '"') arg = arg[0 .. arg.len - 1];
        summary.arg = arg;
    } else {
        summary.label = std.mem.trim(u8, head, " ");
    }
    return summary;
}

const ToolStats = struct {
    bytes: ?u64 = null,
    tokens: ?u64 = null,
    artifacts: ?u64 = null,
    capped: bool = false,
    detail: []const u8 = "",
};

fn parseToolStats(stats: []const u8) ToolStats {
    var parsed = ToolStats{};
    if (stats.len == 0) return parsed;
    if (numberAfter(stats, "returned=")) |n| {
        parsed.bytes = n;
    } else if (numberAfter(stats, "output=")) |n| {
        parsed.bytes = n;
    }
    parsed.tokens = numberAfter(stats, "~");
    parsed.artifacts = numberAfter(stats, "artifacts=");
    parsed.capped = std.mem.indexOf(u8, stats, "preview-capped") != null;
    if (std.mem.indexOfScalar(u8, stats, '"')) |open| {
        var detail = stats[open + 1 ..];
        if (detail.len > 0 and detail[detail.len - 1] == '"') detail = detail[0 .. detail.len - 1];
        parsed.detail = detail;
    }
    return parsed;
}

fn numberAfter(text: []const u8, marker: []const u8) ?u64 {
    const pos = std.mem.indexOf(u8, text, marker) orelse return null;
    var i = pos + marker.len;
    var value: u64 = 0;
    var digits: usize = 0;
    while (i < text.len and std.ascii.isDigit(text[i])) : (i += 1) {
        value = value *% 10 +% (text[i] - '0');
        digits += 1;
    }
    return if (digits == 0) null else value;
}

fn formatBytes(allocator: std.mem.Allocator, bytes: u64) ![]u8 {
    if (bytes >= 1024 * 1024) return std.fmt.allocPrint(allocator, "{d}.{d}MB", .{ bytes / (1024 * 1024), (bytes % (1024 * 1024)) * 10 / (1024 * 1024) });
    if (bytes >= 1024) return std.fmt.allocPrint(allocator, "{d}.{d}KB", .{ bytes / 1024, (bytes % 1024) * 10 / 1024 });
    return std.fmt.allocPrint(allocator, "{d}B", .{bytes});
}

fn renderToolStatus(allocator: std.mem.Allocator, summary: ToolSummary, anim_tick: u64, awaiting_approval: bool) ![]const u8 {
    if (awaiting_approval and summary.status == .running) {
        return tui_theme.warningText().render(allocator, tui_theme.glyph.pending ++ " awaiting approval");
    }
    const stats = parseToolStats(summary.stats);
    var plain: std.Io.Writer.Allocating = .init(allocator);
    const pw = &plain.writer;
    const glyph: []const u8 = switch (summary.status) {
        .running => tui_theme.spinnerFrame(anim_tick),
        .ok => tui_theme.glyph.check,
        .failed => tui_theme.glyph.cross,
        .interrupted => tui_theme.glyph.stop,
    };
    try pw.writeAll(glyph);
    switch (summary.status) {
        .running => try pw.writeAll(" running"),
        .ok => {},
        .failed => try pw.writeAll(" failed"),
        .interrupted => try pw.writeAll(" interrupted"),
    }
    var parts: usize = 0;
    if (stats.bytes) |bytes| {
        const formatted = try formatBytes(allocator, bytes);
        try pw.print(" {s}", .{formatted});
        parts += 1;
    }
    if (stats.tokens) |tokens| {
        try pw.print("{s}~{d} tok", .{ if (parts > 0) " " ++ tui_theme.glyph.dot ++ " " else " ", tokens });
        parts += 1;
    }
    if (stats.artifacts) |count| {
        try pw.print("{s}{d} artifact{s}", .{ if (parts > 0) " " ++ tui_theme.glyph.dot ++ " " else " ", count, if (count == 1) "" else "s" });
        parts += 1;
    } else if (stats.capped) {
        try pw.print("{s}capped", .{if (parts > 0) " " ++ tui_theme.glyph.dot ++ " " else " "});
        parts += 1;
    }
    const style = switch (summary.status) {
        .running => tui_theme.runningText(),
        .ok => tui_theme.successText(),
        .failed => tui_theme.errorText(),
        .interrupted => tui_theme.warningText(),
    };
    return style.render(allocator, plain.written());
}

fn renderToolSummaryRow(allocator: std.mem.Allocator, entry: *const DisplayEntry, width: usize) ![]u8 {
    var summary = parseToolSummaryAfterLabel(entry.text, entry.title) orelse ToolSummary{ .label = entry.text, .arg = "", .status = .running, .stats = "" };
    if (entry.tool_status) |status| summary.status = status;
    if (entry.verbosity.tools == .quiet) {
        const quiet_name = if (entry.tool_name.len > 0) entry.tool_name else summary.label;
        return (try renderToolTitleRow(allocator, entry, summary, quiet_name, if (entry.title.len > 0) entry.title else summary.label, width)).row;
    }
    const tool_name = if (entry.tool_name.len > 0) entry.tool_name else summary.label;
    const label_text = if (entry.title.len > 0) entry.title else summary.label;
    const command = try shellCommand(allocator, tool_name, entry.args_json);
    if (command.len > 0 and summary.arg.len > 0) {
        const flat = try flattenCommand(allocator, command);
        if (std.mem.eql(u8, summary.arg, flat) and std.mem.indexOfAny(u8, std.mem.trim(u8, command, " \t\r\n"), "\r\n") == null) {
            const title = try renderToolTitleRow(allocator, entry, summary, tool_name, label_text, width);
            if (title.whole_arg) return title.row;
            summary.arg = "";
        } else if (std.mem.eql(u8, summary.arg, flat) or clippedFrom(summary.arg, flat)) {
            summary.arg = "";
        }
    }
    const title = try renderToolTitleRow(allocator, entry, summary, tool_name, label_text, width);
    if (command.len == 0) return title.row;
    const block = try tui_shell_highlight.render(allocator, command, bodyWidth(width), if (entry.verbosity.tools == .verbose) std.math.maxInt(usize) else max_command_rows);
    if (block.len == 0) return title.row;
    return std.fmt.allocPrint(allocator, "{s}\n{s}", .{ title.row, try indentBlock(allocator, block, bodyIndent(width)) });
}

fn shellCommand(allocator: std.mem.Allocator, tool_name: []const u8, args_json: []const u8) ![]const u8 {
    if (args_json.len == 0 or tui_theme.toolKindForName(tool_name) != .shell) return "";
    var parsed = std.json.parseFromSlice(std.json.Value, allocator, args_json, .{}) catch return "";
    defer parsed.deinit();
    if (parsed.value != .object) return "";
    const value = parsed.value.object.get("command") orelse return "";
    if (value != .string) return "";
    return allocator.dupe(u8, value.string);
}

fn flattenCommand(allocator: std.mem.Allocator, command: []const u8) ![]u8 {
    var out: std.ArrayList(u8) = .empty;
    errdefer out.deinit(allocator);
    for (command) |c| switch (c) {
        '\n', '\r', '\t' => try out.append(allocator, ' '),
        0x00...0x08, 0x0b, 0x0c, 0x0e...0x1f, 0x7f => {},
        else => try out.append(allocator, c),
    };
    return out.toOwnedSlice(allocator);
}

fn clippedFrom(arg: []const u8, full: []const u8) bool {
    if (!std.mem.endsWith(u8, arg, "…")) return false;
    const stem = arg[0 .. arg.len - "…".len];
    return stem.len > 0 and std.mem.startsWith(u8, full, stem);
}

const TitleRow = struct {
    row: []u8,
    whole_arg: bool,
};

fn renderToolTitleRow(allocator: std.mem.Allocator, entry: *const DisplayEntry, summary: ToolSummary, tool_name: []const u8, label_text: []const u8, width: usize) !TitleRow {
    const status = try renderToolStatus(allocator, summary, entry.anim_tick, entry.awaiting_approval);
    const status_width = tui_text.visibleWidth(status);
    const glyph = try tui_theme.toolRole(tool_name).render(allocator, tui_theme.glyph.tool);
    const gutter = gutterFor(width);
    const label_budget = width -| (gutter + 2 + 2 + status_width);
    const fitted_label = if (tui_text.visibleWidth(label_text) > label_budget) try tui_text.truncateLineToWidth(allocator, label_text, label_budget) else label_text;
    const label = try tui_theme.toolRole(tool_name).render(allocator, fitted_label);
    const label_width = tui_text.visibleWidth(fitted_label);

    const available = width -| (gutter + 2 + label_width + 2 + status_width + 2);
    var arg_text: []const u8 = "";
    if (summary.arg.len > 0 and available >= 4) {
        arg_text = try tui_text.truncateLineToWidth(allocator, summary.arg, available);
    }
    const styled_arg = try tui_theme.soft().render(allocator, arg_text);

    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    for (0..gutter) |_| try writer.writeByte(' ');
    try writer.writeAll(glyph);
    try writer.writeByte(' ');
    try writer.writeAll(label);
    var used = gutter + 2 + label_width;
    if (arg_text.len > 0) {
        try writer.writeAll("  ");
        try writer.writeAll(styled_arg);
        used += 2 + tui_text.visibleWidth(arg_text);
    }
    if (used + 2 + status_width <= width) {
        const pad = width - used - status_width - 1;
        for (0..pad) |_| try writer.writeByte(' ');
        try writer.writeAll(status);
    } else {
        try writer.writeAll("  ");
        try writer.writeAll(status);
    }
    return .{ .row = try out.toOwnedSlice(), .whole_arg = summary.arg.len > 0 and std.mem.eql(u8, arg_text, summary.arg) };
}

fn renderWelcome(allocator: std.mem.Allocator, text: []const u8, width: usize) ![]u8 {
    const box_width = @min(width -| gutter_left, chat_max_column + 4);
    const inner_width = box_width -| 4;
    var body: std.Io.Writer.Allocating = .init(allocator);
    const writer = &body.writer;
    var lines = std.mem.splitScalar(u8, text, '\n');
    var first = true;
    var title_seen = false;
    while (lines.next()) |raw_line| {
        const line = std.mem.trimEnd(u8, raw_line, " \r");
        if (line.len == 0) continue;
        if (!first) try writer.writeByte('\n');
        first = false;
        if (!title_seen) {
            title_seen = true;
            const title = try std.fmt.allocPrint(allocator, "{s} {s}", .{ tui_theme.glyph.welcome, line });
            try writer.writeAll(try tui_theme.accentStrong().render(allocator, title));
            continue;
        }
        if (std.mem.indexOf(u8, line, ": ")) |colon| {
            const key = line[0..colon];
            const value = std.mem.trim(u8, line[colon + 2 ..], " ");
            if (std.mem.eql(u8, key, "tips")) {
                try writer.writeByte('\n');
                const clipped = try tui_text.truncateLineToWidth(allocator, value, inner_width);
                try writer.writeAll(try tui_theme.keyHint().render(allocator, clipped));
                continue;
            }
            const padded_key = try std.fmt.allocPrint(allocator, "{s: <7}", .{key});
            const clipped = try tui_text.truncateLineToWidth(allocator, value, inner_width -| 8);
            try writer.writeAll(try tui_theme.dim().render(allocator, padded_key));
            try writer.writeByte(' ');
            try writer.writeAll(try tui_theme.soft().render(allocator, clipped));
            continue;
        }
        const clipped = try tui_text.truncateLineToWidth(allocator, line, inner_width);
        try writer.writeAll(try tui_theme.soft().render(allocator, clipped));
    }
    const boxed = try tui_theme.titledPanel(allocator, body.written(), .{ .width = box_width, .border = tui_theme.palette.accent_dim });
    return indentBlock(allocator, boxed, gutter_left);
}

fn indentBlock(allocator: std.mem.Allocator, text: []const u8, count: usize) ![]u8 {
    if (count == 0 or text.len == 0) return allocator.dupe(u8, text);

    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    var lines = std.mem.splitScalar(u8, text, '\n');
    var first = true;
    while (lines.next()) |line| {
        if (!first) try writer.writeByte('\n');
        first = false;
        if (line.len == 0) continue;
        try writeSpaces(writer, count);
        try writer.writeAll(line);
    }
    return out.toOwnedSlice();
}

pub fn renderAssistantPlain(allocator: std.mem.Allocator, text: []const u8, width: usize) ![]u8 {
    return renderAssistantText(allocator, text, width, false);
}

fn renderAssistantStyled(allocator: std.mem.Allocator, text: []const u8, width: usize) ![]u8 {
    return renderAssistantText(allocator, text, width, true);
}

const BlockKind = enum { plain, heading, bullet, numbered, quote };

const BlockPrefix = struct {
    kind: BlockKind = .plain,
    content_start: usize = 0,
    marker: []const u8 = "",
    indent: usize = 0,
};

fn detectBlock(line: []const u8) BlockPrefix {
    const ind = lineIndent(line);
    if (ind.width > 3) return .{};
    const rest = line[ind.start..];
    if (rest.len >= 2 and rest[0] == '#') {
        var hashes: usize = 0;
        while (hashes < rest.len and rest[hashes] == '#') hashes += 1;
        if (hashes <= 6 and hashes < rest.len and rest[hashes] == ' ') {
            return .{ .kind = .heading, .content_start = ind.start + hashes + 1, .indent = ind.width };
        }
    }
    if (rest.len >= 2 and (rest[0] == '-' or rest[0] == '*' or rest[0] == '+') and rest[1] == ' ') {
        return .{ .kind = .bullet, .content_start = ind.start + 2, .marker = tui_theme.glyph.bullet, .indent = ind.width };
    }
    if (rest.len >= 2 and rest[0] == '>' and (rest[1] == ' ' or rest.len == 1)) {
        return .{ .kind = .quote, .content_start = ind.start + 2, .marker = tui_theme.glyph.quote_bar, .indent = ind.width };
    }
    var digits: usize = 0;
    while (digits < rest.len and digits < 4 and std.ascii.isDigit(rest[digits])) digits += 1;
    if (digits > 0 and digits + 1 < rest.len and (rest[digits] == '.' or rest[digits] == ')') and rest[digits + 1] == ' ') {
        return .{ .kind = .numbered, .content_start = ind.start + digits + 2, .marker = rest[0 .. digits + 1], .indent = ind.width };
    }
    return .{};
}

fn renderAssistantText(allocator: std.mem.Allocator, text: []const u8, width: usize, styled: bool) ![]u8 {
    const code_width = width -| 2;
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    var in_fence = false;
    var fence_char: u8 = 0;
    var fence_len: usize = 0;
    var first_line = true;
    var lines = std.mem.splitScalar(u8, text, '\n');
    while (lines.next()) |line| {
        if (!in_fence) {
            if (fenceMarker(line)) |marker| {
                in_fence = true;
                fence_char = marker.char;
                fence_len = marker.len;
                if (styled and marker.info.len > 0) {
                    if (!first_line) try writer.writeByte('\n');
                    first_line = false;
                    try writeCodeTag(allocator, writer, marker.info, code_width);
                }
                continue;
            }
        } else if (isFenceClose(line, fence_char, fence_len)) {
            in_fence = false;
            continue;
        }
        if (!first_line) try writer.writeByte('\n');
        first_line = false;
        if (!in_fence) {
            if (styled and std.mem.indexOfScalar(u8, line, '|') != null) {
                if (lines.peek()) |next| {
                    if (try tableAlignments(allocator, next, line)) |aligns| {
                        defer allocator.free(aligns);
                        _ = lines.next();
                        var body = std.ArrayList([]const u8).empty;
                        defer body.deinit(allocator);
                        while (lines.peek()) |row| {
                            if (std.mem.trim(u8, row, " \t\r").len == 0 or std.mem.indexOfScalar(u8, row, '|') == null) break;
                            try body.append(allocator, row);
                            _ = lines.next();
                        }
                        try writeTable(allocator, writer, line, aligns, body.items, width);
                        continue;
                    }
                }
            }
            if (styled) {
                try writeStyledProseLine(allocator, writer, line, width);
            } else {
                try wrapPlainLine(allocator, writer, line, width, false);
            }
            continue;
        }
        const cleaned = try stripControls(allocator, line);
        defer allocator.free(cleaned);
        const expanded = try expandTabs(allocator, cleaned);
        defer allocator.free(expanded);
        const clipped = try tui_text.truncateLineToWidth(allocator, expanded, code_width);
        defer allocator.free(clipped);
        if (!styled) {
            if (clipped.len == 0) continue;
            try writer.writeAll("  ");
            const dimmed = try tui_theme.dim().render(allocator, clipped);
            defer allocator.free(dimmed);
            try writer.writeAll(dimmed);
            continue;
        }
        try writer.writeAll("  ");
        const padded = try std.fmt.allocPrint(allocator, "{s}{s}", .{ clipped, try spaces(allocator, code_width -| tui_text.visibleWidth(clipped)) });
        defer allocator.free(padded);
        const block = try tui_theme.codeBlock().render(allocator, padded);
        defer allocator.free(block);
        try writer.writeAll(block);
    }
    return out.toOwnedSlice();
}

const TableAlign = enum { left, center, right };

const table_gap = " \u{2502} ";
const table_gap_width: usize = 3;
const table_min_cell: usize = 3;

fn tableRowParts(line: []const u8) []const u8 {
    var row = std.mem.trim(u8, line, " \t\r");
    if (row.len > 0 and row[0] == '|') row = row[1..];
    if (row.len > 0 and row[row.len - 1] == '|' and !(row.len > 1 and row[row.len - 2] == '\\')) row = row[0 .. row.len - 1];
    return row;
}

fn tableCellCount(line: []const u8) usize {
    const row = tableRowParts(line);
    var count: usize = 1;
    var i: usize = 0;
    while (i < row.len) : (i += 1) {
        if (row[i] == '\\') {
            i += 1;
            continue;
        }
        if (row[i] == '|') count += 1;
    }
    return count;
}

fn tableAlignments(allocator: std.mem.Allocator, separator: []const u8, header: []const u8) !?[]TableAlign {
    if (std.mem.indexOfScalar(u8, separator, '|') == null) return null;
    const columns = tableCellCount(header);
    if (tableCellCount(separator) != columns) return null;
    const aligns = try allocator.alloc(TableAlign, columns);
    errdefer allocator.free(aligns);
    var parts = std.mem.splitScalar(u8, tableRowParts(separator), '|');
    var index: usize = 0;
    while (parts.next()) |raw| : (index += 1) {
        const part = std.mem.trim(u8, raw, " \t");
        const left = part.len > 0 and part[0] == ':';
        const right = part.len > 0 and part[part.len - 1] == ':';
        const dashes = part[@intFromBool(left) .. part.len - @intFromBool(right and part.len > 1)];
        if (dashes.len == 0) {
            allocator.free(aligns);
            return null;
        }
        for (dashes) |c| if (c != '-') {
            allocator.free(aligns);
            return null;
        };
        aligns[index] = if (left and right) .center else if (right) .right else .left;
    }
    return aligns;
}

fn tableCells(allocator: std.mem.Allocator, line: []const u8, columns: usize) ![]const []const u8 {
    const cells = try allocator.alloc([]const u8, columns);
    @memset(cells, "");
    const row = tableRowParts(line);
    var index: usize = 0;
    var cell = std.ArrayList(u8).empty;
    var i: usize = 0;
    while (i <= row.len) : (i += 1) {
        if (i == row.len or row[i] == '|') {
            if (index < columns) cells[index] = std.mem.trim(u8, try cell.toOwnedSlice(allocator), " \t");
            index += 1;
            cell = .empty;
            continue;
        }
        if (row[i] == '\\' and i + 1 < row.len and row[i + 1] == '|') {
            try cell.append(allocator, '|');
            i += 1;
            continue;
        }
        try cell.append(allocator, row[i]);
    }
    return cells;
}

fn styledCell(allocator: std.mem.Allocator, text: []const u8, style: zz.Style, links: *LinkCursor) ![]const u8 {
    var out: std.Io.Writer.Allocating = .init(allocator);
    try writeInlineStyled(allocator, &out.writer, text, style, links);
    return out.written();
}

fn fitTableColumns(widths: []usize, budget: usize) void {
    var total: usize = 0;
    for (widths) |w| total += w;
    while (total > budget) {
        var widest: usize = 0;
        for (widths, 0..) |w, c| {
            if (w > widths[widest]) widest = c;
        }
        if (widths[widest] <= table_min_cell) return;
        widths[widest] -= 1;
        total -= 1;
    }
}

fn writeTable(allocator: std.mem.Allocator, writer: *std.Io.Writer, header: []const u8, aligns: []const TableAlign, body: []const []const u8, width: usize) !void {
    var arena_state = std.heap.ArenaAllocator.init(allocator);
    defer arena_state.deinit();
    const arena = arena_state.allocator();
    const columns = aligns.len;
    const budget = width -| table_gap_width * (columns - 1);
    if (budget < table_min_cell * columns) {
        try writeStyledProseLine(allocator, writer, header, width);
        for (body) |line| {
            try writer.writeByte('\n');
            try writeStyledProseLine(allocator, writer, line, width);
        }
        return;
    }

    const rows = try arena.alloc([]const []const u8, body.len + 1);
    rows[0] = try tableCells(arena, header, columns);
    for (body, 0..) |line, i| rows[i + 1] = try tableCells(arena, line, columns);
    const links = try arena.alloc([]const ?[]const u8, (body.len + 1) * columns);
    for (rows, 0..) |cells, r| {
        for (cells, 0..) |cell, c| {
            const clean = try expandTabs(arena, try stripControls(arena, cell));
            var urls = std.ArrayList(?[]const u8).empty;
            @constCast(cells)[c] = try extractLinks(arena, clean, &urls);
            links[r * columns + c] = urls.items;
        }
    }

    const widths = try arena.alloc(usize, columns);
    @memset(widths, 1);
    for (rows, 0..) |cells, r| {
        const style = if (r == 0) tui_theme.base().bold(true) else tui_theme.base();
        for (cells, 0..) |cell, c| {
            var cursor = LinkCursor{ .urls = links[r * columns + c] };
            widths[c] = @max(widths[c], tui_text.visibleWidth(try styledCell(arena, cell, style, &cursor)));
        }
    }
    fitTableColumns(widths, budget);

    const gap = try tui_theme.dim().render(arena, table_gap);
    for (rows, 0..) |cells, r| {
        if (r > 0) try writer.writeByte('\n');
        const style = if (r == 0) tui_theme.base().bold(true) else tui_theme.base();
        const wrapped = try arena.alloc([]const []const u8, columns);
        const cursors = try arena.alloc(LinkCursor, columns);
        for (cursors, 0..) |*cursor, c| cursor.* = .{ .urls = links[r * columns + c] };
        var height: usize = 1;
        for (cells, 0..) |cell, c| {
            var probe = cursors[c];
            if (tui_text.visibleWidth(try styledCell(arena, cell, style, &probe)) <= widths[c]) {
                const whole = try arena.alloc([]const u8, 1);
                whole[0] = cell;
                wrapped[c] = whole;
                continue;
            }
            var out: std.Io.Writer.Allocating = .init(arena);
            try wrapPlainLine(arena, &out.writer, cell, widths[c], true);
            var parts = std.ArrayList([]const u8).empty;
            var split = std.mem.splitScalar(u8, out.written(), '\n');
            while (split.next()) |part| try parts.append(arena, part);
            wrapped[c] = parts.items;
            height = @max(height, parts.items.len);
        }
        for (0..height) |line_index| {
            if (line_index > 0) try writer.writeByte('\n');
            for (wrapped, 0..) |parts, c| {
                if (c > 0) try writer.writeAll(gap);
                const text = if (line_index < parts.len) try styledCell(arena, parts[line_index], style, &cursors[c]) else "";
                const room = widths[c] -| tui_text.visibleWidth(text);
                const last = c + 1 == columns;
                const before: usize = switch (aligns[c]) {
                    .left => 0,
                    .right => room,
                    .center => room / 2,
                };
                try writeSpaces(writer, before);
                try writer.writeAll(text);
                if (!last) try writeSpaces(writer, room - before);
            }
        }
        if (r == 0) {
            try writer.writeByte('\n');
            var rule = std.ArrayList(u8).empty;
            for (widths, 0..) |w, c| {
                if (c > 0) try rule.appendSlice(arena, "\u{2500}\u{253c}\u{2500}");
                for (0..w) |_| try rule.appendSlice(arena, "\u{2500}");
            }
            try writer.writeAll(try tui_theme.dim().render(arena, rule.items));
        }
    }
}

fn writeCodeTag(allocator: std.mem.Allocator, writer: *std.Io.Writer, info: []const u8, code_width: usize) !void {
    const clipped = try tui_text.truncateLineToWidth(allocator, info, code_width -| 2);
    defer allocator.free(clipped);
    const padded = try std.fmt.allocPrint(allocator, " {s}{s} ", .{ clipped, try spaces(allocator, code_width -| (tui_text.visibleWidth(clipped) + 2)) });
    defer allocator.free(padded);
    const tag = try tui_theme.codeTag().render(allocator, padded);
    defer allocator.free(tag);
    try writer.writeAll("  ");
    try writer.writeAll(tag);
}

fn isThematicBreak(line: []const u8) bool {
    const ind = lineIndent(line);
    if (ind.width > 3) return false;
    const rest = std.mem.trimEnd(u8, line[ind.start..], " \t\r");
    if (rest.len == 0) return false;
    const mark = rest[0];
    if (mark != '-' and mark != '*' and mark != '_') return false;
    var count: usize = 0;
    for (rest) |c| {
        if (c == mark) {
            count += 1;
        } else if (c != ' ' and c != '\t') {
            return false;
        }
    }
    return count >= 3;
}

fn writeThematicBreak(allocator: std.mem.Allocator, writer: *std.Io.Writer, width: usize) !void {
    var rule = std.ArrayList(u8).empty;
    defer rule.deinit(allocator);
    for (0..width) |_| try rule.appendSlice(allocator, "\u{2500}");
    const styled = try tui_theme.dim().render(allocator, rule.items);
    defer allocator.free(styled);
    try writer.writeAll(styled);
}

const link_open = "\u{E000}";
const link_close = "\u{E001}";
const link_escape = "\u{E002}";

const LinkCursor = struct {
    urls: []const ?[]const u8 = &.{},
    next: usize = 0,
    active: ?usize = null,
};

const LinkMatch = struct { label: []const u8, target: []const u8, end: usize };

fn matchLink(text: []const u8, open: usize) ?LinkMatch {
    const label_end = std.mem.indexOfScalarPos(u8, text, open + 1, ']') orelse return null;
    if (label_end == open + 1 or label_end + 1 >= text.len or text[label_end + 1] != '(') return null;
    const target_end = closingParen(text, label_end + 2) orelse return null;
    const inside = std.mem.trim(u8, text[label_end + 2 .. target_end], " ");
    const target_len = std.mem.indexOfAny(u8, inside, " \t") orelse inside.len;
    const title = std.mem.trim(u8, inside[target_len..], " \t");
    if (target_len == 0 or !isLinkTitle(title)) return null;
    return .{ .label = text[open + 1 .. label_end], .target = inside[0..target_len], .end = target_end + 1 };
}

fn closingParen(text: []const u8, from: usize) ?usize {
    var depth: usize = 0;
    var i = from;
    while (i < text.len) : (i += 1) {
        switch (text[i]) {
            '(' => depth += 1,
            ')' => {
                if (depth == 0) return i;
                depth -= 1;
            },
            else => {},
        }
    }
    return null;
}

fn isLinkTitle(title: []const u8) bool {
    if (title.len == 0) return true;
    if (title.len < 2) return false;
    const quote = title[0];
    return (quote == '"' or quote == '\'') and title[title.len - 1] == quote;
}

fn safeLinkTarget(target: []const u8) ?[]const u8 {
    if (!isUrl(target)) return null;
    for (target) |c| {
        if (c <= 0x20 or c >= 0x7f) return null;
    }
    return target;
}

fn nextLinkBoundary(text: []const u8, from: usize) ?usize {
    var i = from;
    while (i < text.len) {
        if (std.mem.startsWith(u8, text[i..], link_escape)) {
            const next_i = i + link_escape.len;
            const next_len = std.unicode.utf8ByteSequenceLength(text[next_i]) catch 1;
            i = @min(next_i + next_len, text.len);
            continue;
        }
        if (isLinkMarkerAt(text, i)) return i;
        i += 1;
    }
    return null;
}

fn isLinkMarkerAt(text: []const u8, i: usize) bool {
    return std.mem.startsWith(u8, text[i..], link_open) or std.mem.startsWith(u8, text[i..], link_close);
}

fn appendEscaped(allocator: std.mem.Allocator, out: *std.ArrayList(u8), text: []const u8) !void {
    var i: usize = 0;
    while (i < text.len) {
        if (isLinkMarkerAt(text, i) or std.mem.startsWith(u8, text[i..], link_escape)) {
            try out.appendSlice(allocator, link_escape);
            try out.appendSlice(allocator, text[i .. i + link_open.len]);
            i += link_open.len;
            continue;
        }
        try out.append(allocator, text[i]);
        i += 1;
    }
}

fn extractLinks(allocator: std.mem.Allocator, text: []const u8, urls: *std.ArrayList(?[]const u8)) ![]const u8 {
    if (std.mem.indexOfAny(u8, text, "[<") == null and std.mem.indexOf(u8, text, link_open) == null and std.mem.indexOf(u8, text, link_close) == null and std.mem.indexOf(u8, text, link_escape) == null) return text;
    var out = std.ArrayList(u8).empty;
    errdefer out.deinit(allocator);
    var i: usize = 0;
    while (i < text.len) {
        if (isLinkMarkerAt(text, i) or std.mem.startsWith(u8, text[i..], link_escape)) {
            try out.appendSlice(allocator, link_escape);
            try out.appendSlice(allocator, text[i .. i + link_open.len]);
            i += link_open.len;
            continue;
        }
        if (text[i] == '`') {
            var run: usize = 0;
            while (i + run < text.len and text[i + run] == '`') run += 1;
            const end = if (findCodeClose(text, i + run, run)) |close| close + run else i + run;
            try appendEscaped(allocator, &out, text[i..end]);
            i = end;
            continue;
        }
        if (text[i] == '[' and !(i > 0 and text[i - 1] == '!')) {
            if (matchLink(text, i)) |link| {
                try out.appendSlice(allocator, link_open);
                try appendEscaped(allocator, &out, link.label);
                try out.appendSlice(allocator, link_close);
                try urls.append(allocator, safeLinkTarget(link.target));
                i = link.end;
                continue;
            }
        }
        if (text[i] == '<') {
            if (std.mem.indexOfScalarPos(u8, text, i + 1, '>')) |close| {
                if (safeLinkTarget(text[i + 1 .. close])) |target| {
                    try out.appendSlice(allocator, link_open);
                    try out.appendSlice(allocator, target);
                    try out.appendSlice(allocator, link_close);
                    try urls.append(allocator, target);
                    i = close + 1;
                    continue;
                }
            }
        }
        try out.append(allocator, text[i]);
        i += 1;
    }
    return out.toOwnedSlice(allocator);
}

fn writeStyledProseLine(allocator: std.mem.Allocator, writer: *std.Io.Writer, line: []const u8, width: usize) !void {
    if (isThematicBreak(line)) return writeThematicBreak(allocator, writer, width);
    const block = detectBlock(line);
    var urls = std.ArrayList(?[]const u8).empty;
    defer urls.deinit(allocator);
    const linked = try extractLinks(allocator, line[block.content_start..], &urls);
    defer if (linked.ptr != line[block.content_start..].ptr) allocator.free(linked);
    const content = linked;
    var links = LinkCursor{ .urls = urls.items };
    const marker_width = if (block.marker.len > 0) tui_text.visibleWidth(block.marker) + 1 else 0;
    const hang = block.indent + marker_width;
    const wrap_width = @max(width -| hang, 8);

    var wrapped: std.Io.Writer.Allocating = .init(allocator);
    defer wrapped.deinit();
    try wrapPlainLine(allocator, &wrapped.writer, content, wrap_width, true);

    const row_style = switch (block.kind) {
        .heading => tui_theme.heading(),
        .quote => tui_theme.quote(),
        else => tui_theme.base(),
    };
    var rows = std.mem.splitScalar(u8, wrapped.written(), '\n');
    var first = true;
    while (rows.next()) |row| {
        if (!first) try writer.writeByte('\n');
        if (block.indent > 0) try writeSpaces(writer, block.indent);
        if (block.marker.len > 0) {
            if (first) {
                const marker_style = if (block.kind == .quote) tui_theme.dim() else tui_theme.accentText();
                const marker = try marker_style.render(allocator, block.marker);
                defer allocator.free(marker);
                try writer.writeAll(marker);
                try writer.writeByte(' ');
            } else {
                try writeSpaces(writer, marker_width);
            }
        }
        first = false;
        try writeInlineStyled(allocator, writer, row, row_style, &links);
    }
}

fn writeInlineStyled(allocator: std.mem.Allocator, writer: *std.Io.Writer, row: []const u8, base_style: zz.Style, links: *LinkCursor) !void {
    var literal = std.ArrayList(u8).empty;
    defer literal.deinit(allocator);
    var i: usize = 0;
    while (i < row.len) {
        if (std.mem.startsWith(u8, row[i..], link_escape) and i + link_escape.len < row.len) {
            const next_i = i + link_escape.len;
            const next_len = std.unicode.utf8ByteSequenceLength(row[next_i]) catch 1;
            if (next_i + next_len > row.len) break;
            try literal.appendSlice(allocator, row[next_i .. next_i + next_len]);
            i = next_i + next_len;
            continue;
        }
        const opens = std.mem.startsWith(u8, row[i..], link_open);
        if (opens or std.mem.startsWith(u8, row[i..], link_close)) {
            try flushLiteral(allocator, writer, literal.items, base_style, links);
            literal.clearRetainingCapacity();
            if (opens) {
                links.active = links.next;
                links.next += 1;
            } else {
                links.active = null;
            }
            i += link_open.len;
            continue;
        }
        if (row[i] == '`') {
            var run: usize = 0;
            while (i + run < row.len and row[i + run] == '`') run += 1;
            const bound = nextLinkBoundary(row, i + run) orelse row.len;
            if (findCodeClose(row[0..bound], i + run, run)) |close| {
                try flushLiteral(allocator, writer, literal.items, base_style, links);
                literal.clearRetainingCapacity();
                const inner = std.mem.trim(u8, row[i + run .. close], " ");
                if (inner.len > 0) {
                    const decoded = try decodeEscapes(allocator, inner);
                    defer if (decoded.ptr != inner.ptr) allocator.free(decoded);
                    try flushLinked(allocator, writer, decoded, tui_theme.inlineCode(), links);
                }
                i = close + run;
                continue;
            }
            try literal.appendSlice(allocator, row[i .. i + run]);
            i += run;
            continue;
        }
        if (matchEmphasis(row, i)) |span| {
            try flushLiteral(allocator, writer, literal.items, base_style, links);
            literal.clearRetainingCapacity();
            const inner = row[i + span.marker_len .. span.close];
            const style = if (span.strong) base_style.bold(true) else base_style.italic(true);
            var inner_out: std.Io.Writer.Allocating = .init(allocator);
            defer inner_out.deinit();
            try writeInlineStyled(allocator, &inner_out.writer, inner, style, links);
            try writer.writeAll(inner_out.written());
            i = span.close + span.marker_len;
            continue;
        }
        try literal.append(allocator, row[i]);
        i += 1;
    }
    try flushLiteral(allocator, writer, literal.items, base_style, links);
}

fn flushLiteral(allocator: std.mem.Allocator, writer: *std.Io.Writer, text: []const u8, base_style: zz.Style, links: *LinkCursor) !void {
    try flushLinked(allocator, writer, text, base_style, links);
}

fn flushLinked(allocator: std.mem.Allocator, writer: *std.Io.Writer, text: []const u8, base_style: zz.Style, links: *LinkCursor) !void {
    if (text.len == 0) return;
    const index = links.active orelse {
        const styled = try base_style.render(allocator, text);
        defer allocator.free(styled);
        try writer.writeAll(styled);
        return;
    };
    const styled = try tui_theme.link().inherit(base_style).render(allocator, text);
    defer allocator.free(styled);
    const target = if (index < links.urls.len) links.urls[index] else null;
    if (target) |url| {
        try writer.print("\x1b]8;id=oxap-{x};{s}\x1b\\{s}\x1b]8;;\x1b\\", .{ std.hash.Wyhash.hash(0, url), url, styled });
    } else {
        try writer.writeAll(styled);
    }
}

fn decodeEscapes(allocator: std.mem.Allocator, text: []const u8) ![]const u8 {
    if (std.mem.indexOf(u8, text, link_escape) == null) return text;
    var out = std.ArrayList(u8).empty;
    errdefer out.deinit(allocator);
    var i: usize = 0;
    while (i < text.len) {
        if (std.mem.startsWith(u8, text[i..], link_escape)) {
            const next_i = i + link_escape.len;
            const next_len = std.unicode.utf8ByteSequenceLength(text[next_i]) catch 1;
            if (next_i + next_len > text.len) break;
            try out.appendSlice(allocator, text[next_i .. next_i + next_len]);
            i = next_i + next_len;
            continue;
        }
        try out.append(allocator, text[i]);
        i += 1;
    }
    return out.toOwnedSlice(allocator);
}

fn findCodeClose(row: []const u8, from: usize, run: usize) ?usize {
    var i = from;
    while (i < row.len) {
        if (row[i] != '`') {
            i += 1;
            continue;
        }
        var count: usize = 0;
        while (i + count < row.len and row[i + count] == '`') count += 1;
        if (count == run) return i;
        i += count;
    }
    return null;
}

const EmphasisSpan = struct {
    marker_len: usize,
    close: usize,
    strong: bool,
};

fn matchEmphasis(row: []const u8, i: usize) ?EmphasisSpan {
    const c = row[i];
    if (c != '*' and c != '_') return null;
    const strong = i + 1 < row.len and row[i + 1] == c;
    const marker_len: usize = if (strong) 2 else 1;
    const content_start = i + marker_len;
    if (content_start >= row.len or row[content_start] == ' ' or row[content_start] == c) return null;
    if (wordCharBefore(row, i)) return null;
    var j = content_start;
    while (j < row.len) : (j += 1) {
        if (row[j] != c) continue;
        if (strong and (j + 1 >= row.len or row[j + 1] != c)) continue;
        if (row[j - 1] == ' ') continue;
        const after = j + marker_len;
        if (wordCharAt(row, after)) continue;
        if (j == content_start) return null;
        return .{ .marker_len = marker_len, .close = j, .strong = strong };
    }
    return null;
}

fn wordCharBefore(row: []const u8, i: usize) bool {
    if (i == 0) return false;
    if (i >= link_open.len and isLinkMarkerAt(row, i - link_open.len)) return false;
    return isWordChar(row[i - 1]);
}

fn wordCharAt(row: []const u8, i: usize) bool {
    if (i >= row.len or isLinkMarkerAt(row, i)) return false;
    return isWordChar(row[i]);
}

fn isWordChar(c: u8) bool {
    return std.ascii.isAlphanumeric(c) or c >= 0x80;
}

const FenceMarker = struct { char: u8, len: usize, info: []const u8 = "" };

const LineIndent = struct { width: usize, start: usize };

fn lineIndent(line: []const u8) LineIndent {
    var width: usize = 0;
    var i: usize = 0;
    while (i < line.len) : (i += 1) {
        const c = line[i];
        if (c == ' ') {
            width += 1;
        } else if (c == '\t') {
            width = (width / 4 + 1) * 4;
        } else if (c != '\r') {
            break;
        }
    }
    return .{ .width = width, .start = i };
}

fn fenceMarker(line: []const u8) ?FenceMarker {
    const ind = lineIndent(line);
    if (ind.width > 3) return null;
    const rest = line[ind.start..];
    if (rest.len < 3 or (rest[0] != '`' and rest[0] != '~')) return null;
    var n: usize = 0;
    while (n < rest.len and rest[n] == rest[0]) n += 1;
    if (n < 3) return null;
    if (rest[0] == '`' and std.mem.indexOfScalar(u8, rest[n..], '`') != null) return null;
    return .{ .char = rest[0], .len = n, .info = std.mem.trim(u8, rest[n..], " \t\r") };
}

fn isFenceClose(line: []const u8, open_char: u8, open_len: usize) bool {
    const ind = lineIndent(line);
    if (ind.width > 3) return false;
    const trimmed = std.mem.trim(u8, line[ind.start..], " \t\r");
    if (trimmed.len < open_len or trimmed[0] != open_char) return false;
    var n: usize = 0;
    while (n < trimmed.len and trimmed[n] == open_char) n += 1;
    return n == trimmed.len;
}

fn flushWrapRow(writer: *std.Io.Writer, buf: *std.ArrayList(u8), col: *usize, pending_newline: *bool, pad_from: *?usize, encoded: bool) !void {
    var split = std.mem.lastIndexOfScalar(u8, buf.items, ' ') orelse lastCharStart(buf.items);
    if (pad_from.*) |pf| {
        if (split >= pf) split = lastCharStart(buf.items);
    }
    if (std.mem.trim(u8, buf.items[0..split], " ").len == 0) split = lastCharStart(buf.items);
    if (encoded) split = keepEscapeAtomic(buf.items, split);
    if (pending_newline.*) {
        try writer.writeByte('\n');
        pending_newline.* = false;
    }
    try writer.writeAll(buf.items[0..split]);
    const tail_start = if (buf.items[split] == ' ') split + 1 else split;
    const tail_len = buf.items.len - tail_start;
    std.mem.copyForwards(u8, buf.items[0..tail_len], buf.items[tail_start..]);
    buf.shrinkRetainingCapacity(tail_len);
    col.* = if (encoded) escapedVisibleWidth(buf.items) else tui_text.visibleWidth(buf.items);
    if (tail_len > 0) {
        try writer.writeByte('\n');
    } else {
        pending_newline.* = true;
    }
    pad_from.* = null;
}

fn wrapPlainLine(allocator: std.mem.Allocator, writer: *std.Io.Writer, line: []const u8, max_width: usize, encoded: bool) !void {
    if (max_width == 0 or line.len == 0) {
        try writer.writeAll(line);
        return;
    }
    var buf = std.ArrayList(u8).empty;
    defer buf.deinit(allocator);
    var col: usize = 0;
    var pending_newline = false;
    var pad_from: ?usize = null;
    var i: usize = 0;
    while (i < line.len) {
        const c = line[i];
        if (c == 0x1b) {
            skipAnsiSequence(line, &i);
            continue;
        }
        if ((c < 0x20 and c != '\t') or c == 0x7f) {
            i += 1;
            continue;
        }
        if (c == '\t') {
            i += 1;
            pad_from = buf.items.len;
            var pad = tab_width - (col % tab_width);
            while (pad > 0) {
                if (col >= max_width) {
                    if (pending_newline) {
                        try writer.writeByte('\n');
                        pending_newline = false;
                    }
                    try writer.writeAll(buf.items);
                    try writer.writeByte('\n');
                    buf.clearRetainingCapacity();
                    col = 0;
                    pad_from = 0;
                }
                const avail = max_width - col;
                if (pad <= avail) {
                    try buf.appendNTimes(allocator, ' ', pad);
                    col += pad;
                    pad = 0;
                } else {
                    try buf.appendNTimes(allocator, ' ', avail);
                    col += avail;
                    pad -= avail;
                }
            }
            continue;
        }
        if (c == ' ') {
            try buf.append(allocator, ' ');
            col += 1;
            i += 1;
            pad_from = null;
        } else if (encoded and std.mem.startsWith(u8, line[i..], link_escape) and i + link_escape.len < line.len) {
            const inner_i = i + link_escape.len;
            const inner_len = std.unicode.utf8ByteSequenceLength(line[inner_i]) catch 1;
            if (inner_i + inner_len > line.len) break;
            const inner_cp = std.unicode.utf8Decode(line[inner_i .. inner_i + inner_len]) catch {
                i += link_escape.len;
                continue;
            };
            try buf.appendSlice(allocator, line[i .. inner_i + inner_len]);
            col += zz.measure.charWidth(@intCast(inner_cp));
            i = inner_i + inner_len;
        } else {
            const len = std.unicode.utf8ByteSequenceLength(c) catch 1;
            if (i + len > line.len) break;
            const codepoint = std.unicode.utf8Decode(line[i .. i + len]) catch {
                i += 1;
                continue;
            };
            if (codepoint >= 0x80 and codepoint <= 0x9f) {
                i += len;
                continue;
            }
            try buf.appendSlice(allocator, line[i .. i + len]);
            if (!encoded or (codepoint != 0xE000 and codepoint != 0xE001)) {
                col += zz.measure.charWidth(@intCast(codepoint));
            }
            i += len;
        }
        if (col > max_width) try flushWrapRow(writer, &buf, &col, &pending_newline, &pad_from, encoded);
    }
    if (pending_newline) {
        if (std.mem.trim(u8, buf.items, " ").len > 0) {
            try writer.writeByte('\n');
            try writer.writeAll(buf.items);
        }
    } else {
        try writer.writeAll(buf.items);
    }
}

fn lastCharStart(buf: []const u8) usize {
    var i = buf.len;
    while (i > 0) {
        i -= 1;
        if ((buf[i] & 0xc0) != 0x80) return i;
    }
    return 0;
}

fn keepEscapeAtomic(buf: []const u8, split: usize) usize {
    var i: usize = 0;
    while (i < buf.len) {
        if (std.mem.startsWith(u8, buf[i..], link_escape)) {
            const payload_i = i + link_escape.len;
            const payload_len = std.unicode.utf8ByteSequenceLength(buf[payload_i]) catch 1;
            if (payload_i <= split and split < payload_i + payload_len) return i;
            i = @min(payload_i + payload_len, buf.len);
            continue;
        }
        i += std.unicode.utf8ByteSequenceLength(buf[i]) catch 1;
    }
    return split;
}

fn escapedVisibleWidth(buf: []const u8) usize {
    var width: usize = 0;
    var i: usize = 0;
    while (i < buf.len) {
        if (std.mem.startsWith(u8, buf[i..], link_escape)) {
            const next_i = i + link_escape.len;
            const next_len = std.unicode.utf8ByteSequenceLength(buf[next_i]) catch 1;
            if (next_i + next_len > buf.len) break;
            const cp = std.unicode.utf8Decode(buf[next_i .. next_i + next_len]) catch {
                i = next_i;
                continue;
            };
            width += zz.measure.charWidth(@intCast(cp));
            i = next_i + next_len;
            continue;
        }
        const len = std.unicode.utf8ByteSequenceLength(buf[i]) catch 1;
        if (i + len > buf.len) break;
        const cp = std.unicode.utf8Decode(buf[i .. i + len]) catch {
            i += 1;
            continue;
        };
        if (cp != 0xE000 and cp != 0xE001) width += zz.measure.charWidth(@intCast(cp));
        i += len;
    }
    return width;
}

fn stripControls(allocator: std.mem.Allocator, line: []const u8) ![]u8 {
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    var i: usize = 0;
    while (i < line.len) {
        const c = line[i];
        if (c == 0x1b) {
            skipAnsiSequence(line, &i);
            continue;
        }
        if (c == '\t') {
            try writer.writeByte(c);
            i += 1;
            continue;
        }
        if (c < 0x20 or c == 0x7f) {
            i += 1;
            continue;
        }
        const len = std.unicode.utf8ByteSequenceLength(c) catch {
            i += 1;
            continue;
        };
        if (i + len > line.len) break;
        const codepoint = std.unicode.utf8Decode(line[i .. i + len]) catch {
            i += 1;
            continue;
        };
        if (codepoint >= 0x80 and codepoint <= 0x9f) {
            i += len;
            continue;
        }
        try writer.writeAll(line[i .. i + len]);
        i += len;
    }
    return out.toOwnedSlice();
}

const tab_width: usize = 8;

fn expandTabs(allocator: std.mem.Allocator, line: []const u8) ![]u8 {
    if (std.mem.indexOfScalar(u8, line, '\t') == null) return allocator.dupe(u8, line);
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    var col: usize = 0;
    var i: usize = 0;
    while (i < line.len) {
        const c = line[i];
        if (c == '\t') {
            const pad = tab_width - (col % tab_width);
            try writeSpaces(writer, pad);
            col += pad;
            i += 1;
            continue;
        }
        const len = std.unicode.utf8ByteSequenceLength(c) catch 1;
        const take = @min(len, line.len - i);
        const codepoint = std.unicode.utf8Decode(line[i .. i + take]) catch c;
        try writer.writeAll(line[i .. i + take]);
        col += zz.measure.charWidth(@intCast(codepoint));
        i += take;
    }
    return out.toOwnedSlice();
}

fn skipAnsiSequence(text: []const u8, index: *usize) void {
    if (index.* >= text.len or text[index.*] != 0x1b) return;
    index.* += 1;
    if (index.* >= text.len) return;
    const second = text[index.*];
    index.* += 1;

    if (second == '[') {
        while (index.* < text.len) {
            const c = text[index.*];
            index.* += 1;
            if (c >= 0x40 and c <= 0x7e) return;
        }
        return;
    }
    if (second == ']') {
        while (index.* < text.len) {
            const c = text[index.*];
            index.* += 1;
            if (c == 0x07) return;
            if (c == 0x1b and index.* < text.len and text[index.*] == '\\') {
                index.* += 1;
                return;
            }
        }
        return;
    }
    if (second >= '(' and second <= '+') {
        if (index.* < text.len) index.* += 1;
        return;
    }
    if (second == 'P') {
        while (index.* < text.len) {
            const c = text[index.*];
            index.* += 1;
            if (c == 0x07) return;
            if (c == 0x1b and index.* < text.len and text[index.*] == '\\') {
                index.* += 1;
                return;
            }
        }
        return;
    }
}

fn styleEachLine(allocator: std.mem.Allocator, style: zz.Style, text: []const u8) ![]u8 {
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    var lines = std.mem.splitScalar(u8, text, '\n');
    var first = true;
    while (lines.next()) |line| {
        if (!first) try writer.writeByte('\n');
        first = false;
        if (line.len == 0) continue;
        const styled = try style.render(allocator, line);
        defer allocator.free(styled);
        try writer.writeAll(styled);
    }
    return out.toOwnedSlice();
}

fn formatTimestamp(allocator: std.mem.Allocator, ts_ms: i64) ![]u8 {
    if (ts_ms <= 0) return allocator.dupe(u8, "");
    const secs: u64 = @intCast(@divFloor(ts_ms, 1000));
    const epoch_seconds = std.time.epoch.EpochSeconds{ .secs = secs };
    const day_secs = epoch_seconds.getDaySeconds();
    const hh = day_secs.getHoursIntoDay();
    const mm = day_secs.getMinutesIntoHour();
    return std.fmt.allocPrint(allocator, "{d:0>2}:{d:0>2}", .{ hh, mm });
}

fn roleName(kind: TranscriptKind) []const u8 {
    return switch (kind) {
        .user => "You",
        .assistant => "oxap",
        .thinking => "Thinking",
        .tool => "Tool",
        .system => "System",
        .welcome => "oxap",
        .@"error" => "Error",
    };
}

fn inferredToolName(text: []const u8) []const u8 {
    if (parseToolSummary(text)) |summary| return firstToolNameToken(summary.label);
    return firstToolNameToken(text);
}

fn inferredToolTitle(text: []const u8) []const u8 {
    if (parseToolSummary(text)) |summary| return std.mem.trim(u8, summary.label, " \t\r\n");
    return "";
}

fn firstToolNameToken(text: []const u8) []const u8 {
    var start: usize = 0;
    while (start < text.len and std.ascii.isWhitespace(text[start])) start += 1;
    var end = start;
    while (end < text.len) : (end += 1) {
        const c = text[end];
        if (std.ascii.isWhitespace(c) or c == '"' or c == '[' or c == '{' or c == '(') break;
    }
    return text[start..end];
}

pub fn lineWindow(allocator: std.mem.Allocator, text: []const u8, height: usize, scroll: usize) ![]u8 {
    const total = tui_text.lineCount(text);
    if (total <= height and scroll == 0) return allocator.dupe(u8, text);
    const visible = @min(height, total);
    const max_start = total - visible;
    const start_line = max_start -| scroll;
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    const writer = &out.writer;
    var lines = std.mem.splitScalar(u8, text, '\n');
    var line_index: usize = 0;
    var written: usize = 0;
    while (lines.next()) |line| : (line_index += 1) {
        if (line_index < start_line) continue;
        if (written >= visible) break;
        if (written > 0) try writer.writeByte('\n');
        try writer.writeAll(line);
        written += 1;
    }
    return out.toOwnedSlice();
}

fn writeSpaces(writer: *std.Io.Writer, count: usize) !void {
    for (0..count) |_| try writer.writeByte(' ');
}

fn renderedLineContaining(text: []const u8, needle: []const u8) ?[]const u8 {
    var lines = std.mem.splitScalar(u8, text, '\n');
    while (lines.next()) |line| {
        if (std.mem.indexOf(u8, line, needle) != null) return line;
    }
    return null;
}

fn colorFg(allocator: std.mem.Allocator, color: zz.Color) ![]u8 {
    var out: std.Io.Writer.Allocating = .init(allocator);
    errdefer out.deinit();
    try color.writeFg(&out.writer);
    return out.toOwnedSlice();
}

test "transcript verbosity hides notices, collapses thinking and uncaps it, part by part" {
    var state = tui_state.AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendNotice("model catalog refreshed");
    try state.appendTranscript(.system, "Cannot resume a session while a turn is running");
    try state.appendTranscript(.thinking, "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\ntwelve");
    try state.appendTranscript(.assistant, "the answer");

    const normal = try render(std.testing.allocator, &state, .{ .width = 80, .height = 60 });
    defer std.testing.allocator.free(normal);
    try std.testing.expect(std.mem.indexOf(u8, normal, "model catalog refreshed") != null);
    try std.testing.expect(std.mem.indexOf(u8, normal, "two") != null);
    try std.testing.expect(std.mem.indexOf(u8, normal, "twelve") == null);

    state.verbosity.thinking = .verbose;
    const full = try render(std.testing.allocator, &state, .{ .width = 80, .height = 60 });
    defer std.testing.allocator.free(full);
    try std.testing.expect(std.mem.indexOf(u8, full, "twelve") != null);

    state.verbosity = tui_state.Verbosity.all(.quiet);
    const quiet = try render(std.testing.allocator, &state, .{ .width = 80, .height = 60 });
    defer std.testing.allocator.free(quiet);
    try std.testing.expect(std.mem.indexOf(u8, quiet, "model catalog refreshed") == null);
    try std.testing.expect(std.mem.indexOf(u8, quiet, "Cannot resume a session while a turn is running") != null);
    try std.testing.expect(std.mem.indexOf(u8, quiet, "two") == null);
    try std.testing.expect(std.mem.indexOf(u8, quiet, "12 lines of thinking hidden") != null);
    try std.testing.expect(std.mem.indexOf(u8, quiet, "the answer") != null);

    var entry = tui_state.TranscriptEntry{ .kind = .system, .notice = true };
    defer entry.text.deinit(std.testing.allocator);
    try entry.text.appendSlice(std.testing.allocator, "a notice");
    const hidden = try renderTranscriptEntryWith(std.testing.allocator, &entry, 80, .{ .verbosity = tui_state.Verbosity.all(.quiet) });
    defer std.testing.allocator.free(hidden);
    try std.testing.expectEqualStrings("", hidden);
}

test "tool summary parser splits label argument status and stats" {
    const running = parseToolSummary("◈ Shell Execute \"ls -la\"").?;
    try std.testing.expectEqualStrings("Shell Execute", running.label);
    try std.testing.expectEqualStrings("ls -la", running.arg);
    try std.testing.expectEqual(ToolRowStatus.running, running.status);

    const done = parseToolSummary("◈ Shell Execute \"echo \"ok\" now\" ok raw=342B returned=342B ~87 tok").?;
    try std.testing.expectEqualStrings("Shell Execute", done.label);
    try std.testing.expectEqualStrings("echo \"ok\" now", done.arg);
    try std.testing.expectEqual(ToolRowStatus.ok, done.status);
    const stats = parseToolStats(done.stats);
    try std.testing.expectEqual(@as(?u64, 342), stats.bytes);
    try std.testing.expectEqual(@as(?u64, 87), stats.tokens);

    const failed = parseToolSummary("◈ workspace_list failed output=17B \"FileNotFound\"").?;
    try std.testing.expectEqualStrings("workspace_list", failed.label);
    try std.testing.expectEqualStrings("", failed.arg);
    try std.testing.expectEqual(ToolRowStatus.failed, failed.status);
    try std.testing.expectEqualStrings("FileNotFound", parseToolStats(failed.stats).detail);

    const interrupted = parseToolSummary("◈ Shell Execute \"Inspect pwd now\" interrupted").?;
    try std.testing.expectEqual(ToolRowStatus.interrupted, interrupted.status);
    try std.testing.expect(parseToolSummary("plain output row") == null);
}

test "tool summary row keeps status right-aligned within the width" {
    var entry = try TranscriptEntry.init(std.testing.allocator, .tool, "◈ Shell Execute \"Run the whole build and every unit test group twice\" ok output=4096B ~120 tok");
    defer entry.deinit(std.testing.allocator);
    entry.tool_summary = true;

    const rendered = try renderTranscriptEntry(std.testing.allocator, &entry, 60);
    defer std.testing.allocator.free(rendered);

    var lines = std.mem.splitScalar(u8, rendered, '\n');
    const row = lines.next().?;
    try std.testing.expect(tui_text.visibleWidth(row) <= 60);
    try std.testing.expect(std.mem.indexOf(u8, row, "Shell Execute") != null);
    try std.testing.expect(std.mem.indexOf(u8, row, tui_theme.glyph.check) != null);
    try std.testing.expect(std.mem.indexOf(u8, row, "4.0KB") != null);
    try std.testing.expect(std.mem.indexOf(u8, row, "…") != null);
}

test "failed tool summary row stays on one line and marks the failure" {
    var entry = try TranscriptEntry.init(std.testing.allocator, .tool, "◈ workspace_list \"src\" failed output=17B \"FileNotFound\"");
    defer entry.deinit(std.testing.allocator);
    entry.tool_summary = true;

    const rendered = try renderTranscriptEntry(std.testing.allocator, &entry, 80);
    defer std.testing.allocator.free(rendered);
    try std.testing.expectEqual(@as(usize, 1), tui_text.lineCount(rendered));
    try std.testing.expect(std.mem.indexOf(u8, rendered, tui_theme.glyph.cross ++ " failed") != null);

    const awaiting = try renderTranscriptEntryWith(std.testing.allocator, &entry, 80, .{ .awaiting_approval = true });
    defer std.testing.allocator.free(awaiting);
    try std.testing.expect(std.mem.indexOf(u8, awaiting, "awaiting approval") == null);

    var pending = try TranscriptEntry.init(std.testing.allocator, .tool, "◈ Shell Execute \"pwd\"");
    defer pending.deinit(std.testing.allocator);
    const waiting = try renderTranscriptEntryWith(std.testing.allocator, &pending, 80, .{ .awaiting_approval = true });
    defer std.testing.allocator.free(waiting);
    try std.testing.expect(std.mem.indexOf(u8, waiting, "awaiting approval") != null);
}

test "live assistant entry shows spinner header and caret" {
    var entry = try TranscriptEntry.init(std.testing.allocator, .assistant, "partial answer");
    defer entry.deinit(std.testing.allocator);
    entry.timestamp_ms = 1779978720 * 1000;

    const live = try renderTranscriptEntryWith(std.testing.allocator, &entry, 80, .{ .live = true, .anim_tick = 3 });
    defer std.testing.allocator.free(live);
    try std.testing.expect(std.mem.indexOf(u8, live, tui_theme.spinnerFrame(3)) != null);
    try std.testing.expect(std.mem.indexOf(u8, live, tui_theme.glyph.caret) != null);
    try std.testing.expect(std.mem.indexOf(u8, live, "14:32") == null);

    const settled = try renderTranscriptEntry(std.testing.allocator, &entry, 80);
    defer std.testing.allocator.free(settled);
    try std.testing.expect(std.mem.indexOf(u8, settled, tui_theme.glyph.caret) == null);
    try std.testing.expect(std.mem.indexOf(u8, settled, "14:32") != null);
}

test "inline emphasis and code spans are styled without their markers" {
    var out: std.Io.Writer.Allocating = .init(std.testing.allocator);
    defer out.deinit();
    try writeStyledProseLine(std.testing.allocator, &out.writer, "use `zig build` with **care** and *speed* but a*b stays", 80);
    const text = out.written();
    try std.testing.expect(std.mem.indexOf(u8, text, "`") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "**") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "zig build") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "\x1b[1m") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "\x1b[3m") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "a*b") != null);
}

test "unbalanced emphasis markers render literally" {
    var out: std.Io.Writer.Allocating = .init(std.testing.allocator);
    defer out.deinit();
    try writeStyledProseLine(std.testing.allocator, &out.writer, "2 * 3 = 6 and **open", 80);
    const text = out.written();
    try std.testing.expect(std.mem.indexOf(u8, text, "2 * 3 = 6") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "**open") != null);
}

fn plainTable(text: []const u8, width: usize) ![]u8 {
    const styled = try renderAssistantStyled(std.testing.allocator, text, width);
    defer std.testing.allocator.free(styled);
    return stripEscapesForTest(std.testing.allocator, styled);
}

test "a markdown table renders as aligned columns with a rule under the header" {
    const plain = try plainTable("before\n| a | bb |\n|---|---:|\n| ccc | d |\nafter", 40);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("before\na   \u{2502} bb\n\u{2500}\u{2500}\u{2500}\u{2500}\u{253c}\u{2500}\u{2500}\u{2500}\nccc \u{2502}  d\nafter", plain);
}

test "a table cell's inline code is measured without its backticks, and an escaped pipe stays in its cell" {
    const plain = try plainTable("| k | v |\n|:-:|---|\n| `x` | a\\|b |", 40);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("k \u{2502} v\n\u{2500}\u{2500}\u{253c}\u{2500}\u{2500}\u{2500}\u{2500}\nx \u{2502} a|b", plain);
}

test "a table wider than the transcript wraps inside its cells and stays within the width" {
    const plain = try plainTable("| n | text |\n|---|---|\n| 1 | alpha beta gamma delta epsilon zeta |", 20);
    defer std.testing.allocator.free(plain);
    var lines = std.mem.splitScalar(u8, plain, '\n');
    var count: usize = 0;
    while (lines.next()) |line| : (count += 1) {
        try std.testing.expect(tui_text.visibleWidth(line) <= 20);
        try std.testing.expect(std.mem.indexOf(u8, line, "\u{2502}") != null or std.mem.indexOf(u8, line, "\u{253c}") != null);
    }
    try std.testing.expect(count > 3);
    try std.testing.expect(std.mem.indexOf(u8, plain, "epsilon") != null);
}

test "a horizontal rule spans the width, whatever its marker, and a short run stays text" {
    const plain = try plainTable("a\n---\n* * *\n___\n--\nb", 6);
    defer std.testing.allocator.free(plain);
    const rule = repeat("\u{2500}", 6);
    try std.testing.expectEqualStrings("a\n" ++ rule ++ "\n" ++ rule ++ "\n" ++ rule ++ "\n--\nb", plain);
}

test "a markdown link shows its text as a hyperlink to its target" {
    const styled = try renderAssistantStyled(std.testing.allocator, "see [the docs](https://example.com/d \"Docs\") now", 60);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, "\x1b]8;id=oxap-") != null);
    try std.testing.expect(std.mem.indexOf(u8, styled, ";https://example.com/d\x1b\\") != null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("see the docs now", plain);
}

test "an autolink is a hyperlink, and a link to anything but http is only its text" {
    const styled = try renderAssistantStyled(std.testing.allocator, "<https://a.example/x> [run](javascript:alert(1)) `[k](https://b.example)`", 80);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, ";https://a.example/x\x1b\\") != null);
    try std.testing.expect(std.mem.indexOf(u8, styled, "javascript") == null);
    try std.testing.expect(std.mem.indexOf(u8, styled, ";https://b.example") == null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("https://a.example/x run [k](https://b.example)", plain);
}

test "a parenthesis holding more than a target and a quoted title is not a link" {
    const styled = try renderAssistantStyled(std.testing.allocator, "[see](the notes) and [a](https://x.example y)", 80);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, "\x1b]8;") == null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("[see](the notes) and [a](https://x.example y)", plain);
}

test "a private-use character in the text cannot pose as a link marker" {
    const styled = try renderAssistantStyled(std.testing.allocator, "odd \u{E000}glyph\u{E001} then [ok](https://example.com/ok)", 80);
    defer std.testing.allocator.free(styled);
    try std.testing.expectEqual(@as(usize, 1), std.mem.count(u8, styled, "\x1b]8;id="));
    try std.testing.expect(std.mem.indexOf(u8, styled, ";https://example.com/ok\x1b\\") != null);
    try std.testing.expect(std.mem.indexOf(u8, styled, "\u{E002}") == null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("odd \u{E000}glyph\u{E001} then ok", plain);
}

test "a table cell's escape sequences and control bytes never reach the terminal" {
    const styled = try renderAssistantStyled(std.testing.allocator, "| a | b |\n|---|---|\n| x\x1b]52;c;aGk=\x07y | z\x07w |", 40);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, "]52;") == null);
    try std.testing.expect(std.mem.indexOfScalar(u8, styled, 0x07) == null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("a  \u{2502} b\n\u{2500}\u{2500}\u{2500}\u{253c}\u{2500}\u{2500}\u{2500}\nxy \u{2502} zw", plain);
}

test "a marker character inside a link label cannot shift a later link's target" {
    const styled = try renderAssistantStyled(std.testing.allocator, "[a\u{E000}b](https://one.example) [c](https://two.example)", 80);
    defer std.testing.allocator.free(styled);
    try std.testing.expectEqual(@as(usize, 1), std.mem.count(u8, styled, ";https://one.example\x1b\\"));
    try std.testing.expectEqual(@as(usize, 1), std.mem.count(u8, styled, ";https://two.example\x1b\\"));
    try std.testing.expect(std.mem.indexOf(u8, styled, "\u{E002}") == null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("a\u{E000}b c", plain);
}

test "a backtick inside a link label cannot pair with one outside the link" {
    const styled = try renderAssistantStyled(std.testing.allocator, "see [apt`](https://example.com/a) and `git` info", 80);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, link_open) == null and std.mem.indexOf(u8, styled, link_close) == null);
    try std.testing.expectEqual(@as(usize, 1), std.mem.count(u8, styled, ";https://example.com/a\x1b\\"));
    const probe = try tui_theme.inlineCode().render(std.testing.allocator, "git");
    defer std.testing.allocator.free(probe);
    try std.testing.expect(std.mem.indexOf(u8, styled, probe) != null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("see apt` and git info", plain);
}

test "a marker character inside a code span stays inside it and shifts no link" {
    const styled = try renderAssistantStyled(std.testing.allocator, "`x\u{E000}y` and [k](https://b.example)", 80);
    defer std.testing.allocator.free(styled);
    const probe = try tui_theme.inlineCode().render(std.testing.allocator, "x\u{E000}y");
    defer std.testing.allocator.free(probe);
    try std.testing.expect(std.mem.indexOf(u8, styled, probe) != null);
    try std.testing.expectEqual(@as(usize, 1), std.mem.count(u8, styled, "\x1b]8;id="));
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("x\u{E000}y and k", plain);
}

test "an inline code span in a link label keeps the link, whole and mixed" {
    const styled = try renderAssistantStyled(std.testing.allocator, "[`code`](https://c.example) and [pre `mid` post](https://d.example)", 80);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, ";https://c.example\x1b\\") != null);
    try std.testing.expect(std.mem.indexOf(u8, styled, ";https://d.example\x1b\\") != null);
    const opens = std.mem.count(u8, styled, "\x1b]8;id=");
    const closes = std.mem.count(u8, styled, "\x1b]8;;\x1b\\");
    try std.testing.expectEqual(opens, closes);
    try std.testing.expect(opens >= 2);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("code and pre mid post", plain);
}

test "an inline code span in a link label outside a link keeps no hyperlink" {
    const styled = try renderAssistantStyled(std.testing.allocator, "outer `[x](https://e.example)` tail", 80);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, "\x1b]8;id=") == null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("outer [x](https://e.example) tail", plain);
}

test "a link whose visible label exactly fills the width stays on one row" {
    const styled = try renderAssistantStyled(std.testing.allocator, "[abcdefgh](https://e.example)", 8);
    defer std.testing.allocator.free(styled);
    try std.testing.expectEqual(@as(usize, 1), std.mem.count(u8, styled, "\n") + 1 - std.mem.count(u8, styled, "\n"));
    var rows = std.mem.splitScalar(u8, styled, '\n');
    var count: usize = 0;
    while (rows.next()) |row| : (count += 1) {
        try std.testing.expect(std.mem.indexOf(u8, row, ";https://e.example\x1b\\") != null);
    }
    try std.testing.expectEqual(@as(usize, 1), count);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("abcdefgh", plain);
}

test "an escape pair is never split across a wrap and the glyph survives" {
    const styled = try renderAssistantStyled(std.testing.allocator, "abcdefgh\u{E000}", 8);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, "\u{E002}") == null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("abcdefgh\n\u{E000}", plain);
}

test "a literal marker in plain text is measured at its real width" {
    const plain = try renderAssistantPlain(std.testing.allocator, "abcdefgh\u{E000}", 8);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqual(@as(usize, 2), std.mem.count(u8, plain, "\n") + 1);
    try std.testing.expectEqualStrings("abcdefgh\n\u{E000}", plain);
}

test "a literal sentinel and its follower in plain text keep full width" {
    const plain = try renderAssistantPlain(std.testing.allocator, "1234567\u{E002}x", 8);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqual(@as(usize, 2), std.mem.count(u8, plain, "\n") + 1);
    try std.testing.expectEqualStrings("1234567\u{E002}\nx", plain);
}

test "a plain line ending in a literal sentinel wraps without panic" {
    const plain = try renderAssistantPlain(std.testing.allocator, "abcdefgh\u{E002}", 8);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("abcdefgh\n\u{E002}", plain);
}

test "a bare escape sentinel in plain text does not decode past the end" {
    const plain = try renderAssistantPlain(std.testing.allocator, "tail\u{E002}", 40);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("tail\u{E002}", plain);
}

test "a literal escape sentinel survives a hard wrap" {
    const styled = try renderAssistantStyled(std.testing.allocator, "\u{E002}x", 1);
    defer std.testing.allocator.free(styled);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("\u{E002}x", plain);
}

test "a link target keeps its balanced parentheses" {
    const styled = try renderAssistantStyled(std.testing.allocator, "[wiki](https://en.wikipedia.org/wiki/Foo_(bar)) done", 80);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, ";https://en.wikipedia.org/wiki/Foo_(bar)\x1b\\") != null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("wiki done", plain);
}

test "emphasis inside or around a link label styles the link text" {
    const styled = try renderAssistantStyled(std.testing.allocator, "[**x**](https://e.example) and [a *b* c](https://f.example)", 80);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, "*") == null);
    const bold = try tui_theme.link().inherit(tui_theme.base().bold(true)).render(std.testing.allocator, "x");
    defer std.testing.allocator.free(bold);
    try std.testing.expect(std.mem.indexOf(u8, styled, bold) != null);
    const italic = try tui_theme.link().inherit(tui_theme.base().italic(true)).render(std.testing.allocator, "b");
    defer std.testing.allocator.free(italic);
    try std.testing.expect(std.mem.indexOf(u8, styled, italic) != null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("x and a b c", plain);
}

test "a link that wraps keeps its target on every row it spans" {
    const styled = try renderAssistantStyled(std.testing.allocator, "[alpha beta gamma delta](https://example.com/w)", 12);
    defer std.testing.allocator.free(styled);
    var rows = std.mem.splitScalar(u8, styled, '\n');
    var count: usize = 0;
    while (rows.next()) |row| : (count += 1) {
        try std.testing.expect(std.mem.indexOf(u8, row, ";https://example.com/w\x1b\\") != null);
        try std.testing.expect(std.mem.indexOf(u8, row, "\u{E000}") == null and std.mem.indexOf(u8, row, "\u{E001}") == null);
    }
    try std.testing.expect(count >= 2);
}

test "a table cell's link is a hyperlink measured by its text" {
    const styled = try renderAssistantStyled(std.testing.allocator, "| a | b |\n|---|---|\n| [x](https://example.com/t) | y |", 40);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, ";https://example.com/t\x1b\\") != null);
    const plain = try stripEscapesForTest(std.testing.allocator, styled);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("a \u{2502} b\n\u{2500}\u{2500}\u{253c}\u{2500}\u{2500}\nx \u{2502} y", plain);
}

test "pipes without a separator row stay prose" {
    const plain = try plainTable("a | b\nc | d", 40);
    defer std.testing.allocator.free(plain);
    try std.testing.expectEqualStrings("a | b\nc | d", plain);
}

test "bullets numbered lists and headings get block styling with hanging indent" {
    const styled = try renderAssistantStyled(std.testing.allocator, "# Title\n- alpha beta gamma delta\n2. second\n> quoted", 16);
    defer std.testing.allocator.free(styled);
    try std.testing.expect(std.mem.indexOf(u8, styled, "# Title") == null);
    try std.testing.expect(std.mem.indexOf(u8, styled, "Title") != null);
    try std.testing.expect(std.mem.indexOf(u8, styled, tui_theme.glyph.bullet) != null);
    try std.testing.expect(std.mem.indexOf(u8, styled, "- alpha") == null);
    try std.testing.expect(std.mem.indexOf(u8, styled, "2.") != null);
    try std.testing.expect(std.mem.indexOf(u8, styled, tui_theme.glyph.quote_bar) != null);
    var lines = std.mem.splitScalar(u8, styled, '\n');
    var saw_hanging = false;
    while (lines.next()) |line| {
        try std.testing.expect(tui_text.visibleWidth(line) <= 16);
        if (std.mem.startsWith(u8, line, "  ") and std.mem.indexOf(u8, line, "gamma") != null) saw_hanging = true;
    }
    try std.testing.expect(saw_hanging);
}

test "welcome entry renders as a banner with the marker and key hints" {
    var entry = try TranscriptEntry.init(std.testing.allocator, .welcome, "oxap TUI\nmodel: anthropic/claude\ncwd: /tmp/work\ntips: Enter send");
    defer entry.deinit(std.testing.allocator);

    const rendered = try renderTranscriptEntry(std.testing.allocator, &entry, 60);
    defer std.testing.allocator.free(rendered);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "oxap TUI") != null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "anthropic/claude") != null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "/tmp/work") != null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "Enter send") != null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "\u{256d}") != null);
    var lines = std.mem.splitScalar(u8, rendered, '\n');
    while (lines.next()) |line| try std.testing.expect(tui_text.visibleWidth(line) <= 60);
}

test "single line system entries render as one muted row" {
    var entry = try TranscriptEntry.init(std.testing.allocator, .system, "model switched to claude (anthropic)");
    defer entry.deinit(std.testing.allocator);
    const rendered = try renderTranscriptEntry(std.testing.allocator, &entry, 80);
    defer std.testing.allocator.free(rendered);
    try std.testing.expectEqual(@as(usize, 1), tui_text.lineCount(rendered));
    try std.testing.expect(std.mem.indexOf(u8, rendered, "System") == null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "model switched") != null);
}

test "tool rows take their status from the linked tool entry rather than status words in the label" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.tools.append(std.testing.allocator, try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-label",
        "mcp__ci__deployment_failed_checks",
        "Deployment failed checks",
        "{\"description\":\"push build\"}",
        .running,
    ));
    try state.appendToolSummaryTranscript("◈ Deployment failed checks \"push build\"", "call-label");

    const running = try render(std.testing.allocator, &state, .{ .width = 100, .height = 10 });
    defer std.testing.allocator.free(running);
    try std.testing.expect(std.mem.indexOf(u8, running, "Deployment failed checks") != null);
    try std.testing.expect(std.mem.indexOf(u8, running, "push build") != null);
    try std.testing.expect(std.mem.indexOf(u8, running, " running") != null);
    try std.testing.expect(std.mem.indexOf(u8, running, tui_theme.glyph.cross) == null);

    state.tools.items[0].status = .done;
    const done = try render(std.testing.allocator, &state, .{ .width = 100, .height = 10 });
    defer std.testing.allocator.free(done);
    try std.testing.expect(std.mem.indexOf(u8, done, "Deployment failed checks") != null);
    try std.testing.expect(std.mem.indexOf(u8, done, tui_theme.glyph.check) != null);
    try std.testing.expect(std.mem.indexOf(u8, done, tui_theme.glyph.cross) == null);

    const anchored = parseToolSummaryAfterLabel("◈ Deployment failed checks \"push build\" ok output=3B", "Deployment failed checks").?;
    try std.testing.expectEqualStrings("Deployment failed checks", anchored.label);
    try std.testing.expectEqualStrings("push build", anchored.arg);
    try std.testing.expectEqual(ToolRowStatus.ok, anchored.status);
    try std.testing.expectEqualStrings("output=3B", anchored.stats);
}

test "a shell row spends a wide terminal on its description and shows the command under it" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    const description = "Check the Exa env var name in ~/.zshrc without exposing the value itself";
    const args = "{\"description\":\"" ++ description ++ "\",\"command\":\"grep -n 'EXA' ~/.zshrc | sed 's/=.*//'\\nprintenv EXA_API_KEY >/dev/null && echo set\"}";
    const tool = (try state.resolveToolOccurrenceForTest("call-shell", "shell_execute", args, .live_intent, .running)).tool;
    std.testing.allocator.free(tool.label);
    tool.label = try std.testing.allocator.dupe(u8, "Shell Execute");
    try state.appendToolSummaryTranscript("◈ Shell Execute \"" ++ description ++ "\"", tool.id);
    const entry = &state.transcript.items[0];

    const rendered = try renderTranscriptEntryWith(std.testing.allocator, entry, 160, .{ .tool = tool });
    defer std.testing.allocator.free(rendered);
    const plain = try stripEscapesForTest(std.testing.allocator, rendered);
    defer std.testing.allocator.free(plain);
    var rows = std.mem.splitScalar(u8, plain, '\n');
    const title = rows.next().?;
    try std.testing.expect(std.mem.indexOf(u8, title, "Shell Execute  " ++ description) != null);
    try std.testing.expect(std.mem.indexOf(u8, title, "…") == null);
    try std.testing.expect(std.mem.indexOf(u8, title, "grep") == null);
    try std.testing.expectEqualStrings("   $ grep -n 'EXA' ~/.zshrc | sed 's/=.*//'", rows.next().?);
    try std.testing.expectEqualStrings("     printenv EXA_API_KEY >/dev/null && echo set", rows.next().?);
    try std.testing.expect(rows.next() == null);

    const shell_open = try colorFg(std.testing.allocator, tui_theme.palette.tool_shell);
    defer std.testing.allocator.free(shell_open);
    const styled_title = rendered[0 .. std.mem.indexOfScalar(u8, rendered, '\n') orelse rendered.len];
    try std.testing.expect(std.mem.indexOf(u8, styled_title, shell_open) != null);

    const narrow = try renderTranscriptEntryWith(std.testing.allocator, entry, 60, .{ .tool = tool });
    defer std.testing.allocator.free(narrow);
    var narrow_rows = std.mem.splitScalar(u8, narrow, '\n');
    while (narrow_rows.next()) |row| try std.testing.expect(tui_text.visibleWidth(row) <= 60);
}

test "a quiet shell row keeps its description on the title row and drops the command block" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    const description = "Run the DeepSeek adapter tests";
    const args = "{\"description\":\"" ++ description ++ "\",\"command\":\"go test ./go/adapter/deepseek/...\\ngo vet ./...\"}";
    const tool = (try state.resolveToolOccurrenceForTest("call-quiet", "shell_execute", args, .live_intent, .running)).tool;
    std.testing.allocator.free(tool.label);
    tool.label = try std.testing.allocator.dupe(u8, "Shell Execute");
    try state.appendToolSummaryTranscript("\u{25c8} Shell Execute \"" ++ description ++ "\"", tool.id);
    const entry = &state.transcript.items[0];

    const rendered = try renderTranscriptEntryWith(std.testing.allocator, entry, 120, .{ .tool = tool, .verbosity = tui_state.Verbosity.all(.quiet) });
    defer std.testing.allocator.free(rendered);
    const plain = try stripEscapesForTest(std.testing.allocator, rendered);
    defer std.testing.allocator.free(plain);
    try std.testing.expect(std.mem.indexOfScalar(u8, plain, '\n') == null);
    try std.testing.expect(std.mem.indexOf(u8, plain, "Shell Execute  " ++ description) != null);
    try std.testing.expect(std.mem.indexOf(u8, plain, "go test") == null);

    const narrow = try renderTranscriptEntryWith(std.testing.allocator, entry, 40, .{ .tool = tool, .verbosity = tui_state.Verbosity.all(.quiet) });
    defer std.testing.allocator.free(narrow);
    try std.testing.expect(tui_text.visibleWidth(narrow) <= 40);
    try std.testing.expect(std.mem.indexOf(u8, narrow, "\u{2026}") != null);
}

test "a one-line shell command the title shows whole gets no block until the title cannot hold it" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    const tool = (try state.resolveToolOccurrenceForTest("call-bare", "shell_execute", "{\"command\":\"ls -la\"}", .live_intent, .running)).tool;
    try state.appendToolSummaryTranscript("◈ shell_execute \"ls -la\"", tool.id);
    const entry = &state.transcript.items[0];

    const wide = try renderTranscriptEntryWith(std.testing.allocator, entry, 100, .{ .tool = tool });
    defer std.testing.allocator.free(wide);
    try std.testing.expectEqual(@as(usize, 1), tui_text.lineCount(wide));
    const wide_plain = try stripEscapesForTest(std.testing.allocator, wide);
    defer std.testing.allocator.free(wide_plain);
    try std.testing.expectEqual(@as(usize, 1), std.mem.count(u8, wide_plain, "ls -la"));

    const narrow = try renderTranscriptEntryWith(std.testing.allocator, entry, 30, .{ .tool = tool });
    defer std.testing.allocator.free(narrow);
    const narrow_plain = try stripEscapesForTest(std.testing.allocator, narrow);
    defer std.testing.allocator.free(narrow_plain);
    try std.testing.expectEqual(@as(usize, 1), std.mem.count(u8, narrow_plain, "ls -la"));
    try std.testing.expect(std.mem.indexOf(u8, narrow_plain, "   $ ls -la") != null);
}

test "a multiline shell command without a description moves from the title into the block" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    const tool = (try state.resolveToolOccurrenceForTest("call-multi", "shell_execute", "{\"command\":\"cd zig\\nzig build\"}", .live_intent, .running)).tool;
    try state.appendToolSummaryTranscript("◈ shell_execute \"cd zig zig build\"", tool.id);
    const entry = &state.transcript.items[0];

    const rendered = try renderTranscriptEntryWith(std.testing.allocator, entry, 100, .{ .tool = tool });
    defer std.testing.allocator.free(rendered);
    const plain = try stripEscapesForTest(std.testing.allocator, rendered);
    defer std.testing.allocator.free(plain);
    var rows = std.mem.splitScalar(u8, plain, '\n');
    try std.testing.expect(std.mem.indexOf(u8, rows.next().?, "cd zig") == null);
    try std.testing.expectEqualStrings("   $ cd zig", rows.next().?);
    try std.testing.expectEqualStrings("     zig build", rows.next().?);
    try std.testing.expect(rows.next() == null);
}

test "only shell tools get a command block" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    const tool = (try state.resolveToolOccurrenceForTest("call-read", "file_read", "{\"path\":\"src/main.zig\",\"command\":\"not a shell\"}", .live_intent, .running)).tool;
    try state.appendToolSummaryTranscript("◈ file_read \"src/main.zig\"", tool.id);
    const entry = &state.transcript.items[0];
    const rendered = try renderTranscriptEntryWith(std.testing.allocator, entry, 100, .{ .tool = tool });
    defer std.testing.allocator.free(rendered);
    try std.testing.expectEqual(@as(usize, 1), tui_text.lineCount(rendered));
    try std.testing.expect(std.mem.indexOf(u8, rendered, "$ ") == null);
}

test "tool rows keep their status visible on narrow terminals" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    _ = try state.resolveToolOccurrenceForTest("call-narrow", "mcp__very_long_server_name__some_extremely_long_tool_identifier", "{\"path\":\"/tmp/x\"}", .live_intent, .running);
    try state.appendToolSummaryTranscript("◈ Some Extremely Long Tool Identifier From An MCP Server \"/tmp/x\" running", "call-narrow");
    const entry = &state.transcript.items[0];
    const rendered = try renderTranscriptEntry(std.testing.allocator, entry, 30);
    defer std.testing.allocator.free(rendered);
    try std.testing.expectEqual(@as(usize, 1), tui_text.lineCount(rendered));
    try std.testing.expect(tui_text.visibleWidth(rendered) <= 30);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "running") != null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "…") != null);
}

test "system entries wrap long URLs across rows and hyperlink every fragment" {
    const url = "https://claude.ai/oauth/authorize?code=true&client_id=9d1c250a-e61b-44d9-88ed-5944d1962f5e&redirect_uri=https%3A%2F%2Fconsole.anthropic.com%2Foauth%2Fcode%2Fcallback&scope=org%3Acreate_api_key+user%3Aprofile";
    const text = "open this URL to authorize:\n" ++ url ++ "\nPaste the code from the URL after '#code=' below:";
    var entry = try TranscriptEntry.init(std.testing.allocator, .system, text);
    defer entry.deinit(std.testing.allocator);
    const rendered = try renderTranscriptEntry(std.testing.allocator, &entry, 60);
    defer std.testing.allocator.free(rendered);

    try std.testing.expect(std.mem.indexOf(u8, rendered, "…") == null);
    var joined = std.ArrayList(u8).empty;
    defer joined.deinit(std.testing.allocator);
    var fragments: usize = 0;
    var rows = std.mem.splitScalar(u8, rendered, '\n');
    while (rows.next()) |row| {
        try std.testing.expect(tui_text.visibleWidth(row) <= 60);
        const plain = try stripEscapesForTest(std.testing.allocator, row);
        defer std.testing.allocator.free(plain);
        for (plain) |c| if (c != ' ') try joined.append(std.testing.allocator, c);
        fragments += std.mem.count(u8, row, "\x1b]8;id=oxap-");
    }
    try std.testing.expect(std.mem.indexOf(u8, joined.items, url) != null);
    try std.testing.expect(std.mem.indexOf(u8, joined.items, "Pastethecode") != null);
    try std.testing.expect(fragments >= 3);
    try std.testing.expectEqual(fragments, std.mem.count(u8, rendered, ";" ++ url ++ "\x1b\\"));
    try std.testing.expectEqual(fragments, std.mem.count(u8, rendered, "\x1b]8;;\x1b\\"));
}

test "single line system entries wider than the screen wrap instead of truncating" {
    var entry = try TranscriptEntry.init(std.testing.allocator, .system, "the session was restored from disk and every pending steer was reconciled against the runtime");
    defer entry.deinit(std.testing.allocator);
    const rendered = try renderTranscriptEntry(std.testing.allocator, &entry, 40);
    defer std.testing.allocator.free(rendered);
    try std.testing.expect(tui_text.lineCount(rendered) > 2);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "…") == null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "System") != null);
    var rows = std.mem.splitScalar(u8, rendered, '\n');
    while (rows.next()) |row| try std.testing.expect(tui_text.visibleWidth(row) <= 40);
}

fn stripEscapesForTest(allocator: std.mem.Allocator, text: []const u8) ![]u8 {
    var out = std.ArrayList(u8).empty;
    errdefer out.deinit(allocator);
    var i: usize = 0;
    while (i < text.len) {
        if (text[i] != 0x1b) {
            try out.append(allocator, text[i]);
            i += 1;
            continue;
        }
        i += 1;
        if (i >= text.len) break;
        if (text[i] == '[') {
            i += 1;
            while (i < text.len and !(text[i] >= 0x40 and text[i] <= 0x7e)) i += 1;
            i += 1;
        } else if (text[i] == ']') {
            i += 1;
            while (i < text.len and text[i] != 0x07 and !(text[i] == 0x1b and i + 1 < text.len and text[i + 1] == '\\')) i += 1;
            i += if (i < text.len and text[i] == 0x07) 1 else 2;
        } else {
            i += 1;
        }
    }
    return out.toOwnedSlice(allocator);
}

test "tool result rows are capped with a remainder marker" {
    var entry = try TranscriptEntry.init(std.testing.allocator, .tool, "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\nl11");
    defer entry.deinit(std.testing.allocator);
    const rendered = try renderTranscriptEntry(std.testing.allocator, &entry, 80);
    defer std.testing.allocator.free(rendered);
    try std.testing.expect(std.mem.indexOf(u8, rendered, tui_theme.glyph.result) != null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "l8") != null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "l9") == null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "+3 more lines") != null);
}

test "waiting line names the model and spins" {
    const line = try renderWaitingLine(std.testing.allocator, "claude", 2, 3500);
    defer std.testing.allocator.free(line);
    try std.testing.expect(std.mem.indexOf(u8, line, "waiting for claude") != null);
    try std.testing.expect(std.mem.indexOf(u8, line, "3s") != null);
    try std.testing.expect(std.mem.indexOf(u8, line, tui_theme.spinnerFrame(2)) != null);
}

test "transcript renders labels" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendUserMessage("hello");
    try state.appendTranscript(.assistant, "world");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "You") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "hello") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "oxap") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "world") != null);
}

test "transcript renders chat-style alignment and cards" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.system, "system notice");
    try state.appendTranscript(.assistant, "assistant reply");
    try state.appendUserMessage("user reply");
    for (state.transcript.items) |*entry| entry.timestamp_ms = 3_720_000;

    const text = try render(std.testing.allocator, &state, .{ .width = 48, .height = 14 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "system notice") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "oxap") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "You") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "01:02") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "\u{256d}") == null);

    const assistant_line = renderedLineContaining(text, "assistant reply").?;
    try std.testing.expect(std.mem.startsWith(u8, assistant_line, "   "));

    const user_line = renderedLineContaining(text, "user reply").?;
    try std.testing.expect(std.mem.startsWith(u8, user_line, "   "));
    try std.testing.expect(tui_text.visibleWidth(user_line) <= 48);
    var lines = std.mem.splitScalar(u8, text, '\n');
    while (lines.next()) |line| try std.testing.expect(tui_text.visibleWidth(line) <= 48);
}

test "transcript aligns error card content with role label text" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.@"error", "ProviderStreamError");
    state.transcript.items[0].timestamp_ms = 3_720_000;

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 8 });
    defer std.testing.allocator.free(text);

    const header_line = renderedLineContaining(text, "Error").?;
    const error_line = renderedLineContaining(text, "ProviderStreamError").?;
    const label_col = tui_text.visibleWidth(header_line[0..std.mem.indexOf(u8, header_line, "Error").?]);
    const text_col = tui_text.visibleWidth(error_line[0..std.mem.indexOf(u8, error_line, "ProviderStreamError").?]);
    try std.testing.expectEqual(label_col, text_col);
}

test "transcript renders clock timestamp" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendUserMessage("hi");
    for (state.transcript.items) |*entry| entry.timestamp_ms = 1779978720 * 1000;

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 8 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "14:32") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "2026") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "05-28") == null);
}

test "single entry helper renders clock timestamp" {
    var entry = try TranscriptEntry.init(std.testing.allocator, .assistant, "hello");
    defer entry.deinit(std.testing.allocator);
    entry.timestamp_ms = 1779978720 * 1000;

    const rendered = try renderTranscriptEntry(std.testing.allocator, &entry, 80);
    defer std.testing.allocator.free(rendered);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "14:32") != null);
    try std.testing.expect(std.mem.indexOf(u8, rendered, "2026") == null);
}

test "transcript preserves multiline entries" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "alpha\nbeta");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "alpha") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "beta") != null);
}

test "transcript renders backpressure warning" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.@"error", "Warning: 2 events dropped due to backpressure");

    const text = try render(std.testing.allocator, &state, .{ .width = 100, .height = 20 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "Warning: 2 events dropped due to backpressure") != null);
}

test "transcript collapses tool events into intent row without card" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();

    try state.tools.append(std.testing.allocator, try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-1",
        "shell_execute",
        "Shell Execute",
        "{\"description\":\"Run pwd to show current working directory\",\"command\":\"pwd\",\"workspace_root\":\"/tmp\"}",
        .done,
    ));
    state.tools.items[0].returned_total_bytes = 342;
    state.tools.items[0].raw_total_bytes = 342;
    state.tools.items[0].estimated_returned_tokens = 87;

    try state.appendToolSummaryTranscript("◈ Shell Execute \"Run pwd to show current working directory\" ok raw=342B returned=342B ~87 tok", "call-1");
    try state.appendTranscript(.tool, "◈ not-a-summary tool output row");
    state.transcript.items[1].tool_call_id = try std.testing.allocator.dupe(u8, "call-1");
    try state.appendTranscript(.tool, "ok stdout=43 stderr=0");
    state.transcript.items[2].tool_call_id = try std.testing.allocator.dupe(u8, "call-1");

    const text = try render(std.testing.allocator, &state, .{ .width = 120, .height = 20 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "Shell Execute") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "Tool") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "Run pwd to show current working directory") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, tui_theme.glyph.check) != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "342B") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "~87 tok") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "{\"command\"") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "not-a-summary") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "ok stdout=43 stderr=0") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "\u{256d}") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "\u{2570}") == null);
}

test "transcript renders reused tool call ids as distinct occurrences" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();

    try state.tools.append(std.testing.allocator, try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-x",
        "shell_execute",
        "Shell Execute",
        "{\"description\":\"List files\",\"command\":\"ls\"}",
        .done,
    ));
    var second = try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-x\x1f2",
        "shell_execute",
        "Shell Execute",
        "{\"description\":\"Read config\",\"command\":\"cat cfg\"}",
        .@"error",
    );
    second.error_detail_readable = false;
    try state.tools.append(std.testing.allocator, second);

    try state.appendToolSummaryTranscript("◈ Shell Execute \"List files\" ok", "call-x");
    try state.appendTranscript(.tool, "ok stdout=3 stderr=0");
    state.transcript.items[1].tool_call_id = try std.testing.allocator.dupe(u8, "call-x");
    try state.appendToolSummaryTranscript("◈ Shell Execute \"Read config\" failed", "call-x\x1f2");
    try state.appendTranscript(.tool, "Tool execution rejected by user");
    state.transcript.items[3].tool_call_id = try std.testing.allocator.dupe(u8, "call-x\x1f2");

    const text = try render(std.testing.allocator, &state, .{ .width = 120, .height = 20 });
    defer std.testing.allocator.free(text);

    const first_row = std.mem.indexOf(u8, text, "List files") orelse return error.TestUnexpectedResult;
    const second_row = std.mem.indexOf(u8, text, "Read config") orelse return error.TestUnexpectedResult;
    try std.testing.expect(first_row < second_row);
    try std.testing.expect(std.mem.indexOf(u8, text[first_row..second_row], tui_theme.glyph.check) != null);
    try std.testing.expect(std.mem.indexOf(u8, text[second_row..], tui_theme.glyph.cross) != null);
    try std.testing.expect(std.mem.indexOf(u8, text[second_row..], "failed") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "Tool execution rejected by user") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "\u{25b8}") == null);
}

test "transcript balanced mode sanitizes tool descriptions" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();

    try state.tools.append(std.testing.allocator, try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-1",
        "shell_execute",
        "Shell Execute",
        "{\"description\":\"before\\u001b[2Jafter\\u0007\",\"command\":\"pwd\"}",
        .done,
    ));
    try state.appendToolSummaryTranscript("◈ Shell Execute \"before\"", "call-1");

    const text = try render(std.testing.allocator, &state, .{ .width = 120, .height = 20 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "\x1b[2J") == null);
    try std.testing.expect(std.mem.indexOfScalar(u8, text, 0x07) == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "before[2Jafter") != null);
}

test "transcript balanced mode preserves tool call order across turns" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();

    try state.tools.append(std.testing.allocator, try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-1",
        "shell_execute",
        "Shell Execute",
        "{\"description\":\"Inspect pwd now\",\"command\":\"pwd\"}",
        .done,
    ));
    try state.tools.append(std.testing.allocator, try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-2",
        "shell_execute",
        "Shell Execute",
        "{\"description\":\"Inspect uname now\",\"command\":\"uname -a\"}",
        .done,
    ));

    try state.appendUserMessage("first request");
    try state.appendToolSummaryTranscript("◈ Shell Execute \"Inspect pwd now\" ok output=10B", "call-1");
    try state.appendTranscript(.assistant, "PWD done");
    try state.appendUserMessage("second request");
    try state.appendToolSummaryTranscript("◈ Shell Execute \"Inspect uname now\" ok output=20B", "call-2");
    try state.appendTranscript(.assistant, "UNAME done");

    const text = try render(std.testing.allocator, &state, .{ .width = 140, .height = 30 });
    defer std.testing.allocator.free(text);

    const first_user = std.mem.indexOf(u8, text, "first request") orelse return error.MissingFirstUser;
    const first_tool = std.mem.indexOf(u8, text, "Inspect pwd now") orelse return error.MissingFirstTool;
    const first_answer = std.mem.indexOf(u8, text, "PWD done") orelse return error.MissingFirstAnswer;
    const second_user = std.mem.indexOf(u8, text, "second request") orelse return error.MissingSecondUser;
    const second_tool = std.mem.indexOf(u8, text, "Inspect uname now") orelse return error.MissingSecondTool;
    const second_answer = std.mem.indexOf(u8, text, "UNAME done") orelse return error.MissingSecondAnswer;

    try std.testing.expect(first_user < first_tool);
    try std.testing.expect(first_tool < first_answer);
    try std.testing.expect(first_answer < second_user);
    try std.testing.expect(second_user < second_tool);
    try std.testing.expect(second_tool < second_answer);
}

test "transcript keeps rejected result text without consuming later calls" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();

    var rejected = try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-r",
        "shell_execute",
        "Shell Execute",
        "{\"description\":\"Read config\",\"command\":\"cat cfg\"}",
        .@"error",
    );
    rejected.error_detail_readable = false;
    try state.tools.append(std.testing.allocator, rejected);
    try state.tools.append(std.testing.allocator, try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-l",
        "shell_execute",
        "Shell Execute",
        "{\"description\":\"List files\",\"command\":\"ls\"}",
        .done,
    ));

    try state.appendToolSummaryTranscript("◈ Shell Execute \"Read config\" failed output=17B", "call-r");
    try state.appendTranscript(.@"error", "Shell Execute failed: {\"rejected\":true}");
    try state.appendTranscript(.tool, "Tool execution rejected by user");
    state.transcript.items[2].tool_call_id = try std.testing.allocator.dupe(u8, "call-r");
    try state.appendTranscript(.assistant, "trying something else");
    try state.appendToolSummaryTranscript("◈ Shell Execute \"List files\" ok output=4B", "call-l");

    const text = try render(std.testing.allocator, &state, .{ .width = 140, .height = 30 });
    defer std.testing.allocator.free(text);

    const rejected_row = std.mem.indexOf(u8, text, "Tool execution rejected by user") orelse return error.MissingRejectedText;
    const rejected_summary = std.mem.indexOf(u8, text, "Read config") orelse return error.MissingRejectedSummary;
    const later = std.mem.indexOf(u8, text, "List files") orelse return error.MissingLaterCall;
    const occurrences = std.mem.count(u8, text, "List files");

    try std.testing.expectEqual(@as(usize, 1), occurrences);
    try std.testing.expect(rejected_summary < rejected_row);
    try std.testing.expect(rejected_row < later);
}

test "transcript renders interrupted balanced summaries from linked tools" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();

    try state.tools.append(std.testing.allocator, try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-i",
        "shell_execute",
        "Shell Execute",
        "{\"description\":\"Inspect pwd now\",\"command\":\"pwd\"}",
        .interrupted,
    ));
    try state.appendToolSummaryTranscript("◈ Shell Execute \"Inspect pwd now\" interrupted", "call-i");

    const text = try render(std.testing.allocator, &state, .{ .width = 120, .height = 20 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "Inspect pwd now") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, tui_theme.glyph.stop ++ " interrupted") != null);
}

test "transcript renders unlinked tool rows as original text" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();

    try state.tools.append(std.testing.allocator, try tui_state.ToolEntry.init(
        std.testing.allocator,
        "call-1",
        "shell_execute",
        "Shell Execute",
        "{\"description\":\"Run pwd now\",\"command\":\"pwd\"}",
        .done,
    ));
    try state.appendToolSummaryTranscript("◈ Shell Execute \"Run pwd now\" ok", "call-1");
    try state.appendTranscript(.tool, "orphan output row");

    const text = try render(std.testing.allocator, &state, .{ .width = 120, .height = 20 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "Run pwd now") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, tui_theme.glyph.check) != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "orphan output row") != null);
}

test "transcript colors tool cards by inferred operation" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.tool, "◈ shell_execute \"ls\"");
    try state.appendTranscript(.tool, "◈ file_read \"src/main.zig\"");

    const text = try render(std.testing.allocator, &state, .{ .width = 100, .height = 20 });
    defer std.testing.allocator.free(text);

    const shell_open = try colorFg(std.testing.allocator, tui_theme.toolColorForName("shell_execute"));
    defer std.testing.allocator.free(shell_open);
    const read_open = try colorFg(std.testing.allocator, tui_theme.toolColorForName("file_read"));
    defer std.testing.allocator.free(read_open);

    try std.testing.expect(std.mem.indexOf(u8, text, shell_open) != null);
    try std.testing.expect(std.mem.indexOf(u8, text, read_open) != null);
    try std.testing.expect(!std.mem.eql(u8, shell_open, read_open));
}

test "transcript styles assistant headings and bullets" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "# Heading\n- item");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "# Heading") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "Heading") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "- item") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, tui_theme.glyph.bullet) != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "item") != null);
}

test "transcript keeps assistant code indentation" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "```zig\n    const x = 1;\n```\n");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "    const x") != null);
}

test "transcript caps rendered lines to height" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "one\ntwo\nthree\nfour");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 2 });
    defer std.testing.allocator.free(text);

    try std.testing.expectEqual(@as(usize, 2), tui_text.lineCount(text));
    try std.testing.expect(std.mem.indexOf(u8, text, "three") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "four") != null);
}

test "transcript preserves non-assistant whitespace" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.tool, "  alpha   beta\n    gamma");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "  alpha   beta") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "    gamma") != null);
}

test "transcript shows scroll indicator when scrolled up" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    for (0..20) |i| {
        const msg = try std.fmt.allocPrint(std.testing.allocator, "line {d}", .{i});
        defer std.testing.allocator.free(msg);
        try state.appendTranscript(.assistant, msg);
    }
    state.transcript_scroll = 5;

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 5 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "SCROLL") != null);
}

test "transcript hides scroll indicator when at bottom" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    for (0..10) |i| {
        const msg = try std.fmt.allocPrint(std.testing.allocator, "line {d}", .{i});
        defer std.testing.allocator.free(msg);
        try state.appendTranscript(.assistant, msg);
    }
    state.transcript_scroll = 0;

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 5 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "SCROLL") == null);
}

test "transcript keeps one-line viewport within height when scrolled" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "one\ntwo\nthree");
    state.transcript_scroll = 1;

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 1 });
    defer std.testing.allocator.free(text);

    try std.testing.expectEqual(@as(usize, 1), tui_text.lineCount(text));
    try std.testing.expect(std.mem.indexOf(u8, text, "SCROLL") == null);
}

test "transcript wraps assistant list text plainly" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "- first second third");

    const text = try render(std.testing.allocator, &state, .{ .width = 15, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "- first") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "first") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "second") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "third") != null);

    var lines = std.mem.splitScalar(u8, text, '\n');
    while (lines.next()) |line| {
        try std.testing.expect(tui_text.visibleWidth(line) <= 15);
    }
}

test "transcript styles inline code spans without backticks" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "use `code` here");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "`code`") == null);
    const probe = try tui_theme.inlineCode().render(std.testing.allocator, "code");
    defer std.testing.allocator.free(probe);
    try std.testing.expect(std.mem.indexOf(u8, text, probe) != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "here") != null);
}

test "transcript dims and indents fenced code block" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "```zig\n    const x = 1;\n```\n");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    const code_line = renderedLineContaining(text, "const x = 1;").?;
    try std.testing.expect(std.mem.indexOf(u8, text, "```zig") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "```") == null);
    try std.testing.expect(std.mem.indexOf(u8, code_line, "const x = 1;") != null);

    const code_probe = try tui_theme.codeBlock().render(std.testing.allocator, "x");
    defer std.testing.allocator.free(code_probe);
    const x_index = std.mem.indexOf(u8, code_probe, "x").?;
    try std.testing.expect(std.mem.indexOf(u8, code_line, code_probe[0..x_index]) != null);
}

test "transcript wraps assistant text within viewport width" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "alpha beta gamma delta epsilon zeta eta theta");

    const text = try render(std.testing.allocator, &state, .{ .width = 30, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(tui_text.lineCount(text) > 1);
    var lines = std.mem.splitScalar(u8, text, '\n');
    while (lines.next()) |line| {
        try std.testing.expect(tui_text.visibleWidth(line) <= 30);
    }
}

test "transcript hard-splits overlong assistant words" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "see https://example.com/aaaaaaaaaaaaaaaaaaaaaaaaaaaa/path");

    const text = try render(std.testing.allocator, &state, .{ .width = 30, .height = 12 });
    defer std.testing.allocator.free(text);

    var lines = std.mem.splitScalar(u8, text, '\n');
    while (lines.next()) |line| {
        try std.testing.expect(tui_text.visibleWidth(line) <= 30);
    }
    try std.testing.expect(std.mem.indexOf(u8, text, "aaaa") != null);
}

test "transcript preserves whitespace in plain assistant text" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "  indented  double");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "  indented  double") != null);
}

test "transcript expands tabs to column stops in plain assistant text" {
    const out = try renderAssistantPlain(std.testing.allocator, "a:\tvalue", 40);
    defer std.testing.allocator.free(out);
    try std.testing.expect(std.mem.indexOf(u8, out, "a:      value") != null);
}

test "transcript drops the empty wrap row after trailing hard-break spaces" {
    const out = try renderAssistantPlain(std.testing.allocator, "exactfill  ", 9);
    defer std.testing.allocator.free(out);
    try std.testing.expectEqualStrings("exactfill", out);

    const wrapped = try renderAssistantPlain(std.testing.allocator, "exactfill abc", 9);
    defer std.testing.allocator.free(wrapped);
    try std.testing.expectEqualStrings("exactfill\nabc", wrapped);
}

test "transcript clears the deferred newline after emitting it" {
    const out = try renderAssistantPlain(std.testing.allocator, "exactfill abcdefghij", 9);
    defer std.testing.allocator.free(out);
    try std.testing.expectEqualStrings("exactfill\nabcdefghi\nj", out);
}

test "transcript hard-splits leading-space words without a blank row" {
    const out = try renderAssistantPlain(std.testing.allocator, " abcdefghij", 9);
    defer std.testing.allocator.free(out);
    try std.testing.expectEqualStrings(" abcdefgh\nij", out);
}

test "transcript hard-splits indented words without whitespace rows" {
    const out = try renderAssistantPlain(std.testing.allocator, "    abcdefghij", 9);
    defer std.testing.allocator.free(out);
    try std.testing.expectEqualStrings("    abcde\nfghij", out);
}

test "transcript allows tildes in tilde-fence info strings" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "~~~lang~variant\ninside\n~~~\nafter");

    const text = try render(std.testing.allocator, &state, .{ .width = 40, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "inside") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "after") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "~~~") == null);
}

test "transcript drops malformed multibyte leads without passing controls" {
    var out: std.Io.Writer.Allocating = .init(std.testing.allocator);
    defer out.deinit();
    try wrapPlainLine(std.testing.allocator, &out.writer, "a\xC2\x1B[2Jb", 40, true);

    try std.testing.expectEqualStrings("ab", out.written());
}

test "transcript keeps expanded tabs within the wrap width" {
    const out = try renderAssistantPlain(std.testing.allocator, "12345678\tX", 8);
    defer std.testing.allocator.free(out);
    try std.testing.expectEqualStrings("12345678\n        \nX", out);

    const wrapped = try renderAssistantPlain(std.testing.allocator, "abc\tdef", 8);
    defer std.testing.allocator.free(wrapped);
    try std.testing.expectEqualStrings("abc     \ndef", wrapped);
}

test "transcript matches closing fence to opener length" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "````\nline ``` inside\nmore\n````\nafter");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 14 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "line ``` inside") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "more") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "after") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "````") == null);
}

test "transcript closes code fence on CRLF endings" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "```zig\r\nconst x = 1;\r\n```\r\nafter");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 12 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "const x = 1;") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "after") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "```") == null);
}

test "transcript detects tilde code fences" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "~~~text\ninside\n~~~\nafter");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 12 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "inside") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "after") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "~~~") == null);
}

test "transcript does not open a fence from inline code spans" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "```code``` then text\nplain");

    const text = try render(std.testing.allocator, &state, .{ .width = 40, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "code") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "then text") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "plain") != null);
}

test "transcript caps fence opener indent at three spaces" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "    ```\nplain line");

    const text = try render(std.testing.allocator, &state, .{ .width = 40, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "```") != null);
}

test "transcript does not close a fence from a four-space closer" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "```\ninside\n    ```\nafter");

    const text = try render(std.testing.allocator, &state, .{ .width = 40, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "```") != null);
}

test "transcript strips escape sequences from plain assistant text" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "before\x1b[2Jafter");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "\x1b[2J") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "before") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "after") != null);
}

test "transcript renders math markers literally" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "energy is $E = mc^2$ here");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "$E = mc^2$") != null);
}

test "transcript renders fenced block contents without the fence markers" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "Diagram:\n\n```mermaid\nflowchart TD\n  A --> B\n```\n\nend");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 14 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "Diagram:") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "flowchart TD") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "A --> B") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "end") != null);
    try std.testing.expect(std.mem.indexOf(u8, text, "```") == null);
}

test "expandTabs pads to the next eight-column stop" {
    const out = try expandTabs(std.testing.allocator, "a:\tvalue\tend");
    defer std.testing.allocator.free(out);
    try std.testing.expectEqualStrings("a:      value   end", out);
}

test "expandTabs measures wide codepoints by display width" {
    const out = try expandTabs(std.testing.allocator, "中文\tx");
    defer std.testing.allocator.free(out);
    try std.testing.expectEqualStrings("中文    x", out);
    try std.testing.expectEqual(@as(usize, 8), tui_text.visibleWidth(out[0 .. out.len - 1]));
}

test "stripControls drops C1 control codepoints" {
    const out = try stripControls(std.testing.allocator, "a\u{009b}b\u{0085}c");
    defer std.testing.allocator.free(out);
    try std.testing.expectEqualStrings("abc", out);
}

test "stripControls drops raw C1 bytes" {
    const out = try stripControls(std.testing.allocator, "a\x9bb\x85c");
    defer std.testing.allocator.free(out);
    try std.testing.expectEqualStrings("abc", out);
}

test "stripControls keeps multibyte text outside C1" {
    const out = try stripControls(std.testing.allocator, "héllo→世界");
    defer std.testing.allocator.free(out);
    try std.testing.expectEqualStrings("héllo→世界", out);
}

test "transcript strips C1 controls from plain assistant text" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "before\u{009b}after");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOf(u8, text, "\u{009b}") == null);
    try std.testing.expect(std.mem.indexOf(u8, text, "beforeafter") != null);
}

test "transcript expands fenced tabs before rendering" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "```\na:\tvalue\n```");

    const text = try render(std.testing.allocator, &state, .{ .width = 80, .height = 10 });
    defer std.testing.allocator.free(text);

    const code_line = renderedLineContaining(text, "value").?;
    try std.testing.expect(std.mem.indexOfScalar(u8, code_line, '\t') == null);
    try std.testing.expect(std.mem.indexOf(u8, code_line, "a:      value") != null);
}

test "transcript expands fenced tabs and clips to bubble width" {
    var state = AppState.init(std.testing.allocator);
    defer state.deinit();
    try state.appendTranscript(.assistant, "```\n\t" ++ (repeat("x", 60)) ++ "\n```");

    const text = try render(std.testing.allocator, &state, .{ .width = 40, .height = 10 });
    defer std.testing.allocator.free(text);

    try std.testing.expect(std.mem.indexOfScalar(u8, text, '\t') == null);
    var lines = std.mem.splitScalar(u8, text, '\n');
    while (lines.next()) |line| {
        try std.testing.expect(tui_text.visibleWidth(line) <= 40);
    }
}
