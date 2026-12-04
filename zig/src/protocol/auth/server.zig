const std = @import("std");
const compat = @import("compat");
const auth_providers = @import("auth/providers");
const auth_resolver = @import("auth_resolver");
const provider_catalog = @import("provider_catalog");
const auth_types = @import("auth_types");
const anthropic_oauth = @import("oauth/anthropic");
const github_oauth = @import("oauth/github_copilot");
const codex_oauth = @import("oauth/openai_codex");
const oauth_storage = @import("oauth/storage");
const OwnedSlice = @import("owned_slice").OwnedSlice;

fn defaultIo() std.Io {
    return if (@import("builtin").is_test)
        std.testing.io
    else
        std.Io.Threaded.global_single_threaded.io();
}

const FlowState = struct {
    flow_id: auth_types.Ulid,
    provider_id: []u8,
    cancelled: bool = false,
    terminal_emitted: bool = false,
    worker_done: bool = false,
    prompt_counter: u64 = 0,
    waiting_prompt_id: ?[]u8 = null,
    pending_answer: ?[]u8 = null,
    thread: ?std.Thread = null,
    mutex: std.Io.Mutex = .init,
    cond: std.Io.Condition = .init,

    fn init(allocator: std.mem.Allocator, flow_id: auth_types.Ulid, provider_id: []const u8) !FlowState {
        return .{
            .flow_id = flow_id,
            .provider_id = try allocator.dupe(u8, provider_id),
        };
    }

    fn deinit(self: *FlowState, allocator: std.mem.Allocator) void {
        allocator.free(self.provider_id);
        if (self.waiting_prompt_id) |prompt_id| {
            allocator.free(prompt_id);
            self.waiting_prompt_id = null;
        }
        if (self.pending_answer) |answer| {
            allocator.free(answer);
            self.pending_answer = null;
        }
        self.* = undefined;
    }
};

