const std = @import("std");
const builtin = @import("builtin");
const ai_types = @import("ai_types");
const agent = @import("agent");
const artifact_store = @import("artifact/store");
const compat = @import("compat");

pub const max_file_bytes: usize = 16 * 1024 * 1024;
pub const process_output_bytes: usize = 16 * 1024 * 1024;
pub const process_poll_ms: u64 = 100;
pub const process_group_kill_grace_ms: u64 = 50;
pub const max_results: usize = 200;
pub const tool_output_threshold: usize = 20 * 1024;
pub const default_shell_limit: usize = tool_output_threshold;
pub const default_file_limit: usize = tool_output_threshold;
pub const default_search_limit: usize = tool_output_threshold;
pub const default_fallback_limit: usize = tool_output_threshold;

pub const ToolOutputLimits = struct {
    shell: usize = default_shell_limit,
    file: usize = default_file_limit,
    search: usize = default_search_limit,
    fallback: usize = default_fallback_limit,

    pub fn forTool(self: ToolOutputLimits, tool_name: []const u8) usize {
        return switch (classifyTool(tool_name)) {
            .shell => self.shell,
            .file => self.file,
            .search => self.search,
            .other => self.fallback,
        };
    }
};

const ToolKind = enum { shell, file, search, other };

pub const TextResultOptions = struct {
    tool_name: []const u8,
    call_id: []const u8,
    text: []const u8,
    stderr: []const u8 = "",
    details_json: []const u8 = "",
    force_artifact: bool = false,
    limits: ToolOutputLimits = .{},
    store: ?*artifact_store.ArtifactStore = null,
};

pub const TextResult = struct {
    result: agent.AgentToolResult,
    raw_bytes: usize,
    returned_bytes: usize,
    compressed: bool,
    artifact_path: ?[]const u8 = null,

    pub fn deinit(self: *TextResult, allocator: std.mem.Allocator) void {
        self.result.deinit(allocator);
        if (self.artifact_path) |path| allocator.free(path);
    }
};

fn classifyTool(tool_name: []const u8) ToolKind {
    if (matchesToolName(tool_name, "shell")) return .shell;
    if (matchesToolName(tool_name, "file") or matchesToolName(tool_name, "read") or matchesToolName(tool_name, "write") or matchesToolName(tool_name, "edit")) return .file;
    if (matchesToolName(tool_name, "search") or matchesToolName(tool_name, "grep")) return .search;
    return .other;
}

fn matchesToolName(tool_name: []const u8, token: []const u8) bool {
    if (std.ascii.eqlIgnoreCase(tool_name, token)) return true;
    if (!std.ascii.startsWithIgnoreCase(tool_name, token)) return false;
    if (tool_name.len <= token.len) return false;
    const separator = tool_name[token.len];
    return separator == '_' or separator == '-';
}

pub fn defaultIo() std.Io {
    return if (@import("builtin").is_test)
        std.testing.io
    else
        std.Io.Threaded.global_single_threaded.io();
}

pub fn nowMs() i64 {
    return compat.time.nowMillis();
}

pub fn durationMs(start_ms: i64) u64 {
    const elapsed = nowMs() - start_ms;
    return if (elapsed <= 0) 0 else @intCast(elapsed);
}

pub fn isCancelled(cancel_token: ?ai_types.CancelToken) bool {
    if (cancel_token) |token| return token.isCancelled();
    return false;
}

pub fn parseArgs(allocator: std.mem.Allocator, args_json: []const u8) !std.json.Parsed(std.json.Value) {
    const parsed = std.json.parseFromSlice(std.json.Value, allocator, args_json, .{}) catch return error.InvalidArgumentsJson;
    if (parsed.value != .object) {
        var mutable = parsed;
        mutable.deinit();
        return error.InvalidArgumentsJson;
    }
    return parsed;
}

pub fn requiredString(obj: std.json.ObjectMap, key: []const u8) ![]const u8 {
    const value = obj.get(key) orelse return error.MissingRequiredArgument;
    if (value != .string) return error.InvalidArgumentType;
    return value.string;
}

pub fn optionalString(obj: std.json.ObjectMap, key: []const u8) ?[]const u8 {
    const value = obj.get(key) orelse return null;
    if (value != .string) return null;
    return value.string;
}

pub fn optionalBool(obj: std.json.ObjectMap, key: []const u8, default: bool) bool {
    const value = obj.get(key) orelse return default;
    if (value != .bool) return default;
    return value.bool;
}

pub fn optionalU64(obj: std.json.ObjectMap, key: []const u8, default: u64) u64 {
    const value = obj.get(key) orelse return default;
    return switch (value) {
        .integer => |i| if (i < 0) default else @intCast(i),
        .float => |f| floatToU64(f) orelse default,
        .number_string => |s| std.fmt.parseUnsigned(u64, s, 10) catch default,
        else => default,
    };
}

pub fn optionalUsize(obj: std.json.ObjectMap, key: []const u8, default: usize) usize {
    const value = optionalU64(obj, key, default);
    if (value > std.math.maxInt(usize)) return default;
    return @intCast(value);
}

fn floatToU64(value: f64) ?u64 {
    if (!std.math.isFinite(value) or value < 0 or value >= 18446744073709551616.0) return null;
    return @intFromFloat(value);
}

test "optional numeric helpers reject overflow floats" {
    var parsed = try parseArgs(std.testing.allocator, "{\"timeout_ms\":1e30,\"ok\":42}");
    defer parsed.deinit();
    const obj = parsed.value.object;
    try std.testing.expectEqual(@as(u64, 30_000), optionalU64(obj, "timeout_ms", 30_000));
    try std.testing.expectEqual(@as(usize, 42), optionalUsize(obj, "ok", 0));
}

