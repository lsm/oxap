const std = @import("std");

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize = b.standardOptimizeOption(.{});
    const repeat_mod = b.createModule(.{ .root_source_file = b.path("src/compat/repeat.zig"), .target = target, .optimize = optimize });
    const repeat_test = b.addTest(.{ .root_module = repeat_mod });
    const reactor_mod = b.createModule(.{ .root_source_file = b.path("src/reactor/poller_test.zig"), .target = target, .optimize = optimize, .link_libc = true });
    const reactor_test = b.addTest(.{ .root_module = reactor_mod });
    const test_unit_reactor_step = b.step("test-unit-reactor", "Run the reactor primitive tests");
    test_unit_reactor_step.dependOn(&b.addRunArtifact(reactor_test).step);
    const manifest: struct {
        name: @TypeOf(.oxap),
        version: []const u8,
        minimum_zig_version: []const u8,
        dependencies: struct { zigzag: struct { path: []const u8 } },
        paths: []const []const u8,
        fingerprint: u64,
    } = @import("build.zig.zon");
    const version = b.option([]const u8, "version", "The version oxap reports; defaults to build.zig.zon's") orelse manifest.version;
    const version_options = b.addOptions();
    version_options.addOption([]const u8, "version", version);
    const version_module = version_options.createModule();
    const harness_pins_mod = harnessPinsModule(b);
    const zigzag_dep = b.dependency("zigzag", .{
        .target = target,
        .optimize = optimize,
    });
    const zigzag_mod = zigzag_dep.module("zigzag");

    const schema_bytes_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/schema_bytes.zig"),
        .target = target,
        .optimize = optimize,
    });
    schema_bytes_mod.addAnonymousImport("schema_action", .{
        .root_source_file = b.path("../schema/v0.1/action.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_auth", .{
        .root_source_file = b.path("../schema/v0.1/auth.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_capabilities", .{
        .root_source_file = b.path("../schema/v0.1/capabilities.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_common", .{
        .root_source_file = b.path("../schema/v0.1/common.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_envelope", .{
        .root_source_file = b.path("../schema/v0.1/envelope.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_inference", .{
        .root_source_file = b.path("../schema/v0.1/inference.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_interaction", .{
        .root_source_file = b.path("../schema/v0.1/interaction.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_manifest", .{
        .root_source_file = b.path("../schema/v0.1/manifest.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_pack", .{
        .root_source_file = b.path("../schema/v0.1/pack.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_provider_envelope", .{
        .root_source_file = b.path("../schema/v0.1/provider-envelope.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_provider", .{
        .root_source_file = b.path("../schema/v0.1/provider.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_run", .{
        .root_source_file = b.path("../schema/v0.1/run.schema.json"),
    });
    schema_bytes_mod.addAnonymousImport("schema_session", .{
        .root_source_file = b.path("../schema/v0.1/session.schema.json"),
    });
    const usage_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/usage.zig"),
        .target = target,
        .optimize = optimize,
    });
    const jsonschema_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/jsonschema.zig"),
        .target = target,
        .optimize = optimize,
    });
    jsonschema_mod.addImport("schema_bytes", schema_bytes_mod);
    jsonschema_mod.addImport("usage", usage_mod);
    const jsonschema_test = b.addTest(.{ .root_module = jsonschema_mod });
    const gate_options = b.addOptions();
    gate_options.addOption([]const u8, "repository_root", buildPath(b, ".."));
    const fixture_gate_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/fixture_gate.zig"),
        .target = target,
        .optimize = optimize,
    });
    fixture_gate_mod.addImport("jsonschema", jsonschema_mod);
    fixture_gate_mod.addOptions("build_options", gate_options);
    const packs_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/packs.zig"),
        .target = target,
        .optimize = optimize,
    });
    packs_mod.addImport("jsonschema", jsonschema_mod);
    packs_mod.addImport("schema_bytes", schema_bytes_mod);
    fixture_gate_mod.addImport("packs", packs_mod);
    const tolerate_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/tolerate.zig"),
        .target = target,
        .optimize = optimize,
    });
    fixture_gate_mod.addImport("tolerate", tolerate_mod);
    const decode_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/decode.zig"),
        .target = target,
        .optimize = optimize,
    });
    decode_mod.addImport("usage", usage_mod);
    fixture_gate_mod.addImport("decode", decode_mod);
    const decode_test = b.addTest(.{ .root_module = decode_mod });
    const re2_mod = b.createModule(.{ .root_source_file = b.path("src/validation/re2.zig"), .target = target, .optimize = optimize });
    const semantic_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/semantic.zig"),
        .target = target,
        .optimize = optimize,
    });
    semantic_mod.addImport("jsonschema", jsonschema_mod);
    jsonschema_mod.addImport("re2", re2_mod);
    semantic_mod.addImport("re2", re2_mod);
    const re2_test = b.addTest(.{ .root_module = re2_mod });
    const semantic_test = b.addTest(.{ .root_module = semantic_mod });
    const provider_semantic_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/provider_semantic.zig"),
        .target = target,
        .optimize = optimize,
    });
    const validator_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/validator.zig"),
        .target = target,
        .optimize = optimize,
    });
    validator_mod.addImport("repeat", repeat_mod);
    validator_mod.addImport("jsonschema", jsonschema_mod);
    validator_mod.addImport("packs", packs_mod);
    validator_mod.addImport("semantic", semantic_mod);
    validator_mod.addImport("tolerate", tolerate_mod);
    validator_mod.addOptions("build_options", gate_options);
    const packs_test = b.addTest(.{ .root_module = packs_mod });
    const validator_test = b.addTest(.{ .root_module = validator_mod });
    const semantic_gate_mod = b.createModule(.{
        .root_source_file = b.path("src/validation/semantic_gate.zig"),
        .target = target,
        .optimize = optimize,
    });
    semantic_gate_mod.addImport("semantic", semantic_mod);
    semantic_gate_mod.addImport("packs", packs_mod);
    semantic_gate_mod.addImport("provider_semantic", provider_semantic_mod);
    const provider_semantic_test = b.addTest(.{ .root_module = provider_semantic_mod });
    semantic_gate_mod.addOptions("build_options", gate_options);
    const semantic_gate_test = b.addTest(.{ .root_module = semantic_gate_mod });

    const protocol_oxap_types_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/types.zig"),
        .target = target,
        .optimize = optimize,
    });
    const agent_wire_mod = protocol_oxap_types_mod;
    semantic_mod.addImport("oxap_types", agent_wire_mod);

    const adapter_corpus_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/corpus.zig"),
        .target = target,
        .optimize = optimize,
    });
    adapter_corpus_mod.addOptions("build_options", gate_options);
    const adapter_corpus_test = b.addTest(.{ .root_module = adapter_corpus_mod });
    const pi_corpus_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/pi/corpus.zig"),
        .target = target,
        .optimize = optimize,
    });
    pi_corpus_mod.addImport("harness_pins", harness_pins_mod);
    pi_corpus_mod.addImport("oxap_types", protocol_oxap_types_mod);
    pi_corpus_mod.addImport("corpus", adapter_corpus_mod);
    pi_corpus_mod.addOptions("build_options", gate_options);
    const pi_corpus_test = b.addTest(.{ .root_module = pi_corpus_mod });

    const deepseek_session_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/deepseek/corpus.zig"),
        .target = target,
        .optimize = optimize,
    });

    deepseek_session_mod.addImport("harness_pins", harness_pins_mod);
    deepseek_session_mod.addImport("oxap_types", protocol_oxap_types_mod);
    deepseek_session_mod.addImport("corpus", adapter_corpus_mod);
    deepseek_session_mod.addOptions("build_options", gate_options);
    const deepseek_session_test = b.addTest(.{ .root_module = deepseek_session_mod });

    const test_unit_adapter_step = b.step("test-unit-adapter", "Run the shared adapter corpus harness tests");
    const test_unit_hub_step = b.step("test-unit-hub", "Run the multi-session hub core and stdio wire unit tests");
    const compile_hub_step = b.step("compile-hub", "Compile the multi-session hub core and stdio wire without running them");

    test_unit_adapter_step.dependOn(&b.addRunArtifact(adapter_corpus_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(pi_corpus_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(deepseek_session_test).step);
    const tolerate_test = b.addTest(.{ .root_module = tolerate_mod });
    const fixture_gate_test = b.addTest(.{ .root_module = fixture_gate_mod });

    const schema_bytes_test = b.addTest(.{ .root_module = schema_bytes_mod });
    const test_unit_validation_step = b.step("test-unit-validation", "Run validation unit tests");
    test_unit_validation_step.dependOn(&b.addRunArtifact(schema_bytes_test).step);
    test_unit_validation_step.dependOn(&b.addRunArtifact(jsonschema_test).step);
    test_unit_validation_step.dependOn(&b.addRunArtifact(tolerate_test).step);
    test_unit_validation_step.dependOn(&b.addRunArtifact(packs_test).step);
    test_unit_validation_step.dependOn(&b.addRunArtifact(validator_test).step);
    test_unit_validation_step.dependOn(&b.addRunArtifact(fixture_gate_test).step);
    test_unit_validation_step.dependOn(&b.addRunArtifact(semantic_test).step);
    test_unit_validation_step.dependOn(&b.addRunArtifact(re2_test).step);
    test_unit_validation_step.dependOn(&b.addRunArtifact(provider_semantic_test).step);
    test_unit_validation_step.dependOn(&b.addRunArtifact(semantic_gate_test).step);
    test_unit_validation_step.dependOn(&b.addRunArtifact(decode_test).step);

    const deepseek_rpc_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/deepseek/rpc.zig"),
        .target = target,
        .optimize = optimize,
    });
    const deepseek_rpc_test = b.addTest(.{ .root_module = deepseek_rpc_mod });

    const ai_types_mod = b.createModule(.{
        .root_source_file = b.path("src/ai_types.zig"),
        .target = target,
        .optimize = optimize,
    });

    const event_stream_mod = b.createModule(.{
        .root_source_file = b.path("src/event_stream.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
        },
    });

    ai_types_mod.addImport("event_stream", event_stream_mod);

    const sse_parser_mod = b.createModule(.{
        .root_source_file = b.path("src/providers/sse_parser.zig"),
        .target = target,
        .optimize = optimize,
    });

    const provider_error_detail_mod = b.createModule(.{
        .root_source_file = b.path("src/providers/error_detail.zig"),
        .target = target,
        .optimize = optimize,
    });

    const json_writer_mod = b.createModule(.{
        .root_source_file = b.path("src/json/writer.zig"),
        .target = target,
        .optimize = optimize,
    });
    const json_writer_test = b.addTest(.{ .root_module = json_writer_mod });
    const json_encode_mod = b.createModule(.{
        .root_source_file = b.path("src/json/encode.zig"),
        .target = target,
        .optimize = optimize,
    });
    const json_encode_test = b.addTest(.{ .root_module = json_encode_mod });

    const owned_slice_mod = b.createModule(.{
        .root_source_file = b.path("src/owned_slice.zig"),
        .target = target,
        .optimize = optimize,
    });

    ai_types_mod.addImport("owned_slice", owned_slice_mod);

    const string_builder_mod = b.createModule(.{
        .root_source_file = b.path("src/string_builder.zig"),
        .target = target,
        .optimize = optimize,
    });

    const hive_array_mod = b.createModule(.{
        .root_source_file = b.path("src/hive_array.zig"),
        .target = target,
        .optimize = optimize,
    });

    const http_client_patcher = b.addExecutable(.{
        .name = "patch-http-client",
        .root_module = b.createModule(.{ .root_source_file = b.path("src/compat/patch_http_client.zig"), .target = b.graph.host }),
    });
    const patch_http_client = b.addRunArtifact(http_client_patcher);
    patch_http_client.addFileArg(std.Build.LazyPath.zig_lib.path(b, "std/http/Client.zig"));
    const http_client_module = b.createModule(.{
        .root_source_file = patch_http_client.addOutputFileArg("Client.zig"),
        .target = target,
        .optimize = optimize,
    });
    const compat_mod = b.createModule(.{
        .root_source_file = b.path("src/compat/mod.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "sse_parser", .module = sse_parser_mod },
            .{ .name = "http_client", .module = http_client_module },
        },
    });

    ai_types_mod.addImport("compat", compat_mod);

    const connect_probe = b.addExecutable(.{
        .name = "http-connect-probe",
        .root_module = b.createModule(.{
            .root_source_file = b.path("../.claude/skills/verify/scripts/http-connect-probe.zig"),
            .target = target,
            .optimize = optimize,
            .link_libc = true,
            .imports = &.{.{ .name = "compat", .module = compat_mod }},
        }),
    });
    const install_connect_probe = b.addInstallArtifact(connect_probe, .{});
    b.step("build-http-connect-probe", "Build the authenticated HTTPS CONNECT journey probe").dependOn(&install_connect_probe.step);

    const bounded_output_mod = b.createModule(.{
        .root_source_file = b.path("src/transports/bounded_output.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const endpoint_signals_mod = b.createModule(.{
        .root_source_file = b.path("src/transports/endpoint_signals.zig"),
        .target = target,
        .optimize = optimize,
    });

    const claude_rpc_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/claude/rpc.zig"),
        .target = target,
        .optimize = optimize,
    });
    const claude_rpc_test = b.addTest(.{ .root_module = claude_rpc_mod });

    const pi_rpc_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/pi/rpc.zig"),
        .target = target,
        .optimize = optimize,
    });
    const pi_rpc_test = b.addTest(.{ .root_module = pi_rpc_mod });
    const adapter_goquote_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/goquote.zig"),
        .target = target,
        .optimize = optimize,
    });
    const adapter_goquote_test = b.addTest(.{ .root_module = adapter_goquote_mod });

    const adapter_gojson_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/gojson.zig"),
        .target = target,
        .optimize = optimize,
    });
    const adapter_gojson_test = b.addTest(.{ .root_module = adapter_gojson_mod });
    const adapter_process_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/process.zig"),
        .target = target,
        .optimize = optimize,
    });
    const adapter_process_test = b.addTest(.{ .root_module = adapter_process_mod });

    const hermes_rpc_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/hermes/rpc.zig"),
        .target = target,
        .optimize = optimize,
    });
    hermes_rpc_mod.addImport("gojson", adapter_gojson_mod);
    hermes_rpc_mod.addImport("goquote", adapter_goquote_mod);
    const hermes_session_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/hermes/session.zig"),
        .target = target,
        .optimize = optimize,
    });
    hermes_session_mod.addImport("harness_pins", harness_pins_mod);
    hermes_session_mod.addImport("oxap_types", protocol_oxap_types_mod);
    const hermes_session_test = b.addTest(.{ .root_module = hermes_session_mod });
    hermes_session_mod.addImport("rpc", hermes_rpc_mod);
    hermes_session_mod.addImport("goquote", adapter_goquote_mod);
    const hermes_rpc_test = b.addTest(.{ .root_module = hermes_rpc_mod });
    const hermes_corpus_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/hermes/corpus.zig"),
        .target = target,
        .optimize = optimize,
    });
    hermes_corpus_mod.addImport("harness_pins", harness_pins_mod);
    hermes_corpus_mod.addImport("corpus", adapter_corpus_mod);
    hermes_corpus_mod.addImport("rpc", hermes_rpc_mod);
    hermes_corpus_mod.addImport("session", hermes_session_mod);
    hermes_corpus_mod.addOptions("build_options", gate_options);
    const hermes_corpus_test = b.addTest(.{ .root_module = hermes_corpus_mod });

    const acp_rpc_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/acp/rpc.zig"),
        .target = target,
        .optimize = optimize,
    });
    acp_rpc_mod.addImport("gojson", adapter_gojson_mod);
    const acp_rpc_test = b.addTest(.{ .root_module = acp_rpc_mod });

    const acp_session_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/acp/session.zig"),
        .target = target,
        .optimize = optimize,
    });

    acp_session_mod.addImport("harness_pins", harness_pins_mod);
    acp_session_mod.addImport("oxap_types", protocol_oxap_types_mod);
    acp_session_mod.addImport("rpc", acp_rpc_mod);
    deepseek_session_mod.addImport("goquote", adapter_goquote_mod);
    deepseek_session_mod.addImport("gojson", adapter_gojson_mod);
    deepseek_rpc_mod.addImport("gojson", adapter_gojson_mod);
    acp_session_mod.addImport("goquote", adapter_goquote_mod);
    acp_session_mod.addImport("gojson", adapter_gojson_mod);
    const acp_session_test = b.addTest(.{ .root_module = acp_session_mod });

    const claude_session_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/claude/session.zig"),
        .target = target,
        .optimize = optimize,
    });

    claude_session_mod.addImport("harness_pins", harness_pins_mod);
    claude_session_mod.addImport("oxap_types", protocol_oxap_types_mod);
    claude_rpc_mod.addImport("goquote", adapter_goquote_mod);
    claude_rpc_mod.addImport("gojson", adapter_gojson_mod);
    claude_session_mod.addImport("rpc", claude_rpc_mod);
    claude_session_mod.addImport("json_encode", json_encode_mod);
    const claude_session_test = b.addTest(.{ .root_module = claude_session_mod });

    const oxap_endpoint_client_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/endpoint_client.zig"),
        .target = target,
        .optimize = optimize,
    });
    oxap_endpoint_client_mod.addImport("compat", compat_mod);
    const oxap_endpoint_client_test = b.addTest(.{ .root_module = oxap_endpoint_client_mod });

    const acp_corpus_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/acp/corpus.zig"),
        .target = target,
        .optimize = optimize,
    });

    acp_corpus_mod.addImport("harness_pins", harness_pins_mod);
    acp_corpus_mod.addImport("rpc", acp_rpc_mod);
    acp_corpus_mod.addImport("session", acp_session_mod);
    acp_corpus_mod.addImport("adapter_corpus", adapter_corpus_mod);
    const acp_corpus_test = b.addTest(.{ .root_module = acp_corpus_mod });

    const claude_backend_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/claude/backend.zig"),
        .target = target,
        .optimize = optimize,
    });
    claude_backend_mod.addImport("repeat", repeat_mod);
    claude_backend_mod.addImport("rpc", claude_rpc_mod);
    claude_backend_mod.addImport("session", claude_session_mod);
    claude_backend_mod.addImport("process", adapter_process_mod);
    const claude_backend_test = b.addTest(.{ .root_module = claude_backend_mod });

    const claude_corpus_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/claude/corpus.zig"),
        .target = target,
        .optimize = optimize,
    });

    claude_corpus_mod.addImport("harness_pins", harness_pins_mod);
    claude_corpus_mod.addImport("rpc", claude_rpc_mod);
    claude_corpus_mod.addImport("session", claude_session_mod);
    claude_corpus_mod.addImport("adapter_corpus", adapter_corpus_mod);
    const claude_corpus_test = b.addTest(.{ .root_module = claude_corpus_mod });

    const adapter_gomarshal_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/gomarshal.zig"),
        .target = target,
        .optimize = optimize,
    });
    const adapter_gomarshal_test = b.addTest(.{ .root_module = adapter_gomarshal_mod });

    const opencode_native_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/opencode/native.zig"),
        .target = target,
        .optimize = optimize,
    });
    opencode_native_mod.addImport("repeat", repeat_mod);

    opencode_native_mod.addImport("harness_pins", harness_pins_mod);
    opencode_native_mod.addImport("gojson", adapter_gojson_mod);
    opencode_native_mod.addImport("goquote", adapter_goquote_mod);
    opencode_native_mod.addImport("gomarshal", adapter_gomarshal_mod);
    opencode_native_mod.addImport("json_encode", json_encode_mod);
    const opencode_native_test = b.addTest(.{ .root_module = opencode_native_mod });

    const copilot_native_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/copilot/native.zig"),
        .target = target,
        .optimize = optimize,
    });
    copilot_native_mod.addImport("gojson", adapter_gojson_mod);
    copilot_native_mod.addImport("harness_pins", harness_pins_mod);
    const copilot_native_test = b.addTest(.{ .root_module = copilot_native_mod });

    const copilot_session_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/copilot/session.zig"),
        .target = target,
        .optimize = optimize,
    });
    copilot_session_mod.addImport("native", copilot_native_mod);
    copilot_session_mod.addImport("oxap_types", protocol_oxap_types_mod);
    const copilot_session_test = b.addTest(.{ .root_module = copilot_session_mod });

    const opencode_httpapi_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/opencode/httpapi.zig"),
        .target = target,
        .optimize = optimize,
    });
    opencode_httpapi_mod.addImport("repeat", repeat_mod);
    opencode_httpapi_mod.addImport("native", opencode_native_mod);
    opencode_httpapi_mod.addImport("sse_parser", sse_parser_mod);
    opencode_httpapi_mod.addImport("goquote", adapter_goquote_mod);
    opencode_httpapi_mod.addImport("gomarshal", adapter_gomarshal_mod);
    const opencode_httpapi_test = b.addTest(.{ .root_module = opencode_httpapi_mod });

    const opencode_session_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/opencode/session.zig"),
        .target = target,
        .optimize = optimize,
    });

    opencode_session_mod.addImport("harness_pins", harness_pins_mod);
    opencode_session_mod.addImport("oxap_types", protocol_oxap_types_mod);
    opencode_session_mod.addImport("native", opencode_native_mod);
    opencode_session_mod.addImport("gomarshal", adapter_gomarshal_mod);
    const opencode_session_test = b.addTest(.{ .root_module = opencode_session_mod });

    const opencode_client_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/opencode/client.zig"),
        .target = target,
        .optimize = optimize,
    });
    opencode_client_mod.addImport("repeat", repeat_mod);
    opencode_client_mod.addImport("compat", compat_mod);
    opencode_client_mod.addImport("httpapi", opencode_httpapi_mod);
    const opencode_client_test = b.addTest(.{ .root_module = opencode_client_mod });

    const opencode_server_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/opencode/server.zig"),
        .target = target,
        .optimize = optimize,
    });
    opencode_server_mod.addImport("compat", compat_mod);
    opencode_server_mod.addImport("client", opencode_client_mod);
    opencode_server_mod.addImport("httpapi", opencode_httpapi_mod);
    opencode_server_mod.addImport("harness_pins", harness_pins_mod);
    const opencode_server_test = b.addTest(.{ .root_module = opencode_server_mod });

    const opencode_install_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/opencode/install.zig"),
        .target = target,
        .optimize = optimize,
    });
    opencode_install_mod.addImport("compat", compat_mod);
    opencode_install_mod.addImport("harness_pins", harness_pins_mod);
    const opencode_install_test = b.addTest(.{ .root_module = opencode_install_mod });

    const opencode_corpus_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/opencode/corpus.zig"),
        .target = target,
        .optimize = optimize,
    });

    opencode_corpus_mod.addImport("harness_pins", harness_pins_mod);
    opencode_corpus_mod.addImport("adapter_corpus", adapter_corpus_mod);
    opencode_corpus_mod.addImport("native", opencode_native_mod);
    opencode_corpus_mod.addImport("httpapi", opencode_httpapi_mod);
    opencode_corpus_mod.addImport("session", opencode_session_mod);
    opencode_corpus_mod.addImport("gomarshal", adapter_gomarshal_mod);
    opencode_corpus_mod.addImport("jsonschema", jsonschema_mod);
    opencode_corpus_mod.addImport("semantic", semantic_mod);
    const opencode_corpus_test = b.addTest(.{ .root_module = opencode_corpus_mod });

    const codex_rpc_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/codex/rpc.zig"),
        .target = target,
        .optimize = optimize,
    });
    codex_rpc_mod.addImport("gojson", adapter_gojson_mod);
    const codex_rpc_test = b.addTest(.{ .root_module = codex_rpc_mod });

    const codex_native_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/codex/native.zig"),
        .target = target,
        .optimize = optimize,
    });

    codex_native_mod.addImport("harness_pins", harness_pins_mod);
    codex_native_mod.addImport("gojson", adapter_gojson_mod);
    const codex_native_test = b.addTest(.{ .root_module = codex_native_mod });

    const codex_session_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/codex/session.zig"),
        .target = target,
        .optimize = optimize,
    });

    codex_session_mod.addImport("harness_pins", harness_pins_mod);
    codex_session_mod.addImport("rpc", codex_rpc_mod);
    codex_session_mod.addImport("native", codex_native_mod);
    codex_session_mod.addImport("jsonschema", jsonschema_mod);
    const codex_session_test = b.addTest(.{ .root_module = codex_session_mod });

    const codex_conversation = b.path(b.fmt("../{s}-writes/conversation-v2.json", .{currentHarnessCorpus(b, "codex-app-server")}));
    const codex_corpus_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/codex/corpus.zig"),
        .target = target,
        .optimize = optimize,
    });

    codex_corpus_mod.addImport("harness_pins", harness_pins_mod);
    codex_corpus_mod.addImport("rpc", codex_rpc_mod);
    codex_corpus_mod.addImport("native", codex_native_mod);
    codex_corpus_mod.addImport("session", codex_session_mod);
    codex_corpus_mod.addImport("adapter_corpus", adapter_corpus_mod);
    codex_corpus_mod.addImport("semantic", semantic_mod);
    codex_corpus_mod.addImport("jsonschema", jsonschema_mod);
    codex_corpus_mod.addAnonymousImport("codex_conversation", .{ .root_source_file = codex_conversation });
    codex_corpus_mod.addOptions("build_options", gate_options);
    const codex_corpus_test = b.addTest(.{ .root_module = codex_corpus_mod });

    const provider_catalog_data_mod = providerCatalogDataModule(b, target, optimize);
    const provider_catalog_mod = b.createModule(.{
        .root_source_file = b.path("src/provider_catalog.zig"),
        .target = target,
        .optimize = optimize,
    });
    provider_catalog_mod.addImport("data", provider_catalog_data_mod);
    provider_catalog_mod.addImport("ai_types", ai_types_mod);
    provider_catalog_mod.addImport("compat", compat_mod);
    const provider_catalog_test = b.addTest(.{ .root_module = provider_catalog_mod });

    const provider_base_url_mod = b.createModule(.{
        .root_source_file = b.path("src/provider_base_url.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
        },
    });

    const streaming_json_mod = b.createModule(.{
        .root_source_file = b.path("src/streaming_json.zig"),
        .target = target,
        .optimize = optimize,
    });

    const tool_call_tracker_mod = b.createModule(.{
        .root_source_file = b.path("src/tool_call_tracker.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "streaming_json", .module = streaming_json_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
        },
    });

    const artifact_store_mod = b.createModule(.{
        .root_source_file = b.path("src/artifact/store.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
        },
    });

    const oauth_storage_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/oauth/storage.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
        },
    });
    if (target.result.os.tag == .macos) {
        if (macOsSdkDir(b)) |sdk_dir| {
            const frameworks_dir = std.fs.path.join(
                b.allocator,
                &.{ sdk_dir, "System/Library/Frameworks" },
            ) catch @panic("OOM");
            oauth_storage_mod.addFrameworkPath(.{ .cwd_relative = frameworks_dir });
            const libraries_dir = std.fs.path.join(b.allocator, &.{ sdk_dir, "usr/lib" }) catch @panic("OOM");
            oauth_storage_mod.addLibraryPath(.{ .cwd_relative = libraries_dir });
        }
        oauth_storage_mod.linkFramework("Security", .{});
        oauth_storage_mod.linkFramework("CoreFoundation", .{});
    }

    const refresh_lock_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/oauth/refresh_lock.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const api_registry_mod = b.createModule(.{
        .root_source_file = b.path("src/api_registry.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "oauth/storage", .module = oauth_storage_mod },
        },
    });

    const github_copilot_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/oauth/github_copilot.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const oauth_utils_pkce_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/oauth/pkce.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const oauth_loopback_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/oauth/loopback.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const oauth_anthropic_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/oauth/anthropic.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "oauth/pkce", .module = oauth_utils_pkce_mod },
            .{ .name = "oauth/loopback", .module = oauth_loopback_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const oauth_openai_codex_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/oauth/openai_codex.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oauth/pkce", .module = oauth_utils_pkce_mod },
            .{ .name = "oauth/loopback", .module = oauth_loopback_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const custom_providers_mod = b.createModule(.{
        .root_source_file = b.path("src/custom_providers.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "provider_base_url", .module = provider_base_url_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
        },
    });
    const custom_providers_test = b.addTest(.{ .root_module = custom_providers_mod });

    const auth_resolver_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/auth_resolver.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oauth/storage", .module = oauth_storage_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "custom_providers", .module = custom_providers_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "provider_base_url", .module = provider_base_url_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
        },
    });

    const provider_credential_mod = b.createModule(.{
        .root_source_file = b.path("src/provider_credential.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "auth_resolver", .module = auth_resolver_mod },
        },
    });
    const provider_credential_test = b.addTest(.{ .root_module = provider_credential_mod });

    const auth_provider_defs_mod = b.createModule(.{
        .root_source_file = b.path("src/auth/providers.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const provider_caps_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/provider_caps.zig"),
        .target = target,
        .optimize = optimize,
    });

    const overflow_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/overflow.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
        },
    });

    const retry_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/retry.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "overflow", .module = overflow_mod },
        },
    });

    const oom_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/oom.zig"),
        .target = target,
        .optimize = optimize,
    });

    const sanitize_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/sanitize.zig"),
        .target = target,
        .optimize = optimize,
    });

    const pre_transform_mod = b.createModule(.{
        .root_source_file = b.path("src/utils/pre_transform.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "string_builder", .module = string_builder_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const test_helpers_mod = b.createModule(.{
        .root_source_file = b.path("test/e2e/test_helpers.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "oauth/github_copilot", .module = github_copilot_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
        },
    });

    const oauth_pkce_mod = b.createModule(.{
        .root_source_file = b.path("src/oauth/pkce.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const openai_completions_api_mod = b.createModule(.{
        .root_source_file = b.path("src/providers/openai_completions_api.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "version_options", .module = version_module },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "provider_error_detail", .module = provider_error_detail_mod },
            .{ .name = "sse_parser", .module = sse_parser_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "github_copilot", .module = github_copilot_mod },
            .{ .name = "tool_call_tracker", .module = tool_call_tracker_mod },
            .{ .name = "provider_caps", .module = provider_caps_mod },
            .{ .name = "sanitize", .module = sanitize_mod },
            .{ .name = "retry", .module = retry_mod },
            .{ .name = "pre_transform", .module = pre_transform_mod },
            .{ .name = "string_builder", .module = string_builder_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });
    openai_completions_api_mod.addImport("repeat", repeat_mod);

    const anthropic_messages_api_mod = b.createModule(.{
        .root_source_file = b.path("src/providers/anthropic_messages_api.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "provider_error_detail", .module = provider_error_detail_mod },
            .{ .name = "sse_parser", .module = sse_parser_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "tool_call_tracker", .module = tool_call_tracker_mod },
            .{ .name = "oauth/storage", .module = oauth_storage_mod },
            .{ .name = "oauth/anthropic", .module = oauth_anthropic_mod },
            .{ .name = "sanitize", .module = sanitize_mod },
            .{ .name = "retry", .module = retry_mod },
            .{ .name = "pre_transform", .module = pre_transform_mod },
            .{ .name = "string_builder", .module = string_builder_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "provider_caps", .module = provider_caps_mod },
            .{ .name = "version_options", .module = version_module },
        },
    });

    const openai_responses_api_mod = b.createModule(.{
        .root_source_file = b.path("src/providers/openai_responses_api.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "version_options", .module = version_module },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "provider_error_detail", .module = provider_error_detail_mod },
            .{ .name = "sse_parser", .module = sse_parser_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "tool_call_tracker", .module = tool_call_tracker_mod },
            .{ .name = "provider_caps", .module = provider_caps_mod },
            .{ .name = "sanitize", .module = sanitize_mod },
            .{ .name = "retry", .module = retry_mod },
            .{ .name = "pre_transform", .module = pre_transform_mod },
            .{ .name = "string_builder", .module = string_builder_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "oauth/storage", .module = oauth_storage_mod },
            .{ .name = "oauth/openai_codex", .module = oauth_openai_codex_mod },
        },
    });

    const responses_proxy_probe = b.addExecutable(.{
        .name = "responses-proxy-probe",
        .root_module = b.createModule(.{
            .root_source_file = b.path("../.claude/skills/verify/scripts/responses-proxy-probe.zig"),
            .target = target,
            .optimize = optimize,
            .link_libc = true,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "event_stream", .module = event_stream_mod },
                .{ .name = "openai_responses_api", .module = openai_responses_api_mod },
            },
        }),
    });
    const install_responses_proxy_probe = b.addInstallArtifact(responses_proxy_probe, .{});
    b.step("build-responses-proxy-probe", "Build the Responses proxy and attempt audit journey probe").dependOn(&install_responses_proxy_probe.step);

    const azure_openai_responses_api_mod = b.createModule(.{
        .root_source_file = b.path("src/providers/azure_openai_responses_api.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "provider_error_detail", .module = provider_error_detail_mod },
            .{ .name = "sse_parser", .module = sse_parser_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const azure_provider_probe = b.addExecutable(.{
        .name = "azure-provider-probe",
        .root_module = b.createModule(.{
            .root_source_file = b.path("../.claude/skills/verify/scripts/azure-provider-probe.zig"),
            .target = target,
            .optimize = optimize,
            .link_libc = true,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "azure_openai_responses_api", .module = azure_openai_responses_api_mod },
            },
        }),
    });
    const install_azure_provider_probe = b.addInstallArtifact(azure_provider_probe, .{});
    b.step("build-azure-provider-probe", "Build the Azure Responses provider loopback journey probe").dependOn(&install_azure_provider_probe.step);

    const google_generative_api_mod = b.createModule(.{
        .root_source_file = b.path("src/providers/google_generative_api.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "sse_parser", .module = sse_parser_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "sanitize", .module = sanitize_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "retry", .module = retry_mod },
            .{ .name = "pre_transform", .module = pre_transform_mod },
            .{ .name = "string_builder", .module = string_builder_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const google_provider_probe = b.addExecutable(.{
        .name = "google-provider-probe",
        .root_module = b.createModule(.{
            .root_source_file = b.path("../.claude/skills/verify/scripts/google-provider-probe.zig"),
            .target = target,
            .optimize = optimize,
            .link_libc = true,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "google_generative_api", .module = google_generative_api_mod },
            },
        }),
    });
    const install_google_provider_probe = b.addInstallArtifact(google_provider_probe, .{});
    b.step("build-google-provider-probe", "Build the Google provider loopback journey probe").dependOn(&install_google_provider_probe.step);

    const ollama_api_mod = b.createModule(.{
        .root_source_file = b.path("src/providers/ollama_api.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "sanitize", .module = sanitize_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "retry", .module = retry_mod },
            .{ .name = "pre_transform", .module = pre_transform_mod },
            .{ .name = "string_builder", .module = string_builder_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const register_builtins_mod = b.createModule(.{
        .root_source_file = b.path("src/register_builtins.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "anthropic_messages_api", .module = anthropic_messages_api_mod },
            .{ .name = "openai_completions_api", .module = openai_completions_api_mod },
            .{ .name = "openai_responses_api", .module = openai_responses_api_mod },
            .{ .name = "azure_openai_responses_api", .module = azure_openai_responses_api_mod },
            .{ .name = "google_generative_api", .module = google_generative_api_mod },
            .{ .name = "ollama_api", .module = ollama_api_mod },
        },
    });

    const stream_mod = b.createModule(.{
        .root_source_file = b.path("src/stream.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
        },
    });

    const envelope_fields_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/envelope_fields.zig"),
        .target = target,
        .optimize = optimize,
    });

    const transport_mod = b.createModule(.{
        .root_source_file = b.path("src/transport.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "envelope_fields", .module = envelope_fields_mod },
        },
    });

    const stdio_transport_mod = b.createModule(.{
        .root_source_file = b.path("src/transports/stdio.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "transport", .module = transport_mod },
        },
    });

    const sse_transport_mod = b.createModule(.{
        .root_source_file = b.path("src/transports/sse.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "transport", .module = transport_mod },
            .{ .name = "sse_parser", .module = sse_parser_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const websocket_transport_mod = b.createModule(.{
        .root_source_file = b.path("src/transports/websocket.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "transport", .module = transport_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const in_process_transport_mod = b.createModule(.{
        .root_source_file = b.path("src/transports/in_process.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "transport", .module = transport_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "oom", .module = oom_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const transport_retry_mod = b.createModule(.{
        .root_source_file = b.path("src/transports/transport_retry.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "transport", .module = transport_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
        },
    });

    const protocol_model_ref_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/model_ref.zig"),
        .target = target,
        .optimize = optimize,
    });
    const protocol_model_catalog_types_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/model_catalog_types.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "owned_slice", .module = owned_slice_mod },
        },
    });

    const content_partial_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/provider/content_partial.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
        },
    });

    const partial_serializer_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/provider/partial_serializer.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "content_partial", .module = content_partial_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const protocol_types_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/provider/types.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "model_catalog_types", .module = protocol_model_catalog_types_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const protocol_envelope_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/provider/envelope.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "transport", .module = transport_mod },
            .{ .name = "protocol_types", .module = protocol_types_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "envelope_fields", .module = envelope_fields_mod },
        },
    });
    protocol_envelope_mod.addImport("repeat", repeat_mod);

    const partial_reconstructor_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/provider/partial_reconstructor.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "streaming_json", .module = streaming_json_mod },
            .{ .name = "content_partial", .module = content_partial_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
        },
    });

    const protocol_server_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/provider/server.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "retry", .module = retry_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "content_partial", .module = content_partial_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "transport", .module = transport_mod },
            .{ .name = "protocol_types", .module = protocol_types_mod },
            .{ .name = "protocol_envelope", .module = protocol_envelope_mod },
            .{ .name = "model_ref", .module = protocol_model_ref_mod },
            .{ .name = "model_catalog_types", .module = protocol_model_catalog_types_mod },
            .{ .name = "hive_array", .module = hive_array_mod },
            .{ .name = "auth_resolver", .module = auth_resolver_mod },
            .{ .name = "oauth/storage", .module = oauth_storage_mod },
            .{ .name = "oauth/refresh_lock", .module = refresh_lock_mod },
            .{ .name = "oauth/github_copilot", .module = github_copilot_mod },
            .{ .name = "oom", .module = oom_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "provider_base_url", .module = provider_base_url_mod },
        },
    });

    const protocol_client_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/provider/client.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "transport", .module = transport_mod },
            .{ .name = "streaming_json", .module = streaming_json_mod },
            .{ .name = "content_partial", .module = content_partial_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "protocol_types", .module = protocol_types_mod },
            .{ .name = "protocol_envelope", .module = protocol_envelope_mod },
            .{ .name = "oom", .module = oom_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "transport_retry", .module = transport_retry_mod },
        },
    });

    const protocol_runtime_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/provider/runtime.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "protocol_server", .module = protocol_server_mod },
            .{ .name = "protocol_client", .module = protocol_client_mod },
            .{ .name = "protocol_envelope", .module = protocol_envelope_mod },
            .{ .name = "transports/in_process", .module = in_process_transport_mod },
            .{ .name = "envelope_fields", .module = envelope_fields_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
        },
    });

    const protocol_oxap_envelope_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/envelope.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
        },
    });
    protocol_oxap_envelope_mod.addImport("repeat", repeat_mod);

    const oxap_conformance_runner_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/conformance_runner.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "types", .module = protocol_oxap_types_mod },
            .{ .name = "envelope", .module = protocol_oxap_envelope_mod },
            .{ .name = "endpoint_client", .module = oxap_endpoint_client_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
        },
    });
    const oxap_conformance_runner_test = b.addTest(.{ .root_module = oxap_conformance_runner_mod });

    const adapter_contract_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/contract.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
        },
    });
    const adapter_contract_test = b.addTest(.{ .root_module = adapter_contract_mod });
    deepseek_session_mod.addImport("contract", adapter_contract_mod);
    claude_session_mod.addImport("contract", adapter_contract_mod);
    codex_session_mod.addImport("contract", adapter_contract_mod);
    acp_session_mod.addImport("contract", adapter_contract_mod);
    opencode_session_mod.addImport("contract", adapter_contract_mod);
    hermes_session_mod.addImport("contract", adapter_contract_mod);
    pi_corpus_mod.addImport("contract", adapter_contract_mod);

    const adapter_endpoint_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/endpoint.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "oxap_envelope", .module = protocol_oxap_envelope_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
        },
    });
    adapter_endpoint_mod.addImport("repeat", repeat_mod);
    const adapter_endpoint_test = b.addTest(.{ .root_module = adapter_endpoint_mod });

    const adapter_config_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/config.zig"),
        .target = target,
        .optimize = optimize,
    });
    adapter_config_mod.addImport("json_encode", json_encode_mod);
    adapter_config_mod.addAnonymousImport("example_registry", .{
        .root_source_file = b.path("../examples/oxap-serve.json"),
    });
    const adapter_config_test = b.addTest(.{ .root_module = adapter_config_mod });

    const claude_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/claude/adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "backend", .module = claude_backend_mod },
            .{ .name = "session", .module = claude_session_mod },
            .{ .name = "rpc", .module = claude_rpc_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
        },
    });
    claude_adapter_mod.addImport("repeat", repeat_mod);

    claude_adapter_mod.addImport("harness_pins", harness_pins_mod);
    const claude_adapter_test = b.addTest(.{ .root_module = claude_adapter_mod });

    const acp_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/acp/adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "process", .module = adapter_process_mod },
            .{ .name = "session", .module = acp_session_mod },
            .{ .name = "rpc", .module = acp_rpc_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
            .{ .name = "gomarshal", .module = adapter_gomarshal_mod },
        },
    });

    acp_adapter_mod.addImport("harness_pins", harness_pins_mod);
    acp_corpus_mod.addImport("acp_adapter", acp_adapter_mod);
    const acp_adapter_test = b.addTest(.{ .root_module = acp_adapter_mod });

    const pi_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/pi/adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "process", .module = adapter_process_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
        },
    });

    pi_adapter_mod.addImport("harness_pins", harness_pins_mod);
    pi_adapter_mod.addImport("repeat", repeat_mod);
    const pi_adapter_test = b.addTest(.{ .root_module = pi_adapter_mod });

    codex_session_mod.addImport("oxap_types", protocol_oxap_types_mod);

    const codex_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/codex/adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "oxap_envelope", .module = protocol_oxap_envelope_mod },
            .{ .name = "process", .module = adapter_process_mod },
            .{ .name = "session", .module = codex_session_mod },
            .{ .name = "native", .module = codex_native_mod },
            .{ .name = "rpc", .module = codex_rpc_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
        },
    });
    codex_adapter_mod.addImport("repeat", repeat_mod);

    codex_adapter_mod.addImport("harness_pins", harness_pins_mod);
    codex_adapter_mod.addAnonymousImport("codex_conversation", .{ .root_source_file = codex_conversation });
    const codex_adapter_test = b.addTest(.{ .root_module = codex_adapter_mod });

    const claude_endpoint_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/unit/claude_endpoint.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "endpoint", .module = adapter_endpoint_mod },
                .{ .name = "claude_adapter", .module = claude_adapter_mod },
                .{ .name = "semantic", .module = semantic_mod },
                .{ .name = "jsonschema", .module = jsonschema_mod },
                .{ .name = "compat", .module = compat_mod },
            },
        }),
    });

    const hermes_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/hermes/adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "process", .module = adapter_process_mod },
            .{ .name = "session", .module = hermes_session_mod },
            .{ .name = "rpc", .module = hermes_rpc_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
        },
    });

    hermes_adapter_mod.addImport("harness_pins", harness_pins_mod);
    const hermes_adapter_test = b.addTest(.{ .root_module = hermes_adapter_mod });

    const hermes_endpoint_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/unit/hermes_endpoint.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "endpoint", .module = adapter_endpoint_mod },
                .{ .name = "hermes_adapter", .module = hermes_adapter_mod },
                .{ .name = "semantic", .module = semantic_mod },
                .{ .name = "jsonschema", .module = jsonschema_mod },
                .{ .name = "compat", .module = compat_mod },
            },
        }),
    });

    const memory_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/memory/adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "oxap_types", .module = agent_wire_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
            .{ .name = "jsonschema", .module = jsonschema_mod },
        },
    });
    memory_adapter_mod.addImport("repeat", repeat_mod);
    const memory_adapter_test = b.addTest(.{ .root_module = memory_adapter_mod });

    const memory_skills_example = b.addExecutable(.{
        .name = "memory-skills-example",
        .root_module = b.createModule(.{
            .root_source_file = b.path("src/adapter/memory/skills_example.zig"),
            .target = target,
            .optimize = optimize,
            .link_libc = true,
            .imports = &.{
                .{ .name = "memory", .module = memory_adapter_mod },
                .{ .name = "contract", .module = adapter_contract_mod },
                .{ .name = "oxap_types", .module = agent_wire_mod },
            },
        }),
    });
    b.step("run-memory-skills-example", "Run the memory skills adapter consumer").dependOn(&b.addRunArtifact(memory_skills_example).step);

    const hub_mod = b.createModule(.{
        .root_source_file = b.path("src/hub/hub.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "config", .module = adapter_config_mod },
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "memory", .module = memory_adapter_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "process", .module = adapter_process_mod },
            .{ .name = "oxap_envelope", .module = protocol_oxap_envelope_mod },
        },
    });
    hub_mod.addImport("repeat", repeat_mod);
    const hub_routes_mod = b.createModule(.{
        .root_source_file = b.path("src/hub/routes.zig"),
        .target = target,
        .optimize = optimize,
    });
    const hub_routes_test = b.addTest(.{ .root_module = hub_routes_mod });
    const hub_http_mod = b.createModule(.{
        .root_source_file = b.path("src/hub/http.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "oxap_envelope", .module = protocol_oxap_envelope_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });
    hub_http_mod.addImport("repeat", repeat_mod);
    hub_http_mod.addImport("hub_routes", hub_routes_mod);
    const hub_http_test = b.addTest(.{ .root_module = hub_http_mod });
    const hub_stdio_mod = b.createModule(.{
        .root_source_file = b.path("src/hub/stdio.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "oxap_envelope", .module = protocol_oxap_envelope_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "jsonschema", .module = jsonschema_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "hub", .module = hub_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });
    hub_stdio_mod.addImport("repeat", repeat_mod);
    const hub_stdio_test = b.addTest(.{ .root_module = hub_stdio_mod });
    const hub_test = b.addTest(.{ .root_module = hub_mod });
    const hub_daemon_mod = b.createModule(.{
        .root_source_file = b.path("src/hub/daemon.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "oxap_envelope", .module = protocol_oxap_envelope_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "hub", .module = hub_mod },
            .{ .name = "hub_http", .module = hub_http_mod },
            .{ .name = "hub_routes", .module = hub_routes_mod },
            .{ .name = "hub_stdio", .module = hub_stdio_mod },
            .{ .name = "memory", .module = memory_adapter_mod },
        },
    });
    const hub_daemon_test = b.addTest(.{ .root_module = hub_daemon_mod });

    const copilot_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/copilot/adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "process", .module = adapter_process_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
            .{ .name = "native", .module = copilot_native_mod },
            .{ .name = "copilot_session", .module = copilot_session_mod },
        },
    });
    copilot_adapter_mod.addImport("harness_pins", harness_pins_mod);
    const copilot_adapter_test = b.addTest(.{ .root_module = copilot_adapter_mod });
    const copilot_corpus_mod = b.createModule(.{ .root_source_file = b.path("src/adapter/copilot/corpus.zig"), .target = target, .optimize = optimize });
    copilot_corpus_mod.addImport("corpus", adapter_corpus_mod);
    copilot_corpus_mod.addImport("harness_pins", harness_pins_mod);
    copilot_corpus_mod.addImport("native", copilot_native_mod);
    copilot_corpus_mod.addImport("copilot_session", copilot_session_mod);
    const copilot_corpus_test = b.addTest(.{ .root_module = copilot_corpus_mod });
    const copilot_corpus_step = b.step("test-copilot-corpus", "Replay the synthetic Copilot corpus through Zig");
    copilot_corpus_step.dependOn(&b.addRunArtifact(copilot_corpus_test).step);

    const deepseek_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/deepseek/adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "process", .module = adapter_process_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
            .{ .name = "gojson", .module = adapter_gojson_mod },
            .{ .name = "goquote", .module = adapter_goquote_mod },
        },
    });

    deepseek_adapter_mod.addImport("harness_pins", harness_pins_mod);
    const deepseek_adapter_test = b.addTest(.{ .root_module = deepseek_adapter_mod });

    const deepseek_endpoint_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/unit/deepseek_endpoint.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "endpoint", .module = adapter_endpoint_mod },
                .{ .name = "deepseek_adapter", .module = deepseek_adapter_mod },
                .{ .name = "semantic", .module = semantic_mod },
                .{ .name = "jsonschema", .module = jsonschema_mod },
                .{ .name = "compat", .module = compat_mod },
            },
        }),
    });

    const opencode_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/opencode/adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
            .{ .name = "session", .module = opencode_session_mod },
            .{ .name = "native", .module = opencode_native_mod },
            .{ .name = "httpapi", .module = opencode_httpapi_mod },
            .{ .name = "client", .module = opencode_client_mod },
        },
    });

    opencode_adapter_mod.addImport("harness_pins", harness_pins_mod);
    const opencode_adapter_test = b.addTest(.{ .root_module = opencode_adapter_mod });

    const opencode_endpoint_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/unit/opencode_endpoint.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "endpoint", .module = adapter_endpoint_mod },
                .{ .name = "opencode_adapter", .module = opencode_adapter_mod },
                .{ .name = "semantic", .module = semantic_mod },
                .{ .name = "jsonschema", .module = jsonschema_mod },
                .{ .name = "compat", .module = compat_mod },
            },
        }),
    });

    const acp_endpoint_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/unit/acp_endpoint.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "endpoint", .module = adapter_endpoint_mod },
                .{ .name = "acp_adapter", .module = acp_adapter_mod },
                .{ .name = "semantic", .module = semantic_mod },
                .{ .name = "jsonschema", .module = jsonschema_mod },
                .{ .name = "compat", .module = compat_mod },
            },
        }),
    });

    const codex_endpoint_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/unit/codex_endpoint.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "endpoint", .module = adapter_endpoint_mod },
                .{ .name = "codex_adapter", .module = codex_adapter_mod },
                .{ .name = "semantic", .module = semantic_mod },
                .{ .name = "jsonschema", .module = jsonschema_mod },
                .{ .name = "compat", .module = compat_mod },
            },
        }),
    });

    const protocol_oxap_provider_types_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/provider/types.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
        },
    });

    const protocol_oxap_provider_envelope_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/provider/envelope.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "oxap_envelope", .module = protocol_oxap_envelope_mod },
            .{ .name = "oxap_provider_types", .module = protocol_oxap_provider_types_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
        },
    });

    const protocol_oxap_provider_server_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/provider/server.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "provider_base_url", .module = provider_base_url_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "auth_resolver", .module = auth_resolver_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "oxap_provider_types", .module = protocol_oxap_provider_types_mod },
            .{ .name = "oxap_provider_envelope", .module = protocol_oxap_provider_envelope_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
        },
    });

    const usage_probe = b.addExecutable(.{
        .name = "provider-usage",
        .root_module = b.createModule(.{
            .root_source_file = b.path("../.claude/skills/verify/scripts/provider-usage.zig"),
            .target = target,
            .optimize = optimize,
            .link_libc = true,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "server", .module = protocol_oxap_provider_server_mod },
                .{ .name = "provider_catalog", .module = provider_catalog_mod },
            },
        }),
    });
    const verify_usage = b.step("verify-provider-usage", "Replay provider quota windows and rate-limit headers");
    const UsageRoute = enum { direct, file, environment, malformed };
    for ([_]UsageRoute{ .direct, .file, .environment, .malformed }) |route| {
        const home = b.addWriteFiles();
        _ = home.add(".oxap/providers.json", switch (route) {
            .file =>
            \\{"overrides":[{"id":"opencode-go","base_url":"https://gateway.invalid/v1","forwards_credential":true}]}
            ,
            .malformed => "{",
            else => "{}",
        });
        const run = b.addRunArtifact(usage_probe);
        run.clearEnvironment();
        run.setCwd(home.getDirectory());
        run.setEnvironmentVariable("HOME", ".");
        if (route == .environment) run.setEnvironmentVariable("OXAP_BASE_URL", "https://gateway.invalid/v1");
        if (route != .direct) run.addArg(@tagName(route));
        verify_usage.dependOn(&run.step);
    }
    const decoders_probe = b.addExecutable(.{
        .name = "provider-usage-decoders",
        .root_module = b.createModule(.{
            .root_source_file = b.path("../.claude/skills/verify/scripts/provider-usage-decoders.zig"),
            .target = target,
            .optimize = optimize,
            .link_libc = true,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "server", .module = protocol_oxap_provider_server_mod },
                .{ .name = "provider_catalog", .module = provider_catalog_mod },
            },
        }),
    });
    const decoders_home = b.addWriteFiles();
    _ = decoders_home.add(".oxap/providers.json", "{}");
    const decoders_run = b.addRunArtifact(decoders_probe);
    decoders_run.clearEnvironment();
    decoders_run.setCwd(decoders_home.getDirectory());
    decoders_run.setEnvironmentVariable("HOME", ".");
    const usage_trace = decoders_run.addOutputFileArg("provider-usage-trace.json");
    verify_usage.dependOn(&b.addInstallFile(usage_trace, "provider-usage-trace.json").step);

    const protocol_oxap_provider_catalog_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/provider/catalog.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "oxap_provider_types", .module = protocol_oxap_provider_types_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
        },
    });

    const protocol_oxap_provider_grant_channel_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/provider/grant_channel.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const protocol_oxap_provider_http_policy_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/provider/http_policy.zig"),
        .target = target,
        .optimize = optimize,
    });

    const protocol_oxap_provider_http_client_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/provider/http_client.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "sse_parser", .module = sse_parser_mod },
            .{ .name = "oxap_provider_http_policy", .module = protocol_oxap_provider_http_policy_mod },
        },
    });

    const protocol_oxap_provider_runtime_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/provider/runtime.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "oxap_provider_types", .module = protocol_oxap_provider_types_mod },
            .{ .name = "oxap_provider_server", .module = protocol_oxap_provider_server_mod },
            .{ .name = "oxap_provider_envelope", .module = protocol_oxap_provider_envelope_mod },
        },
    });

    const protocol_auth_types_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/auth/types.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "protocol_types", .module = protocol_types_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
        },
    });

    const protocol_auth_envelope_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/auth/envelope.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "auth_types", .module = protocol_auth_types_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "envelope_fields", .module = envelope_fields_mod },
        },
    });

    const protocol_auth_server_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/auth/server.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "auth_types", .module = protocol_auth_types_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "auth_resolver", .module = auth_resolver_mod },
            .{ .name = "auth/providers", .module = auth_provider_defs_mod },
            .{ .name = "oauth/anthropic", .module = oauth_anthropic_mod },
            .{ .name = "oauth/github_copilot", .module = github_copilot_mod },
            .{ .name = "oauth/openai_codex", .module = oauth_openai_codex_mod },
            .{ .name = "oauth/storage", .module = oauth_storage_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const protocol_oxap_auth_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/oxap/auth_adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "auth_types", .module = protocol_auth_types_mod },
            .{ .name = "auth_server", .module = protocol_auth_server_mod },
            .{ .name = "auth/providers", .module = auth_provider_defs_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
        },
    });

    const protocol_auth_runtime_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/auth/runtime.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "auth_server", .module = protocol_auth_server_mod },
            .{ .name = "auth_envelope", .module = protocol_auth_envelope_mod },
            .{ .name = "transports/in_process", .module = in_process_transport_mod },
            .{ .name = "envelope_fields", .module = envelope_fields_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const protocol_tool_types_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/tool/types.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "protocol_types", .module = protocol_types_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
        },
    });

    const protocol_tool_envelope_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/tool/envelope.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "tool_types", .module = protocol_tool_types_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "envelope_fields", .module = envelope_fields_mod },
        },
    });

    const protocol_tool_runtime_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/tool/runtime.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "tool_envelope", .module = protocol_tool_envelope_mod },
            .{ .name = "transports/in_process", .module = in_process_transport_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "envelope_fields", .module = envelope_fields_mod },
        },
    });

    const permission_mod = b.createModule(.{
        .root_source_file = b.path("src/tools/permission.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const agent_types_mod = b.createModule(.{
        .root_source_file = b.path("src/agent/types.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "permission", .module = permission_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const protocol_tool_local_runtime_mod = b.createModule(.{
        .root_source_file = b.path("src/protocol/tool/local_runtime.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "agent_types", .module = agent_types_mod },
            .{ .name = "tool_types", .module = protocol_tool_types_mod },
            .{ .name = "tool_envelope", .module = protocol_tool_envelope_mod },
            .{ .name = "tool_runtime", .module = protocol_tool_runtime_mod },
            .{ .name = "transports/in_process", .module = in_process_transport_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "envelope_fields", .module = envelope_fields_mod },
        },
    });

    const agent_loop_mod = b.createModule(.{
        .root_source_file = b.path("src/agent/agent_loop.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "agent_types", .module = agent_types_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "permission", .module = permission_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
        },
    });
    agent_loop_mod.addImport("repeat", repeat_mod);
    agent_loop_mod.addImport("retry", retry_mod);
    agent_loop_mod.addImport("overflow", overflow_mod);

    const agent_compaction_mod = b.createModule(.{
        .root_source_file = b.path("src/agent/compaction.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "agent_loop", .module = agent_loop_mod },
        },
    });
    agent_compaction_mod.addImport("repeat", repeat_mod);

    const agent_mod = b.createModule(.{
        .root_source_file = b.path("src/agent/mod.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "agent_types", .module = agent_types_mod },
            .{ .name = "agent_loop", .module = agent_loop_mod },
            .{ .name = "agent_compaction", .module = agent_compaction_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "protocol_server", .module = protocol_server_mod },
            .{ .name = "protocol_client", .module = protocol_client_mod },
            .{ .name = "protocol_runtime", .module = protocol_runtime_mod },
            .{ .name = "tool_local_runtime", .module = protocol_tool_local_runtime_mod },
            .{ .name = "transports/in_process", .module = in_process_transport_mod },
            .{ .name = "provider_caps", .module = provider_caps_mod },
        },
    });
    agent_mod.addImport("repeat", repeat_mod);

    const agent_provider_protocol_bridge_mod = b.createModule(.{
        .root_source_file = b.path("src/agent/provider_protocol_bridge.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "agent_types", .module = agent_types_mod },
            .{ .name = "protocol_server", .module = protocol_server_mod },
            .{ .name = "protocol_client", .module = protocol_client_mod },
            .{ .name = "protocol_runtime", .module = protocol_runtime_mod },
            .{ .name = "transports/in_process", .module = in_process_transport_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "provider_caps", .module = provider_caps_mod },
        },
    });
    agent_mod.addImport("provider_protocol_bridge", agent_provider_protocol_bridge_mod);

    const agent_oxap_provider_bridge_mod = b.createModule(.{
        .root_source_file = b.path("src/agent/oxap_provider_bridge.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "agent_types", .module = agent_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "oxap_provider_types", .module = protocol_oxap_provider_types_mod },
            .{ .name = "oxap_provider_envelope", .module = protocol_oxap_provider_envelope_mod },
            .{ .name = "oxap_provider_catalog", .module = protocol_oxap_provider_catalog_mod },
        },
    });

    const agent_oxap_remote_provider_transport_mod = b.createModule(.{
        .root_source_file = b.path("src/agent/oxap_remote_provider_transport.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "agent_oxap_provider_bridge", .module = agent_oxap_provider_bridge_mod },
            .{ .name = "oxap_provider_http_client", .module = protocol_oxap_provider_http_client_mod },
            .{ .name = "oxap_provider_http_policy", .module = protocol_oxap_provider_http_policy_mod },
            .{ .name = "oxap_provider_envelope", .module = protocol_oxap_provider_envelope_mod },
            .{ .name = "oxap_provider_types", .module = protocol_oxap_provider_types_mod },
        },
    });

    const session_events_mod = b.createModule(.{
        .root_source_file = b.path("src/session/events.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "agent", .module = agent_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
        },
    });

    const tui_config_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/config.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json/writer", .module = json_writer_mod },
        },
    });

    const tools_common_mod = b.createModule(.{ .root_source_file = b.path("src/tools/common.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "ai_types", .module = ai_types_mod }, .{ .name = "agent", .module = agent_mod }, .{ .name = "artifact/store", .module = artifact_store_mod }, .{ .name = "compat", .module = compat_mod } } });
    const tools_process_runner_mod = b.createModule(.{ .root_source_file = b.path("src/tools/process_runner.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "ai_types", .module = ai_types_mod }, .{ .name = "compat", .module = compat_mod }, .{ .name = "tools/common", .module = tools_common_mod } } });
    const tools_shell_mod = b.createModule(.{ .root_source_file = b.path("src/tools/shell.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "re2", .module = re2_mod }, .{ .name = "compat", .module = compat_mod }, .{ .name = "ai_types", .module = ai_types_mod }, .{ .name = "agent", .module = agent_mod }, .{ .name = "tools/common", .module = tools_common_mod }, .{ .name = "tools/process_runner", .module = tools_process_runner_mod } } });
    const tools_file_mod = b.createModule(.{ .root_source_file = b.path("src/tools/file.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "ai_types", .module = ai_types_mod }, .{ .name = "agent", .module = agent_mod }, .{ .name = "tools/common", .module = tools_common_mod } } });
    const tools_edit_mod = b.createModule(.{ .root_source_file = b.path("src/tools/edit.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "ai_types", .module = ai_types_mod }, .{ .name = "agent", .module = agent_mod }, .{ .name = "tools/common", .module = tools_common_mod } } });
    const tools_mcp_bridge_mod = b.createModule(.{ .root_source_file = b.path("src/tools/mcp_bridge.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "compat", .module = compat_mod }, .{ .name = "ai_types", .module = ai_types_mod }, .{ .name = "agent", .module = agent_mod }, .{ .name = "tools/common", .module = tools_common_mod }, .{ .name = "build_options", .module = version_module }, .{ .name = "json_encode", .module = json_encode_mod } } });
    tools_mcp_bridge_mod.addImport("sse_parser", sse_parser_mod);
    const mcp_http_probe_mod = b.createModule(.{ .root_source_file = b.path("../.claude/skills/verify/scripts/mcp-challenge-probe.zig"), .target = target, .optimize = optimize });
    const mcp_http_mod = b.createModule(.{ .root_source_file = b.path("src/tools/mcp_http.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "compat", .module = compat_mod }, .{ .name = "ai_types", .module = ai_types_mod }, .{ .name = "sse_parser", .module = sse_parser_mod } } });
    mcp_http_probe_mod.addImport("mcp_http", mcp_http_mod);
    const mcp_http_probe = b.addExecutable(.{ .name = "mcp-challenge-probe", .root_module = mcp_http_probe_mod });
    const install_mcp_http_probe = b.addInstallArtifact(mcp_http_probe, .{});
    b.step("mcp-challenge-probe", "Build the MCP authorization challenge probe").dependOn(&install_mcp_http_probe.step);
    const mcp_oauth_mod = b.createModule(.{ .root_source_file = b.path("src/tools/mcp_oauth.zig"), .target = target, .optimize = optimize, .imports = &.{.{ .name = "compat", .module = compat_mod }} });
    tools_mcp_bridge_mod.addImport("mcp_http", mcp_http_mod);
    tools_mcp_bridge_mod.addImport("mcp_oauth", mcp_oauth_mod);
    const mcp_oauth_login_mod = b.createModule(.{ .root_source_file = b.path("src/tools/mcp_oauth_login.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "compat", .module = compat_mod }, .{ .name = "mcp_oauth", .module = mcp_oauth_mod }, .{ .name = "mcp_http", .module = mcp_http_mod }, .{ .name = "oauth/loopback", .module = oauth_loopback_mod }, .{ .name = "oauth/pkce", .module = oauth_pkce_mod }, .{ .name = "oauth/storage", .module = oauth_storage_mod } } });
    const mcp_oauth_credentials_mod = b.createModule(.{ .root_source_file = b.path("src/tools/mcp_oauth_credentials.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "compat", .module = compat_mod }, .{ .name = "mcp_oauth", .module = mcp_oauth_mod }, .{ .name = "mcp_oauth_login", .module = mcp_oauth_login_mod }, .{ .name = "oauth/storage", .module = oauth_storage_mod } } });
    tools_mcp_bridge_mod.addImport("mcp_oauth_credentials", mcp_oauth_credentials_mod);
    const mcp_oauth_probe_mod = b.createModule(.{ .root_source_file = b.path("../.claude/skills/verify/scripts/mcp-oauth-discovery-probe.zig"), .target = target, .optimize = optimize, .imports = &.{.{ .name = "mcp_oauth", .module = mcp_oauth_mod }} });
    const mcp_oauth_probe = b.addExecutable(.{ .name = "mcp-oauth-discovery-probe", .root_module = mcp_oauth_probe_mod });
    const install_mcp_oauth_probe = b.addInstallArtifact(mcp_oauth_probe, .{});
    b.step("mcp-oauth-discovery-probe", "Build the MCP OAuth metadata probe").dependOn(&install_mcp_oauth_probe.step);
    const tools_registry_mod = b.createModule(.{ .root_source_file = b.path("src/tools/registry.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "agent", .module = agent_mod }, .{ .name = "permission", .module = permission_mod }, .{ .name = "tools/shell", .module = tools_shell_mod }, .{ .name = "tools/file", .module = tools_file_mod }, .{ .name = "tools/edit", .module = tools_edit_mod }, .{ .name = "tools/mcp_bridge", .module = tools_mcp_bridge_mod } } });

    const model_catalog_mod = b.createModule(.{
        .root_source_file = b.path("src/model_catalog.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "oauth/storage", .module = oauth_storage_mod },
            .{ .name = "oauth/openai_codex", .module = oauth_openai_codex_mod },
            .{ .name = "oauth/anthropic", .module = oauth_anthropic_mod },
            .{ .name = "custom_providers", .module = custom_providers_mod },
            .{ .name = "oauth/github_copilot", .module = github_copilot_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "provider_credential", .module = provider_credential_mod },
            .{ .name = "provider_base_url", .module = provider_base_url_mod },
            .{ .name = "auth_resolver", .module = auth_resolver_mod },
            .{ .name = "anthropic_messages_api", .module = anthropic_messages_api_mod },
            .{ .name = "openai_completions_api", .module = openai_completions_api_mod },
            .{ .name = "openai_responses_api", .module = openai_responses_api_mod },
            .{ .name = "ollama_api", .module = ollama_api_mod },
        },
    });

    const session_runtime_mod = b.createModule(.{
        .root_source_file = b.path("src/session/runtime.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "agent", .module = agent_mod },
            .{ .name = "model_catalog", .module = model_catalog_mod },
            .{ .name = "permission", .module = permission_mod },
            .{ .name = "session_events", .module = session_events_mod },
            .{ .name = "tools/registry", .module = tools_registry_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
        },
    });
    session_runtime_mod.addImport("repeat", repeat_mod);

    const oxap_adapter_mod = b.createModule(.{
        .root_source_file = b.path("src/adapter/oxap/adapter.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "contract", .module = adapter_contract_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "agent", .module = agent_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "session_runtime", .module = session_runtime_mod },
            .{ .name = "session_events", .module = session_events_mod },
            .{ .name = "model_ref", .module = protocol_model_ref_mod },
            .{ .name = "permission", .module = permission_mod },
            .{ .name = "tools/registry", .module = tools_registry_mod },
            .{ .name = "agent_types", .module = agent_types_mod },
            .{ .name = "transport", .module = transport_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "tool_local_runtime", .module = protocol_tool_local_runtime_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
        },
    });
    oxap_adapter_mod.addImport("repeat", repeat_mod);
    oxap_adapter_mod.addImport("jsonschema", jsonschema_mod);
    oxap_adapter_mod.addImport("oxap_provider_types", protocol_oxap_provider_types_mod);
    oxap_adapter_mod.addImport("oxap_provider_catalog", protocol_oxap_provider_catalog_mod);
    oxap_adapter_mod.addImport("endpoint", adapter_endpoint_mod);
    oxap_adapter_mod.addImport("semantic", semantic_mod);
    const oxap_adapter_test = b.addTest(.{ .root_module = oxap_adapter_mod });
    const tui_hub_link_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/hub_link.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "sse", .module = sse_transport_mod },
        },
    });
    const tui_hub_link_test = b.addTest(.{ .root_module = tui_hub_link_mod });
    const tui_oxap_execution_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/oxap_execution.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "agent_types", .module = agent_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
            .{ .name = "model_ref", .module = protocol_model_ref_mod },
            .{ .name = "session_runtime", .module = session_runtime_mod },
            .{ .name = "session_events", .module = session_events_mod },
            .{ .name = "adapter_endpoint", .module = adapter_endpoint_mod },
            .{ .name = "adapter_contract", .module = adapter_contract_mod },
            .{ .name = "oxap_adapter", .module = oxap_adapter_mod },
            .{ .name = "hub_link", .module = tui_hub_link_mod },
            .{ .name = "memory_adapter", .module = memory_adapter_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "jsonschema", .module = jsonschema_mod },
            .{ .name = "semantic", .module = semantic_mod },
        },
    });
    const tui_oxap_execution_test = b.addTest(.{ .root_module = tui_oxap_execution_mod });

    const tui_opencode_route_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/opencode_route.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "adapter_config", .module = adapter_config_mod },
            .{ .name = "opencode_adapter", .module = opencode_adapter_mod },
            .{ .name = "opencode_server", .module = opencode_server_mod },
            .{ .name = "opencode_install", .module = opencode_install_mod },
            .{ .name = "opencode_client", .module = opencode_client_mod },
            .{ .name = "opencode_httpapi", .module = opencode_httpapi_mod },
            .{ .name = "tui/oxap_execution", .module = tui_oxap_execution_mod },
        },
    });
    const tui_opencode_route_test = b.addTest(.{ .root_module = tui_opencode_route_mod });

    const tui_session_store_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/session_store.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "session_events", .module = session_events_mod },
            .{ .name = "session_runtime", .module = session_runtime_mod },
            .{ .name = "overflow", .module = overflow_mod },
            .{ .name = "agent_compaction", .module = agent_compaction_mod },
            .{ .name = "json/writer", .module = json_writer_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
        },
    });

    const tui_auto_continue_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/auto_continue.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "overflow", .module = overflow_mod },
        },
    });

    const tui_state_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/state.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "agent_compaction", .module = agent_compaction_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "session_runtime", .module = session_runtime_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "tui_config", .module = tui_config_mod },
        },
    });
    tui_state_mod.addImport("repeat", repeat_mod);

    const tui_commands_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/commands.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "agent_loop", .module = agent_loop_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "session_runtime", .module = session_runtime_mod },
            .{ .name = "tui_state", .module = tui_state_mod },
            .{ .name = "tui/oxap_execution", .module = tui_oxap_execution_mod },
        },
    });

    const tui_theme_mod = b.createModule(.{ .root_source_file = b.path("src/tui/theme.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "zigzag", .module = zigzag_mod }, .{ .name = "tui_state", .module = tui_state_mod } } });
    const tui_text_mod = b.createModule(.{ .root_source_file = b.path("src/tui/text.zig"), .target = target, .optimize = optimize, .imports = &.{.{ .name = "zigzag", .module = zigzag_mod }} });
    const tui_render_mod = b.createModule(.{ .root_source_file = b.path("src/tui/render.zig"), .target = target, .optimize = optimize, .imports = &.{.{ .name = "zigzag", .module = zigzag_mod }} });
    const tui_shell_highlight_mod = b.createModule(.{ .root_source_file = b.path("src/tui/shell_highlight.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "zigzag", .module = zigzag_mod }, .{ .name = "tui_theme", .module = tui_theme_mod } } });

    const tui_view_transcript_mod = b.createModule(.{ .root_source_file = b.path("src/tui/views/transcript.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "zigzag", .module = zigzag_mod }, .{ .name = "tui_state", .module = tui_state_mod }, .{ .name = "tui_theme", .module = tui_theme_mod }, .{ .name = "tui_text", .module = tui_text_mod }, .{ .name = "tui_render", .module = tui_render_mod }, .{ .name = "tui_shell_highlight", .module = tui_shell_highlight_mod } } });
    tui_view_transcript_mod.addImport("repeat", repeat_mod);
    const tui_view_composer_mod = b.createModule(.{ .root_source_file = b.path("src/tui/views/composer.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "zigzag", .module = zigzag_mod }, .{ .name = "tui_state", .module = tui_state_mod }, .{ .name = "tui_theme", .module = tui_theme_mod }, .{ .name = "tui_text", .module = tui_text_mod }, .{ .name = "tui_render", .module = tui_render_mod } } });
    const tui_view_status_bar_mod = b.createModule(.{ .root_source_file = b.path("src/tui/views/status_bar.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "zigzag", .module = zigzag_mod }, .{ .name = "tui_state", .module = tui_state_mod }, .{ .name = "tui_theme", .module = tui_theme_mod }, .{ .name = "tui_text", .module = tui_text_mod }, .{ .name = "tui_render", .module = tui_render_mod } } });
    const tui_view_approval_mod = b.createModule(.{ .root_source_file = b.path("src/tui/views/approval.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "zigzag", .module = zigzag_mod }, .{ .name = "tui_state", .module = tui_state_mod }, .{ .name = "tui_theme", .module = tui_theme_mod }, .{ .name = "tui_text", .module = tui_text_mod }, .{ .name = "tui_render", .module = tui_render_mod }, .{ .name = "json_encode", .module = json_encode_mod } } });
    tui_view_approval_mod.addImport("repeat", repeat_mod);
    const tui_view_session_picker_mod = b.createModule(.{ .root_source_file = b.path("src/tui/views/session_picker.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "zigzag", .module = zigzag_mod }, .{ .name = "tui_state", .module = tui_state_mod }, .{ .name = "tui_theme", .module = tui_theme_mod }, .{ .name = "tui_text", .module = tui_text_mod }, .{ .name = "tui_render", .module = tui_render_mod } } });
    const tui_view_menu_picker_mod = b.createModule(.{ .root_source_file = b.path("src/tui/views/menu_picker.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "tui_theme", .module = tui_theme_mod }, .{ .name = "tui_text", .module = tui_text_mod }, .{ .name = "tui_render", .module = tui_render_mod } } });
    const tui_view_zen_mod = b.createModule(.{ .root_source_file = b.path("src/tui/views/zen.zig"), .target = target, .optimize = optimize, .imports = &.{ .{ .name = "zigzag", .module = zigzag_mod }, .{ .name = "tui_theme", .module = tui_theme_mod }, .{ .name = "tui_text", .module = tui_text_mod } } });
    tui_view_zen_mod.addImport("repeat", repeat_mod);

    const tui_worktree_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/worktree.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "json/writer", .module = json_writer_mod },
            .{ .name = "tools/common", .module = tools_common_mod },
            .{ .name = "tools/process_runner", .module = tools_process_runner_mod },
        },
    });
    const tui_login_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/login.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "oauth/storage", .module = oauth_storage_mod },
            .{ .name = "oauth/anthropic", .module = oauth_anthropic_mod },
            .{ .name = "oauth/github_copilot", .module = github_copilot_mod },
            .{ .name = "oauth/openai_codex", .module = oauth_openai_codex_mod },
        },
    });

    const tui_fixture_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/fixture_provider.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "agent_types", .module = agent_types_mod },
        },
    });

    const tui_app_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/app.zig"),
        .target = target,
        .optimize = optimize,
        .link_libc = true,
        .imports = &.{
            .{ .name = "tui/oxap_execution", .module = tui_oxap_execution_mod },
            .{ .name = "tui/opencode_route", .module = tui_opencode_route_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "zigzag", .module = zigzag_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "register_builtins", .module = register_builtins_mod },
            .{ .name = "agent_compaction", .module = agent_compaction_mod },
            .{ .name = "agent_loop", .module = agent_loop_mod },
            .{ .name = "agent_types", .module = agent_types_mod },
            .{ .name = "provider_protocol_bridge", .module = agent_provider_protocol_bridge_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "session_runtime", .module = session_runtime_mod },
            .{ .name = "tui_auto_continue", .module = tui_auto_continue_mod },
            .{ .name = "tui_state", .module = tui_state_mod },
            .{ .name = "tui_commands", .module = tui_commands_mod },
            .{ .name = "tui_login", .module = tui_login_mod },
            .{ .name = "auth_resolver", .module = auth_resolver_mod },
            .{ .name = "custom_providers", .module = custom_providers_mod },
            .{ .name = "model_catalog", .module = model_catalog_mod },
            .{ .name = "tui_config", .module = tui_config_mod },
            .{ .name = "tui_theme", .module = tui_theme_mod },
            .{ .name = "tui_text", .module = tui_text_mod },
            .{ .name = "oauth/storage", .module = oauth_storage_mod },
            .{ .name = "tui_render", .module = tui_render_mod },
            .{ .name = "tui_session_store", .module = tui_session_store_mod },
            .{ .name = "tui_worktree", .module = tui_worktree_mod },
            .{ .name = "tui_view_transcript", .module = tui_view_transcript_mod },
            .{ .name = "tui_view_composer", .module = tui_view_composer_mod },
            .{ .name = "tui_view_status_bar", .module = tui_view_status_bar_mod },
            .{ .name = "tui_view_approval", .module = tui_view_approval_mod },
            .{ .name = "tui_view_session_picker", .module = tui_view_session_picker_mod },
            .{ .name = "tui_view_menu_picker", .module = tui_view_menu_picker_mod },
            .{ .name = "tui_view_zen", .module = tui_view_zen_mod },
            .{ .name = "permission", .module = permission_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "tools/common", .module = tools_common_mod },
            .{ .name = "tui_fixture", .module = tui_fixture_mod },
            .{ .name = "oxap_provider_server", .module = protocol_oxap_provider_server_mod },
        },
    });
    tui_app_mod.addImport("repeat", repeat_mod);

    const tui_tests_mock_transport_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/tests/mock_transport.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "transport", .module = transport_mod },
        },
    });

    const tui_tests_fixtures_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/tests/fixtures/mod.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "agent_types", .module = agent_types_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "tui_fixture", .module = tui_fixture_mod },
        },
    });

    const tui_tests_scenarios_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/tests/scenario_tests.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "session_runtime", .module = session_runtime_mod },
            .{ .name = "session_events", .module = session_events_mod },
            .{ .name = "tui_session_store", .module = tui_session_store_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "tui_fixture", .module = tui_fixture_mod },
            .{ .name = "tui_tests_mock_transport", .module = tui_tests_mock_transport_mod },
            .{ .name = "tui_tests_fixtures", .module = tui_tests_fixtures_mod },
            .{ .name = "oxap_adapter", .module = oxap_adapter_mod },
        },
    });

    const tui_tests_e2e_mod = b.createModule(.{
        .root_source_file = b.path("src/tui/tests/e2e_tests.zig"),
        .target = target,
        .optimize = optimize,
        .link_libc = true,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "zigzag", .module = zigzag_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "tui_app", .module = tui_app_mod },
            .{ .name = "session_runtime", .module = session_runtime_mod },
            .{ .name = "tui_state", .module = tui_state_mod },
            .{ .name = "session_events", .module = session_events_mod },
            .{ .name = "tui_session_store", .module = tui_session_store_mod },
            .{ .name = "tui_config", .module = tui_config_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "tui_fixture", .module = tui_fixture_mod },
            .{ .name = "tui_tests_fixtures", .module = tui_tests_fixtures_mod },
        },
    });

    const owned_slice_test = b.addTest(.{ .root_module = owned_slice_mod });
    const string_builder_test = b.addTest(.{ .root_module = string_builder_mod });
    const hive_array_test = b.addTest(.{ .root_module = hive_array_mod });
    const compat_test = b.addTest(.{ .root_module = compat_mod });
    const artifact_store_test = b.addTest(.{ .root_module = artifact_store_mod });
    const provider_base_url_test = b.addTest(.{ .root_module = provider_base_url_mod });

    const event_stream_test = b.addTest(.{ .root_module = event_stream_mod });

    const streaming_json_test = b.addTest(.{ .root_module = streaming_json_mod });

    const ai_types_test = b.addTest(.{ .root_module = ai_types_mod });

    const tool_call_tracker_test = b.addTest(.{ .root_module = tool_call_tracker_mod });

    const api_registry_test = b.addTest(.{ .root_module = api_registry_mod });

    const stream_test = b.addTest(.{ .root_module = stream_mod });

    const register_builtins_test = b.addTest(.{ .root_module = register_builtins_mod });

    const github_copilot_test = b.addTest(.{ .root_module = github_copilot_mod });

    const overflow_test = b.addTest(.{ .root_module = overflow_mod });

    const retry_test = b.addTest(.{ .root_module = retry_mod });

    const oom_test = b.addTest(.{ .root_module = oom_mod });

    const sanitize_test = b.addTest(.{ .root_module = sanitize_mod });

    const pre_transform_test = b.addTest(.{ .root_module = pre_transform_mod });
    const provider_caps_test = b.addTest(.{ .root_module = provider_caps_mod });

    const auth_provider_defs_test = b.addTest(.{ .root_module = auth_provider_defs_mod });

    const auth_resolver_test = b.addTest(.{ .root_module = auth_resolver_mod });

    const openai_completions_api_test = b.addTest(.{ .root_module = openai_completions_api_mod });
    const provider_error_detail_test = b.addTest(.{ .root_module = provider_error_detail_mod });

    const anthropic_messages_api_test = b.addTest(.{ .root_module = anthropic_messages_api_mod });
    const openai_responses_api_test = b.addTest(.{ .root_module = openai_responses_api_mod });
    const azure_openai_responses_api_test = b.addTest(.{ .root_module = azure_openai_responses_api_mod });
    const google_generative_api_test = b.addTest(.{ .root_module = google_generative_api_mod });
    const ollama_api_test = b.addTest(.{ .root_module = ollama_api_mod });
    const sse_parser_test = b.addTest(.{ .root_module = sse_parser_mod });

    const oauth_pkce_test = b.addTest(.{ .root_module = oauth_pkce_mod });
    const oauth_utils_pkce_test = b.addTest(.{ .root_module = oauth_utils_pkce_mod });
    const oauth_loopback_test = b.addTest(.{ .root_module = oauth_loopback_mod });
    const oauth_anthropic_test = b.addTest(.{ .root_module = oauth_anthropic_mod });
    const oauth_openai_codex_test = b.addTest(.{ .root_module = oauth_openai_codex_mod });

    const oauth_storage_test = b.addTest(.{ .root_module = oauth_storage_mod });
    const refresh_lock_test = b.addTest(.{ .root_module = refresh_lock_mod });

    const oauth_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("src/oauth/mod.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "pkce", .module = oauth_pkce_mod },
                .{ .name = "compat", .module = compat_mod },
            },
        }),
    });

    const e2e_anthropic_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/anthropic_api.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "register_builtins", .module = register_builtins_mod },
                .{ .name = "stream", .module = stream_mod },
                .{ .name = "test_helpers", .module = test_helpers_mod },
            },
        }),
    });

    const provider_smoke_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/provider_smoke.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "register_builtins", .module = register_builtins_mod },
                .{ .name = "stream", .module = stream_mod },
                .{ .name = "test_helpers", .module = test_helpers_mod },
                .{ .name = "event_stream", .module = event_stream_mod },
                .{ .name = "provider_catalog", .module = provider_catalog_mod },
                .{ .name = "provider_credential", .module = provider_credential_mod },
                .{ .name = "provider_base_url", .module = provider_base_url_mod },
            },
        }),
    });

    const e2e_openai_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/openai_api.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "register_builtins", .module = register_builtins_mod },
                .{ .name = "stream", .module = stream_mod },
                .{ .name = "test_helpers", .module = test_helpers_mod },
                .{ .name = "event_stream", .module = event_stream_mod },
            },
        }),
    });

    const e2e_azure_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/azure_api.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "register_builtins", .module = register_builtins_mod },
                .{ .name = "stream", .module = stream_mod },
                .{ .name = "test_helpers", .module = test_helpers_mod },
            },
        }),
    });

    const e2e_google_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/google_api.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "register_builtins", .module = register_builtins_mod },
                .{ .name = "stream", .module = stream_mod },
                .{ .name = "test_helpers", .module = test_helpers_mod },
            },
        }),
    });

    const e2e_ollama_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/ollama_api.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "register_builtins", .module = register_builtins_mod },
                .{ .name = "stream", .module = stream_mod },
                .{ .name = "test_helpers", .module = test_helpers_mod },
            },
        }),
    });

    const e2e_provider_protocol_fullstack_ollama_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/provider_protocol_fullstack_ollama.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "register_builtins", .module = register_builtins_mod },
                .{ .name = "test_helpers", .module = test_helpers_mod },
                .{ .name = "protocol_server", .module = protocol_server_mod },
                .{ .name = "protocol_client", .module = protocol_client_mod },
                .{ .name = "envelope", .module = protocol_envelope_mod },
                .{ .name = "transports/in_process", .module = in_process_transport_mod },
                .{ .name = "protocol_runtime", .module = protocol_runtime_mod },
            },
        }),
    });

    const e2e_provider_protocol_fullstack_github_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/provider_protocol_fullstack_github.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "register_builtins", .module = register_builtins_mod },
                .{ .name = "test_helpers", .module = test_helpers_mod },
                .{ .name = "protocol_server", .module = protocol_server_mod },
                .{ .name = "protocol_client", .module = protocol_client_mod },
                .{ .name = "envelope", .module = protocol_envelope_mod },
                .{ .name = "transports/in_process", .module = in_process_transport_mod },
                .{ .name = "protocol_runtime", .module = protocol_runtime_mod },
            },
        }),
    });

    const e2e_protocol_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/protocol.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "event_stream", .module = event_stream_mod },
                .{ .name = "transport", .module = transport_mod },
                .{ .name = "protocol_envelope", .module = protocol_envelope_mod },
                .{ .name = "stdio", .module = stdio_transport_mod },
            },
        }),
    });

    const e2e_provider_base_url_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/provider_base_url.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "event_stream", .module = event_stream_mod },
                .{ .name = "protocol_server", .module = protocol_server_mod },
                .{ .name = "protocol_client", .module = protocol_client_mod },
                .{ .name = "envelope", .module = protocol_envelope_mod },
                .{ .name = "protocol_runtime", .module = protocol_runtime_mod },
                .{ .name = "transports/in_process", .module = in_process_transport_mod },
            },
        }),
    });
    const e2e_provider_base_url_test_run = b.addRunArtifact(e2e_provider_base_url_test);
    e2e_provider_base_url_test_run.setEnvironmentVariable("OXAP_BASE_URL", "");
    e2e_provider_base_url_test_run.setEnvironmentVariable("ANTHROPIC_BASE_URL", "");
    e2e_provider_base_url_test_run.setEnvironmentVariable("DEEPSEEK_BASE_URL", "");
    e2e_provider_base_url_test_run.setEnvironmentVariable("KIMI_REGION", "");
    e2e_provider_base_url_test_run.setEnvironmentVariable("OPENAI_BASE_URL", "https://env-override.oxap.test/openai");
    e2e_provider_base_url_test_run.setEnvironmentVariable("OXAP_BASE_URL_IS_PROXY", "");
    e2e_provider_base_url_test_run.setEnvironmentVariable("ANTHROPIC_BASE_URL_IS_PROXY", "");
    e2e_provider_base_url_test_run.setEnvironmentVariable("DEEPSEEK_BASE_URL_IS_PROXY", "");
    e2e_provider_base_url_test_run.setEnvironmentVariable("OPENAI_BASE_URL_IS_PROXY", "true");

    const e2e_distributed_fullstack_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/distributed_fullstack.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "event_stream", .module = event_stream_mod },
                .{ .name = "agent_types", .module = agent_types_mod },
                .{ .name = "agent_loop", .module = agent_loop_mod },
                .{ .name = "agent_bridge", .module = agent_provider_protocol_bridge_mod },
                .{ .name = "tool_types", .module = protocol_tool_types_mod },
                .{ .name = "tool_envelope", .module = protocol_tool_envelope_mod },
                .{ .name = "tool_runtime", .module = protocol_tool_runtime_mod },
                .{ .name = "tool_local_runtime", .module = protocol_tool_local_runtime_mod },
                .{ .name = "transports/in_process", .module = in_process_transport_mod },
            },
        }),
    });
    e2e_distributed_fullstack_test.use_llvm = true;

    const e2e_distributed_fullstack_github_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/distributed_fullstack_github.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "register_builtins", .module = register_builtins_mod },
                .{ .name = "test_helpers", .module = test_helpers_mod },
                .{ .name = "agent_types", .module = agent_types_mod },
                .{ .name = "agent_loop", .module = agent_loop_mod },
                .{ .name = "agent_bridge", .module = agent_provider_protocol_bridge_mod },
                .{ .name = "tool_types", .module = protocol_tool_types_mod },
                .{ .name = "tool_envelope", .module = protocol_tool_envelope_mod },
                .{ .name = "tool_runtime", .module = protocol_tool_runtime_mod },
                .{ .name = "transports/in_process", .module = in_process_transport_mod },
            },
        }),
    });

    const transport_test = b.addTest(.{ .root_module = transport_mod });

    const stdio_transport_test = b.addTest(.{ .root_module = stdio_transport_mod });

    const sse_transport_test = b.addTest(.{ .root_module = sse_transport_mod });

    const websocket_transport_test = b.addTest(.{ .root_module = websocket_transport_mod });

    const in_process_transport_test = b.addTest(.{ .root_module = in_process_transport_mod });

    const transport_retry_test = b.addTest(.{ .root_module = transport_retry_mod });

    const protocol_model_ref_test = b.addTest(.{ .root_module = protocol_model_ref_mod });
    const protocol_model_catalog_types_test = b.addTest(.{ .root_module = protocol_model_catalog_types_mod });

    const content_partial_test = b.addTest(.{ .root_module = content_partial_mod });

    const partial_serializer_test = b.addTest(.{ .root_module = partial_serializer_mod });

    const protocol_types_test = b.addTest(.{ .root_module = protocol_types_mod });

    const envelope_fields_test = b.addTest(.{ .root_module = envelope_fields_mod });
    const protocol_envelope_test = b.addTest(.{ .root_module = protocol_envelope_mod });

    const partial_reconstructor_test = b.addTest(.{ .root_module = partial_reconstructor_mod });

    const protocol_server_test = b.addTest(.{ .root_module = protocol_server_mod });

    const protocol_client_test = b.addTest(.{ .root_module = protocol_client_mod });

    const protocol_runtime_test = b.addTest(.{ .root_module = protocol_runtime_mod });

    const protocol_oxap_types_test = b.addTest(.{ .root_module = protocol_oxap_types_mod });
    const protocol_oxap_provider_types_test = b.addTest(.{ .root_module = protocol_oxap_provider_types_mod });
    const protocol_oxap_provider_envelope_test = b.addTest(.{ .root_module = protocol_oxap_provider_envelope_mod });
    const protocol_oxap_provider_server_test = b.addTest(.{ .root_module = protocol_oxap_provider_server_mod });
    const protocol_oxap_provider_catalog_test = b.addTest(.{ .root_module = protocol_oxap_provider_catalog_mod });
    const protocol_oxap_provider_grant_channel_test = b.addTest(.{ .root_module = protocol_oxap_provider_grant_channel_mod });
    const protocol_oxap_provider_http_policy_test = b.addTest(.{ .root_module = protocol_oxap_provider_http_policy_mod });
    const protocol_oxap_provider_http_client_test = b.addTest(.{ .root_module = protocol_oxap_provider_http_client_mod });
    const protocol_oxap_provider_runtime_test = b.addTest(.{ .root_module = protocol_oxap_provider_runtime_mod });
    const protocol_oxap_envelope_test = b.addTest(.{ .root_module = protocol_oxap_envelope_mod });

    const protocol_auth_types_test = b.addTest(.{ .root_module = protocol_auth_types_mod });
    const protocol_auth_envelope_test = b.addTest(.{ .root_module = protocol_auth_envelope_mod });
    const protocol_auth_server_test = b.addTest(.{ .root_module = protocol_auth_server_mod });
    const protocol_oxap_auth_adapter_test = b.addTest(.{ .root_module = protocol_oxap_auth_adapter_mod });
    const protocol_auth_runtime_test = b.addTest(.{ .root_module = protocol_auth_runtime_mod });

    const protocol_tool_types_test = b.addTest(.{ .root_module = protocol_tool_types_mod });
    const protocol_tool_envelope_test = b.addTest(.{ .root_module = protocol_tool_envelope_mod });
    const protocol_tool_runtime_test = b.addTest(.{ .root_module = protocol_tool_runtime_mod });
    const protocol_tool_local_runtime_test = b.addTest(.{ .root_module = protocol_tool_local_runtime_mod });

    const permission_test = b.addTest(.{ .root_module = permission_mod });

    const agent_types_test = b.addTest(.{ .root_module = agent_types_mod });
    const agent_loop_test = b.addTest(.{ .root_module = agent_loop_mod });

    const agent_mod_test = b.addTest(.{ .root_module = agent_mod });
    const agent_compaction_test = b.addTest(.{ .root_module = agent_compaction_mod });

    const agent_provider_protocol_bridge_test = b.addTest(.{ .root_module = agent_provider_protocol_bridge_mod });
    const agent_oxap_provider_bridge_test = b.addTest(.{ .root_module = agent_oxap_provider_bridge_mod });
    const agent_oxap_remote_provider_transport_test = b.addTest(.{ .root_module = agent_oxap_remote_provider_transport_mod });
    const session_events_test = b.addTest(.{ .root_module = session_events_mod });
    const tui_config_test = b.addTest(.{ .root_module = tui_config_mod });
    const session_runtime_test = b.addTest(.{ .root_module = session_runtime_mod });
    const tui_session_store_test = b.addTest(.{ .root_module = tui_session_store_mod });
    const tui_state_test = b.addTest(.{ .root_module = tui_state_mod });
    const tui_auto_continue_test = b.addTest(.{ .root_module = tui_auto_continue_mod });
    const tui_commands_test = b.addTest(.{ .root_module = tui_commands_mod });
    const tui_login_test = b.addTest(.{ .root_module = tui_login_mod });
    const model_catalog_test = b.addTest(.{ .root_module = model_catalog_mod });
    const tui_app_test = b.addTest(.{ .root_module = tui_app_mod });
    const tui_theme_test = b.addTest(.{ .root_module = tui_theme_mod });
    const tui_text_test = b.addTest(.{ .root_module = tui_text_mod });
    const tui_render_test = b.addTest(.{ .root_module = tui_render_mod });
    const tui_shell_highlight_test = b.addTest(.{ .root_module = tui_shell_highlight_mod });
    const tui_view_transcript_test = b.addTest(.{ .root_module = tui_view_transcript_mod });
    const tui_view_composer_test = b.addTest(.{ .root_module = tui_view_composer_mod });
    const tui_view_status_bar_test = b.addTest(.{ .root_module = tui_view_status_bar_mod });
    const tui_view_approval_test = b.addTest(.{ .root_module = tui_view_approval_mod });
    const tui_view_session_picker_test = b.addTest(.{ .root_module = tui_view_session_picker_mod });
    const tui_view_menu_picker_test = b.addTest(.{ .root_module = tui_view_menu_picker_mod });
    const tui_view_zen_test = b.addTest(.{ .root_module = tui_view_zen_mod });
    const tui_fixture_test = b.addTest(.{ .root_module = tui_fixture_mod });
    const tui_worktree_test = b.addTest(.{ .root_module = tui_worktree_mod });
    const tui_tests_scenarios_test = b.addTest(.{ .root_module = tui_tests_scenarios_mod });
    const tui_tests_e2e_test = b.addTest(.{ .root_module = tui_tests_e2e_mod });
    const tui_tests_mock_transport_test = b.addTest(.{ .root_module = tui_tests_mock_transport_mod });
    const tui_tests_fixtures_test = b.addTest(.{ .root_module = tui_tests_fixtures_mod });
    const tools_common_test = b.addTest(.{ .root_module = tools_common_mod });
    const tools_process_runner_test = b.addTest(.{ .root_module = tools_process_runner_mod });
    const tools_shell_test = b.addTest(.{ .root_module = tools_shell_mod });
    const tools_file_test = b.addTest(.{ .root_module = tools_file_mod });
    const tools_edit_test = b.addTest(.{ .root_module = tools_edit_mod });
    const tools_mcp_bridge_test = b.addTest(.{ .root_module = tools_mcp_bridge_mod });
    const tools_registry_test = b.addTest(.{ .root_module = tools_registry_mod });
    agent_provider_protocol_bridge_test.use_llvm = true;

    const agent_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/unit/agent.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "event_stream", .module = event_stream_mod },
                .{ .name = "agent_types", .module = agent_types_mod },
                .{ .name = "agent_loop", .module = agent_loop_mod },
            },
        }),
    });

    const auth_cli_mod = b.createModule(.{
        .root_source_file = b.path("src/tools/auth_cli.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "auth_server", .module = protocol_auth_server_mod },
            .{ .name = "auth_runtime", .module = protocol_auth_runtime_mod },
            .{ .name = "auth_envelope", .module = protocol_auth_envelope_mod },
            .{ .name = "auth/providers", .module = auth_provider_defs_mod },
            .{ .name = "transports/in_process", .module = in_process_transport_mod },
            .{ .name = "owned_slice", .module = owned_slice_mod },
            .{ .name = "compat", .module = compat_mod },
        },
    });

    const one_shot_mod = b.createModule(.{
        .root_source_file = b.path("src/tools/one_shot.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "endpoint_client", .module = oxap_endpoint_client_mod },
        },
    });
    const one_shot_test_run = b.addRunArtifact(b.addTest(.{ .root_module = one_shot_mod }));

    const oxap_cli_module = b.createModule(.{
        .root_source_file = b.path("src/tools/oxap.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "pre_transform", .module = pre_transform_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "api_registry", .module = api_registry_mod },
            .{ .name = "event_stream", .module = event_stream_mod },
            .{ .name = "agent_loop", .module = agent_loop_mod },
            .{ .name = "agent_bridge", .module = agent_mod },
            .{ .name = "transport", .module = transport_mod },
            .{ .name = "model_ref", .module = protocol_model_ref_mod },
            .{ .name = "json_writer", .module = json_writer_mod },
            .{ .name = "json_encode", .module = json_encode_mod },
            .{ .name = "oauth/anthropic", .module = oauth_anthropic_mod },
            .{ .name = "oauth/github_copilot", .module = github_copilot_mod },
            .{ .name = "oauth/storage", .module = oauth_storage_mod },
            .{ .name = "register_builtins", .module = register_builtins_mod },
            .{ .name = "mcp_oauth_login", .module = mcp_oauth_login_mod },
            .{ .name = "protocol_server", .module = protocol_server_mod },
            .{ .name = "protocol_runtime", .module = protocol_runtime_mod },
            .{ .name = "protocol_envelope", .module = protocol_envelope_mod },
            .{ .name = "auth_server", .module = protocol_auth_server_mod },
            .{ .name = "auth_runtime", .module = protocol_auth_runtime_mod },
            .{ .name = "auth_envelope", .module = protocol_auth_envelope_mod },
            .{ .name = "auth/providers", .module = auth_provider_defs_mod },
            .{ .name = "auth_cli", .module = auth_cli_mod },
            .{ .name = "transports/in_process", .module = in_process_transport_mod },
            .{ .name = "stdio", .module = stdio_transport_mod },
            .{ .name = "tui_app", .module = tui_app_mod },
            .{ .name = "tui_session_store", .module = tui_session_store_mod },
            .{ .name = "model_catalog", .module = model_catalog_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "provider_base_url", .module = provider_base_url_mod },
            .{ .name = "provider_catalog", .module = provider_catalog_mod },
            .{ .name = "provider_credential", .module = provider_credential_mod },
            .{ .name = "oxap_conformance", .module = oxap_conformance_runner_mod },
            .{ .name = "oxap_auth_adapter", .module = protocol_oxap_auth_adapter_mod },
            .{ .name = "oxap_provider_types", .module = protocol_oxap_provider_types_mod },
            .{ .name = "oxap_provider_envelope", .module = protocol_oxap_provider_envelope_mod },
            .{ .name = "oxap_provider_server", .module = protocol_oxap_provider_server_mod },
            .{ .name = "oxap_provider_catalog", .module = protocol_oxap_provider_catalog_mod },
            .{ .name = "agent_oxap_provider_bridge", .module = agent_oxap_provider_bridge_mod },
            .{ .name = "oxap_remote_provider_transport", .module = agent_oxap_remote_provider_transport_mod },
            .{ .name = "oxap_provider_http_policy", .module = protocol_oxap_provider_http_policy_mod },
            .{ .name = "oxap_provider_grant_channel", .module = protocol_oxap_provider_grant_channel_mod },
            .{ .name = "auth_resolver", .module = auth_resolver_mod },
            .{ .name = "oxap_provider_runtime", .module = protocol_oxap_provider_runtime_mod },
            .{ .name = "oxap_types", .module = protocol_oxap_types_mod },
            .{ .name = "semantic", .module = semantic_mod },
            .{ .name = "provider_semantic", .module = provider_semantic_mod },
            .{ .name = "packs", .module = packs_mod },
            .{ .name = "validator", .module = validator_mod },
            .{ .name = "decode", .module = decode_mod },
            .{ .name = "version_options", .module = version_module },
            .{ .name = "adapter_endpoint", .module = adapter_endpoint_mod },
            .{ .name = "adapter_contract", .module = adapter_contract_mod },
            .{ .name = "adapter_config", .module = adapter_config_mod },
            .{ .name = "claude_adapter", .module = claude_adapter_mod },
            .{ .name = "codex_adapter", .module = codex_adapter_mod },
            .{ .name = "acp_adapter", .module = acp_adapter_mod },
            .{ .name = "pi_adapter", .module = pi_adapter_mod },
            .{ .name = "deepseek_adapter", .module = deepseek_adapter_mod },
            .{ .name = "opencode_adapter", .module = opencode_adapter_mod },
            .{ .name = "opencode_server", .module = opencode_server_mod },
            .{ .name = "opencode_install", .module = opencode_install_mod },
            .{ .name = "hermes_adapter", .module = hermes_adapter_mod },
            .{ .name = "memory_adapter", .module = memory_adapter_mod },
            .{ .name = "oxap_adapter", .module = oxap_adapter_mod },
            .{ .name = "hub", .module = hub_mod },
            .{ .name = "hub_http", .module = hub_http_mod },
            .{ .name = "hub_stdio", .module = hub_stdio_mod },
            .{ .name = "hub_daemon", .module = hub_daemon_mod },
            .{ .name = "bounded_output", .module = bounded_output_mod },
            .{ .name = "endpoint_signals", .module = endpoint_signals_mod },
            .{ .name = "one_shot", .module = one_shot_mod },
        },
    });
    oxap_cli_module.addImport("repeat", repeat_mod);

    const oxap_cli = b.addExecutable(.{
        .name = "oxap",
        .root_module = oxap_cli_module,
    });

    const oxap_cli_test = b.addTest(.{ .root_module = oxap_cli_module });
    const oxap_cli_test_run = b.addRunArtifact(oxap_cli_test);
    const bounded_output_test_run = b.addRunArtifact(b.addTest(.{ .root_module = bounded_output_mod }));
    const endpoint_signals_test_run = b.addRunArtifact(b.addTest(.{ .root_module = endpoint_signals_mod }));
    const auth_cli_test = b.addTest(.{ .root_module = auth_cli_mod });
    const auth_cli_test_run = b.addRunArtifact(auth_cli_test);
    b.installArtifact(oxap_cli);

    const run_cmd = b.addRunArtifact(oxap_cli);
    run_cmd.addPassthruArgs();
    const run_step = b.step("run", "Run the oxap CLI");
    run_step.dependOn(&run_cmd.step);

    const run_tui_cmd = b.addRunArtifact(oxap_cli);
    const run_tui_step = b.step("run-tui", "Run the oxap TUI");
    run_tui_step.dependOn(&run_tui_cmd.step);

    const counting_allocator_mod = b.createModule(.{
        .root_source_file = b.path("src/bench/counting_allocator.zig"),
        .target = target,
        .optimize = optimize,
    });
    const bench_options = b.addOptions();
    bench_options.addOption([]const u8, "git_revision", b.option([]const u8, "git-revision", "Source revision recorded in benchmark reports") orelse "unknown");
    const bench_mod = b.createModule(.{
        .root_source_file = b.path("src/bench/main.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{
            .{ .name = "sse_parser", .module = sse_parser_mod },
            .{ .name = "protocol_envelope", .module = protocol_envelope_mod },
            .{ .name = "protocol_types", .module = protocol_types_mod },
            .{ .name = "ai_types", .module = ai_types_mod },
            .{ .name = "counting_allocator", .module = counting_allocator_mod },
            .{ .name = "compat", .module = compat_mod },
            .{ .name = "bench_options", .module = bench_options.createModule() },
        },
    });
    bench_mod.addImport("repeat", repeat_mod);
    const bench_exe = b.addExecutable(.{ .name = "oxap-bench", .root_module = bench_mod });
    const bench_run = b.addRunArtifact(bench_exe);
    bench_run.addPassthruArgs();
    const bench_step = b.step("bench", "Run deterministic performance and allocation baselines");
    bench_step.dependOn(&bench_run.step);

    const bench_compare_mod = b.createModule(.{
        .root_source_file = b.path("src/bench/compare.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{.{ .name = "compat", .module = compat_mod }},
    });
    const bench_compare_exe = b.addExecutable(.{ .name = "oxap-bench-compare", .root_module = bench_compare_mod });
    const bench_compare_run = b.addRunArtifact(bench_compare_exe);
    bench_compare_run.addPassthruArgs();
    const bench_compare_step = b.step("bench-compare", "Compare compatible benchmark JSON reports");
    bench_compare_step.dependOn(&bench_compare_run.step);

    const counting_allocator_test = b.addTest(.{ .root_module = counting_allocator_mod });
    const bench_compare_test = b.addTest(.{ .root_module = bench_compare_mod });

    const test_step = b.step("test", "Run tests");
    test_step.dependOn(&b.addRunArtifact(repeat_test).step);
    test_step.dependOn(test_unit_reactor_step);
    test_step.dependOn(&b.addRunArtifact(pi_corpus_test).step);
    test_step.dependOn(&b.addRunArtifact(hermes_corpus_test).step);
    test_step.dependOn(&b.addRunArtifact(deepseek_session_test).step);
    test_step.dependOn(&b.addRunArtifact(adapter_corpus_test).step);
    test_step.dependOn(&b.addRunArtifact(deepseek_rpc_test).step);
    test_step.dependOn(&b.addRunArtifact(claude_corpus_test).step);
    test_step.dependOn(&b.addRunArtifact(claude_backend_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(claude_corpus_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(claude_backend_test).step);
    test_step.dependOn(&b.addRunArtifact(adapter_contract_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(adapter_contract_test).step);
    test_step.dependOn(&b.addRunArtifact(adapter_endpoint_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(adapter_endpoint_test).step);
    test_step.dependOn(&b.addRunArtifact(hub_test).step);
    test_step.dependOn(&b.addRunArtifact(hub_routes_test).step);
    test_step.dependOn(&b.addRunArtifact(hub_http_test).step);
    test_step.dependOn(&b.addRunArtifact(hub_stdio_test).step);
    test_step.dependOn(&b.addRunArtifact(hub_daemon_test).step);
    compile_hub_step.dependOn(&hub_test.step);
    compile_hub_step.dependOn(&hub_routes_test.step);
    compile_hub_step.dependOn(&hub_http_test.step);
    compile_hub_step.dependOn(&hub_stdio_test.step);
    compile_hub_step.dependOn(&hub_daemon_test.step);
    test_unit_hub_step.dependOn(&b.addRunArtifact(hub_test).step);
    test_unit_hub_step.dependOn(&b.addRunArtifact(hub_routes_test).step);
    test_unit_hub_step.dependOn(&b.addRunArtifact(hub_http_test).step);
    test_unit_hub_step.dependOn(&b.addRunArtifact(hub_stdio_test).step);
    test_unit_hub_step.dependOn(&b.addRunArtifact(hub_daemon_test).step);
    test_step.dependOn(&b.addRunArtifact(claude_adapter_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(claude_adapter_test).step);
    test_step.dependOn(&b.addRunArtifact(codex_adapter_test).step);
    test_step.dependOn(&b.addRunArtifact(acp_adapter_test).step);
    test_step.dependOn(&b.addRunArtifact(pi_adapter_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(pi_adapter_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(acp_adapter_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(codex_adapter_test).step);
    test_step.dependOn(&b.addRunArtifact(claude_endpoint_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(claude_endpoint_test).step);
    test_step.dependOn(&b.addRunArtifact(codex_endpoint_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(codex_endpoint_test).step);
    test_step.dependOn(&b.addRunArtifact(acp_endpoint_test).step);
    test_step.dependOn(&b.addRunArtifact(deepseek_adapter_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(deepseek_adapter_test).step);
    test_step.dependOn(&b.addRunArtifact(memory_adapter_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(memory_adapter_test).step);
    test_step.dependOn(&isolatedHomeRun(b, oxap_adapter_test, "test/oxap_adapter_test").step);
    test_unit_adapter_step.dependOn(&isolatedHomeRun(b, oxap_adapter_test, "test-unit-adapter/oxap_adapter_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_oxap_execution_test, "test/tui_oxap_execution_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_opencode_route_test, "test/tui_opencode_route_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_hub_link_test, "test/tui_hub_link_test").step);
    test_step.dependOn(&b.addRunArtifact(deepseek_endpoint_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(deepseek_endpoint_test).step);
    test_step.dependOn(&b.addRunArtifact(hermes_adapter_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(hermes_adapter_test).step);
    test_step.dependOn(&b.addRunArtifact(hermes_endpoint_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(hermes_endpoint_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(acp_endpoint_test).step);
    test_step.dependOn(&b.addRunArtifact(adapter_config_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(adapter_config_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(deepseek_rpc_test).step);
    test_step.dependOn(&b.addRunArtifact(packs_test).step);
    test_step.dependOn(&b.addRunArtifact(schema_bytes_test).step);
    test_step.dependOn(&b.addRunArtifact(jsonschema_test).step);
    test_step.dependOn(&b.addRunArtifact(tolerate_test).step);
    test_step.dependOn(&b.addRunArtifact(validator_test).step);
    test_step.dependOn(&b.addRunArtifact(fixture_gate_test).step);
    test_step.dependOn(&b.addRunArtifact(semantic_test).step);
    test_step.dependOn(&b.addRunArtifact(re2_test).step);
    test_step.dependOn(&b.addRunArtifact(provider_semantic_test).step);
    test_step.dependOn(&b.addRunArtifact(semantic_gate_test).step);
    test_step.dependOn(&b.addRunArtifact(decode_test).step);
    test_step.dependOn(&b.addRunArtifact(counting_allocator_test).step);
    test_step.dependOn(&b.addRunArtifact(bench_compare_test).step);
    test_step.dependOn(&b.addRunArtifact(owned_slice_test).step);
    test_step.dependOn(&b.addRunArtifact(custom_providers_test).step);
    test_step.dependOn(&b.addRunArtifact(string_builder_test).step);
    test_step.dependOn(&b.addRunArtifact(hive_array_test).step);
    test_step.dependOn(&b.addRunArtifact(compat_test).step);
    test_step.dependOn(&b.addRunArtifact(json_writer_test).step);
    test_step.dependOn(&b.addRunArtifact(json_encode_test).step);
    test_step.dependOn(&b.addRunArtifact(artifact_store_test).step);
    test_step.dependOn(&b.addRunArtifact(provider_base_url_test).step);
    test_step.dependOn(&b.addRunArtifact(provider_catalog_test).step);
    test_step.dependOn(&b.addRunArtifact(event_stream_test).step);
    test_step.dependOn(&b.addRunArtifact(streaming_json_test).step);
    test_step.dependOn(&b.addRunArtifact(ai_types_test).step);
    test_step.dependOn(&b.addRunArtifact(tool_call_tracker_test).step);
    test_step.dependOn(&b.addRunArtifact(api_registry_test).step);
    test_step.dependOn(&b.addRunArtifact(stream_test).step);
    test_step.dependOn(&b.addRunArtifact(sse_parser_test).step);
    test_step.dependOn(&b.addRunArtifact(transport_test).step);
    test_step.dependOn(&b.addRunArtifact(stdio_transport_test).step);
    test_step.dependOn(&b.addRunArtifact(sse_transport_test).step);
    test_step.dependOn(&b.addRunArtifact(websocket_transport_test).step);
    test_step.dependOn(&b.addRunArtifact(in_process_transport_test).step);
    test_step.dependOn(&b.addRunArtifact(transport_retry_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_model_ref_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_model_catalog_types_test).step);
    test_step.dependOn(&b.addRunArtifact(content_partial_test).step);
    test_step.dependOn(&b.addRunArtifact(partial_serializer_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_types_test).step);
    test_step.dependOn(&b.addRunArtifact(envelope_fields_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_envelope_test).step);
    test_step.dependOn(&b.addRunArtifact(partial_reconstructor_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_server_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_client_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_runtime_test).step);
    test_step.dependOn(&b.addRunArtifact(register_builtins_test).step);
    test_step.dependOn(&b.addRunArtifact(github_copilot_test).step);
    test_step.dependOn(&b.addRunArtifact(overflow_test).step);
    test_step.dependOn(&b.addRunArtifact(retry_test).step);
    test_step.dependOn(&b.addRunArtifact(oom_test).step);
    test_step.dependOn(&bounded_output_test_run.step);
    test_step.dependOn(&endpoint_signals_test_run.step);
    test_step.dependOn(&b.addRunArtifact(sanitize_test).step);
    test_step.dependOn(&b.addRunArtifact(pre_transform_test).step);
    test_step.dependOn(&b.addRunArtifact(provider_caps_test).step);
    test_step.dependOn(&b.addRunArtifact(auth_provider_defs_test).step);
    test_step.dependOn(&b.addRunArtifact(auth_resolver_test).step);
    test_step.dependOn(&b.addRunArtifact(provider_credential_test).step);
    test_step.dependOn(&b.addRunArtifact(openai_completions_api_test).step);
    test_step.dependOn(&b.addRunArtifact(provider_error_detail_test).step);
    test_step.dependOn(&b.addRunArtifact(anthropic_messages_api_test).step);
    test_step.dependOn(&b.addRunArtifact(openai_responses_api_test).step);
    test_step.dependOn(&b.addRunArtifact(azure_openai_responses_api_test).step);
    test_step.dependOn(&b.addRunArtifact(google_generative_api_test).step);
    test_step.dependOn(&b.addRunArtifact(ollama_api_test).step);
    test_step.dependOn(&b.addRunArtifact(oauth_pkce_test).step);
    test_step.dependOn(&b.addRunArtifact(oauth_utils_pkce_test).step);
    test_step.dependOn(&b.addRunArtifact(oauth_loopback_test).step);
    test_step.dependOn(&b.addRunArtifact(oauth_anthropic_test).step);
    test_step.dependOn(&b.addRunArtifact(oauth_openai_codex_test).step);
    test_step.dependOn(&b.addRunArtifact(oauth_storage_test).step);
    test_step.dependOn(&b.addRunArtifact(refresh_lock_test).step);
    test_step.dependOn(&b.addRunArtifact(oauth_test).step);
    test_step.dependOn(&b.addRunArtifact(permission_test).step);
    test_step.dependOn(&b.addRunArtifact(agent_types_test).step);
    test_step.dependOn(&b.addRunArtifact(tools_common_test).step);
    test_step.dependOn(&b.addRunArtifact(tools_file_test).step);
    test_step.dependOn(&b.addRunArtifact(tools_edit_test).step);
    test_step.dependOn(&b.addRunArtifact(tools_shell_test).step);
    test_step.dependOn(&b.addRunArtifact(tools_mcp_bridge_test).step);
    test_step.dependOn(&b.addRunArtifact(tools_registry_test).step);
    test_step.dependOn(&b.addRunArtifact(agent_loop_test).step);
    test_step.dependOn(&b.addRunArtifact(agent_mod_test).step);
    test_step.dependOn(&b.addRunArtifact(agent_compaction_test).step);
    test_step.dependOn(&b.addRunArtifact(agent_provider_protocol_bridge_test).step);
    test_step.dependOn(&b.addRunArtifact(agent_oxap_provider_bridge_test).step);
    test_step.dependOn(&b.addRunArtifact(agent_oxap_remote_provider_transport_test).step);
    test_step.dependOn(&isolatedHomeRun(b, session_events_test, "test/session_events_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_config_test, "test/tui_config_test").step);
    test_step.dependOn(&isolatedHomeRun(b, session_runtime_test, "test/session_runtime_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_session_store_test, "test/tui_session_store_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_state_test, "test/tui_state_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_auto_continue_test, "test/tui_auto_continue_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_commands_test, "test/tui_commands_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_login_test, "test/tui_login_test").step);
    test_step.dependOn(&isolatedHomeRun(b, model_catalog_test, "test/model_catalog_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_app_test, "test/tui_app_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_theme_test, "test/tui_theme_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_text_test, "test/tui_text_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_render_test, "test/tui_render_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_shell_highlight_test, "test/tui_shell_highlight_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_view_transcript_test, "test/tui_view_transcript_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_view_composer_test, "test/tui_view_composer_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_view_status_bar_test, "test/tui_view_status_bar_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_view_approval_test, "test/tui_view_approval_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_view_session_picker_test, "test/tui_view_session_picker_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_view_menu_picker_test, "test/tui_view_menu_picker_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_view_zen_test, "test/tui_view_zen_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_fixture_test, "test/tui_fixture_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_worktree_test, "test/tui_worktree_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_tests_scenarios_test, "test/tui_tests_scenarios_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_tests_e2e_test, "test/tui_tests_e2e_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_tests_mock_transport_test, "test/tui_tests_mock_transport_test").step);
    test_step.dependOn(&isolatedHomeRun(b, tui_tests_fixtures_test, "test/tui_tests_fixtures_test").step);
    test_step.dependOn(&b.addRunArtifact(tools_process_runner_test).step);
    test_step.dependOn(&b.addRunArtifact(agent_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_types_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_types_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_envelope_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_server_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_catalog_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_grant_channel_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_http_policy_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_http_client_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_runtime_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_envelope_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_oxap_auth_adapter_test).step);
    test_step.dependOn(&b.addRunArtifact(acp_rpc_test).step);
    test_step.dependOn(&b.addRunArtifact(adapter_gojson_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(adapter_gojson_test).step);
    test_step.dependOn(&b.addRunArtifact(adapter_process_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(adapter_process_test).step);
    test_step.dependOn(&b.addRunArtifact(hermes_rpc_test).step);
    test_step.dependOn(&b.addRunArtifact(hermes_session_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(hermes_session_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(hermes_rpc_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(hermes_corpus_test).step);
    test_step.dependOn(&b.addRunArtifact(adapter_goquote_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(adapter_goquote_test).step);
    test_step.dependOn(&b.addRunArtifact(acp_session_test).step);
    test_step.dependOn(&b.addRunArtifact(acp_corpus_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(acp_corpus_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(acp_session_test).step);
    test_step.dependOn(&b.addRunArtifact(claude_session_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(claude_session_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(acp_rpc_test).step);
    test_step.dependOn(&b.addRunArtifact(oxap_endpoint_client_test).step);
    test_step.dependOn(&b.addRunArtifact(oxap_conformance_runner_test).step);
    test_step.dependOn(&b.addRunArtifact(pi_rpc_test).step);
    test_step.dependOn(&b.addRunArtifact(claude_rpc_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(pi_rpc_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(claude_rpc_test).step);
    test_step.dependOn(&b.addRunArtifact(adapter_gomarshal_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(adapter_gomarshal_test).step);
    test_step.dependOn(&b.addRunArtifact(opencode_native_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(opencode_native_test).step);
    test_step.dependOn(&b.addRunArtifact(copilot_native_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(copilot_native_test).step);
    test_step.dependOn(&b.addRunArtifact(copilot_session_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(copilot_session_test).step);
    test_step.dependOn(&b.addRunArtifact(copilot_adapter_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(copilot_adapter_test).step);
    test_step.dependOn(&b.addRunArtifact(copilot_corpus_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(copilot_corpus_test).step);
    test_step.dependOn(&b.addRunArtifact(opencode_httpapi_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(opencode_httpapi_test).step);
    test_step.dependOn(&b.addRunArtifact(opencode_session_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(opencode_endpoint_test).step);
    test_step.dependOn(&b.addRunArtifact(opencode_endpoint_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(opencode_adapter_test).step);
    test_step.dependOn(&b.addRunArtifact(opencode_adapter_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(opencode_client_test).step);
    test_step.dependOn(&b.addRunArtifact(opencode_client_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(opencode_server_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(opencode_install_test).step);
    test_step.dependOn(&b.addRunArtifact(opencode_install_test).step);
    test_step.dependOn(&b.addRunArtifact(opencode_server_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(opencode_session_test).step);
    test_step.dependOn(&b.addRunArtifact(opencode_corpus_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(opencode_corpus_test).step);
    test_step.dependOn(&b.addRunArtifact(codex_rpc_test).step);
    test_step.dependOn(&b.addRunArtifact(codex_native_test).step);
    test_step.dependOn(&b.addRunArtifact(codex_session_test).step);
    test_step.dependOn(&b.addRunArtifact(codex_corpus_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(codex_rpc_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(codex_native_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(codex_session_test).step);
    test_unit_adapter_step.dependOn(&b.addRunArtifact(codex_corpus_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_auth_types_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_auth_envelope_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_auth_server_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_auth_runtime_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_tool_types_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_tool_envelope_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_tool_runtime_test).step);
    test_step.dependOn(&b.addRunArtifact(protocol_tool_local_runtime_test).step);
    test_step.dependOn(&auth_cli_test_run.step);
    test_step.dependOn(&oxap_cli_test_run.step);
    test_step.dependOn(&one_shot_test_run.step);

    const test_unit_core_step = b.step("test-unit-core", "Run core types unit tests");
    test_unit_core_step.dependOn(&b.addRunArtifact(repeat_test).step);
    test_unit_core_step.dependOn(test_unit_reactor_step);
    test_unit_core_step.dependOn(&b.addRunArtifact(event_stream_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(streaming_json_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(ai_types_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(tool_call_tracker_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(owned_slice_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(custom_providers_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(provider_catalog_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(string_builder_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(hive_array_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(compat_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(json_writer_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(json_encode_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(artifact_store_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(counting_allocator_test).step);
    test_unit_core_step.dependOn(&b.addRunArtifact(bench_compare_test).step);

    const test_unit_transport_step = b.step("test-unit-transport", "Run transport layer unit tests");
    test_unit_transport_step.dependOn(&b.addRunArtifact(transport_test).step);
    test_unit_transport_step.dependOn(&b.addRunArtifact(stdio_transport_test).step);
    test_unit_transport_step.dependOn(&b.addRunArtifact(sse_transport_test).step);
    test_unit_transport_step.dependOn(&b.addRunArtifact(websocket_transport_test).step);
    test_unit_transport_step.dependOn(&b.addRunArtifact(in_process_transport_test).step);
    test_unit_transport_step.dependOn(&b.addRunArtifact(transport_retry_test).step);

    const test_unit_protocol_step = b.step("test-unit-protocol", "Run protocol layer unit tests");
    test_unit_protocol_step.dependOn(&b.addRunArtifact(provider_base_url_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_model_ref_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_model_catalog_types_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(content_partial_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(partial_serializer_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_types_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(envelope_fields_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_envelope_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(partial_reconstructor_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_server_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_client_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_runtime_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_types_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_types_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_envelope_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_server_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_catalog_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_grant_channel_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_http_policy_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_http_client_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_provider_runtime_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_envelope_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_oxap_auth_adapter_test).step);
    const test_unit_oxap_auth_adapter_step = b.step("test-unit-oxap-auth-adapter", "Run OXAP auth adapter unit tests");
    test_unit_oxap_auth_adapter_step.dependOn(&b.addRunArtifact(protocol_oxap_auth_adapter_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(oxap_endpoint_client_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(oxap_conformance_runner_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_auth_types_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_auth_envelope_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_auth_server_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_auth_runtime_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_tool_types_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_tool_envelope_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_tool_runtime_test).step);
    test_unit_protocol_step.dependOn(&b.addRunArtifact(protocol_tool_local_runtime_test).step);

    const test_unit_providers_step = b.step("test-unit-providers", "Run provider unit tests");
    test_unit_providers_step.dependOn(&b.addRunArtifact(api_registry_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(stream_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(register_builtins_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(openai_completions_api_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(provider_error_detail_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(anthropic_messages_api_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(openai_responses_api_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(azure_openai_responses_api_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(google_generative_api_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(ollama_api_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(sse_parser_test).step);
    test_unit_providers_step.dependOn(&b.addRunArtifact(auth_provider_defs_test).step);

    const test_unit_utils_step = b.step("test-unit-utils", "Run utils/oauth unit tests");
    test_unit_utils_step.dependOn(&b.addRunArtifact(github_copilot_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(oauth_pkce_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(oauth_utils_pkce_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(oauth_loopback_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(oauth_anthropic_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(oauth_openai_codex_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(oauth_storage_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(refresh_lock_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(oauth_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(overflow_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(retry_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(oom_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(sanitize_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(pre_transform_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(provider_caps_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(auth_resolver_test).step);
    test_unit_utils_step.dependOn(&b.addRunArtifact(provider_credential_test).step);

    const test_unit_oxap_cli_step = b.step("test-unit-oxap-cli", "Run oxap CLI unit tests");
    test_unit_oxap_cli_step.dependOn(&auth_cli_test_run.step);
    test_unit_oxap_cli_step.dependOn(&oxap_cli_test_run.step);
    test_unit_oxap_cli_step.dependOn(&one_shot_test_run.step);

    const test_unit_stdio_host_step = b.step("test-unit-stdio-host", "Run the stdio host's output bound and signal unit tests");
    test_unit_stdio_host_step.dependOn(&bounded_output_test_run.step);
    test_unit_stdio_host_step.dependOn(&endpoint_signals_test_run.step);

    const test_unit_tools_step = b.step("test-unit-tools", "Run agent tool unit tests");
    test_unit_tools_step.dependOn(&b.addRunArtifact(tools_common_test).step);
    test_unit_tools_step.dependOn(&b.addRunArtifact(tools_process_runner_test).step);
    test_unit_tools_step.dependOn(&b.addRunArtifact(tools_shell_test).step);
    test_unit_tools_step.dependOn(&b.addRunArtifact(tools_file_test).step);
    test_unit_tools_step.dependOn(&b.addRunArtifact(tools_edit_test).step);
    test_unit_tools_step.dependOn(&b.addRunArtifact(tools_mcp_bridge_test).step);
    test_unit_tools_step.dependOn(&b.addRunArtifact(tools_registry_test).step);
    test_unit_tools_step.dependOn(&b.addRunArtifact(permission_test).step);

    const test_unit_agent_step = b.step("test-unit-agent", "Run agent unit tests");
    test_unit_agent_step.dependOn(&b.addRunArtifact(agent_types_test).step);
    test_unit_agent_step.dependOn(test_unit_tools_step);
    test_unit_agent_step.dependOn(&b.addRunArtifact(agent_loop_test).step);
    test_unit_agent_step.dependOn(&b.addRunArtifact(agent_mod_test).step);
    test_unit_agent_step.dependOn(&b.addRunArtifact(agent_compaction_test).step);
    test_unit_agent_step.dependOn(&b.addRunArtifact(agent_provider_protocol_bridge_test).step);
    test_unit_agent_step.dependOn(&b.addRunArtifact(session_events_test).step);
    test_unit_agent_step.dependOn(&b.addRunArtifact(tui_config_test).step);
    test_unit_agent_step.dependOn(&b.addRunArtifact(session_runtime_test).step);
    test_unit_agent_step.dependOn(&b.addRunArtifact(tui_session_store_test).step);
    test_unit_agent_step.dependOn(&b.addRunArtifact(agent_test).step);

    const test_unit_agent_types_step = b.step("test-unit-agent-types", "Run agent types unit tests");
    test_unit_agent_types_step.dependOn(&b.addRunArtifact(permission_test).step);
    test_unit_agent_types_step.dependOn(&b.addRunArtifact(agent_types_test).step);

    const test_unit_agent_loop_step = b.step("test-unit-agent-loop", "Run agent loop unit tests");
    test_unit_agent_loop_step.dependOn(&b.addRunArtifact(agent_loop_test).step);

    const test_unit_agent_mod_step = b.step("test-unit-agent-mod", "Run agent module unit tests");
    test_unit_agent_mod_step.dependOn(&b.addRunArtifact(agent_mod_test).step);
    test_unit_agent_mod_step.dependOn(&b.addRunArtifact(agent_compaction_test).step);

    const test_unit_agent_bridge_step = b.step("test-unit-agent-bridge", "Run agent bridge unit tests");
    test_unit_agent_bridge_step.dependOn(&b.addRunArtifact(agent_provider_protocol_bridge_test).step);
    test_unit_agent_bridge_step.dependOn(&b.addRunArtifact(agent_oxap_provider_bridge_test).step);
    test_unit_agent_bridge_step.dependOn(&b.addRunArtifact(agent_oxap_remote_provider_transport_test).step);

    const test_unit_agent_unit_step = b.step("test-unit-agent-unit", "Run agent unit test file");
    test_unit_agent_unit_step.dependOn(&b.addRunArtifact(agent_test).step);

    const test_unit_tui_step = b.step("test-unit-tui", "Run TUI runtime unit tests");
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, session_events_test, "test-unit-tui/session_events_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_config_test, "test-unit-tui/tui_config_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, session_runtime_test, "test-unit-tui/session_runtime_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_session_store_test, "test-unit-tui/tui_session_store_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_state_test, "test-unit-tui/tui_state_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_auto_continue_test, "test-unit-tui/tui_auto_continue_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_oxap_execution_test, "test-unit-tui/tui_oxap_execution_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_opencode_route_test, "test-unit-tui/tui_opencode_route_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_hub_link_test, "test-unit-tui/tui_hub_link_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_commands_test, "test-unit-tui/tui_commands_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_login_test, "test-unit-tui/tui_login_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, model_catalog_test, "test-unit-tui/model_catalog_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_app_test, "test-unit-tui/tui_app_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_theme_test, "test-unit-tui/tui_theme_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_text_test, "test-unit-tui/tui_text_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_render_test, "test-unit-tui/tui_render_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_shell_highlight_test, "test-unit-tui/tui_shell_highlight_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_view_transcript_test, "test-unit-tui/tui_view_transcript_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_view_composer_test, "test-unit-tui/tui_view_composer_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_view_status_bar_test, "test-unit-tui/tui_view_status_bar_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_view_approval_test, "test-unit-tui/tui_view_approval_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_view_session_picker_test, "test-unit-tui/tui_view_session_picker_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_view_menu_picker_test, "test-unit-tui/tui_view_menu_picker_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_view_zen_test, "test-unit-tui/tui_view_zen_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_fixture_test, "test-unit-tui/tui_fixture_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_worktree_test, "test-unit-tui/tui_worktree_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_tests_scenarios_test, "test-unit-tui/tui_tests_scenarios_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_tests_e2e_test, "test-unit-tui/tui_tests_e2e_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_tests_mock_transport_test, "test-unit-tui/tui_tests_mock_transport_test").step);
    test_unit_tui_step.dependOn(&isolatedHomeRun(b, tui_tests_fixtures_test, "test-unit-tui/tui_tests_fixtures_test").step);

    const test_e2e_anthropic_step = b.step("test-e2e-anthropic", "Run Anthropic E2E tests");
    test_e2e_anthropic_step.dependOn(&liveRun(b, e2e_anthropic_test).step);

    const test_e2e_openai_step = b.step("test-e2e-openai", "Run OpenAI E2E tests");
    test_e2e_openai_step.dependOn(&liveRun(b, e2e_openai_test).step);

    const test_e2e_provider_smoke_step = b.step("test-e2e-provider-smoke", "Run one catalogued row's live smoke gate (opt-in, never in CI)");
    test_e2e_provider_smoke_step.dependOn(&liveRun(b, provider_smoke_test).step);
    test_unit_providers_step.dependOn(&liveRun(b, provider_smoke_test).step);
    test_step.dependOn(&liveRun(b, provider_smoke_test).step);

    const test_e2e_azure_step = b.step("test-e2e-azure", "Run Azure E2E tests");
    test_e2e_azure_step.dependOn(&liveRun(b, e2e_azure_test).step);

    const test_e2e_google_step = b.step("test-e2e-google", "Run Google E2E tests");
    test_e2e_google_step.dependOn(&liveRun(b, e2e_google_test).step);

    const test_e2e_ollama_step = b.step("test-e2e-ollama", "Run Ollama E2E tests");
    test_e2e_ollama_step.dependOn(&liveRun(b, e2e_ollama_test).step);

    const test_e2e_provider_protocol_fullstack_ollama_step = b.step("test-e2e-provider-protocol-fullstack-ollama", "Run Provider Protocol Fullstack E2E tests - Ollama");
    test_e2e_provider_protocol_fullstack_ollama_step.dependOn(&liveRun(b, e2e_provider_protocol_fullstack_ollama_test).step);

    const e2e_github_copilot_test = b.addTest(.{
        .root_module = b.createModule(.{
            .root_source_file = b.path("test/e2e/github_copilot_api.zig"),
            .target = target,
            .optimize = optimize,
            .imports = &.{
                .{ .name = "compat", .module = compat_mod },
                .{ .name = "ai_types", .module = ai_types_mod },
                .{ .name = "api_registry", .module = api_registry_mod },
                .{ .name = "register_builtins", .module = register_builtins_mod },
                .{ .name = "stream", .module = stream_mod },
                .{ .name = "test_helpers", .module = test_helpers_mod },
            },
        }),
    });

    const test_e2e_provider_protocol_fullstack_github_step = b.step("test-e2e-provider-protocol-fullstack-github", "Run Provider Protocol Fullstack E2E tests - GitHub Copilot");
    test_e2e_provider_protocol_fullstack_github_step.dependOn(&liveRun(b, e2e_provider_protocol_fullstack_github_test).step);

    const test_e2e_github_copilot_step = b.step("test-e2e-github-copilot", "Run GitHub Copilot E2E tests");
    test_e2e_github_copilot_step.dependOn(&liveRun(b, e2e_github_copilot_test).step);

    const test_e2e_protocol_step = b.step("test-e2e-protocol", "Run Protocol E2E tests (mock-based)");
    test_e2e_protocol_step.dependOn(&b.addRunArtifact(e2e_protocol_test).step);
    test_e2e_protocol_step.dependOn(&e2e_provider_base_url_test_run.step);
    test_e2e_protocol_step.dependOn(&b.addRunArtifact(e2e_distributed_fullstack_test).step);

    const test_e2e_distributed_fullstack_step = b.step("test-e2e-distributed-fullstack", "Run distributed fullstack E2E tests (mock-based)");
    test_e2e_distributed_fullstack_step.dependOn(&b.addRunArtifact(e2e_distributed_fullstack_test).step);

    const test_e2e_distributed_fullstack_github_step = b.step("test-e2e-distributed-fullstack-github", "Run distributed fullstack E2E tests (GitHub Copilot)");
    test_e2e_distributed_fullstack_github_step.dependOn(&liveRun(b, e2e_distributed_fullstack_github_test).step);

    const test_e2e_step = b.step("test-e2e", "Run E2E tests");
    test_e2e_step.dependOn(test_e2e_anthropic_step);
    test_e2e_step.dependOn(test_e2e_openai_step);
    test_e2e_step.dependOn(test_e2e_azure_step);
    test_e2e_step.dependOn(test_e2e_google_step);
    test_e2e_step.dependOn(test_e2e_ollama_step);
    test_e2e_step.dependOn(test_e2e_github_copilot_step);
    test_e2e_step.dependOn(test_e2e_provider_protocol_fullstack_ollama_step);
    test_e2e_step.dependOn(test_e2e_provider_protocol_fullstack_github_step);
    test_e2e_step.dependOn(test_e2e_protocol_step);

    const test_protocol_types_step = b.step("test-protocol-types", "Run protocol types tests");
    test_protocol_types_step.dependOn(&b.addRunArtifact(protocol_types_test).step);

    b.modules.put(b.allocator, b.dupe("ai_types"), ai_types_mod) catch @panic("OOM");
    b.modules.put(b.allocator, b.dupe("event_stream"), event_stream_mod) catch @panic("OOM");
    b.modules.put(b.allocator, b.dupe("stream"), stream_mod) catch @panic("OOM");
    b.modules.put(b.allocator, b.dupe("api_registry"), api_registry_mod) catch @panic("OOM");
    b.modules.put(b.allocator, b.dupe("register_builtins"), register_builtins_mod) catch @panic("OOM");
    b.modules.put(b.allocator, b.dupe("transport"), transport_mod) catch @panic("OOM");
    b.modules.put(b.allocator, b.dupe("protocol_runtime"), protocol_runtime_mod) catch @panic("OOM");
    b.modules.put(b.allocator, b.dupe("agent"), agent_mod) catch @panic("OOM");
}

fn liveRun(b: *std.Build, artifact: *std.Build.Step.Compile) *std.Build.Step.Run {
    const run = b.addRunArtifact(artifact);
    run.has_side_effects = true;
    return run;
}

fn isolatedHomeRun(b: *std.Build, artifact: *std.Build.Step.Compile, name: []const u8) *std.Build.Step.Run {
    const run = b.addRunArtifact(artifact);
    const home = buildPath(b, b.fmt(".zig-cache/test-home/{s}", .{name}));
    run.setEnvironmentVariable("HOME", home);
    if (b.graph.host.result.os.tag != .windows) {
        const wipe = b.addSystemCommand(&.{ "rm", "-rf", home });
        run.step.dependOn(&wipe.step);
    }
    return run;
}

fn macOsSdkDir(b: *std.Build) ?[]const u8 {
    b.graph.poisonCache();
    if (b.graph.environ_map.get("SDKROOT")) |sdkroot| {
        if (sdkroot.len > 0) return sdkroot;
    }
    if (@import("builtin").os.tag != .macos) return null;

    const run_result = std.process.run(b.allocator, b.graph.io, .{
        .argv = &.{ "/usr/bin/xcrun", "--show-sdk-path" },
    }) catch return null;
    switch (run_result.term) {
        .exited => |code| if (code != 0) return null,
        else => return null,
    }
    const sdkroot = std.mem.trim(u8, run_result.stdout, " \t\r\n");
    if (sdkroot.len == 0) return null;
    return b.allocator.dupe(u8, sdkroot) catch null;
}

fn providerCatalogDataModule(b: *std.Build, target: std.Build.ResolvedTarget, optimize: std.lang.Optimize) *std.Build.Module {
    const Endpoint = struct {
        wire: []const u8,
        base_url: []const u8,
        region: ?[]const u8 = null,
        carries_version: bool = false,
        session_header: ?[]const u8 = null,
    };
    const Origin = struct {
        exact: []const []const u8 = &.{},
        domain: ?[]const u8 = null,
        credential_declares_origin: bool = false,
    };
    const Usage = struct {
        url: []const u8,
        shape: []const u8,
    };
    const Model = struct {
        id: []const u8,
        name: ?[]const u8 = null,
        context_window: ?u32 = null,
        max_context_window: ?u32 = null,
        max_tokens: ?u32 = null,
    };
    const Row = struct {
        id: []const u8,
        display_name: ?[]const u8 = null,
        auth: []const []const u8 = &.{},
        offering: ?[]const u8 = null,
        status: ?[]const u8 = null,
        credential_env: []const []const u8 = &.{},
        base_url_env: []const []const u8 = &.{},
        region_env: ?[]const u8 = null,
        default_region: ?[]const u8 = null,
        wires: []const []const u8 = &.{},
        base_url_source: ?[]const u8 = null,
        endpoints: []const Endpoint = &.{},
        headers: std.json.Value = .null,
        models_endpoint: ?[]const u8 = null,
        models_dev: ?[]const u8 = null,
        credential_group: ?[]const u8 = null,
        context_window: ?u32 = null,
        max_context_window: ?u32 = null,
        max_tokens: ?u32 = null,
        models: []const Model = &.{},
        oauth_origin: ?Origin = null,
        usage: ?Usage = null,
        docs: ?[]const u8 = null,
    };
    const File = struct {
        providers: []const Row,
    };
    const PinnedRow = struct {
        id: []const u8,
        wire: []const u8,
        region: ?[]const u8 = null,
        base_url: []const u8,
        models_url: ?[]const u8 = null,
        request_url: ?[]const u8 = null,
    };
    const PinnedFile = struct {
        endpoints: []const PinnedRow,
    };

    const source = b.fmt("../providers/catalog.json", .{});
    const bytes = readConfigFile(b, source) catch |err|
        std.debug.panic("reading providers/catalog.json: {t}", .{err});
    const catalog = std.json.parseFromSliceLeaky(File, b.allocator, bytes, .{ .ignore_unknown_fields = false }) catch |err|
        std.debug.panic("parsing providers/catalog.json: {t}", .{err});
    if (catalog.providers.len == 0) std.debug.panic("providers/catalog.json catalogues no provider", .{});

    const pinned_source = b.fmt("../providers/resolved_urls.json", .{});
    const pinned_bytes = readConfigFile(b, pinned_source) catch |err|
        std.debug.panic("reading providers/resolved_urls.json: {t}", .{err});
    const pinned = std.json.parseFromSliceLeaky(PinnedFile, b.allocator, pinned_bytes, .{ .ignore_unknown_fields = false }) catch |err|
        std.debug.panic("parsing providers/resolved_urls.json: {t}", .{err});
    if (pinned.endpoints.len == 0) std.debug.panic("providers/resolved_urls.json pins no endpoint", .{});

    const gpa = b.allocator;
    const versioned_wires = [_][]const u8{ "openai-completions", "openai-responses", "anthropic-messages" };
    for (catalog.providers) |row| {
        for (row.endpoints) |endpoint| {
            if (!endpoint.carries_version) continue;
            var versioned = false;
            for (versioned_wires) |wire| {
                if (std.mem.eql(u8, wire, endpoint.wire)) versioned = true;
            }
            if (!versioned) std.debug.panic(
                "providers/catalog.json records carries_version on {s}'s {s} endpoint, whose wire appends a path with no leading /v1/, so the fact cannot apply to it",
                .{ row.id, endpoint.wire },
            );
        }
        if (row.context_window) |window| {
            if (row.max_context_window) |ceiling| {
                if (window > ceiling) std.debug.panic(
                    "providers/catalog.json gives {s} a context_window of {d} above the {d} it records as max_context_window, so the default window would be one the ceiling refuses",
                    .{ row.id, window, ceiling },
                );
            }
        }
        if (row.usage) |usage| {
            var shared = false;
            for (row.endpoints) |endpoint| {
                if (std.ascii.eqlIgnoreCase(urlOrigin(usage.url), urlOrigin(endpoint.base_url))) shared = true;
            }
            if (!shared) std.debug.panic(
                "providers/catalog.json reads {s}'s usage from {s}, whose origin none of its endpoints shares, so the row's credential would reach another host",
                .{ row.id, usage.url },
            );
        }
        for (row.models) |model| {
            const window = model.context_window orelse row.context_window orelse continue;
            const ceiling = model.max_context_window orelse row.max_context_window orelse continue;
            if (window > ceiling) std.debug.panic(
                "providers/catalog.json gives {s}'s model {s} a context_window of {d} above the {d} it resolves, so the window would be one the ceiling refuses",
                .{ row.id, model.id, window, ceiling },
            );
        }
    }
    var out = std.ArrayList(u8).empty;
    out.appendSlice(gpa, "pub const AuthKind = enum { api_key, oauth, none };\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const Offering = enum { coding_plan, subscription, api_key };\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const Status = enum { current, supported, withheld };\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const Endpoint = struct {\n    wire: []const u8,\n    base_url: []const u8,\n    region: ?[]const u8 = null,\n    carries_version: bool = false,\n    session_header: ?[]const u8 = null,\n};\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const Model = struct {\n    id: []const u8,\n    name: ?[]const u8 = null,\n    context_window: ?u32 = null,\n    max_context_window: ?u32 = null,\n    max_tokens: ?u32 = null,\n};\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const OAuthOrigin = struct {\n    exact: []const []const u8 = &.{},\n    domain: ?[]const u8 = null,\n    credential_declares_origin: bool = false,\n};\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const UsageShape = enum { opencode_go, minimax_remains, openrouter_key, deepseek_balance, zai_quota_limit };\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const Usage = struct {\n    url: []const u8,\n    shape: UsageShape,\n};\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const Header = struct { name: []const u8, literal: ?[]const u8 = null, env: ?[]const u8 = null };\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const Provider = struct {\n    id: []const u8,\n    display_name: ?[]const u8 = null,\n    auth: []const AuthKind = &.{},\n    offering: ?Offering = null,\n    status: ?Status = null,\n    credential_env: []const []const u8 = &.{},\n    base_url_env: []const []const u8 = &.{},\n    region_env: ?[]const u8 = null,\n    default_region: ?[]const u8 = null,\n    wires: []const []const u8 = &.{},\n    base_url_source: ?[]const u8 = null,\n    endpoints: []const Endpoint = &.{},\n    headers: []const Header = &.{},\n    models_endpoint: ?[]const u8 = null,\n    models_dev: ?[]const u8 = null,\n    credential_group: ?[]const u8 = null,\n    context_window: ?u32 = null,\n    max_context_window: ?u32 = null,\n    max_tokens: ?u32 = null,\n    models: []const Model = &.{},\n    oauth_origin: ?OAuthOrigin = null,\n    usage: ?Usage = null,\n    docs: ?[]const u8 = null,\n};\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const providers: []const Provider = &.{\n") catch @panic("out of memory");
    for (catalog.providers) |row| {
        out.print(gpa, "    .{{\n        .id = \"{f}\",\n", .{std.zig.fmtString(row.id)}) catch @panic("out of memory");
        if (row.display_name) |name| {
            out.print(gpa, "        .display_name = \"{f}\",\n", .{std.zig.fmtString(name)}) catch @panic("out of memory");
        }
        if (row.auth.len > 0) {
            out.appendSlice(gpa, "        .auth = &.{") catch @panic("out of memory");
            for (row.auth, 0..) |kind, index| {
                if (index > 0) out.appendSlice(gpa, ", ") catch @panic("out of memory");
                out.print(gpa, ".@\"{s}\"", .{kind}) catch @panic("out of memory");
            }
            out.appendSlice(gpa, "},\n") catch @panic("out of memory");
        }
        if (row.offering) |kind| {
            out.print(gpa, "        .offering = .@\"{s}\",\n", .{kind}) catch @panic("out of memory");
        }
        if (row.status) |rank| {
            out.print(gpa, "        .status = .@\"{s}\",\n", .{rank}) catch @panic("out of memory");
        }
        tryWriteStrings(gpa, &out, "        .credential_env = ", row.credential_env);
        tryWriteStrings(gpa, &out, "        .base_url_env = ", row.base_url_env);
        tryWriteStrings(gpa, &out, "        .wires = ", row.wires);
        if (row.region_env) |name| {
            out.print(gpa, "        .region_env = \"{f}\",\n", .{std.zig.fmtString(name)}) catch @panic("out of memory");
        }
        if (row.default_region) |name| {
            out.print(gpa, "        .default_region = \"{f}\",\n", .{std.zig.fmtString(name)}) catch @panic("out of memory");
        }
        if (row.base_url_source) |source_kind| {
            out.print(gpa, "        .base_url_source = \"{f}\",\n", .{std.zig.fmtString(source_kind)}) catch @panic("out of memory");
        }
        if (row.endpoints.len > 0) {
            out.appendSlice(gpa, "        .endpoints = &.{\n") catch @panic("out of memory");
            for (row.endpoints) |endpoint| {
                out.print(gpa, "            .{{ .wire = \"{f}\", .base_url = \"{f}\"", .{
                    std.zig.fmtString(endpoint.wire),
                    std.zig.fmtString(endpoint.base_url),
                }) catch @panic("out of memory");
                if (endpoint.region) |region| {
                    out.print(gpa, ", .region = \"{f}\"", .{std.zig.fmtString(region)}) catch @panic("out of memory");
                }
                if (endpoint.carries_version) {
                    out.appendSlice(gpa, ", .carries_version = true") catch @panic("out of memory");
                }
                if (endpoint.session_header) |header| {
                    out.print(gpa, ", .session_header = \"{f}\"", .{std.zig.fmtString(header)}) catch @panic("out of memory");
                }
                out.appendSlice(gpa, " },\n") catch @panic("out of memory");
            }
            out.appendSlice(gpa, "        },\n") catch @panic("out of memory");
        }
        if (row.headers != .null) {
            if (row.headers != .object) @panic("catalog headers must be an object");
            out.appendSlice(gpa, "        .headers = &.{\n") catch @panic("out of memory");
            var headers = row.headers.object.iterator();
            while (headers.next()) |entry| {
                out.print(gpa, "            .{{ .name = \"{f}\"", .{std.zig.fmtString(entry.key_ptr.*)}) catch @panic("out of memory");
                switch (entry.value_ptr.*) {
                    .string => |value| out.print(gpa, ", .literal = \"{f}\"", .{std.zig.fmtString(value)}) catch @panic("out of memory"),
                    .object => |value| {
                        const env = value.get("env") orelse @panic("catalog header needs env");
                        if (value.count() != 1 or env != .string or env.string.len == 0) @panic("invalid catalog header env");
                        out.print(gpa, ", .env = \"{f}\"", .{std.zig.fmtString(env.string)}) catch @panic("out of memory");
                    },
                    else => @panic("invalid catalog header value"),
                }
                out.appendSlice(gpa, " },\n") catch @panic("out of memory");
            }
            out.appendSlice(gpa, "        },\n") catch @panic("out of memory");
        }
        if (row.models_endpoint) |path_text| {
            out.print(gpa, "        .models_endpoint = \"{f}\",\n", .{std.zig.fmtString(path_text)}) catch @panic("out of memory");
        }
        if (row.credential_group) |group| {
            out.print(gpa, "        .credential_group = \"{f}\",\n", .{std.zig.fmtString(group)}) catch @panic("out of memory");
        }
        if (row.models_dev) |key| {
            out.print(gpa, "        .models_dev = \"{f}\",\n", .{std.zig.fmtString(key)}) catch @panic("out of memory");
        }
        if (row.context_window) |window| {
            out.print(gpa, "        .context_window = {d},\n", .{window}) catch @panic("out of memory");
        }
        if (row.max_context_window) |window| {
            out.print(gpa, "        .max_context_window = {d},\n", .{window}) catch @panic("out of memory");
        }
        if (row.max_tokens) |tokens| {
            out.print(gpa, "        .max_tokens = {d},\n", .{tokens}) catch @panic("out of memory");
        }
        if (row.models.len > 0) {
            out.appendSlice(gpa, "        .models = &.{\n") catch @panic("out of memory");
            for (row.models) |model| {
                out.print(gpa, "            .{{ .id = \"{f}\"", .{std.zig.fmtString(model.id)}) catch @panic("out of memory");
                if (model.name) |model_name| {
                    out.print(gpa, ", .name = \"{f}\"", .{std.zig.fmtString(model_name)}) catch @panic("out of memory");
                }
                if (model.context_window) |window| {
                    out.print(gpa, ", .context_window = {d}", .{window}) catch @panic("out of memory");
                }
                if (model.max_context_window) |window| {
                    out.print(gpa, ", .max_context_window = {d}", .{window}) catch @panic("out of memory");
                }
                if (model.max_tokens) |tokens| {
                    out.print(gpa, ", .max_tokens = {d}", .{tokens}) catch @panic("out of memory");
                }
                out.appendSlice(gpa, " },\n") catch @panic("out of memory");
            }
            out.appendSlice(gpa, "        },\n") catch @panic("out of memory");
        }
        if (row.oauth_origin) |origin| {
            out.appendSlice(gpa, "        .oauth_origin = .{") catch @panic("out of memory");
            if (origin.exact.len > 0) {
                out.appendSlice(gpa, " .exact = &.{") catch @panic("out of memory");
                for (origin.exact, 0..) |entry, index| {
                    if (index > 0) out.appendSlice(gpa, ", ") catch @panic("out of memory");
                    out.print(gpa, "\"{f}\"", .{std.zig.fmtString(entry)}) catch @panic("out of memory");
                }
                out.appendSlice(gpa, " },") catch @panic("out of memory");
            }
            if (origin.domain) |domain| {
                out.print(gpa, " .domain = \"{f}\",", .{std.zig.fmtString(domain)}) catch @panic("out of memory");
            }
            if (origin.credential_declares_origin) {
                out.appendSlice(gpa, " .credential_declares_origin = true,") catch @panic("out of memory");
            }
            out.appendSlice(gpa, " },\n") catch @panic("out of memory");
        }
        if (row.usage) |usage| {
            out.print(gpa, "        .usage = .{{ .url = \"{f}\", .shape = .@\"{s}\" }},\n", .{ std.zig.fmtString(usage.url), usage.shape }) catch @panic("out of memory");
        }
        if (row.docs) |docs| {
            out.print(gpa, "        .docs = \"{f}\",\n", .{std.zig.fmtString(docs)}) catch @panic("out of memory");
        }
        out.appendSlice(gpa, "    },\n") catch @panic("out of memory");
    }
    out.appendSlice(gpa, "};\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const Pinned = struct {\n    id: []const u8,\n    wire: []const u8,\n    region: ?[]const u8 = null,\n    base_url: []const u8,\n    models_url: ?[]const u8 = null,\n    request_url: ?[]const u8 = null,\n    carries_version: bool = false,\n};\n\n") catch @panic("out of memory");
    out.appendSlice(gpa, "pub const pinned: []const Pinned = &.{\n") catch @panic("out of memory");
    for (pinned.endpoints) |endpoint| {
        out.print(gpa, "    .{{ .id = \"{f}\", .wire = \"{f}\", .base_url = \"{f}\"", .{
            std.zig.fmtString(endpoint.id),
            std.zig.fmtString(endpoint.wire),
            std.zig.fmtString(endpoint.base_url),
        }) catch @panic("out of memory");
        if (endpoint.region) |region| {
            out.print(gpa, ", .region = \"{f}\"", .{std.zig.fmtString(region)}) catch @panic("out of memory");
        }
        if (endpoint.models_url) |models_url| {
            out.print(gpa, ", .models_url = \"{f}\"", .{std.zig.fmtString(models_url)}) catch @panic("out of memory");
        }
        if (endpoint.request_url) |request_url| {
            out.print(gpa, ", .request_url = \"{f}\"", .{std.zig.fmtString(request_url)}) catch @panic("out of memory");
        }
        for (catalog.providers) |row| {
            if (!std.mem.eql(u8, row.id, endpoint.id)) continue;
            for (row.endpoints) |served| {
                if (!std.mem.eql(u8, served.base_url, endpoint.base_url) or !std.mem.eql(u8, served.wire, endpoint.wire)) continue;
                if (!std.mem.eql(u8, served.region orelse "", endpoint.region orelse "")) continue;
                if (served.carries_version) out.appendSlice(gpa, ", .carries_version = true") catch @panic("out of memory");
            }
        }
        out.appendSlice(gpa, " },\n") catch @panic("out of memory");
    }
    out.appendSlice(gpa, "};\n") catch @panic("out of memory");

    const generated = b.addWriteFiles();
    const path = generated.add("provider_catalog_data.zig", out.items);
    return b.createModule(.{
        .root_source_file = path,
        .target = target,
        .optimize = optimize,
    });
}

fn urlOrigin(url: []const u8) []const u8 {
    const scheme_end = std.mem.indexOf(u8, url, "://") orelse return url;
    const rest = url[scheme_end + 3 ..];
    const host_end = std.mem.indexOfAny(u8, rest, "/?#") orelse rest.len;
    return url[0 .. scheme_end + 3 + host_end];
}

fn tryWriteStrings(gpa: std.mem.Allocator, out: *std.ArrayList(u8), indent_and_name: []const u8, values: []const []const u8) void {
    if (values.len == 0) return;
    out.appendSlice(gpa, indent_and_name) catch @panic("out of memory");
    out.appendSlice(gpa, "&.{") catch @panic("out of memory");
    for (values, 0..) |value, index| {
        if (index > 0) out.appendSlice(gpa, ", ") catch @panic("out of memory");
        out.print(gpa, "\"{f}\"", .{std.zig.fmtString(value)}) catch @panic("out of memory");
    }
    out.appendSlice(gpa, " },\n") catch @panic("out of memory");
}

fn currentHarnessCorpus(b: *std.Build, id: []const u8) []const u8 {
    const Entry = struct { versions: []const struct { status: []const u8, corpus: ?[]const u8 = null } };
    const path = b.fmt("../harnesses/{s}.json", .{id});
    const bytes = readConfigFile(b, path) catch |err| std.debug.panic("reading {s}: {t}", .{ path, err });
    const entry = std.json.parseFromSliceLeaky(Entry, b.allocator, bytes, .{ .ignore_unknown_fields = true }) catch |err| std.debug.panic("parsing {s}: {t}", .{ path, err });
    var current: ?[]const u8 = null;
    for (entry.versions) |version| {
        if (!std.mem.eql(u8, version.status, "current")) continue;
        if (current != null) std.debug.panic("{s} has more than one current version", .{path});
        current = version.corpus orelse std.debug.panic("{s}: current version has no corpus", .{path});
    }
    return current orelse std.debug.panic("{s} has no current version", .{path});
}

fn harnessPinsModule(b: *std.Build) *std.Build.Module {
    const Version = struct {
        label: []const u8,
        status: []const u8,
        endpoint_version: ?[]const u8 = null,
        capability_revision: ?[]const u8 = null,
        zig_capability_revision: ?[]const u8 = null,
        corpus: ?[]const u8 = null,
        admits: ?[]const []const u8 = null,
        sources: []const struct { component: []const u8, tag: ?[]const u8 = null, commit: []const u8, tree: ?[]const u8 = null } = &.{},
        artifacts: []const struct { component: []const u8, platform: []const u8, kind: []const u8, name: []const u8 = "", sha256: []const u8, bytes: u64 = 0 } = &.{},
    };
    const Entry = struct { versions: []const Version };
    const options = b.addOptions();
    const ids = [_][]const u8{ "acp", "claude-code", "codex-app-server", "copilot-cli", "deepseek-harness", "hermes", "opencode", "pi" };
    for (ids) |id| {
        const path = b.fmt("../harnesses/{s}.json", .{id});
        const bytes = readConfigFile(b, path) catch |err| std.debug.panic("reading {s}: {t}", .{ path, err });
        const entry = std.json.parseFromSliceLeaky(Entry, b.allocator, bytes, .{ .ignore_unknown_fields = true }) catch |err| std.debug.panic("parsing {s}: {t}", .{ path, err });
        const prefix = b.allocator.dupe(u8, id) catch @panic("OOM");
        std.mem.replaceScalar(u8, prefix, '-', '_');
        var current: ?Version = null;
        for (entry.versions) |version| {
            if (!std.mem.eql(u8, version.status, "current")) continue;
            if (current != null) std.debug.panic("{s} has more than one current version", .{path});
            current = version;
        }
        const pin = current orelse std.debug.panic("{s} has no current version", .{path});
        options.addOption([]const u8, b.fmt("{s}_label", .{prefix}), pin.label);
        options.addOption([]const u8, b.fmt("{s}_endpoint_version", .{prefix}), pin.endpoint_version orelse std.debug.panic("{s}: current version has no endpoint_version", .{path}));
        options.addOption([]const u8, b.fmt("{s}_capability_revision", .{prefix}), pin.capability_revision orelse std.debug.panic("{s}: current version has no capability_revision", .{path}));
        if (pin.zig_capability_revision) |revision| options.addOption([]const u8, b.fmt("{s}_zig_capability_revision", .{prefix}), revision);
        options.addOption([]const u8, b.fmt("{s}_corpus", .{prefix}), pin.corpus orelse std.debug.panic("{s}: current version has no corpus", .{path}));
        options.addOption([]const []const u8, b.fmt("{s}_admits", .{prefix}), pin.admits orelse &.{});
        for (pin.sources) |source| {
            const name = std.fmt.allocPrint(b.allocator, "{s}_{s}", .{ prefix, source.component }) catch @panic("OOM");
            std.mem.replaceScalar(u8, name, '-', '_');
            options.addOption([]const u8, b.fmt("{s}_commit", .{name}), source.commit);
            if (source.tag) |tag| options.addOption([]const u8, b.fmt("{s}_tag", .{name}), tag);
            if (source.tree) |tree| options.addOption([]const u8, b.fmt("{s}_tree", .{name}), tree);
        }
        for (pin.artifacts) |artifact| {
            if (!std.mem.eql(u8, artifact.platform, "any")) {
                const stem = b.fmt("{s}_{s}_{s}_{s}", .{ prefix, artifact.component, artifact.platform, artifact.kind });
                std.mem.replaceScalar(u8, stem, '-', '_');
                options.addOption([]const u8, b.fmt("{s}_name", .{stem}), artifact.name);
                options.addOption([]const u8, b.fmt("{s}_sha256", .{stem}), artifact.sha256);
                options.addOption(u64, b.fmt("{s}_bytes", .{stem}), artifact.bytes);
                continue;
            }
            const name = std.fmt.allocPrint(b.allocator, "{s}_{s}_{s}_sha256", .{ prefix, artifact.component, artifact.kind }) catch @panic("OOM");
            std.mem.replaceScalar(u8, name, '-', '_');
            options.addOption([]const u8, name, artifact.sha256);
        }
    }
    return options.createModule();
}

fn readConfigFile(b: *std.Build, path: []const u8) ![]u8 {
    b.dependOnFileContents(b.path(path));
    const file_path = try b.root.join(b.allocator, path);
    return file_path.root_dir.handle.readFileAlloc(b.graph.io, file_path.sub_path, b.allocator, .limited(1 << 20));
}

fn buildPath(b: *std.Build, path: []const u8) []const u8 {
    const root = b.root.root_dir.handle.realPathFileAlloc(
        b.graph.io,
        if (b.root.sub_path.len == 0) "." else b.root.sub_path,
        b.allocator,
    ) catch @panic("resolving build root");
    return std.fs.path.resolve(b.allocator, &.{ root, path }) catch @panic("OOM");
}