pub const AuthProtocolServer = struct {
    allocator: std.mem.Allocator,
    expected_sequences: std.AutoHashMap(auth_types.Ulid, u64),
    outgoing_sequences: std.AutoHashMap(auth_types.Ulid, u64),
    flows: std.AutoHashMap(auth_types.Ulid, *FlowState),
    outbox: std.ArrayList(auth_types.Envelope),
    mutex: std.Io.Mutex = .init,
    options: Options,

    const Self = @This();
    const ScopeKind = enum { query, flow };

    pub const Options = struct {
        persist_credentials: bool = true,
        enable_real_oauth: bool = true,
        spawn_login_workers: bool = true,
        fixture_asks_default: bool = false,
        copilot_fetch: github_oauth.Fetch = compat.http.fetch,
        answers_prompts: bool = true,
        anthropic_fetch: anthropic_oauth.Fetch = compat.http.fetch,
        codex_fetch: codex_oauth.Fetch = compat.http.fetch,
        codex_browser_port: ?u16 = codex_oauth.browser_callback_port,
    };

    pub fn init(allocator: std.mem.Allocator, options: Options) Self {
        return .{
            .allocator = allocator,
            .expected_sequences = std.AutoHashMap(auth_types.Ulid, u64).init(allocator),
            .outgoing_sequences = std.AutoHashMap(auth_types.Ulid, u64).init(allocator),
            .flows = std.AutoHashMap(auth_types.Ulid, *FlowState).init(allocator),
            .outbox = .empty,
            .options = options,
        };
    }

    pub fn deinit(self: *Self) void {
        const allocator = self.allocator;
        self.mutex.lockUncancelable(defaultIo());

        var flow_iter = self.flows.iterator();
        while (flow_iter.next()) |entry| {
            const flow = entry.value_ptr.*;
            flow.mutex.lockUncancelable(defaultIo());
            flow.cancelled = true;
            flow.cond.broadcast(defaultIo());
            flow.mutex.unlock(defaultIo());
        }

        var join_list = std.ArrayList(*FlowState).empty;
        defer join_list.deinit(allocator);

        flow_iter = self.flows.iterator();
        while (flow_iter.next()) |entry| {
            join_list.append(allocator, entry.value_ptr.*) catch {};
        }

        self.mutex.unlock(defaultIo());

        for (join_list.items) |flow| {
            if (flow.thread) |thread| {
                thread.join();
                flow.thread = null;
            }
        }

        self.mutex.lockUncancelable(defaultIo());

        flow_iter = self.flows.iterator();
        while (flow_iter.next()) |entry| {
            const flow = entry.value_ptr.*;
            flow.deinit(allocator);
            allocator.destroy(flow);
        }

        self.flows.deinit();
        self.expected_sequences.deinit();
        self.outgoing_sequences.deinit();

        for (self.outbox.items) |*env| {
            env.deinit(allocator);
        }
        self.outbox.deinit(allocator);

        self.mutex.unlock(defaultIo());
        self.* = undefined;
    }

    pub fn handleEnvelope(self: *Self, env: auth_types.Envelope) !?auth_types.Envelope {
        self.mutex.lockUncancelable(defaultIo());
        defer self.mutex.unlock(defaultIo());
        self.cleanupCompletedFlowsLocked();

        if (env.version != auth_types.PROTOCOL_VERSION) {
            return try self.makeNackLocked(
                env.stream_id,
                env.message_id,
                .version_mismatch,
                "unsupported auth protocol version",
            );
        }

        switch (env.payload) {
            .auth_providers_request => return try self.handleProvidersRequestLocked(env),
            .auth_login_start => |request| return try self.handleLoginStartLocked(env, request),
            .auth_prompt_response => |response| return try self.handlePromptResponseLocked(env, response),
            .auth_cancel => |request| return try self.handleCancelLocked(env, request),
            .ping => {
                const ping_id = try auth_types.ulidToString(env.message_id, self.allocator);
                return .{
                    .stream_id = env.stream_id,
                    .message_id = auth_types.generateUlid(),
                    .sequence = self.nextOutgoingSequenceLocked(env.stream_id),
                    .in_reply_to = env.message_id,
                    .timestamp = compat.time.nowMillis(),
                    .payload = .{ .pong = .{
                        .ping_id = OwnedSlice(u8).initOwned(ping_id),
                    } },
                };
            },
            .ack, .nack, .auth_providers_response, .auth_event, .auth_login_result, .pong, .goodbye => {
                return null;
            },
        }
    }

    pub fn popOutbound(self: *Self) ?auth_types.Envelope {
        self.mutex.lockUncancelable(defaultIo());
        defer self.mutex.unlock(defaultIo());
        self.cleanupCompletedFlowsLocked();

        if (self.outbox.items.len == 0) return null;
        return self.outbox.orderedRemove(0);
    }

    pub fn activeFlowCount(self: *Self) usize {
        self.mutex.lockUncancelable(defaultIo());
        defer self.mutex.unlock(defaultIo());
        self.cleanupCompletedFlowsLocked();

        var count: usize = 0;
        var iter = self.flows.iterator();
        while (iter.next()) |entry| {
            const flow = entry.value_ptr.*;
            flow.mutex.lockUncancelable(defaultIo());
            const active = !flow.terminal_emitted;
            flow.mutex.unlock(defaultIo());
            if (active) count += 1;
        }

        return count;
    }

    fn handleProvidersRequestLocked(self: *Self, env: auth_types.Envelope) !?auth_types.Envelope {
        self.validateAndUpdateSequenceLocked(.query, env.stream_id, env.sequence) catch |err| {
            return try self.sequenceNackLocked(env.stream_id, env.message_id, err);
        };

        const ack = self.makeAckLocked(env.stream_id, env.message_id);

        const providers = try self.buildProvidersResponse();
        const response = auth_types.Envelope{
            .stream_id = env.stream_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(env.stream_id),
            .in_reply_to = env.message_id,
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .auth_providers_response = providers },
        };
        try self.outbox.append(self.allocator, response);

        return ack;
    }

    fn handleLoginStartLocked(self: *Self, env: auth_types.Envelope, request: auth_types.AuthLoginStartRequest) !?auth_types.Envelope {
        self.validateAndUpdateSequenceLocked(.flow, env.stream_id, env.sequence) catch |err| {
            return try self.sequenceNackLocked(env.stream_id, env.message_id, err);
        };

        if (self.flows.contains(env.stream_id)) {
            return try self.makeNackLocked(
                env.stream_id,
                env.message_id,
                .invalid_request,
                "auth flow already exists",
            );
        }

        const flow = try self.allocator.create(FlowState);
        errdefer self.allocator.destroy(flow);
        flow.* = try FlowState.init(self.allocator, env.stream_id, request.provider_id.slice());
        errdefer flow.deinit(self.allocator);
        flow.worker_done = !self.options.spawn_login_workers;

        const ack = self.makeAckLocked(env.stream_id, env.message_id);

        try self.flows.put(env.stream_id, flow);
        if (!self.options.spawn_login_workers) return ack;

        const thread = std.Thread.spawn(.{}, loginWorkerMain, .{ self, flow }) catch |spawn_err| {
            _ = self.flows.remove(env.stream_id);
            flow.deinit(self.allocator);
            self.allocator.destroy(flow);
            return try self.makeNackLocked(
                env.stream_id,
                env.message_id,
                .internal_error,
                @errorName(spawn_err),
            );
        };
        flow.thread = thread;

        return ack;
    }

    fn handlePromptResponseLocked(self: *Self, env: auth_types.Envelope, response: auth_types.AuthPromptResponse) !?auth_types.Envelope {
        if (!std.mem.eql(u8, env.stream_id[0..], response.flow_id[0..])) {
            return try self.makeNackLocked(
                env.stream_id,
                env.message_id,
                .invalid_request,
                "stream_id must match flow_id for auth_prompt_response",
            );
        }

        const flow = self.flows.get(response.flow_id) orelse {
            return self.makeAckLocked(env.stream_id, env.message_id);
        };

        flow.mutex.lockUncancelable(defaultIo());
        const terminal = flow.terminal_emitted;
        const cancelled = flow.cancelled;
        flow.mutex.unlock(defaultIo());
        if (terminal or cancelled) {
            return self.makeAckLocked(env.stream_id, env.message_id);
        }

        self.validateAndUpdateSequenceLocked(.flow, response.flow_id, env.sequence) catch |err| {
            return try self.sequenceNackLocked(env.stream_id, env.message_id, err);
        };

        const ack = self.makeAckLocked(env.stream_id, env.message_id);

        flow.mutex.lockUncancelable(defaultIo());
        defer flow.mutex.unlock(defaultIo());

        if (flow.waiting_prompt_id) |pending_prompt_id| {
            if (std.mem.eql(u8, pending_prompt_id, response.prompt_id.slice()) and flow.pending_answer == null and !flow.cancelled and !flow.terminal_emitted) {
                flow.pending_answer = self.allocator.dupe(u8, response.answer.slice()) catch null;
                self.allocator.free(pending_prompt_id);
                flow.waiting_prompt_id = null;
                flow.cond.broadcast(defaultIo());
            }
        }

        return ack;
    }

    fn handleCancelLocked(self: *Self, env: auth_types.Envelope, request: auth_types.AuthCancelRequest) !?auth_types.Envelope {
        if (!std.mem.eql(u8, env.stream_id[0..], request.flow_id[0..])) {
            return try self.makeNackLocked(
                env.stream_id,
                env.message_id,
                .invalid_request,
                "stream_id must match flow_id for auth_cancel",
            );
        }

        const flow = self.flows.get(request.flow_id) orelse {
            return self.makeAckLocked(env.stream_id, env.message_id);
        };

        flow.mutex.lockUncancelable(defaultIo());
        const terminal = flow.terminal_emitted;
        const cancelled = flow.cancelled;
        flow.mutex.unlock(defaultIo());
        if (terminal or cancelled) {
            return self.makeAckLocked(env.stream_id, env.message_id);
        }

        self.validateAndUpdateSequenceLocked(.flow, request.flow_id, env.sequence) catch |err| {
            return try self.sequenceNackLocked(env.stream_id, env.message_id, err);
        };

        const ack = self.makeAckLocked(env.stream_id, env.message_id);

        flow.mutex.lockUncancelable(defaultIo());
        flow.cancelled = true;

        var should_emit_cancel_result = false;
        if (!flow.terminal_emitted) {
            flow.terminal_emitted = true;
            should_emit_cancel_result = true;
        }

        if (flow.waiting_prompt_id) |prompt_id| {
            self.allocator.free(prompt_id);
            flow.waiting_prompt_id = null;
        }
        if (flow.pending_answer) |answer| {
            self.allocator.free(answer);
            flow.pending_answer = null;
        }
        flow.cond.broadcast(defaultIo());
        flow.mutex.unlock(defaultIo());

        if (should_emit_cancel_result) {
            try self.outbox.append(self.allocator, auth_types.Envelope{
                .stream_id = request.flow_id,
                .message_id = auth_types.generateUlid(),
                .sequence = self.nextOutgoingSequenceLocked(request.flow_id),
                .timestamp = compat.time.nowMillis(),
                .payload = .{ .auth_login_result = .{
                    .flow_id = request.flow_id,
                    .provider_id = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, flow.provider_id)),
                    .status = .cancelled,
                } },
            });
        }

        return ack;
    }

    fn cleanupCompletedFlowsLocked(self: *Self) void {
        var completed = std.ArrayList(auth_types.Ulid).empty;
        defer completed.deinit(self.allocator);

        var iter = self.flows.iterator();
        while (iter.next()) |entry| {
            const flow = entry.value_ptr.*;
            flow.mutex.lockUncancelable(defaultIo());
            const should_remove = flow.worker_done and flow.terminal_emitted;
            flow.mutex.unlock(defaultIo());
            if (!should_remove) continue;
            completed.append(self.allocator, entry.key_ptr.*) catch return;
        }

        for (completed.items) |flow_id| {
            if (self.flows.fetchRemove(flow_id)) |removed| {
                const flow = removed.value;
                if (flow.thread) |thread| {
                    thread.join();
                    flow.thread = null;
                }
                flow.deinit(self.allocator);
                self.allocator.destroy(flow);
            }
            _ = self.expected_sequences.remove(flow_id);
            _ = self.outgoing_sequences.remove(flow_id);
        }
    }

    fn buildProvidersResponse(self: *Self) !auth_types.AuthProvidersResponse {
        const served = auth_providers.servedDefinitions();
        const providers = try self.allocator.alloc(auth_types.AuthProviderInfo, served.len);
        var built: usize = 0;
        errdefer {
            for (providers[0..built]) |*provider| provider.deinit(self.allocator);
            self.allocator.free(providers);
        }

        var storage = oauth_storage.AuthStorage.loadDefault(self.allocator) catch null;
        defer if (storage) |*auth_storage| auth_storage.deinit();

        const now_ms = compat.time.nowMillis();
        var overrides = try auth_resolver.loadOverrides(self.allocator);
        defer overrides.deinit(self.allocator);

        for (served, 0..) |definition, index| {
            var status: auth_types.AuthStatus = .login_required;
            if (storage) |*auth_storage| {
                if (auth_storage.providers.get(provider_catalog.credentialKey(definition.id)) orelse auth_storage.providers.get(definition.id)) |provider_auth| {
                    switch (provider_auth) {
                        .api_key => status = .authenticated,
                        .oauth => |credentials| {
                            status = if (now_ms >= credentials.expires) .expired else .authenticated;
                        },
                    }
                }
            }
            if (status == .login_required and try provider_catalog.credentialEnvIsSet(self.allocator, definition.id)) {
                status = .authenticated;
            }

            const kinds = try self.allocator.dupe(auth_types.AuthKind, definition.auth_kinds);
            errdefer self.allocator.free(kinds);
            const host = auth_resolver.overrideHost(self.allocator, overrides.overrides, definition.id, if (storage) |*auth_storage| auth_storage else null) catch |err| switch (err) {
                error.OutOfMemory => return error.OutOfMemory,
                else => null,
            };
            errdefer if (host) |value| self.allocator.free(value);
            const id = try self.allocator.dupe(u8, definition.id);
            errdefer self.allocator.free(id);
            const name = try self.allocator.dupe(u8, definition.name);
            providers[index] = .{
                .id = OwnedSlice(u8).initOwned(id),
                .name = OwnedSlice(u8).initOwned(name),
                .auth_kinds = kinds,
                .auth_status = status,
                .override_host = if (host) |value| OwnedSlice(u8).initOwned(value) else OwnedSlice(u8).initBorrowed(""),
            };
            built = index + 1;
        }

        return .{
            .providers = OwnedSlice(auth_types.AuthProviderInfo).initOwned(providers),
        };
    }

    fn validateAndUpdateSequenceLocked(self: *Self, _: ScopeKind, scope_id: auth_types.Ulid, received: u64) !void {
        if (received == 0) return error.InvalidSequence;
        const expected = self.expected_sequences.get(scope_id) orelse 1;
        if (received < expected) return error.DuplicateSequence;
        if (received > expected) return error.SequenceGap;
        try self.expected_sequences.put(scope_id, received + 1);
    }

    fn nextOutgoingSequenceLocked(self: *Self, scope_id: auth_types.Ulid) u64 {
        const current = self.outgoing_sequences.get(scope_id) orelse 0;
        const next = current + 1;
        self.outgoing_sequences.put(scope_id, next) catch {};
        return next;
    }

    fn makeAckLocked(self: *Self, scope_id: auth_types.Ulid, in_reply_to: auth_types.Ulid) auth_types.Envelope {
        return .{
            .stream_id = scope_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(scope_id),
            .in_reply_to = in_reply_to,
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .ack = .{
                .acknowledged_id = in_reply_to,
            } },
        };
    }

    fn sequenceNackLocked(self: *Self, scope_id: auth_types.Ulid, in_reply_to: auth_types.Ulid, err: anyerror) !auth_types.Envelope {
        return switch (err) {
            error.InvalidSequence => try self.makeNackLocked(scope_id, in_reply_to, .invalid_sequence, "invalid sequence"),
            error.DuplicateSequence => try self.makeNackLocked(scope_id, in_reply_to, .duplicate_sequence, "duplicate sequence"),
            error.SequenceGap => try self.makeNackLocked(scope_id, in_reply_to, .sequence_gap, "sequence gap"),
            else => try self.makeNackLocked(scope_id, in_reply_to, .internal_error, @errorName(err)),
        };
    }

    fn makeNackLocked(
        self: *Self,
        scope_id: auth_types.Ulid,
        in_reply_to: auth_types.Ulid,
        error_code: auth_types.ErrorCode,
        reason: []const u8,
    ) !auth_types.Envelope {
        return .{
            .stream_id = scope_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(scope_id),
            .in_reply_to = in_reply_to,
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .nack = .{
                .rejected_id = in_reply_to,
                .reason = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, reason)),
                .error_code = error_code,
            } },
        };
    }

    fn loginWorkerMain(server: *Self, flow: *FlowState) void {
        defer {
            flow.mutex.lockUncancelable(defaultIo());
            flow.worker_done = true;
            flow.cond.broadcast(defaultIo());
            flow.mutex.unlock(defaultIo());
        }

        server.runLoginFlow(flow) catch {};
    }

    fn runLoginFlow(self: *Self, flow: *FlowState) !void {
        try self.emitProgress(flow, "Auth flow started.");

        var credentials = self.executeProviderLogin(flow) catch |err| {
            if (err == error.AuthFlowCancelled) {
                try self.emitCancelledIfNeeded(flow);
                return;
            }
            try self.emitFailureIfNeeded(flow, @errorName(err), "auth login failed");
            return;
        };
        var credentials_consumed = false;
        defer if (!credentials_consumed) credentials.deinit(self.allocator);

        flow.mutex.lockUncancelable(defaultIo());
        const cancelled = flow.cancelled;
        flow.mutex.unlock(defaultIo());
        if (cancelled) {
            try self.emitCancelledIfNeeded(flow);
            return;
        }

        if (self.options.persist_credentials) {
            saveOAuthCredentials(flow.provider_id, credentials, self.allocator) catch |err| {
                try self.emitFailureIfNeeded(flow, @errorName(err), "failed to persist credentials");
                return;
            };
            credentials_consumed = true;
        }

        try self.emitSuccessIfNeeded(flow);
    }

    fn executeProviderLogin(self: *Self, flow: *FlowState) !oauth_storage.Credentials {
        if (std.mem.eql(u8, flow.provider_id, auth_providers.fixture_provider_id)) {
            if (!auth_providers.fixtureRequested()) return error.UnknownProvider;
            return try self.loginTestFixture(flow);
        }

        if (!self.options.enable_real_oauth) {
            return error.UnknownProvider;
        }

        if (std.mem.eql(u8, flow.provider_id, "anthropic")) {
            return try self.loginAnthropic(flow);
        }

        if (std.mem.eql(u8, flow.provider_id, "github-copilot")) {
            return try self.loginGitHubCopilot(flow);
        }

        if (std.mem.eql(u8, flow.provider_id, "openai-codex")) {
            return try self.loginOpenAICodex(flow);
        }

        return error.UnknownProvider;
    }

    fn loginTestFixture(self: *Self, flow: *FlowState) !oauth_storage.Credentials {
        if (self.options.fixture_asks_default) {
            const domain = try self.promptForAnswer(flow, "Fixture domain (press Enter for the default):", true);
            defer self.allocator.free(domain);
            if (domain.len > 0) return error.FixtureDomainUnknown;
        }
        try self.emitAuthUrl(
            flow,
            "https://example.invalid/oxap-test-fixture-login",
            "Enter code 'ok' to complete fixture login.",
        );

        while (true) {
            const answer = try self.promptForAnswer(flow, "Enter fixture code:", false);
            defer self.allocator.free(answer);
            if (std.mem.eql(u8, answer, "ok")) break;
            try self.emitProgress(flow, "Invalid fixture code, try again.");
        }

        return .{
            .refresh = try self.allocator.dupe(u8, "fixture-refresh-token"),
            .access = try self.allocator.dupe(u8, "fixture-access-token"),
            .expires = compat.time.nowMillis() + (60 * 60 * 1000),
            .provider_data = try self.allocator.dupe(u8, "{\"provider\":\"test-fixture\"}"),
        };
    }

    fn loginAnthropic(self: *Self, flow: *FlowState) !oauth_storage.Credentials {
        var context = OAuthThreadContext{
            .server = self,
            .flow = flow,
        };
        g_oauth_thread_context = &context;
        defer g_oauth_thread_context = null;

        const credentials = if (self.options.answers_prompts or !anthropic_oauth.loopback_supported)
            try anthropic_oauth.login(.{
                .onAuth = anthropicOnAuth,
                .onPrompt = anthropicOnPrompt,
            }, self.allocator)
        else
            try anthropic_oauth.loginWithLoopback(.{
                .onAuth = anthropicOnAuth,
                .isCancelled = oauthFlowCancelled,
                .fetch = self.options.anthropic_fetch,
            }, self.allocator);

        return .{
            .refresh = credentials.refresh,
            .access = credentials.access,
            .expires = credentials.expires,
        };
    }

    fn loginGitHubCopilot(self: *Self, flow: *FlowState) !oauth_storage.Credentials {
        var context = OAuthThreadContext{
            .server = self,
            .flow = flow,
        };
        g_oauth_thread_context = &context;
        defer g_oauth_thread_context = null;

        const credentials = try github_oauth.login(.{
            .onAuth = githubOnAuth,
            .onPrompt = githubOnPrompt,
            .isCancelled = oauthFlowCancelled,
            .fetch = self.options.copilot_fetch,
        }, self.allocator);

        if (credentials.enabled_models) |models| {
            for (models) |model| self.allocator.free(model);
            self.allocator.free(models);
        }
        if (credentials.base_url) |base_url| {
            self.allocator.free(base_url);
        }

        return .{
            .refresh = credentials.refresh,
            .access = credentials.access,
            .expires = credentials.expires,
            .provider_data = credentials.provider_data,
        };
    }

    fn loginOpenAICodex(self: *Self, flow: *FlowState) !oauth_storage.Credentials {
        var context = OAuthThreadContext{
            .server = self,
            .flow = flow,
        };
        g_oauth_thread_context = &context;
        defer g_oauth_thread_context = null;

        const credentials = if (self.options.answers_prompts)
            try codex_oauth.login(.{
                .onAuth = codexOnAuth,
                .onPrompt = codexOnPrompt,
            }, self.allocator)
        else
            try codex_oauth.loginWithBrowserOrDeviceCode(.{
                .onAuth = codexOnAuth,
                .isCancelled = oauthFlowCancelled,
                .fetch = self.options.codex_fetch,
                .browser_port = self.options.codex_browser_port,
            }, self.allocator);

        return .{
            .refresh = credentials.refresh,
            .access = credentials.access,
            .expires = credentials.expires,
            .provider_data = credentials.provider_data,
        };
    }

    fn promptForAnswer(self: *Self, flow: *FlowState, message: []const u8, allow_empty: bool) ![]u8 {
        while (true) {
            try self.queuePrompt(flow, message, allow_empty);

            flow.mutex.lockUncancelable(defaultIo());
            defer flow.mutex.unlock(defaultIo());

            while (true) {
                if (flow.cancelled or flow.terminal_emitted) {
                    if (flow.waiting_prompt_id) |prompt_id| {
                        self.allocator.free(prompt_id);
                        flow.waiting_prompt_id = null;
                    }
                    if (flow.pending_answer) |answer| {
                        self.allocator.free(answer);
                        flow.pending_answer = null;
                    }
                    return error.AuthFlowCancelled;
                }

                if (flow.pending_answer) |answer| {
                    flow.pending_answer = null;
                    if (allow_empty or answer.len > 0) {
                        return answer;
                    }

                    self.allocator.free(answer);
                    break;
                }

                flow.cond.waitUncancelable(defaultIo(), &flow.mutex);
            }
        }
    }

    fn queuePrompt(self: *Self, flow: *FlowState, message: []const u8, allow_empty: bool) !void {
        self.mutex.lockUncancelable(defaultIo());
        defer self.mutex.unlock(defaultIo());

        flow.mutex.lockUncancelable(defaultIo());
        defer flow.mutex.unlock(defaultIo());

        if (flow.cancelled or flow.terminal_emitted) {
            return error.AuthFlowCancelled;
        }

        flow.prompt_counter += 1;
        const prompt_id = try std.fmt.allocPrint(self.allocator, "prompt-{d}", .{flow.prompt_counter});
        errdefer self.allocator.free(prompt_id);

        if (flow.waiting_prompt_id) |existing| {
            self.allocator.free(existing);
        }
        flow.waiting_prompt_id = prompt_id;

        const env = auth_types.Envelope{
            .stream_id = flow.flow_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(flow.flow_id),
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .auth_event = .{ .prompt = .{
                .flow_id = flow.flow_id,
                .prompt_id = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, prompt_id)),
                .provider_id = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, flow.provider_id)),
                .message = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, message)),
                .allow_empty = allow_empty,
            } } },
        };
        try self.outbox.append(self.allocator, env);
    }

    fn emitProgress(self: *Self, flow: *FlowState, message: []const u8) !void {
        self.mutex.lockUncancelable(defaultIo());
        defer self.mutex.unlock(defaultIo());

        flow.mutex.lockUncancelable(defaultIo());
        defer flow.mutex.unlock(defaultIo());
        if (flow.cancelled or flow.terminal_emitted) return;

        try self.outbox.append(self.allocator, auth_types.Envelope{
            .stream_id = flow.flow_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(flow.flow_id),
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .auth_event = .{ .progress = .{
                .flow_id = flow.flow_id,
                .provider_id = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, flow.provider_id)),
                .message = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, message)),
            } } },
        });
    }

    fn emitAuthUrl(self: *Self, flow: *FlowState, url: []const u8, instructions: ?[]const u8) !void {
        self.mutex.lockUncancelable(defaultIo());
        defer self.mutex.unlock(defaultIo());

        flow.mutex.lockUncancelable(defaultIo());
        defer flow.mutex.unlock(defaultIo());
        if (flow.cancelled or flow.terminal_emitted) return;

        var event = auth_types.AuthEvent{ .auth_url = .{
            .flow_id = flow.flow_id,
            .provider_id = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, flow.provider_id)),
            .url = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, url)),
        } };
        if (instructions) |value| {
            event.auth_url.instructions = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, value));
        }

        try self.outbox.append(self.allocator, auth_types.Envelope{
            .stream_id = flow.flow_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(flow.flow_id),
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .auth_event = event },
        });
    }

    fn tryBeginTerminal(flow: *FlowState) bool {
        flow.mutex.lockUncancelable(defaultIo());
        defer flow.mutex.unlock(defaultIo());

        if (flow.terminal_emitted) return false;
        flow.terminal_emitted = true;
        return true;
    }

    fn emitSuccessIfNeeded(self: *Self, flow: *FlowState) !void {
        if (!tryBeginTerminal(flow)) return;

        self.mutex.lockUncancelable(defaultIo());
        defer self.mutex.unlock(defaultIo());

        try self.outbox.append(self.allocator, auth_types.Envelope{
            .stream_id = flow.flow_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(flow.flow_id),
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .auth_event = .{ .success = .{
                .flow_id = flow.flow_id,
                .provider_id = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, flow.provider_id)),
            } } },
        });

        try self.outbox.append(self.allocator, auth_types.Envelope{
            .stream_id = flow.flow_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(flow.flow_id),
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .auth_login_result = .{
                .flow_id = flow.flow_id,
                .provider_id = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, flow.provider_id)),
                .status = .success,
            } },
        });
    }

    fn emitFailureIfNeeded(self: *Self, flow: *FlowState, code: []const u8, message: []const u8) !void {
        if (!tryBeginTerminal(flow)) return;

        self.mutex.lockUncancelable(defaultIo());
        defer self.mutex.unlock(defaultIo());

        try self.outbox.append(self.allocator, auth_types.Envelope{
            .stream_id = flow.flow_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(flow.flow_id),
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .auth_event = .{ .@"error" = .{
                .flow_id = flow.flow_id,
                .provider_id = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, flow.provider_id)),
                .code = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, code)),
                .message = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, message)),
            } } },
        });

        try self.outbox.append(self.allocator, auth_types.Envelope{
            .stream_id = flow.flow_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(flow.flow_id),
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .auth_login_result = .{
                .flow_id = flow.flow_id,
                .provider_id = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, flow.provider_id)),
                .status = .failed,
            } },
        });
    }

    fn emitCancelledIfNeeded(self: *Self, flow: *FlowState) !void {
        if (!tryBeginTerminal(flow)) return;

        self.mutex.lockUncancelable(defaultIo());
        defer self.mutex.unlock(defaultIo());

        try self.outbox.append(self.allocator, auth_types.Envelope{
            .stream_id = flow.flow_id,
            .message_id = auth_types.generateUlid(),
            .sequence = self.nextOutgoingSequenceLocked(flow.flow_id),
            .timestamp = compat.time.nowMillis(),
            .payload = .{ .auth_login_result = .{
                .flow_id = flow.flow_id,
                .provider_id = OwnedSlice(u8).initOwned(try self.allocator.dupe(u8, flow.provider_id)),
                .status = .cancelled,
            } },
        });
    }
};