pub fn hasParentTraversal(path: []const u8) bool {
    var it = std.mem.tokenizeAny(u8, path, "/\\");
    while (it.next()) |part| {
        if (std.mem.eql(u8, part, "..")) return true;
    }
    return false;
}

pub fn openWorkspace(workspace_root: []const u8, iterate: bool) !std.Io.Dir {
    if (!std.Io.Dir.path.isAbsolute(workspace_root)) return error.WorkspaceRootMustBeAbsolute;
    return std.Io.Dir.openDirAbsolute(defaultIo(), workspace_root, .{ .iterate = iterate });
}

pub fn resolveWorkspacePath(allocator: std.mem.Allocator, workspace_root: []const u8, path_value: []const u8) ![]u8 {
    if (std.Io.Dir.path.isAbsolute(path_value)) {
        const normalized_root = try std.Io.Dir.path.resolve(allocator, &.{workspace_root});
        defer allocator.free(normalized_root);
        const normalized_path = try std.Io.Dir.path.resolve(allocator, &.{path_value});
        defer allocator.free(normalized_path);
        if (std.mem.eql(u8, normalized_path, normalized_root)) return try allocator.dupe(u8, "");
        if (isFilesystemRoot(normalized_root)) {
            if (!std.mem.startsWith(u8, normalized_path, normalized_root)) return error.PathEscapesWorkspace;
            const offset: usize = if (std.mem.endsWith(u8, normalized_root, &.{std.Io.Dir.path.sep})) normalized_root.len else normalized_root.len + 1;
            if (normalized_path.len < offset) return try allocator.dupe(u8, "");
            return try allocator.dupe(u8, normalized_path[offset..]);
        }
        if (!std.mem.startsWith(u8, normalized_path, normalized_root)) return error.PathEscapesWorkspace;
        if (normalized_path.len <= normalized_root.len) return error.PathEscapesWorkspace;
        const sep = normalized_path[normalized_root.len];
        if (sep != std.Io.Dir.path.sep) return error.PathEscapesWorkspace;
        return try allocator.dupe(u8, normalized_path[normalized_root.len + 1 ..]);
    }
    if (hasParentTraversal(path_value)) return error.PathEscapesWorkspace;
    return try allocator.dupe(u8, path_value);
}

fn isFilesystemRoot(path: []const u8) bool {
    if (std.mem.eql(u8, path, &.{std.Io.Dir.path.sep})) return true;
    if (@import("builtin").os.tag == .windows) {
        return path.len == 3 and std.ascii.isAlphabetic(path[0]) and path[1] == ':' and (path[2] == '/' or path[2] == '\\');
    }
    return false;
}

pub fn readWorkspaceFile(allocator: std.mem.Allocator, workspace_root: []const u8, path_value: []const u8, max_bytes: usize) ![]u8 {
    var file = try openWorkspaceFile(allocator, workspace_root, path_value);
    defer file.close(defaultIo());
    var file_reader = file.reader(defaultIo(), &.{});
    return file_reader.interface.allocRemaining(allocator, .limited(max_bytes)) catch |err| switch (err) {
        error.ReadFailed => return file_reader.err.?,
        error.OutOfMemory, error.StreamTooLong => |e| return e,
    };
}

pub fn writeWorkspaceFile(allocator: std.mem.Allocator, workspace_root: []const u8, path_value: []const u8, data: []const u8) !void {
    const relative_path = try resolveWorkspacePath(allocator, workspace_root, path_value);
    defer allocator.free(relative_path);
    var dir = try openWorkspace(workspace_root, false);
    defer dir.close(defaultIo());
    try ensureNoSymlinkComponents(allocator, dir, relative_path);
    var file = try dir.createFile(defaultIo(), relative_path, .{ .truncate = true, .permissions = compat.fs.default_file_mode, .resolve_beneath = true });
    defer file.close(defaultIo());
    try file.writeStreamingAll(defaultIo(), data);
}

pub fn statWorkspaceFile(allocator: std.mem.Allocator, workspace_root: []const u8, path_value: []const u8) !std.Io.File.Stat {
    const relative_path = try resolveWorkspacePath(allocator, workspace_root, path_value);
    defer allocator.free(relative_path);
    var dir = try openWorkspace(workspace_root, false);
    defer dir.close(defaultIo());
    try ensureNoSymlinkComponents(allocator, dir, relative_path);
    return dir.statFile(defaultIo(), relative_path, .{ .follow_symlinks = false });
}

pub fn openWorkspaceFile(allocator: std.mem.Allocator, workspace_root: []const u8, path_value: []const u8) !std.Io.File {
    const relative_path = try resolveWorkspacePath(allocator, workspace_root, path_value);
    defer allocator.free(relative_path);
    var dir = try openWorkspace(workspace_root, false);
    defer dir.close(defaultIo());
    try ensureNoSymlinkComponents(allocator, dir, relative_path);
    return dir.openFile(defaultIo(), relative_path, .{ .allow_directory = false, .follow_symlinks = false, .resolve_beneath = true });
}

fn ensureNoSymlinkComponents(allocator: std.mem.Allocator, dir: std.Io.Dir, relative_path: []const u8) !void {
    if (relative_path.len == 0) return error.InvalidFilePath;
    var prefix = std.ArrayList(u8).empty;
    defer prefix.deinit(allocator);
    var it = std.mem.tokenizeAny(u8, relative_path, "/\\");
    while (it.next()) |part| {
        if (prefix.items.len != 0) try prefix.append(allocator, std.Io.Dir.path.sep);
        try prefix.appendSlice(allocator, part);
        dir.access(defaultIo(), prefix.items, .{ .follow_symlinks = false }) catch |err| switch (err) {
            error.FileNotFound => continue,
            else => return err,
        };
        const st = try dir.statFile(defaultIo(), prefix.items, .{ .follow_symlinks = false });
        if (st.kind == .sym_link) return error.PathEscapesWorkspace;
    }
}

