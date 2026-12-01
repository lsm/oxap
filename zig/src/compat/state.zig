const std = @import("std");
const fs = @import("fs.zig");

pub const dir_name = ".oxap";
const legacy_dir_name = ".oapx";

pub const Unmigrated = struct {
    legacy: []const u8,
    expected: []const u8,
};

pub fn unmigratedUnder(allocator: std.mem.Allocator, base: []const u8) !?Unmigrated {
    const expected = try std.fs.path.join(allocator, &.{ base, dir_name });
    errdefer allocator.free(expected);
    const legacy = try std.fs.path.join(allocator, &.{ base, legacy_dir_name });
    errdefer allocator.free(legacy);
    if (fs.fileKind(fs.getCwd(), expected) == .absent and fs.fileKind(fs.getCwd(), legacy) == .directory) {
        return .{ .legacy = legacy, .expected = expected };
    }
    allocator.free(legacy);
    allocator.free(expected);
    return null;
}

fn expectUnmigrated(layout: []const []const u8, kind: enum { file, directory }, want: bool) !void {
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    for (layout) |name| switch (kind) {
        .directory => try tmp.dir.createDirPath(std.testing.io, name),
        .file => try tmp.dir.writeFile(std.testing.io, .{ .sub_path = name, .data = "" }),
    };
    const base = try tmp.dir.realPathFileAlloc(std.testing.io, ".", std.testing.allocator);
    defer std.testing.allocator.free(base);
    const found = try unmigratedUnder(std.testing.allocator, base);
    try std.testing.expectEqual(want, found != null);
    if (found) |paths| {
        defer std.testing.allocator.free(paths.legacy);
        defer std.testing.allocator.free(paths.expected);
        try std.testing.expect(std.mem.endsWith(u8, paths.legacy, "/.oapx"));
        try std.testing.expect(std.mem.endsWith(u8, paths.expected, "/.oxap"));
    }
}

test "only a legacy state directory needs migration" {
    try expectUnmigrated(&.{legacy_dir_name}, .directory, true);
}

test "a base with no state or with both directories needs no migration" {
    try expectUnmigrated(&.{}, .directory, false);
    try expectUnmigrated(&.{ legacy_dir_name, dir_name }, .directory, false);
}

test "a legacy name that is a file, not a directory, is not taken as state" {
    try expectUnmigrated(&.{legacy_dir_name}, .file, false);
}