const OAuthThreadContext = struct {
    server: *AuthProtocolServer,
    flow: *FlowState,
};

threadlocal var g_oauth_thread_context: ?*OAuthThreadContext = null;

fn anthropicOnAuth(info: anthropic_oauth.AuthInfo) void {
    const context = g_oauth_thread_context orelse return;
    context.server.emitAuthUrl(context.flow, info.url, info.instructions) catch {};
}

fn emptyPromptAnswer(allocator: std.mem.Allocator) []const u8 {
    return allocator.alloc(u8, 0) catch @panic("OOM");
}

fn anthropicOnPrompt(prompt: anthropic_oauth.Prompt) []const u8 {
    const context = g_oauth_thread_context orelse @panic("missing oauth context");
    return context.server.promptForAnswer(context.flow, prompt.message, prompt.allow_empty) catch emptyPromptAnswer(context.server.allocator);
}

fn githubOnAuth(info: github_oauth.AuthInfo) void {
    const context = g_oauth_thread_context orelse return;
    context.server.emitAuthUrl(context.flow, info.url, info.instructions) catch {};
}

fn githubOnPrompt(prompt: github_oauth.Prompt) []const u8 {
    const context = g_oauth_thread_context orelse @panic("missing oauth context");
    return context.server.promptForAnswer(context.flow, prompt.message, prompt.allow_empty) catch emptyPromptAnswer(context.server.allocator);
}