pub fn isBinary(data: []const u8) bool {
    const limit = @min(data.len, 4096);
    return std.mem.indexOfScalar(u8, data[0..limit], 0) != null;
}

pub fn lineHash(line: []const u8) [16]u8 {
    var hasher = std.hash.Wyhash.init(0);
    hasher.update(line);
    return hexU64(hasher.final());
}

pub fn countLines(text: []const u8) usize {
    if (text.len == 0) return 0;
    var count: usize = 1;
    for (text) |c| {
        if (c == '\n') count += 1;
    }
    if (text[text.len - 1] == '\n') count -= 1;
    return count;
}

var test_artifact_root: if (builtin.is_test) ?std.Io.Dir else void = if (builtin.is_test) null else {};

fn artifactRoot() std.Io.Dir {
    if (builtin.is_test) {
        return test_artifact_root orelse @panic("artifact store accessed without TestArtifactRoot.init(); tests must isolate the artifact root");
    }
    return std.Io.Dir.cwd();
}

pub const TestArtifactRoot = struct {
    tmp: std.testing.TmpDir,
    previous: ?std.Io.Dir,

    pub fn init() TestArtifactRoot {
        comptime std.debug.assert(builtin.is_test);
        const tmp = std.testing.tmpDir(.{});
        const previous = test_artifact_root;
        test_artifact_root = tmp.dir;
        return .{ .tmp = tmp, .previous = previous };
    }

    pub fn deinit(self: *TestArtifactRoot) void {
        test_artifact_root = self.previous;
        self.tmp.cleanup();
        self.* = undefined;
    }
};

const artifact_dir = compat.state.dir_name ++ "/tool-artifacts";

pub fn storeArtifact(allocator: std.mem.Allocator, key: []const u8, data: []const u8) ![]u8 {
    const root = artifactRoot();
    root.createDirPath(defaultIo(), artifact_dir) catch |err| switch (err) {
        error.PathAlreadyExists => {},
        else => return err,
    };
    const safe = try sanitizeKey(allocator, key);
    defer allocator.free(safe);
    const path = try std.fmt.allocPrint(allocator, "{s}/{s}.txt", .{ artifact_dir, safe });
    errdefer allocator.free(path);
    try root.writeFile(defaultIo(), .{ .sub_path = path, .data = data });
    return path;
}

pub fn cleanupArtifacts() !void {
    const root = artifactRoot();
    if (root.access(defaultIo(), artifact_dir, .{})) {
        try root.deleteTree(defaultIo(), artifact_dir);
    } else |_| {}
}

pub fn retrieveArtifact(allocator: std.mem.Allocator, reference: []const u8, max_bytes: usize) ![]u8 {
    if (!std.mem.startsWith(u8, reference, artifact_dir ++ "/")) return error.InvalidArtifactReference;
    if (hasParentTraversal(reference) or std.Io.Dir.path.isAbsolute(reference)) return error.InvalidArtifactReference;
    const root = artifactRoot();
    const st = try root.statFile(defaultIo(), reference, .{ .follow_symlinks = false });
    if (st.kind == .sym_link) return error.InvalidArtifactReference;
    var file = try root.openFile(defaultIo(), reference, .{ .allow_directory = false, .follow_symlinks = false, .resolve_beneath = true });
    defer file.close(defaultIo());
    var reader = file.reader(defaultIo(), &.{});
    return reader.interface.allocRemaining(allocator, .limited(max_bytes)) catch |err| switch (err) {
        error.ReadFailed => return reader.err.?,
        error.OutOfMemory, error.StreamTooLong => |e| return e,
    };
}

pub fn telemetryDetails(allocator: std.mem.Allocator, raw_bytes: usize, returned_bytes: usize, compressed: bool) ![]u8 {
    return std.fmt.allocPrint(allocator, "{{\"raw_bytes\":{d},\"returned_bytes\":{d},\"saved_bytes\":{d},\"compressed\":{s}}}", .{ raw_bytes, returned_bytes, raw_bytes -| returned_bytes, if (compressed) "true" else "false" });
}

pub fn makeTextResult(allocator: std.mem.Allocator, text: []const u8, details_json: []const u8) !agent.AgentToolResult {
    const parts = try allocator.alloc(ai_types.UserContentPart, 1);
    errdefer allocator.free(parts);
    parts[0] = .{ .text = .{ .text = try allocator.dupe(u8, text) } };
    errdefer parts[0].deinit(allocator);
    return .{
        .content = ai_types.OwnedSlice(ai_types.UserContentPart).initOwned(parts),
        .details_json = ai_types.OwnedSlice(u8).initOwned(try allocator.dupe(u8, details_json)),
    };
}

pub fn makeTextResultOwned(allocator: std.mem.Allocator, text: []u8, details_json: []u8) !agent.AgentToolResult {
    const parts = try allocator.alloc(ai_types.UserContentPart, 1);
    errdefer allocator.free(parts);
    parts[0] = .{ .text = .{ .text = text } };
    return .{
        .content = ai_types.OwnedSlice(ai_types.UserContentPart).initOwned(parts),
        .details_json = ai_types.OwnedSlice(u8).initOwned(details_json),
    };
}

pub fn jsonString(allocator: std.mem.Allocator, value: anytype) ![]u8 {
    return std.json.Stringify.valueAlloc(allocator, value, .{});
}

const stderr_section_prefix = "\nstderr:\n";

fn combinedOutput(allocator: std.mem.Allocator, text: []const u8, stderr: []const u8) ![]u8 {
    if (stderr.len == 0) return allocator.dupe(u8, text);
    return std.fmt.allocPrint(allocator, "{s}{s}{s}", .{ text, stderr_section_prefix, stderr });
}