fn codexOnAuth(info: codex_oauth.AuthInfo) void {
    const context = g_oauth_thread_context orelse return;
    context.server.emitAuthUrl(context.flow, info.url, info.instructions) catch {};
}

fn codexOnPrompt(prompt: codex_oauth.Prompt) []const u8 {
    const context = g_oauth_thread_context orelse @panic("missing oauth context");
    return context.server.promptForAnswer(context.flow, prompt.message, prompt.allow_empty) catch emptyPromptAnswer(context.server.allocator);
}

fn oauthFlowCancelled() bool {
    const context = g_oauth_thread_context orelse return true;
    context.flow.mutex.lockUncancelable(defaultIo());
    defer context.flow.mutex.unlock(defaultIo());
    return context.flow.cancelled or context.flow.terminal_emitted;
}

fn saveOAuthCredentials(provider_id: []const u8, credentials: oauth_storage.Credentials, allocator: std.mem.Allocator) !void {
    var storage = try oauth_storage.AuthStorage.loadDefault(allocator);
    defer storage.deinit();

    for ([_][]const u8{ provider_catalog.credentialKey(provider_id), provider_id }) |held| {
        if (storage.providers.fetchRemove(held)) |existing| {
            allocator.free(existing.key);
            existing.value.deinit(allocator);
        }
    }
    for (provider_catalog.all) |row| {
        if (!provider_catalog.sharesCredential(row.id, provider_id)) continue;
        if (storage.providers.fetchRemove(row.id)) |existing| {
            allocator.free(existing.key);
            existing.value.deinit(allocator);
        }
    }

    const key = try allocator.dupe(u8, provider_catalog.credentialKey(provider_id));
    try storage.providers.put(key, .{
        .oauth = .{
            .refresh = credentials.refresh,
            .access = credentials.access,
            .expires = credentials.expires,
            .provider_data = credentials.provider_data,
        },
    });
    try storage.persist();
}

test "the providers response carries each row's own credential kinds, in the catalog's order" {
    const allocator = std.testing.allocator;
    var server = AuthProtocolServer.init(allocator, .{
        .persist_credentials = false,
        .enable_real_oauth = false,
    });
    defer server.deinit();

    const response = try server.buildProvidersResponse();
    var owned = response;
    defer owned.providers.deinit(allocator);

    try std.testing.expectEqual(auth_providers.servedDefinitions().len, owned.providers.slice().len);

    auth_providers.test_fixture_opt_in = true;
    defer auth_providers.test_fixture_opt_in = null;
    const with_fixture = try server.buildProvidersResponse();
    var fixture_owned = with_fixture;
    defer fixture_owned.providers.deinit(allocator);

    const served = fixture_owned.providers.slice();
    try std.testing.expectEqual(auth_providers.ALL_DEFINITIONS.len, served.len);
    for (served, 0..) |info, index| {
        const definition = auth_providers.ALL_DEFINITIONS[index];
        try std.testing.expectEqualStrings(definition.id, info.id.slice());
        try std.testing.expect(info.auth_kinds.len > 0);
        try std.testing.expectEqual(definition.auth_kinds.len, info.auth_kinds.len);
        for (info.auth_kinds, definition.auth_kinds) |got, want| {
            try std.testing.expectEqual(want, got);
        }
    }

    const ollama = auth_providers.findProvider("ollama") orelse return error.TestExpectedProvider;
    try std.testing.expect(ollama.auth_kinds.len > 0);
    try std.testing.expect(ollama.auth_kinds[0] == .none);
}