fn combinedOutputLen(text: []const u8, stderr: []const u8) usize {
    return text.len + (if (stderr.len > 0) stderr_section_prefix.len + stderr.len else 0);
}

pub fn makeTextResultWithArtifact(allocator: std.mem.Allocator, options: TextResultOptions) !TextResult {
    const raw_bytes = combinedOutputLen(options.text, options.stderr);
    const limit = options.limits.forTool(options.tool_name);
    const should_store = options.force_artifact or raw_bytes > limit;
    if (!should_store) {
        const body = try combinedOutput(allocator, options.text, options.stderr);
        defer allocator.free(body);
        const result = try makeTextResult(allocator, body, options.details_json);
        const returned_bytes = body.len + options.details_json.len;
        return .{ .result = result, .raw_bytes = raw_bytes, .returned_bytes = returned_bytes, .compressed = false };
    }

    const key = try std.fmt.allocPrint(allocator, "{s}:{s}", .{ options.tool_name, options.call_id });
    defer allocator.free(key);

    const full_output = try combinedOutput(allocator, options.text, options.stderr);
    defer allocator.free(full_output);
    var reference = if (options.store) |store|
        try store.write(.{ .content = full_output, .mime_type = "text/plain", .description = key })
    else
        try makeFileArtifactReference(allocator, key, full_output, full_output.len);
    errdefer reference.deinit(if (options.store) |store| store.allocator else allocator);

    const artifact_uri = reference.getUri() orelse reference.artifact_id;
    const artifact_path = if (options.store == null) try allocator.dupe(u8, artifact_uri) else null;
    errdefer if (artifact_path) |path| allocator.free(path);

    const shown_path = try shownArtifactPath(allocator, artifact_uri, options.store == null);
    defer allocator.free(shown_path);
    const summary = try summarizeArtifactBackedOutput(allocator, full_output, limit, shown_path);
    defer allocator.free(summary);
    const details = if (options.details_json.len > 0)
        try std.fmt.allocPrint(allocator, "{{\"raw_bytes\":{d},\"returned_bytes\":{d},\"saved_bytes\":{d},\"compressed\":true,\"artifact_path\":\"{s}\",\"details\":{s}}}", .{ raw_bytes, summary.len, raw_bytes -| summary.len, artifact_uri, options.details_json })
    else
        try std.fmt.allocPrint(allocator, "{{\"raw_bytes\":{d},\"returned_bytes\":{d},\"saved_bytes\":{d},\"compressed\":true,\"artifact_path\":\"{s}\"}}", .{ raw_bytes, summary.len, raw_bytes -| summary.len, artifact_uri });
    defer allocator.free(details);
    var result = try makeTextResult(allocator, summary, details);
    errdefer result.deinit(allocator);
    const artifact_refs = try allocator.alloc(ai_types.ArtifactReference, 1);
    errdefer allocator.free(artifact_refs);
    artifact_refs[0] = if (options.store != null) try cloneArtifactReference(allocator, reference) else reference;
    errdefer artifact_refs[0].deinit(allocator);
    if (options.store) |store| reference.deinit(store.allocator);
    result.artifacts = ai_types.OwnedSlice(ai_types.ArtifactReference).initOwned(artifact_refs);
    return .{ .result = result, .raw_bytes = raw_bytes, .returned_bytes = summary.len + details.len, .compressed = true, .artifact_path = artifact_path };
}

fn makeFileArtifactReference(allocator: std.mem.Allocator, key: []const u8, text: []const u8, raw_bytes: usize) !ai_types.ArtifactReference {
    const artifact_path = try storeArtifact(allocator, key, text);
    errdefer allocator.free(artifact_path);
    const artifact_id = try allocator.dupe(u8, key);
    errdefer allocator.free(artifact_id);
    return .{
        .artifact_id = artifact_id,
        .uri = ai_types.OwnedSlice(u8).initOwned(artifact_path),
        .byte_size = raw_bytes,
    };
}

fn cloneArtifactReference(allocator: std.mem.Allocator, reference: ai_types.ArtifactReference) !ai_types.ArtifactReference {
    var cloned = ai_types.ArtifactReference{
        .artifact_id = try allocator.dupe(u8, reference.artifact_id),
        .byte_size = reference.byte_size,
    };
    errdefer cloned.deinit(allocator);

    if (reference.uri.slice().len > 0) cloned.uri = ai_types.OwnedSlice(u8).initOwned(try allocator.dupe(u8, reference.uri.slice()));
    if (reference.mime_type.slice().len > 0) cloned.mime_type = ai_types.OwnedSlice(u8).initOwned(try allocator.dupe(u8, reference.mime_type.slice()));
    if (reference.sha256.slice().len > 0) cloned.sha256 = ai_types.OwnedSlice(u8).initOwned(try allocator.dupe(u8, reference.sha256.slice()));
    if (reference.description.slice().len > 0) cloned.description = ai_types.OwnedSlice(u8).initOwned(try allocator.dupe(u8, reference.description.slice()));
    return cloned;
}

fn shownArtifactPath(allocator: std.mem.Allocator, artifact_uri: []const u8, on_disk: bool) ![]u8 {
    if (!on_disk) return allocator.dupe(u8, artifact_uri);
    const absolute = artifactRoot().realPathFileAlloc(defaultIo(), artifact_uri, allocator) catch |err| switch (err) {
        error.OutOfMemory => return error.OutOfMemory,
        else => return allocator.dupe(u8, artifact_uri),
    };
    defer allocator.free(absolute);
    return allocator.dupe(u8, absolute);
}