test "the providers response names the host an override sends a row to, and nothing for a row without one" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();
    auth_resolver.test_override_config = "{\"overrides\":[{\"id\":\"deepseek\",\"base_url\":\"https://proxy.example/deepseek\"},{\"id\":\"openrouter\",\"headers\":{\"X-Tenant\":\"acme\"}}]}";
    defer auth_resolver.test_override_config = null;
    var server = AuthProtocolServer.init(allocator, .{
        .persist_credentials = false,
        .enable_real_oauth = false,
    });
    defer server.deinit();

    const response = try server.buildProvidersResponse();
    var owned = response;
    defer owned.providers.deinit(allocator);
    var seen: usize = 0;
    for (owned.providers.slice()) |info| {
        if (std.mem.eql(u8, info.id.slice(), "deepseek")) {
            try std.testing.expectEqualStrings("proxy.example", info.override_host.slice());
            seen += 1;
        } else if (std.mem.eql(u8, info.id.slice(), "openrouter")) {
            try std.testing.expect(info.override_host.slice().len > 0);
            try std.testing.expect(!std.mem.eql(u8, info.override_host.slice(), "proxy.example"));
            seen += 1;
        } else if (std.mem.eql(u8, info.id.slice(), "openai")) {
            try std.testing.expectEqual(@as(usize, 0), info.override_host.slice().len);
            seen += 1;
        }
    }
    try std.testing.expectEqual(@as(usize, 3), seen);
}