fn summarizeArtifactBackedOutput(allocator: std.mem.Allocator, combined: []const u8, limit: usize, artifact_path: []const u8) ![]u8 {
    const half = @max(limit / 2, 1);
    const head_end = headEnd(combined, half);
    const tail_start = @max(tailStart(combined, half), head_end);
    const omitted = combined[head_end..tail_start];
    var out: std.Io.Writer.Allocating = .init(allocator);
    defer out.deinit();
    const writer = &out.writer;
    try writer.writeAll(combined[0..head_end]);
    if (head_end > 0 and combined[head_end - 1] != '\n') try writer.writeByte('\n');
    try writer.print("... {d} bytes, {d} lines omitted. The full output ({d} bytes, {d} lines) is saved at {s}; read the rest with Shell, for example grep or sed -n on that file ...\n", .{ omitted.len, countLines(omitted), combined.len, countLines(combined), artifact_path });
    try writer.writeAll(combined[tail_start..]);
    return out.toOwnedSlice();
}

fn headEnd(text: []const u8, budget: usize) usize {
    if (text.len <= budget) return text.len;
    if (std.mem.lastIndexOfScalar(u8, text[0..budget], '\n')) |newline| return newline + 1;
    return budget;
}

fn tailStart(text: []const u8, budget: usize) usize {
    if (text.len <= budget) return 0;
    const start = text.len - budget;
    if (start > 0 and text[start - 1] == '\n') return start;
    if (std.mem.indexOfScalar(u8, text[start..], '\n')) |newline| {
        if (start + newline + 1 < text.len) return start + newline + 1;
    }
    return start;
}

test "a long output keeps a line-aligned head and tail around a marker naming the saved file" {
    var text = std.ArrayList(u8).empty;
    defer text.deinit(std.testing.allocator);
    for (0..400) |i| try text.print(std.testing.allocator, "line {d:0>4}\n", .{i});
    const summary = try summarizeArtifactBackedOutput(std.testing.allocator, text.items, 400, "/work/.oxap/tool-artifacts/Shell_call.txt");
    defer std.testing.allocator.free(summary);
    try std.testing.expect(std.mem.startsWith(u8, summary, "line 0000\n"));
    try std.testing.expect(std.mem.endsWith(u8, summary, "line 0399\n"));
    try std.testing.expect(std.mem.indexOf(u8, summary, "is saved at /work/.oxap/tool-artifacts/Shell_call.txt") != null);
    try std.testing.expect(std.mem.indexOf(u8, summary, "(4000 bytes, 400 lines)") != null);
    var lines = std.mem.splitScalar(u8, summary, '\n');
    while (lines.next()) |line| {
        if (line.len == 0 or std.mem.startsWith(u8, line, "... ")) continue;
        try std.testing.expect(std.mem.startsWith(u8, line, "line ") and line.len == 9);
    }
    try std.testing.expect(summary.len < 400 + 300);
}

fn sanitizeKey(allocator: std.mem.Allocator, key: []const u8) ![]u8 {
    var out = try allocator.alloc(u8, key.len);
    for (key, 0..) |c, i| out[i] = if (std.ascii.isAlphanumeric(c) or c == '-' or c == '_') c else '_';
    return out;
}

fn hexU64(value: u64) [16]u8 {
    const alphabet = "0123456789abcdef";
    var out: [16]u8 = undefined;
    for (&out, 0..) |*c, i| {
        const shift: u6 = @intCast((15 - i) * 4);
        c.* = alphabet[@as(u4, @truncate(value >> shift))];
    }
    return out;
}

test "common path and binary helpers" {
    const cwd = try std.process.currentPathAlloc(defaultIo(), std.testing.allocator);
    defer std.testing.allocator.free(cwd);
    const root = try std.Io.Dir.path.join(std.testing.allocator, &.{ cwd, ".zig-cache", "tmp", "common-test-root" });
    defer std.testing.allocator.free(root);
    const inside_abs = try std.Io.Dir.path.join(std.testing.allocator, &.{ root, "dir", "file.txt" });
    defer std.testing.allocator.free(inside_abs);
    const inside_rel = try resolveWorkspacePath(std.testing.allocator, root, inside_abs);
    defer std.testing.allocator.free(inside_rel);
    try std.testing.expectEqualStrings("dir/file.txt", inside_rel);
    const root_rel = try resolveWorkspacePath(std.testing.allocator, root, root);
    defer std.testing.allocator.free(root_rel);
    try std.testing.expectEqualStrings("", root_rel);
    if (@import("builtin").os.tag != .windows) {
        const root_child = try resolveWorkspacePath(std.testing.allocator, "/", "/tmp/root-child.txt");
        defer std.testing.allocator.free(root_child);
        try std.testing.expectEqualStrings("tmp/root-child.txt", root_child);
    } else {
        try std.testing.expect(isFilesystemRoot("C:\\"));
    }
    const outside = try std.Io.Dir.path.join(std.testing.allocator, &.{ cwd, ".zig-cache", "outside.txt" });
    defer std.testing.allocator.free(outside);
    try std.testing.expectError(error.PathEscapesWorkspace, resolveWorkspacePath(std.testing.allocator, root, outside));
    const traversal = try std.Io.Dir.path.join(std.testing.allocator, &.{ root, "..", "outside.txt" });
    defer std.testing.allocator.free(traversal);
    try std.testing.expectError(error.PathEscapesWorkspace, resolveWorkspacePath(std.testing.allocator, root, traversal));
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const tmp_root = try std.Io.Dir.path.join(std.testing.allocator, &.{ cwd, ".zig-cache", "tmp", tmp.sub_path[0..] });
    defer std.testing.allocator.free(tmp_root);
    try tmp.dir.symLink(defaultIo(), "/", "link", .{ .is_directory = true });
    try std.testing.expectError(error.PathEscapesWorkspace, readWorkspaceFile(std.testing.allocator, tmp_root, "link/passwd", 1024));
    try std.testing.expect(hasParentTraversal("a/../b"));
    try std.testing.expect(hasParentTraversal("a\\..\\b"));
    try std.testing.expect(!hasParentTraversal("a/..b/c"));
    try std.testing.expect(!isBinary(""));
    try std.testing.expect(!isBinary("abc"));
    try std.testing.expect(isBinary("a\x00b"));
    var boundary = @as([4097]u8, @splat('a'));
    boundary[4095] = 0;
    try std.testing.expect(isBinary(&boundary));
    boundary[4095] = 'a';
    boundary[4096] = 0;
    try std.testing.expect(!isBinary(&boundary));
}