test "the providers response counts a key in the provider's environment variable as signed in, for that provider only" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();
    try compat.setTestEnv(allocator, "HOME", "/nonexistent/oapx-auth-status-test-home");
    var server = AuthProtocolServer.init(allocator, .{
        .persist_credentials = false,
        .enable_real_oauth = false,
    });
    defer server.deinit();

    var before = try server.buildProvidersResponse();
    defer before.providers.deinit(allocator);
    try std.testing.expectEqual(auth_types.AuthStatus.login_required, statusOf(before, "anthropic") orelse return error.TestExpectedProvider);

    try compat.setTestEnv(allocator, provider_catalog.credentialEnv("anthropic")[1], "sk-ant-test");
    var after = try server.buildProvidersResponse();
    defer after.providers.deinit(allocator);
    try std.testing.expectEqual(auth_types.AuthStatus.authenticated, statusOf(after, "anthropic") orelse return error.TestExpectedProvider);
    try std.testing.expectEqual(auth_types.AuthStatus.login_required, statusOf(after, "openai") orelse return error.TestExpectedProvider);
}

test "one stored OpenCode credential signs in both offerings, and removing it signs out both" {
    const allocator = std.testing.allocator;
    try provider_catalog.blankEnvironment(allocator);
    defer compat.clearTestEnv();
    var tmp = std.testing.tmpDir(.{});
    defer tmp.cleanup();
    const home = try std.fs.path.join(allocator, &.{ ".zig-cache", "tmp", &tmp.sub_path });
    defer allocator.free(home);
    try compat.setTestEnv(allocator, "HOME", home);
    var server = AuthProtocolServer.init(allocator, .{
        .persist_credentials = false,
        .enable_real_oauth = false,
    });
    defer server.deinit();

    var storage = try oauth_storage.AuthStorage.loadFromFile(allocator);
    const key = try allocator.dupe(u8, provider_catalog.credentialKey("opencode-go"));
    try storage.providers.put(key, .{ .api_key = try allocator.dupe(u8, "opencode-secret") });
    try storage.saveToFile();
    storage.deinit();

    var signed_in = try server.buildProvidersResponse();
    defer signed_in.providers.deinit(allocator);
    try std.testing.expectEqual(auth_types.AuthStatus.authenticated, statusOf(signed_in, "opencode-go") orelse return error.TestExpectedProvider);
    try std.testing.expectEqual(auth_types.AuthStatus.authenticated, statusOf(signed_in, "opencode-zen") orelse return error.TestExpectedProvider);

    try std.testing.expect(try oauth_storage.AuthStorage.removeStored(allocator, provider_catalog.credentialKey("opencode-zen")));
    var signed_out = try server.buildProvidersResponse();
    defer signed_out.providers.deinit(allocator);
    try std.testing.expectEqual(auth_types.AuthStatus.login_required, statusOf(signed_out, "opencode-go") orelse return error.TestExpectedProvider);
    try std.testing.expectEqual(auth_types.AuthStatus.login_required, statusOf(signed_out, "opencode-zen") orelse return error.TestExpectedProvider);
}

fn statusOf(response: auth_types.AuthProvidersResponse, id: []const u8) ?auth_types.AuthStatus {
    for (response.providers.slice()) |info| {
        if (std.mem.eql(u8, info.id.slice(), id)) return info.auth_status;
    }
    return null;
}

test "AuthProtocolServer type is available" {
    _ = AuthProtocolServer;
}

fn waitForAuthOutbound(server: *AuthProtocolServer, comptime predicate: anytype, timeout_ms: u64) !auth_types.Envelope {
    const start = compat.time.monotonicNanos() catch 0;
    const timeout_ns = timeout_ms * std.time.ns_per_ms;

    while (true) {
        if (server.popOutbound()) |env| {
            if (predicate(env)) return env;
            var discard = env;
            discard.deinit(server.allocator);
        } else {
            const now = compat.time.monotonicNanos() catch 0;
            if (now -| start >= timeout_ns) return error.TestAuthOutboundTimeout;
            defaultIo().sleep(.fromNanoseconds(1 * std.time.ns_per_ms), .boot) catch {};
        }
    }
}

test "AuthProtocolServer refuses the fixture login when the opt-in is not set" {
    const allocator = std.testing.allocator;
    var server = AuthProtocolServer.init(allocator, .{
        .persist_credentials = false,
        .enable_real_oauth = false,
    });
    defer server.deinit();

    const start_payload = auth_types.AuthLoginStartRequest{
        .provider_id = OwnedSlice(u8).initOwned(try allocator.dupe(u8, auth_providers.fixture_provider_id)),
    };
    const flow_id = auth_types.generateUlid();
    var start_env = auth_types.Envelope{
        .stream_id = flow_id,
        .message_id = auth_types.generateUlid(),
        .sequence = 1,
        .timestamp = compat.time.nowMillis(),
        .payload = .{ .auth_login_start = start_payload },
    };
    defer start_env.deinit(allocator);

    const IsFailure = struct {
        fn check(env: auth_types.Envelope) bool {
            return env.payload == .auth_event and env.payload.auth_event == .@"error";
        }
    }.check;
    const IsPrompt = struct {
        fn check(env: auth_types.Envelope) bool {
            return env.payload == .auth_event and env.payload.auth_event == .prompt;
        }
    }.check;

    try std.testing.expect((try server.handleEnvelope(start_env)).?.payload == .ack);
    var refused = try waitForAuthOutbound(&server, IsFailure, 2_000);
    refused.deinit(allocator);
    while (server.popOutbound()) |rest| {
        try std.testing.expect(rest.payload != .auth_event or rest.payload.auth_event != .prompt);
        var owned = rest;
        owned.deinit(allocator);
    }

    auth_providers.test_fixture_opt_in = true;
    defer auth_providers.test_fixture_opt_in = null;
    const second_payload = auth_types.AuthLoginStartRequest{
        .provider_id = OwnedSlice(u8).initOwned(try allocator.dupe(u8, auth_providers.fixture_provider_id)),
    };
    var second_env = auth_types.Envelope{
        .stream_id = auth_types.generateUlid(),
        .message_id = auth_types.generateUlid(),
        .sequence = 1,
        .timestamp = compat.time.nowMillis(),
        .payload = .{ .auth_login_start = second_payload },
    };
    defer second_env.deinit(allocator);

    try std.testing.expect((try server.handleEnvelope(second_env)).?.payload == .ack);
    var prompt = try waitForAuthOutbound(&server, IsPrompt, 2_000);
    defer prompt.deinit(allocator);
    try std.testing.expectEqualStrings("Enter fixture code:", prompt.payload.auth_event.prompt.message.slice());
}

test "AuthProtocolServer fixture login waits for prompt response" {
    const allocator = std.testing.allocator;
    var server = AuthProtocolServer.init(allocator, .{
        .persist_credentials = false,
        .enable_real_oauth = false,
    });
    defer server.deinit();
    auth_providers.test_fixture_opt_in = true;
    defer auth_providers.test_fixture_opt_in = null;

    const flow_id = auth_types.generateUlid();
    const start_id = auth_types.generateUlid();
    var start_env = auth_types.Envelope{
        .stream_id = flow_id,
        .message_id = start_id,
        .sequence = 1,
        .timestamp = compat.time.nowMillis(),
        .payload = .{ .auth_login_start = .{
            .provider_id = OwnedSlice(u8).initOwned(try allocator.dupe(u8, "test-fixture")),
        } },
    };
    defer start_env.deinit(allocator);

    var ack = (try server.handleEnvelope(start_env)).?;
    defer ack.deinit(allocator);
    try std.testing.expect(ack.payload == .ack);

    var prompt_env = try waitForAuthOutbound(&server, struct {
        fn isPrompt(env: auth_types.Envelope) bool {
            return env.payload == .auth_event and env.payload.auth_event == .prompt;
        }
    }.isPrompt, 30_000);
    defer prompt_env.deinit(allocator);
    const id = prompt_env.payload.auth_event.prompt.prompt_id.slice();

    var response_env = auth_types.Envelope{
        .stream_id = flow_id,
        .message_id = auth_types.generateUlid(),
        .sequence = 2,
        .timestamp = compat.time.nowMillis(),
        .payload = .{ .auth_prompt_response = .{
            .flow_id = flow_id,
            .prompt_id = OwnedSlice(u8).initOwned(try allocator.dupe(u8, id)),
            .answer = OwnedSlice(u8).initOwned(try allocator.dupe(u8, "ok")),
        } },
    };
    defer response_env.deinit(allocator);

    var response_ack = (try server.handleEnvelope(response_env)).?;
    defer response_ack.deinit(allocator);
    try std.testing.expect(response_ack.payload == .ack);

    var success_env = try waitForAuthOutbound(&server, struct {
        fn isSuccess(env: auth_types.Envelope) bool {
            return env.payload == .auth_event and env.payload.auth_event == .success;
        }
    }.isSuccess, 30_000);
    defer success_env.deinit(allocator);

    var result_env = try waitForAuthOutbound(&server, struct {
        fn isLoginResult(env: auth_types.Envelope) bool {
            return env.payload == .auth_login_result;
        }
    }.isLoginResult, 30_000);
    defer result_env.deinit(allocator);
    try std.testing.expectEqual(auth_types.AuthLoginStatus.success, result_env.payload.auth_login_result.status);
}

test "AuthProtocolServer without login workers keeps a login silent until cancelled" {
    const allocator = std.testing.allocator;
    var server = AuthProtocolServer.init(allocator, .{
        .persist_credentials = false,
        .enable_real_oauth = false,
        .spawn_login_workers = false,
    });
    defer server.deinit();
    auth_providers.test_fixture_opt_in = true;
    defer auth_providers.test_fixture_opt_in = null;

    const flow_id = auth_types.generateUlid();
    var start_env = auth_types.Envelope{
        .stream_id = flow_id,
        .message_id = auth_types.generateUlid(),
        .sequence = 1,
        .timestamp = compat.time.nowMillis(),
        .payload = .{ .auth_login_start = .{
            .provider_id = OwnedSlice(u8).initOwned(try allocator.dupe(u8, "test-fixture")),
        } },
    };
    defer start_env.deinit(allocator);

    var ack = (try server.handleEnvelope(start_env)).?;
    defer ack.deinit(allocator);
    try std.testing.expect(ack.payload == .ack);
    try std.testing.expect((server.flows.get(flow_id) orelse return error.MissingFlow).thread == null);
    try std.testing.expect(server.popOutbound() == null);
    try std.testing.expectEqual(@as(usize, 1), server.activeFlowCount());

    const cancel_env = auth_types.Envelope{
        .stream_id = flow_id,
        .message_id = auth_types.generateUlid(),
        .sequence = 2,
        .timestamp = compat.time.nowMillis(),
        .payload = .{ .auth_cancel = .{ .flow_id = flow_id } },
    };
    var cancel_ack = (try server.handleEnvelope(cancel_env)).?;
    defer cancel_ack.deinit(allocator);
    try std.testing.expect(cancel_ack.payload == .ack);

    var result_env = server.popOutbound() orelse return error.MissingLoginResult;
    defer result_env.deinit(allocator);
    try std.testing.expectEqual(auth_types.AuthLoginStatus.cancelled, result_env.payload.auth_login_result.status);
    try std.testing.expectEqual(@as(usize, 0), server.flows.count());
}