test "line hash and artifact helpers" {
    var artifact_root = TestArtifactRoot.init();
    defer artifact_root.deinit();
    try std.testing.expectEqual(@as(usize, 16), lineHash("one").len);
    try std.testing.expect(!std.mem.eql(u8, &lineHash("one"), &lineHash("two")));
    const buf = try std.testing.allocator.alloc(u8, tool_output_threshold + 10);
    defer std.testing.allocator.free(buf);
    @memset(buf, 'x');
    var made = try makeTextResultWithArtifact(std.testing.allocator, .{ .tool_name = "test", .call_id = "call", .text = buf });
    defer made.deinit(std.testing.allocator);
    try std.testing.expect(made.compressed);
    try std.testing.expect(made.artifact_path != null);
    try std.testing.expectEqual(@as(usize, 1), made.result.artifacts.slice().len);
    try std.testing.expectEqualStrings("test:call", made.result.artifacts.slice()[0].artifact_id);
    try std.testing.expectEqualStrings(made.artifact_path.?, made.result.artifacts.slice()[0].getUri().?);
    try std.testing.expectEqual(@as(?u64, buf.len), made.result.artifacts.slice()[0].byte_size);
    try std.testing.expect(std.mem.indexOf(u8, made.result.content.slice()[0].text.text, "lines omitted") != null);
    const full = try retrieveArtifact(std.testing.allocator, made.artifact_path.?, buf.len + 1);
    defer std.testing.allocator.free(full);
    try std.testing.expectEqualStrings(buf, full);
    try cleanupArtifacts();
    try std.testing.expectError(error.FileNotFound, retrieveArtifact(std.testing.allocator, made.artifact_path.?, buf.len + 1));
}

test "tool output limits classify by exact token prefix" {
    const limits = ToolOutputLimits{ .shell = 8, .file = 16, .search = 24, .fallback = 4 };
    try std.testing.expectEqual(@as(usize, 8), limits.forTool("shell_execute"));
    try std.testing.expectEqual(@as(usize, 16), limits.forTool("file_read"));
    try std.testing.expectEqual(@as(usize, 24), limits.forTool("search_text"));
    try std.testing.expectEqual(@as(usize, 4), limits.forTool("profile_read"));
    try std.testing.expectEqual(@as(usize, 4), limits.forTool("seashell_analyzer"));
}

test "artifact helper respects per-tool limits" {
    var artifact_root = TestArtifactRoot.init();
    defer artifact_root.deinit();
    const buf = try std.testing.allocator.alloc(u8, 12);
    defer std.testing.allocator.free(buf);
    @memset(buf, 'x');

    var shell_made = try makeTextResultWithArtifact(std.testing.allocator, .{ .tool_name = "shell_execute", .call_id = "shell", .text = buf, .limits = .{ .shell = 8, .file = 32, .search = 32, .fallback = 32 } });
    defer shell_made.deinit(std.testing.allocator);
    try std.testing.expect(shell_made.compressed);

    var file_made = try makeTextResultWithArtifact(std.testing.allocator, .{ .tool_name = "file_read", .call_id = "file", .text = buf, .limits = .{ .shell = 8, .file = 32, .search = 32, .fallback = 32 } });
    defer file_made.deinit(std.testing.allocator);
    try std.testing.expect(!file_made.compressed);
    try cleanupArtifacts();
}

test "tool results remain inline through 32 KiB and store once the combined output passes it" {
    var artifact_root = TestArtifactRoot.init();
    defer artifact_root.deinit();
    const limits = ToolOutputLimits{ .shell = tool_output_threshold, .file = tool_output_threshold, .search = tool_output_threshold, .fallback = tool_output_threshold };

    const at_limit = try std.testing.allocator.alloc(u8, tool_output_threshold);
    defer std.testing.allocator.free(at_limit);
    @memset(at_limit, 'x');
    var inline_result = try makeTextResultWithArtifact(std.testing.allocator, .{ .tool_name = "shell_execute", .call_id = "at", .text = at_limit, .limits = limits });
    defer inline_result.deinit(std.testing.allocator);
    try std.testing.expect(!inline_result.compressed);

    const over = try std.testing.allocator.alloc(u8, tool_output_threshold + 1);
    defer std.testing.allocator.free(over);
    @memset(over, 'x');
    var stored = try makeTextResultWithArtifact(std.testing.allocator, .{ .tool_name = "shell_execute", .call_id = "over", .text = over, .limits = limits });
    defer stored.deinit(std.testing.allocator);
    try std.testing.expect(stored.compressed);

    const small = try std.testing.allocator.alloc(u8, 1);
    defer std.testing.allocator.free(small);
    @memset(small, 'x');
    const stderr = try std.testing.allocator.alloc(u8, tool_output_threshold);
    defer std.testing.allocator.free(stderr);
    @memset(stderr, 'e');
    var stderr_triggered = try makeTextResultWithArtifact(std.testing.allocator, .{ .tool_name = "shell_execute", .call_id = "err", .text = small, .stderr = stderr, .limits = limits });
    defer stderr_triggered.deinit(std.testing.allocator);
    try std.testing.expect(stderr_triggered.compressed);
    try cleanupArtifacts();
}

test "artifact helper uses ArtifactStore backend when provided" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    const root_path = try std.fs.path.join(allocator, &.{ ".zig-cache", "tmp", &tmp.sub_path, "artifacts" });
    defer allocator.free(root_path);
    try compat.fs.createDir(compat.fs.getCwd(), root_path);
    var store = try artifact_store.ArtifactStore.initWithPath(allocator, root_path, null);
    defer {
        store.deinit();
        tmp.cleanup();
    }

    var made = try makeTextResultWithArtifact(allocator, .{ .tool_name = "search_text", .call_id = "call", .text = "abcdefghijklmnopqrstuvwxyz", .limits = .{ .search = 8 }, .store = &store });
    defer made.deinit(allocator);
    try std.testing.expect(made.compressed);
    try std.testing.expectEqual(@as(?[]const u8, null), made.artifact_path);
    try std.testing.expectEqual(@as(usize, 1), made.result.artifacts.slice().len);
    const artifact = made.result.artifacts.slice()[0];
    try std.testing.expect(std.mem.startsWith(u8, artifact.getUri().?, "makai-artifact://"));

    var stored = try store.read(artifact.artifact_id);
    defer stored.deinit(allocator);
    try std.testing.expectEqualStrings("abcdefghijklmnopqrstuvwxyz", stored.content);
}

test "artifact backs combined stdout and stderr and byte_size counts the stored bytes" {
    var artifact_root = TestArtifactRoot.init();
    defer artifact_root.deinit();

    const stdout_marker = "stdout marker line\nsecond stdout line\n";
    const stderr_marker = "stderr marker line\nsecond stderr line\n";
    var made = try makeTextResultWithArtifact(std.testing.allocator, .{
        .tool_name = "shell_execute",
        .call_id = "combined",
        .text = stdout_marker,
        .stderr = stderr_marker,
        .limits = .{ .shell = 4 },
    });
    defer made.deinit(std.testing.allocator);
    try std.testing.expect(made.compressed);

    const path = made.artifact_path orelse return error.MissingArtifactPath;
    const retrieved = try retrieveArtifact(std.testing.allocator, path, 4096);
    defer std.testing.allocator.free(retrieved);
    const expected = "stdout marker line\nsecond stdout line\n\nstderr:\nstderr marker line\nsecond stderr line\n";
    try std.testing.expectEqualStrings(expected, retrieved);
    try std.testing.expectEqual(@as(?u64, expected.len), made.result.artifacts.slice()[0].byte_size);
    try std.testing.expectEqual(expected.len, made.raw_bytes);

    const details = made.result.getDetailsJson().?;
    const details_prefix = try std.fmt.allocPrint(std.testing.allocator, "{{\"raw_bytes\":{d},", .{expected.len});
    defer std.testing.allocator.free(details_prefix);
    try std.testing.expectEqualStrings(details_prefix, details[0..details_prefix.len]);

    const summary = made.result.content.slice()[0].text.text;
    const summary_size = try std.fmt.allocPrint(std.testing.allocator, "The full output ({d} bytes, 6 lines)", .{expected.len});
    defer std.testing.allocator.free(summary_size);
    try std.testing.expect(std.mem.indexOf(u8, summary, summary_size) != null);
    try std.testing.expect(std.mem.indexOf(u8, summary, "lines omitted") != null);
}

test "artifact summary bounds a large stderr preview and keeps the whole stderr retrievable" {
    var artifact_root = TestArtifactRoot.init();
    defer artifact_root.deinit();

    const stderr_fill = try std.testing.allocator.alloc(u8, 4096);
    defer std.testing.allocator.free(stderr_fill);
    @memset(stderr_fill, 'e');
    var made = try makeTextResultWithArtifact(std.testing.allocator, .{
        .tool_name = "shell_execute",
        .call_id = "large-stderr",
        .text = "tiny stdout\n",
        .stderr = stderr_fill,
        .limits = .{ .shell = 4 },
    });
    defer made.deinit(std.testing.allocator);
    try std.testing.expect(made.compressed);

    const summary = made.result.content.slice()[0].text.text;
    try std.testing.expect(std.mem.indexOf(u8, summary, stderr_fill) == null);
    try std.testing.expect(summary.len < stderr_fill.len);
    try std.testing.expect(std.mem.indexOf(u8, summary, " bytes, 4 lines) is saved at ") != null);

    const path = made.artifact_path orelse return error.MissingArtifactPath;
    const retrieved = try retrieveArtifact(std.testing.allocator, path, 8192);
    defer std.testing.allocator.free(retrieved);
    const prefix = "tiny stdout\n\nstderr:\n";
    try std.testing.expectEqualStrings(prefix, retrieved[0..prefix.len]);
    try std.testing.expectEqual(prefix.len + stderr_fill.len, retrieved.len);
    try std.testing.expectEqual(@as(?u64, retrieved.len), made.result.artifacts.slice()[0].byte_size);
}

test "stderr-only artifact retrieves from the ArtifactStore backend with matching byte_size" {
    const allocator = std.testing.allocator;
    var tmp = std.testing.tmpDir(.{});
    const root_path = try std.fs.path.join(allocator, &.{ ".zig-cache", "tmp", &tmp.sub_path, "artifacts" });
    defer allocator.free(root_path);
    try compat.fs.createDir(compat.fs.getCwd(), root_path);
    var store = try artifact_store.ArtifactStore.initWithPath(allocator, root_path, null);
    defer {
        store.deinit();
        tmp.cleanup();
    }

    var made = try makeTextResultWithArtifact(allocator, .{ .tool_name = "search_text", .call_id = "stderr-only", .text = "", .stderr = "stderr marker\n", .force_artifact = true, .store = &store });
    defer made.deinit(allocator);
    try std.testing.expect(made.compressed);
    try std.testing.expectEqual(@as(?[]const u8, null), made.artifact_path);

    const reference = made.result.artifacts.slice()[0];
    const expected = "\nstderr:\nstderr marker\n";
    try std.testing.expectEqual(@as(?u64, expected.len), reference.byte_size);
    try std.testing.expect(std.mem.indexOf(u8, made.result.content.slice()[0].text.text, " bytes, 3 lines) is saved at ") != null);
    var stored = try store.read(reference.artifact_id);
    defer stored.deinit(allocator);
    try std.testing.expectEqualStrings(expected, stored.content);
    try std.testing.expectEqual(@as(?u64, expected.len), stored.reference.byte_size);

    var empty = try makeTextResultWithArtifact(allocator, .{ .tool_name = "search_text", .call_id = "empty", .text = "", .stderr = "", .force_artifact = true, .store = &store });
    defer empty.deinit(allocator);
    try std.testing.expect(empty.compressed);
    const empty_reference = empty.result.artifacts.slice()[0];
    try std.testing.expectEqual(@as(?u64, 0), empty_reference.byte_size);
    try std.testing.expect(std.mem.indexOf(u8, empty.result.content.slice()[0].text.text, "(0 bytes, 0 lines)") != null);
    var empty_stored = try store.read(empty_reference.artifact_id);
    defer empty_stored.deinit(allocator);
    try std.testing.expectEqualStrings("", empty_stored.content);
}

test "empty stderr stores exactly the stdout bytes and the inline control stays artifact-free" {
    var artifact_root = TestArtifactRoot.init();
    defer artifact_root.deinit();

    const stdout_only = "only stdout\n";
    var stored_result = try makeTextResultWithArtifact(std.testing.allocator, .{ .tool_name = "file_read", .call_id = "stdout-only", .text = stdout_only, .limits = .{ .file = 4 } });
    defer stored_result.deinit(std.testing.allocator);
    try std.testing.expect(stored_result.compressed);
    const path = stored_result.artifact_path orelse return error.MissingArtifactPath;
    const retrieved = try retrieveArtifact(std.testing.allocator, path, 1024);
    defer std.testing.allocator.free(retrieved);
    try std.testing.expectEqualStrings(stdout_only, retrieved);
    try std.testing.expect(std.mem.indexOf(u8, retrieved, "stderr") == null);
    try std.testing.expectEqual(@as(?u64, stdout_only.len), stored_result.result.artifacts.slice()[0].byte_size);

    var inline_result = try makeTextResultWithArtifact(std.testing.allocator, .{ .tool_name = "file_read", .call_id = "inline", .text = "inline stdout\n", .stderr = "inline stderr\n", .limits = .{ .file = 1024 } });
    defer inline_result.deinit(std.testing.allocator);
    try std.testing.expect(!inline_result.compressed);
    try std.testing.expectEqual(@as(usize, 0), inline_result.result.artifacts.slice().len);
    try std.testing.expectEqualStrings("inline stdout\n\nstderr:\ninline stderr\n", inline_result.result.content.slice()[0].text.text);

    var stderr_only_inline = try makeTextResultWithArtifact(std.testing.allocator, .{ .tool_name = "file_read", .call_id = "stderr-inline", .text = "", .stderr = "kept inline\n", .limits = .{ .file = 1024 } });
    defer stderr_only_inline.deinit(std.testing.allocator);
    try std.testing.expect(!stderr_only_inline.compressed);
    try std.testing.expectEqual(@as(usize, 0), stderr_only_inline.result.artifacts.slice().len);
    try std.testing.expectEqual(stderr_only_inline.raw_bytes, stderr_only_inline.result.content.slice()[0].text.text.len);
    try std.testing.expect(std.mem.indexOf(u8, stderr_only_inline.result.content.slice()[0].text.text, "kept inline\n") != null);
}

test "artifact retrieval rejects symlink targets" {
    if (builtin.os.tag == .windows) return error.SkipZigTest;
    var artifact_root = TestArtifactRoot.init();
    defer artifact_root.deinit();
    const root = artifactRoot();
    root.createDirPath(defaultIo(), ".oxap/tool-artifacts") catch |err| switch (err) {
        error.PathAlreadyExists => {},
        else => return err,
    };
    defer cleanupArtifacts() catch {};
    try root.writeFile(defaultIo(), .{ .sub_path = ".oxap/artifact-outside.txt", .data = "secret" });
    defer root.deleteFile(defaultIo(), ".oxap/artifact-outside.txt") catch {};
    try root.symLink(defaultIo(), "../artifact-outside.txt", ".oxap/tool-artifacts/link.txt", .{ .is_directory = false });
    try std.testing.expectError(error.InvalidArtifactReference, retrieveArtifact(std.testing.allocator, ".oxap/tool-artifacts/link.txt", 1024));
}

test "output limits classify the built-in names whatever their case" {
    const limits = ToolOutputLimits{ .shell = 8, .file = 16, .search = 24, .fallback = 4 };
    try std.testing.expectEqual(@as(usize, 8), limits.forTool("Shell"));
    try std.testing.expectEqual(@as(usize, 16), limits.forTool("Read"));
    try std.testing.expectEqual(@as(usize, 16), limits.forTool("Edit"));
    try std.testing.expectEqual(@as(usize, 16), limits.forTool("Write"));
    try std.testing.expectEqual(@as(usize, 4), limits.forTool("Output"));
}

test "a workspace with no state stores tool artifacts under .oxap" {
    var artifact_root = TestArtifactRoot.init();
    defer artifact_root.deinit();
    const reference = try storeArtifact(std.testing.allocator, "call", "body");
    defer std.testing.allocator.free(reference);
    try std.testing.expectEqualStrings(".oxap/tool-artifacts/call.txt", reference);
    const read = try retrieveArtifact(std.testing.allocator, reference, 1024);
    defer std.testing.allocator.free(read);
    try std.testing.expectEqualStrings("body", read);
}

