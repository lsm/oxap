const std = @import("std");
const jsonschema = @import("jsonschema");
const re2 = @import("re2");
const wire = @import("oxap_types");

pub const code_unmatched_steer = "unmatched_steer";
pub const code_duplicate_steer = "duplicate_steer";
pub const code_compaction_unpaired = "compaction_unpaired";
pub const code_compaction_ended_without_start = "compaction_ended_without_start";
pub const code_compaction_open_at_terminal = "compaction_open_at_terminal";
pub const code_compaction_run_mismatch = "compaction_run_mismatch";
pub const code_compaction_stop_reason_mismatch = "compaction_stop_reason_mismatch";
pub const code_compaction_failed_without_error = "compaction_failed_without_error";
pub const code_pending_steer_at_terminal = "pending_steer_at_terminal";

pub const code_duplicate_envelope_id = "duplicate_envelope_id";
pub const code_undeclared_replay_gap = "undeclared_replay_gap";
pub const code_unmatched_response = "unmatched_response";
pub const code_missing_response = "missing_response";
pub const code_duplicate_response = "duplicate_response";
pub const code_unhonoured_capability = "unhonoured_capability";
pub const code_auth_flow_order = "auth_flow_order";
pub const code_missing_auth_terminal = "missing_auth_terminal";
pub const code_unknown_participant = "unknown_participant";
pub const code_undisclosed_selection_scope = "undisclosed_selection_scope";
pub const code_premature_session_mutation = "premature_session_mutation";
pub const code_illegal_run_transition = "illegal_run_transition";
pub const code_missing_run_started = "missing_run_started";
pub const code_missing_run_terminal = "missing_run_terminal";
pub const code_duplicate_run_terminal = "duplicate_run_terminal";
pub const code_event_after_terminal = "event_after_terminal";
pub const code_duplicate_message_completion = "duplicate_message_completion";
pub const code_content_after_completion = "content_after_completion";
pub const code_sequence_gap = "sequence_gap";
pub const code_sequence_regression = "sequence_regression";
pub const code_cancel_not_settled = "cancel_not_settled";
pub const code_queue_order_violation = "queue_order_violation";
pub const code_queue_limit_exceeded = "queue_limit_exceeded";
pub const code_undisclosed_queue_limit = "undisclosed_queue_limit";
pub const code_unavailable_capability = "unavailable_capability";
pub const code_stale_capability_revision = "stale_capability_revision";
pub const code_degraded_without_optin = "degraded_without_optin";
pub const code_unsatisfiable_control = "unsatisfiable_control";
pub const code_unapplied_control = "unapplied_control";
const refused_by_policy = "refused_by_policy";
pub const code_duplicate_tool_name = "duplicate_tool_name";
pub const code_duplicate_skill_name = "duplicate_skill_name";
pub const code_model_not_in_catalog = "model_not_in_catalog";
pub const code_duplicate_model_id = "duplicate_model_id";
pub const code_duplicate_provider = "duplicate_provider";
pub const code_scope_mismatch = "scope_mismatch";
pub const code_session_state_mismatch = "session_state_mismatch";
pub const code_unmatched_provider = "unmatched_provider";
pub const code_ambiguous_default_model = "ambiguous_default_model";
pub const code_unannounced_catalog_change = "unannounced_catalog_change";
pub const code_undisclosed_attach_modes = "undisclosed_attach_modes";
pub const code_duplicate_tool_source = "duplicate_tool_source";
pub const code_unmatched_tool_source = "unmatched_tool_source";
pub const code_unattributed_call = "unattributed_call";
pub const code_catalog_mismatch = "catalog_mismatch";
pub const code_undisclosed_attach_limit = "undisclosed_attach_limit";
pub const code_unmatched_tool = "unmatched_tool";
pub const code_illegal_tool_transition = "illegal_tool_transition";
pub const code_pending_tool_at_terminal = "pending_tool_at_terminal";
pub const code_duplicate_interaction = "duplicate_interaction";
pub const code_unmatched_interaction = "unmatched_interaction";
pub const code_wrong_interaction_responder = "wrong_interaction_responder";
pub const code_pending_interaction_at_terminal = "pending_interaction_at_terminal";
pub const code_resolution_payload_mismatch = "resolution_payload_mismatch";
pub const code_wrong_tool_owner = "wrong_tool_owner";
pub const code_undisclosed_provide_limit = "undisclosed_provide_limit";
pub const code_attachment_field_in_catalog = "attachment_field_in_catalog";
pub const code_session_list_over_limit = "session_list_over_limit";
pub const code_session_list_order = "session_list_order";
pub const code_duplicate_session_entry = "duplicate_session_entry";
pub const code_transcript_over_limit = "transcript_over_limit";
pub const code_duplicate_transcript_entry = "duplicate_transcript_entry";
pub const code_transcript_gap_mismatch = "transcript_gap_mismatch";

const attachment_only_members = [_][]const u8{ "command", "args", "environment", "credential_ref" };

pub const implemented = [_][]const u8{
    code_unmatched_steer,                 code_duplicate_steer,                 code_pending_steer_at_terminal,
    code_compaction_unpaired,             code_compaction_ended_without_start,  code_compaction_open_at_terminal,
    code_compaction_run_mismatch,         code_compaction_stop_reason_mismatch, code_compaction_failed_without_error,
    code_duplicate_envelope_id,           code_undeclared_replay_gap,           code_illegal_run_transition,
    code_missing_run_started,             code_missing_run_terminal,            code_duplicate_run_terminal,
    code_event_after_terminal,            code_sequence_gap,                    code_sequence_regression,
    code_cancel_not_settled,              code_queue_order_violation,           code_queue_limit_exceeded,
    code_undisclosed_queue_limit,         code_unavailable_capability,          code_stale_capability_revision,
    code_degraded_without_optin,          code_unsatisfiable_control,           code_unapplied_control,
    code_duplicate_tool_name,             code_model_not_in_catalog,            code_duplicate_model_id,
    code_duplicate_provider,              code_ambiguous_default_model,         code_unannounced_catalog_change,
    code_undisclosed_attach_modes,        code_duplicate_tool_source,           code_unmatched_tool_source,
    code_unattributed_call,               code_catalog_mismatch,                code_undisclosed_attach_limit,
    code_unmatched_tool,                  code_illegal_tool_transition,         code_pending_tool_at_terminal,
    code_duplicate_interaction,           code_unmatched_interaction,           code_wrong_interaction_responder,
    code_pending_interaction_at_terminal, code_resolution_payload_mismatch,     code_wrong_tool_owner,
    code_undisclosed_provide_limit,       code_attachment_field_in_catalog,     code_session_list_over_limit,
    code_session_list_order,              code_duplicate_session_entry,         code_duplicate_message_completion,
    code_content_after_completion,        code_transcript_over_limit,           code_duplicate_transcript_entry,
    code_transcript_gap_mismatch,         code_unmatched_response,              code_missing_response,
    code_duplicate_response,              code_unhonoured_capability,           code_auth_flow_order,
    code_missing_auth_terminal,           code_unknown_participant,             code_undisclosed_selection_scope,
    code_unmatched_provider,              code_premature_session_mutation,      code_duplicate_skill_name,
};

pub fn isImplemented(code: []const u8) bool {
    for (implemented) |name| {
        if (std.mem.eql(u8, name, code)) return true;
    }
    return false;
}

pub const Diagnostic = struct {
    code: []const u8,
    index: usize,
};

const run_event_types = [_][]const u8{
    "run.compaction.started",     "run.compaction.ended",
    "run.steer.applied",          "run.steer.dropped",
    "run.started",                "run.status.updated",
    "content.delta",              "content.completed",
    "run.completed",              "run.failed",
    "run.cancelled",              "action.call.requested",
    "action.call.started",        "action.call.progress",
    "action.call.completed",      "action.call.failed",
    "action.call.cancelled",      "action.permission.requested",
    "action.permission.resolved", "user.input.requested",
    "user.input.resolved",
};

fn isRunEvent(declared: []const u8) bool {
    for (run_event_types) |name| {
        if (std.mem.eql(u8, name, declared)) return true;
    }
    return false;
}

fn isTerminal(declared: []const u8) bool {
    return std.mem.eql(u8, declared, "run.completed") or
        std.mem.eql(u8, declared, "run.failed") or
        std.mem.eql(u8, declared, "run.cancelled");
}

fn preStartSettlement(declared: []const u8) bool {
    return std.mem.eql(u8, declared, "run.failed") or std.mem.eql(u8, declared, "run.cancelled");
}

fn legalRunStatusTransition(from: []const u8, to: []const u8) bool {
    if (std.mem.eql(u8, from, "queued")) {
        return std.mem.eql(u8, to, "running") or std.mem.eql(u8, to, "cancelling");
    }
    if (std.mem.eql(u8, from, "running") or std.mem.eql(u8, from, "waiting_for_input")) {
        return std.mem.eql(u8, to, "running") or std.mem.eql(u8, to, "waiting_for_input") or
            std.mem.eql(u8, to, "cancelling");
    }
    if (std.mem.eql(u8, from, "cancelling")) return std.mem.eql(u8, to, "cancelling");
    return false;
}

fn namesShape(value: []const u8, started: []const u8, queued: []const u8) []const u8 {
    if (std.mem.eql(u8, value, started)) return "started";
    if (std.mem.eql(u8, value, queued)) return "queued";
    return "";
}

fn admissionShape(admission: []const u8, delivery: []const u8, status: []const u8) bool {
    const votes = [_][]const u8{
        namesShape(admission, "started", "queued"),
        namesShape(delivery, "start", "queue"),
        namesShape(status, "running", "queued"),
    };
    var named: []const u8 = "";
    for (votes) |shape| {
        if (shape.len == 0) return false;
        if (named.len != 0 and !std.mem.eql(u8, named, shape)) return false;
        named = shape;
    }
    return true;
}

fn field(envelope: std.json.Value, name: []const u8) []const u8 {
    if (envelope != .object) return "";
    const value = envelope.object.get(name) orelse return "";
    if (value != .string) return "";
    return value.string;
}

fn unsigned(envelope: std.json.Value, name: []const u8) ?u64 {
    if (envelope != .object) return null;
    const value = envelope.object.get(name) orelse return null;
    return switch (value) {
        .integer => |n| if (n < 0) null else @intCast(n),
        else => null,
    };
}

fn member(container: std.json.Value, name: []const u8) ?std.json.Value {
    if (container != .object) return null;
    return container.object.get(name);
}

fn memberString(container: std.json.Value, name: []const u8) []const u8 {
    const value = member(container, name) orelse return "";
    if (value != .string) return "";
    return value.string;
}

fn memberBool(container: std.json.Value, name: []const u8) bool {
    const value = member(container, name) orelse return false;
    if (value != .bool) return false;
    return value.bool;
}

const SteerSnapshot = struct { index: usize, envelope: std.json.Value, payload: std.json.Value };

const Steer = struct {
    request: []const u8,
    messages: ?std.json.Value,
    admitted_at: usize,
    settled_at: ?usize = null,
    settled_sequence: u64 = 0,
    unwitnessed: bool = false,
};

const Compaction = struct {
    reason: []const u8,
    outcome: []const u8 = "",
    started_at: usize,
    ended_at: ?usize = null,
};

const Run = struct {
    compactions: std.StringArrayHashMapUnmanaged(Compaction) = .empty,
    open_compaction: []const u8 = "",
    compaction_run: bool = false,
    compaction_continue: bool = false,
    compaction_opened: bool = false,
    steers: std.StringArrayHashMapUnmanaged(Steer) = .empty,
    id: []const u8,
    session: []const u8,
    admitted: bool = false,
    started: bool = false,
    terminal: bool = false,
    terminal_at: usize = 0,
    terminal_sequence: ?u64 = null,
    terminal_type: []const u8 = "",
    next: u64 = 1,
    last_index: usize = 0,
    cancel_accepted: bool = false,
    recovered: bool = false,
    admitted_queued: bool = false,
    order: usize = 0,
    admitted_model: []const u8 = "",
    admitted_at: usize = 0,
    submit_request: []const u8 = "",
    started_at: usize = 0,
    start_sequence: u64 = 0,
    controls: Controls = .{},
    deferred_controls: bool = false,
    status: []const u8 = "",
    prior_unknown: bool = false,
    tools: std.StringArrayHashMapUnmanaged(ToolTrack) = .empty,
    interactions: std.StringArrayHashMapUnmanaged(*Interaction) = .empty,
    completed_messages: std.StringArrayHashMapUnmanaged(void) = .empty,
};

const CallStatus = enum { requested, started, progress, completed, failed, cancelled };

const ToolTrack = struct {
    status: CallStatus,
    interaction: []const u8 = "",
    source: []const u8 = "",
    owner: []const u8 = "",
};

const InteractionKind = enum { permission, input, tool_call };

const Arm = enum { started, result, @"error" };

const Reason = enum {
    unknown_interaction,
    wrong_responder,
    already_resolved,
    repeated_acknowledgement,
    late_acknowledgement,
};

const Interaction = struct {
    kind: InteractionKind = .permission,
    requested_by: []const u8 = "",
    responded_by: []const u8 = "",
    allow_cancel: bool = false,
    choices: ?std.json.Value = null,
    questions: ?std.json.Value = null,
    tool_call: []const u8 = "",
    resolved: bool = false,
    opened_at: u64 = 0,
    resolved_at: u64 = 0,
    unwitnessed: bool = false,
    acked: bool = false,
    settled: bool = false,
    accepted_arm: ?Arm = null,
    accepted_result: ?std.json.Value = null,
    accepted_error: ?std.json.Value = null,
    resolve_requests: std.StringArrayHashMapUnmanaged(void) = .empty,
    settlements: std.StringArrayHashMapUnmanaged(void) = .empty,
};

const PendingResolve = struct {
    run: []const u8,
    interaction: []const u8,
    arm: ?Arm,
    reason: ?Reason = null,
    judged: bool = true,
};

const ToolCatalog = struct {
    revision: []const u8,
    owners: std.StringArrayHashMapUnmanaged([]const u8) = .empty,
    attribution: std.StringArrayHashMapUnmanaged([]const u8) = .empty,
    sources: std.StringArrayHashMapUnmanaged(void) = .empty,
};

const Unjudged = struct {
    model: []const u8,
    revision: []const u8,
    admitted: bool,
    index: usize,
    refusal: std.json.Value,
};

const ProviderBinding = struct {
    provider_id: []const u8,
    service_id: []const u8,
};

const SwitchObservation = struct {
    model: []const u8,
    seen: bool,
    accepted: bool = false,
    response_index: usize = 0,
};

const SettingsUpdate = struct {
    level: []const u8,
    policy: ?std.json.Value,
    accepted: bool = false,
    seen: bool = false,
    response_index: usize = 0,
};

const ModelAnchor = struct {
    request: []const u8,
    model: []const u8,
    index: usize,
};

const QueueClaim = struct {
    run: []const u8,
    queued: bool,
    sequence: u64 = 0,
    stated: bool = false,
    held: bool = false,
    index: usize,
    done: bool = false,
};

const Admission = enum { good, wrong, pending };

const AdmissionClaim = struct {
    session: []const u8,
    run: []const u8,
    request: []const u8,
    accounted: []const []const u8 = &.{},
    index: usize,
    lead: ?usize = null,
    done: bool = false,
};

const LedEntry = struct {
    entry: std.json.Value,
    payload: std.json.Value,
    index: usize,
    queue_ahead: u64,
    executing: []const u8 = "",
    group: usize = 0,
    classify: bool = false,
    resolved: bool = false,
    reservation: bool = false,
    judged: bool = false,
    run: []const u8 = "",
    order: usize = 0,
};

const LedGroup = struct {
    first: usize,
    len: usize,
    settled: bool = false,
};

const CaptureClaim = struct {
    run: []const u8,
    sequence: u64,
    listed: ?std.json.Value,
    index: usize,
    done: bool = false,
};

const RunPosition = struct {
    session: []const u8,
    run: []const u8,
    index: usize,
};

const SessionSelection = struct {
    tool: ?std.json.Value = null,
    skill: ?std.json.Value = null,

    fn from(payload: std.json.Value) SessionSelection {
        return .{ .tool = member(payload, "tool_choice"), .skill = member(payload, "skill_choice") };
    }

    fn matches(self: SessionSelection, payload: std.json.Value) bool {
        const reported = from(payload);
        return sameStatement(self.tool, reported.tool) and sameStatement(self.skill, reported.skill);
    }
};

const Session = struct {
    selection: ?SessionSelection = null,
    redelivery_roots: std.StringArrayHashMapUnmanaged([]const u8) = .empty,
    redelivery_heads: std.StringArrayHashMapUnmanaged([]const u8) = .empty,
    redelivery_closed: std.StringArrayHashMapUnmanaged(void) = .empty,
    redelivery_held: ?std.ArrayList([]const u8) = null,
    active: []const u8 = "",
    provided: std.ArrayList([]const u8) = .empty,
    attached: std.StringArrayHashMapUnmanaged(void) = .empty,
    attached_providers: std.StringArrayHashMapUnmanaged(ProviderBinding) = .empty,
    switches: std.StringArrayHashMapUnmanaged(SwitchObservation) = .empty,
    settings_updates: std.StringArrayHashMapUnmanaged(SettingsUpdate) = .empty,
    model_anchors: std.ArrayList(ModelAnchor) = .empty,
    unjudged: std.ArrayList(Unjudged) = .empty,
    order: std.ArrayList([]const u8) = .empty,
    current_model: []const u8 = "",
    current_known: bool = false,
    opening_model: []const u8 = "",
    opening_known: bool = false,
    mutated: bool = false,
    expected_default: []const u8 = "",
    guard_default: bool = false,
    provided_owners: std.StringArrayHashMapUnmanaged([]const u8) = .empty,
    provided_tools: std.StringArrayHashMapUnmanaged(std.json.Value) = .empty,
    attached_sources: std.StringArrayHashMapUnmanaged(std.json.Value) = .empty,
    tool_catalog: ?ToolCatalog = null,
};

const Window = struct {
    request: []const u8,
    session: []const u8,
    delivery: []const u8,
    offered: bool = false,
    busy_at_request: bool = false,
    busy_ever: bool = false,
    started_ever: bool = false,
    reached_strict: bool = false,
    reached_loose: bool = false,
    max_active: ?i64 = null,
    max_queued: ?i64 = null,
    mutation: bool = false,
    closed: bool = false,
};

const rung_capability: u8 = 1;
const rung_degradation: u8 = 2;
const rung_unsatisfiable: u8 = 3;
const unnamed_defect = "";

const Expectation = struct {
    rung: u8,
    key: []const u8,
    pointer: []const u8,
    code: []const u8,
    reason: []const u8 = "",
    detail_name: []const u8 = "",
    detail_value: []const u8 = "",
    diagnostic: []const u8,
};

const Controls = struct {
    present: bool = false,
    model_present: bool = false,
    model: []const u8 = "",
    mode: []const u8 = "",
    schema: ?std.json.Value = null,
    fixed_result: ?std.json.Value = null,
    choice: ?ToolChoice = null,
    excluded_skills: []const []const u8 = &.{},
    catalog: []const []const u8 = &.{},
    catalog_known: bool = false,
    calls: std.StringArrayHashMapUnmanaged(bool) = .empty,
};

const Pending = struct {
    control: ?Expectation = null,
    attachment: ?Expectation = null,
    subscribe: ?Expectation = null,
    reopen: ?Expectation = null,
    reopening: bool = false,
    reasoning: ?Expectation = null,
    compaction: ?Expectation = null,
    compact_focus: ?Expectation = null,
    skill_selection: ?Expectation = null,
    tool_selection: ?Expectation = null,
    selection: SessionSelection = .{},
    asked_level: []const u8 = "",
    asked_policy: ?std.json.Value = null,
    fired: bool = false,
    provided: []const []const u8 = &.{},
    tools: ?std.json.Value = null,
    honour: []const u8 = "",
    unjudged: bool = false,
    attachments: ?std.json.Value = null,
    model_listed: bool = false,
    limit_refusal: ?Expectation = null,
    model_query: bool = false,
    served: bool = false,
    catalog_query: bool = false,
    subscribe_served: bool = false,
    list_limit: ?u64 = null,
    list_cursor: bool = false,
    satisfies: bool = false,
    model_unjudged: bool = false,
    revision: []const u8 = "",
    satisfiable: std.StringArrayHashMapUnmanaged(void) = .empty,
    controls: Controls = .{},
    session: []const u8 = "",
};

const ToolChoice = wire.ToolChoice;

const ModelCatalog = struct {
    revision: []const u8 = "",
    known: bool = false,
    binding: bool = false,
    models: ?std.json.Value = null,
    provider_descriptors: ?std.json.Value = null,
    ids: std.StringArrayHashMapUnmanaged(void) = .empty,
    providers: std.StringArrayHashMapUnmanaged(void) = .empty,

    fn binds(self: *const ModelCatalog, revision: []const u8) bool {
        return self.known and self.binding and revision.len != 0 and
            std.mem.eql(u8, self.revision, revision);
    }
};

const Limits = struct {
    max_active: ?i64 = null,
    max_queued: ?i64 = null,
};

const Snapshot = struct {
    revision: []const u8,
    stale: bool,
    models: []const u8,
    queue: []const u8,
    limits: ?Limits,
};

const SettledClaim = struct {
    run: []const u8,
    sequence: u64,
    index: usize,
    done: bool = false,
};

const ModelClaim = struct {
    session: []const u8,
    run: []const u8,
    sequence: u64,
    model: []const u8,
    index: usize,
    done: bool = false,
};

const AuthFlow = struct {
    provider: []const u8,
    next: u64 = 1,
    terminal: bool = false,
    index: usize,
};

const Recovery = struct {
    run: []const u8 = "",
    gap: bool = false,
    cursor: u64 = 0,
    cursor_set: bool = false,
    state_checked: bool = false,
    first_replay_seen: bool = false,
    open_index: usize = 0,
};

const Scope = struct {
    session: []const u8 = "",
    run: []const u8 = "",
};

const session_scoped_requests = [_][]const u8{
    "session.message.submit.request",  "session.compact.request",      "session.state.request",
    "transcript.load.request",         "session.model.switch.request", "session.settings.update.request",
    "session.provider.attach.request", "models.request",               "session.open.request",
    "skills.list.request",
};

const run_scoped_requests = [_][]const u8{
    "run.cancel.request",         "action.permission.resolve.request", "action.call.resolve.request",
    "user.input.resolve.request", "user.input.cancel.request",
};

const session_scoped_responses = [_][]const u8{
    "session.state.response",   "session.state.updated",            "session.model.switch.response",
    "transcript.load.response", "session.settings.update.response", "session.provider.attach.response",
    "models.response",          "session.open.response",            "action.tools.list.response",
    "skills.list.response",
};

const run_scoped_responses = [_][]const u8{
    "session.message.submit.response",    "session.compact.response",     "run.cancel.response",
    "action.permission.resolve.response", "action.call.resolve.response", "user.input.resolve.response",
    "user.input.cancel.response",
};

const refresh_exempt = [_][]const u8{
    "protocol.initialize.request", "capabilities.request",
    "run.cancel.request",          "action.permission.resolve.request",
    "user.input.resolve.request",  "user.input.cancel.request",
    "action.call.resolve.request",
};

const interaction_scoped = [_][]const u8{
    "action.permission.resolve.request", "action.permission.resolve.response",
    "action.call.resolve.request",       "action.call.resolve.response",
    "user.input.resolve.request",        "user.input.resolve.response",
    "user.input.cancel.request",         "user.input.cancel.response",
};

const settling_requests = [_][]const u8{
    "run.cancel.request",          "action.permission.resolve.request",
    "user.input.resolve.request",  "user.input.cancel.request",
    "action.call.resolve.request",
};

const settling_events = [_][]const u8{ "action.permission.resolved", "user.input.resolved" };

const Request = struct {
    session: []const u8 = "",
    run: []const u8 = "",
    interaction: []const u8 = "",
    message: ?std.json.Value = null,
    payload: std.json.Value = .{ .null = {} },
    declared: []const u8,
    revision: []const u8 = "",
    carries_message: bool = false,
    responded: bool = false,
    gates: []const Gate = &.{},
    index: usize = 0,
    settled_under: []const u8 = "",
};

pub const PackedType = struct {
    name: []const u8,
    role: []const u8,
    capability: []const u8 = "",
    response: []const u8 = "",
    refusals: []const []const u8 = &.{},
};

pub const PackedMember = struct {
    payload_type: []const u8,
    name: []const u8,
    capability: []const u8 = "",
};

pub const Packs = struct {
    types: []const PackedType = &.{},
    members: []const PackedMember = &.{},

    fn declaredType(self: Packs, name: []const u8) ?PackedType {
        for (self.types) |held| {
            if (std.mem.eql(u8, held.name, name)) return held;
        }
        return null;
    }
};

const Gate = struct {
    key: []const u8,
    refusals: []const []const u8 = &.{},
    typed: bool = false,
    advertised: bool = false,
};

pub const Machine = struct {
    allocator: std.mem.Allocator,
    arena: std.heap.ArenaAllocator,
    diagnostics: std.ArrayList(Diagnostic) = .empty,
    ids: std.StringArrayHashMapUnmanaged(usize) = .empty,
    runs: std.StringArrayHashMapUnmanaged(*Run) = .empty,
    sessions: std.StringArrayHashMapUnmanaged(*Session) = .empty,
    recoveries: std.StringArrayHashMapUnmanaged(*Recovery) = .empty,
    requests: std.StringArrayHashMapUnmanaged(Request) = .empty,
    late_cancels: std.StringArrayHashMapUnmanaged(void) = .empty,
    settled_claims: std.ArrayList(SettledClaim) = .empty,
    model_claims: std.ArrayList(ModelClaim) = .empty,
    run_positions: std.ArrayList(RunPosition) = .empty,
    queue_claims: std.ArrayList(QueueClaim) = .empty,
    participants: std.StringArrayHashMapUnmanaged(void) = .empty,
    initialized: bool = false,
    auth_flows: std.StringArrayHashMapUnmanaged(*AuthFlow) = .empty,
    packs: Packs = .{},
    features: std.StringArrayHashMapUnmanaged([]const u8) = .empty,
    scopes: std.StringArrayHashMapUnmanaged([]const u8) = .empty,
    supports: std.StringArrayHashMapUnmanaged(std.json.Value) = .empty,
    catalog: std.ArrayList([]const u8) = .empty,
    declared_sources: std.StringArrayHashMapUnmanaged(std.json.Value) = .empty,
    duplicate_source: []const u8 = "",
    control_participant: []const u8 = "",
    agent_participant: []const u8 = "",
    catalog_known: bool = false,
    catalog_ambiguous: bool = false,
    catalogs: std.StringArrayHashMapUnmanaged(*ModelCatalog) = .empty,
    current_capability: []const u8 = "",
    current_sequence: u64 = 0,
    capture_claims: std.ArrayList(CaptureClaim) = .empty,
    admission_claims: std.ArrayList(AdmissionClaim) = .empty,
    led_entries: std.ArrayList(LedEntry) = .empty,
    led_groups: std.ArrayList(LedGroup) = .empty,
    capabilities_stale: bool = false,
    previous_capability: []const u8 = "",
    settling: bool = false,
    limits: ?Limits = null,
    windows: std.StringArrayHashMapUnmanaged(*Window) = .empty,
    submits: std.StringArrayHashMapUnmanaged(*Pending) = .empty,
    resolves: std.StringArrayHashMapUnmanaged(PendingResolve) = .empty,
    steer_snapshots: std.ArrayList(SteerSnapshot) = .empty,
    descriptor_owners: std.StringArrayHashMapUnmanaged([]const u8) = .empty,
    descriptor_attribution: std.StringArrayHashMapUnmanaged([]const u8) = .empty,

    pub fn init(allocator: std.mem.Allocator) Machine {
        return .{ .allocator = allocator, .arena = std.heap.ArenaAllocator.init(allocator) };
    }

    pub fn deinit(self: *Machine) void {
        self.diagnostics.deinit(self.allocator);
        self.ids.deinit(self.allocator);
        self.late_cancels.deinit(self.allocator);
        self.runs.deinit(self.allocator);
        self.recoveries.deinit(self.allocator);
        self.settled_claims.deinit(self.allocator);
        self.model_claims.deinit(self.allocator);
        self.run_positions.deinit(self.allocator);
        self.queue_claims.deinit(self.allocator);
        self.capture_claims.deinit(self.allocator);
        self.admission_claims.deinit(self.allocator);
        self.led_entries.deinit(self.allocator);
        self.led_groups.deinit(self.allocator);
        self.participants.deinit(self.allocator);
        self.auth_flows.deinit(self.allocator);
        self.requests.deinit(self.allocator);
        self.features.deinit(self.allocator);
        self.scopes.deinit(self.allocator);
        self.supports.deinit(self.allocator);
        self.catalog.deinit(self.allocator);
        self.declared_sources.deinit(self.allocator);
        self.catalogs.deinit(self.allocator);
        self.windows.deinit(self.allocator);
        self.submits.deinit(self.allocator);
        self.resolves.deinit(self.allocator);
        self.steer_snapshots.deinit(self.allocator);
        self.descriptor_owners.deinit(self.allocator);
        self.descriptor_attribution.deinit(self.allocator);
        for (self.sessions.values()) |holder| {
            holder.order.deinit(self.allocator);
            holder.provided.deinit(self.allocator);
            holder.attached.deinit(self.allocator);
            holder.attached_providers.deinit(self.allocator);
            holder.switches.deinit(self.allocator);
            holder.settings_updates.deinit(self.allocator);
            holder.model_anchors.deinit(self.allocator);
            holder.unjudged.deinit(self.allocator);
        }
        self.sessions.deinit(self.allocator);
        self.arena.deinit();
    }

    fn add(self: *Machine, code: []const u8, index: usize) !void {
        try self.diagnostics.append(self.allocator, .{ .code = code, .index = index });
    }

    fn sessionFor(self: *Machine, session: []const u8) !*Session {
        if (self.sessions.get(session)) |existing| return existing;
        const created = try self.arena.allocator().create(Session);
        created.* = .{};
        try self.sessions.put(self.allocator, session, created);
        return created;
    }

    pub fn apply(self: *Machine, index: usize, envelope: std.json.Value) !void {
        self.current_sequence = unsigned(envelope, "sequence") orelse 0;
        const id = field(envelope, "id");
        if (id.len != 0) {
            if (self.ids.get(id) != null) {
                try self.add(code_duplicate_envelope_id, index);
                return;
            }
            try self.ids.put(self.allocator, id, index);
        }

        const declared = field(envelope, "type");
        const payload = member(envelope, "payload") orelse std.json.Value{ .null = {} };

        if (self.isRequestType(declared)) {
            const scope = self.requestScope(envelope, declared, payload);
            if (!self.tolerantRunEvent(envelope, declared)) try self.checkScope(index, envelope, scope);
            try self.requests.put(self.allocator, id, .{
                .session = scope.session,
                .run = scope.run,
                .interaction = if (listedIn(&interaction_scoped, declared)) memberString(payload, "interaction_id") else "",
                .index = index,
                .declared = declared,
                .payload = payload,
                .revision = field(envelope, "capability_revision"),
                .message = member(payload, "message"),
                .carries_message = member(payload, "message") != null,
            });
        }
        var duplicate = false;
        if (self.isResponseType(declared)) {
            duplicate = try self.correlate(index, envelope, declared);
        }
        const revision = field(envelope, "capability_revision");
        self.settling = self.settlesUnderPrevious(envelope, declared, revision);
        if (!self.settling and revision.len != 0 and self.current_capability.len != 0 and
            !std.mem.eql(u8, revision, self.current_capability) and
            !exemptFromRevision(declared))
        {
            try self.add(code_stale_capability_revision, index);
        }
        if (self.capabilities_stale and self.isRequestType(declared) and !listedIn(&refresh_exempt, declared)) {
            try self.add(code_stale_capability_revision, index);
        }
        if (duplicate) return;

        try self.dispatch(index, envelope, declared, payload);
        try self.packEnvelope(index, envelope, declared, payload);
    }

    fn isRequestType(self: *const Machine, declared: []const u8) bool {
        if (self.packs.declaredType(declared)) |held| return std.mem.eql(u8, held.role, "request");
        return std.mem.endsWith(u8, declared, ".request");
    }

    fn isResponseType(self: *const Machine, declared: []const u8) bool {
        if (self.packs.declaredType(declared)) |held| return std.mem.eql(u8, held.role, "response");
        return std.mem.endsWith(u8, declared, ".response");
    }

    fn answers(self: *const Machine, asked: []const u8, declared: []const u8) bool {
        if (self.packs.declaredType(asked)) |held| {
            if (held.response.len == 0) return false;
            return std.mem.eql(u8, declared, held.response);
        }
        const suffix = ".request";
        if (!std.mem.endsWith(u8, asked, suffix)) return false;
        const stem = asked[0 .. asked.len - suffix.len];
        if (!std.mem.startsWith(u8, declared, stem)) return false;
        return std.mem.eql(u8, declared[stem.len..], ".response");
    }

    fn advertisedKey(self: *const Machine, key: []const u8) bool {
        if (self.current_capability.len == 0 or self.capabilities_stale) return false;
        return affirmative(self.features.get(key) orelse "");
    }

    fn memberGates(self: *Machine, declared: []const u8, payload: std.json.Value, out: *std.ArrayList(Gate)) !void {
        if (payload != .object) return;
        for (self.packs.members) |held| {
            if (held.capability.len == 0) continue;
            if (!std.mem.eql(u8, held.payload_type, declared)) continue;
            if (payload.object.get(held.name) == null) continue;
            try out.append(self.arena.allocator(), .{ .key = held.capability });
        }
    }

    fn packEnvelope(self: *Machine, index: usize, envelope: std.json.Value, declared: []const u8, payload: std.json.Value) !void {
        if (self.packs.types.len == 0 and self.packs.members.len == 0) return;
        const packed_type = self.packs.declaredType(declared);
        const role = if (packed_type) |held| held.role else if (std.mem.endsWith(u8, declared, ".request"))
            "request"
        else if (std.mem.endsWith(u8, declared, ".response"))
            "response"
        else
            "event";

        if (packed_type) |held| {
            if (std.mem.eql(u8, role, "event") and held.capability.len != 0) {
                try self.featureKeys(index, envelope, &.{held.capability});
            }
        }

        var gates = std.ArrayList(Gate).empty;
        if (!std.mem.eql(u8, role, "request")) {
            try self.memberGates(declared, payload, &gates);
            for (gates.items) |gate| try self.featureKeys(index, envelope, &.{gate.key});
            gates.clearRetainingCapacity();
        }

        if (std.mem.eql(u8, role, "request")) {
            if (packed_type) |held| {
                if (held.capability.len != 0) {
                    try gates.append(self.arena.allocator(), .{
                        .key = held.capability,
                        .refusals = held.refusals,
                        .typed = true,
                    });
                }
            }
            try self.memberGates(declared, payload, &gates);
            for (gates.items) |*gate| gate.advertised = self.advertisedKey(gate.key);
            if (self.requests.getPtr(field(envelope, "id"))) |asked| {
                asked.gates = try gates.toOwnedSlice(self.arena.allocator());
            }
            return;
        }

        const failure = std.mem.eql(u8, declared, "error.response");
        if (!std.mem.eql(u8, role, "response") and !failure) return;
        const asked = self.requests.get(field(envelope, "in_reply_to")) orelse return;
        if (failure) {
            try self.settlePackRefusal(index, payload, asked.gates);
            return;
        }
        for (asked.gates) |gate| {
            if (!gate.advertised) try self.add(code_unavailable_capability, index);
        }
    }

    fn settlePackRefusal(self: *Machine, index: usize, payload: std.json.Value, gates: []const Gate) !void {
        const raised = member(payload, "error") orelse std.json.Value{ .null = {} };
        var unadvertised = false;
        var named_by_refusal = false;
        const details = member(raised, "details") orelse std.json.Value{ .null = {} };
        const named = memberString(details, "feature");
        for (gates) |gate| {
            if (gate.advertised) continue;
            unadvertised = true;
            if (std.mem.eql(u8, gate.key, named)) named_by_refusal = true;
        }
        if (!unadvertised) {
            const refused_with = memberString(raised, "code");
            for (gates) |gate| {
                if (!gate.typed) continue;
                for (gate.refusals) |declared_code| {
                    if (std.mem.eql(u8, declared_code, refused_with)) return;
                }
                try self.add(code_unhonoured_capability, index);
                return;
            }
            return;
        }
        if (std.mem.eql(u8, memberString(raised, "code"), error_unsupported_feature) and
            std.mem.eql(u8, memberString(details, "reason"), reason_unadvertised) and
            named_by_refusal) return;
        try self.add(code_unavailable_capability, index);
    }

    fn dispatch(self: *Machine, index: usize, envelope: std.json.Value, declared: []const u8, payload: std.json.Value) !void {
        try self.checkResultImages(index, declared, payload);
        if (std.mem.startsWith(u8, declared, "auth.login.")) {
            try self.authEnvelope(index, envelope, declared, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "protocol.initialize.request")) {
            self.initialized = true;
            if (member(payload, "participant")) |who| {
                const named = memberString(who, "id");
                if (named.len != 0) self.control_participant = named;
                try self.participants.put(self.allocator, named, {});
            }
            return;
        }
        if (std.mem.eql(u8, declared, "protocol.initialize.response")) {
            self.initialized = true;
            if (member(payload, "endpoint")) |endpoint| {
                self.agent_participant = memberString(endpoint, "id");
                try self.participants.put(self.allocator, self.agent_participant, {});
            }
            if (self.requests.get(field(envelope, "in_reply_to"))) |asked| {
                if (member(asked.payload, "participant")) |who| try self.participants.put(self.allocator, memberString(who, "id"), {});
            }
            return;
        }
        if (std.mem.eql(u8, declared, "capabilities.response")) {
            try self.capabilitiesResponse(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "capabilities.updated")) {
            const previous = memberString(payload, "previous_revision");
            if (self.current_capability.len != 0 and !std.mem.eql(u8, previous, self.current_capability)) {
                try self.add(code_stale_capability_revision, index);
            }
            if (std.mem.eql(u8, field(envelope, "capability_revision"), previous)) {
                try self.add(code_stale_capability_revision, index);
            }
            self.previous_capability = self.current_capability;
            self.current_capability = field(envelope, "capability_revision");
            self.capabilities_stale = true;
            self.limits = null;
            self.descriptor_owners.clearRetainingCapacity();
            self.descriptor_attribution.clearRetainingCapacity();
            self.declared_sources.clearRetainingCapacity();
            return;
        }
        if (std.mem.eql(u8, declared, "session.message.submit.request")) {
            try self.openSubmitWindow(index, envelope, payload, "", true);
            return;
        }
        if (std.mem.eql(u8, declared, "models.request")) {
            try self.modelsRequest(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "models.response")) {
            try self.modelsResponse(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "session.list.request")) {
            try self.sessionListRequest(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "session.list.response")) {
            try self.sessionListResponse(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "transcript.load.request")) {
            try self.transcriptLoadRequest(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "transcript.load.response")) {
            try self.transcriptLoadResponse(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "session.model.switch.request")) {
            const holder = try self.sessionFor(memberString(payload, "session_id"));
            const model_id = memberString(payload, "model_id");
            try holder.switches.put(self.allocator, field(envelope, "id"), .{
                .model = model_id,
                .seen = holder.current_known and std.mem.eql(u8, holder.current_model, model_id),
            });
            return;
        }
        if (std.mem.eql(u8, declared, "session.model.switch.response")) {
            try self.modelSwitchResponse(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "session.settings.update.request")) {
            try self.settingsUpdateRequest(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "session.settings.update.response")) {
            try self.settingsUpdateResponse(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "session.provider.attach.request")) {
            try self.gatedRequest(index, envelope, payload, feature_providers_attach, "/payload/provider");
            return;
        }
        if (std.mem.eql(u8, declared, "session.provider.attach.response")) {
            try self.providerAttachResponse(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "session.open.request")) {
            if (member(payload, "message")) |message| {
                try self.openSubmitWindow(index, envelope, message, memberString(payload, "session_id"), false);
            }
            try self.sessionOpenRequest(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "action.tools.list.request") or std.mem.eql(u8, declared, "skills.list.request")) {
            const key = if (std.mem.eql(u8, declared, "skills.list.request")) feature_skills_list else feature_tools_list;
            try self.gatedRequest(index, envelope, payload, key, "/payload");
            if (self.submits.get(field(envelope, "id"))) |query| query.catalog_query = true;
            return;
        }
        if (std.mem.eql(u8, declared, "skills.list.response")) {
            try self.gatedResponse(index, envelope, .control);
            try self.checkSkillsList(index, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "action.tools.list.response")) {
            try self.gatedResponse(index, envelope, .control);
            try self.checkScope(index, envelope, .{ .session = memberString(payload, "session_id") });
            if (self.requests.get(field(envelope, "in_reply_to"))) |asked| {
                const listed_session = memberString(payload, "session_id");
                const scope = if (listed_session.len == 0) field(envelope, "session_id") else listed_session;
                if (std.mem.eql(u8, asked.declared, "action.tools.list.request") and asked.session.len == 0 and scope.len != 0) {
                    try self.add(code_scope_mismatch, index);
                }
                if (std.mem.eql(u8, asked.declared, "action.tools.list.request") and asked.session.len != 0 and
                    std.mem.eql(u8, listed_session, asked.session) and !std.mem.eql(u8, field(envelope, "session_id"), asked.session))
                {
                    try self.add(code_scope_mismatch, index);
                }
            }
            if (duplicateSourceId(member(payload, "sources")).len != 0) {
                try self.add(code_duplicate_tool_source, index);
            }
            try self.duplicateNames(index, member(payload, "tools"));
            const request = self.submits.get(field(envelope, "in_reply_to"));
            try self.checkListedToolSources(index, payload, if (request) |pending| pending.control != null else false);
            try self.checkSessionCatalog(index, payload);
            try self.servedCatalog(payload);
            try self.checkPublishedSources(index, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "action.call.resolve.request")) {
            try self.callAgreement(index, envelope, payload);
            try self.feature(index, envelope, "tools");
            try self.resolveRequest(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "action.call.resolve.response")) {
            try self.callAgreement(index, envelope, payload);
            try self.feature(index, envelope, "tools");
            try self.resolveResponse(index, envelope, payload);
            return;
        }
        if (interactionFeature(declared)) |name| {
            try self.feature(index, envelope, name);
            if (resolutionKind(declared)) |kind| try self.resolutionRequest(index, envelope, payload, declared, kind);
            return;
        }
        if (std.mem.eql(u8, declared, "error.response")) {
            if (!try self.settleControlRefusal(index, envelope, payload)) {
                try self.settleQueueRefusal(index, envelope, payload);
            }
            try self.steerRefusal(index, envelope, payload);
            try self.closeSubmitWindow(field(envelope, "in_reply_to"));
            return;
        }
        if (std.mem.eql(u8, declared, "session.message.submit.response")) {
            try self.admit(index, envelope, payload);
            try self.closeSubmitWindow(field(envelope, "in_reply_to"));
            return;
        }
        if (std.mem.eql(u8, declared, "session.compact.request")) {
            try self.compactRequest(index, envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "session.compact.response")) {
            try self.compactResponse(index, envelope, payload);
            try self.closeSubmitWindow(field(envelope, "in_reply_to"));
            return;
        }
        if (std.mem.eql(u8, declared, "endpoint.shutdown.started") or
            (std.mem.eql(u8, declared, "endpoint.shutdown.response") and !std.mem.eql(u8, memberString(payload, "outcome"), "choose")))
        {
            try self.redeliveryHeld(payload);
            return;
        }
        if (std.mem.eql(u8, declared, "session.open.response")) {
            try self.openResponse(index, envelope, payload);
            try self.reopenResponse(index, envelope, payload);
            try self.settingsResponse(index, envelope, payload);
            try self.closeSubmitWindow(field(envelope, "in_reply_to"));
            return;
        }
        if (std.mem.eql(u8, declared, "session.state.response") or
            std.mem.eql(u8, declared, "session.state.updated"))
        {
            try self.steerState(index, envelope, payload);
            try self.stateDocument(index, envelope, payload, std.mem.eql(u8, declared, "session.state.updated"));
            return;
        }
        if (std.mem.eql(u8, declared, "run.cancel.request")) {
            try self.cancelRequest(envelope, payload);
            return;
        }
        if (std.mem.eql(u8, declared, "run.cancel.response")) {
            try self.cancelResponse(index, field(envelope, "in_reply_to"), payload);
            return;
        }
        if (isRunEvent(declared)) {
            try self.runEvent(index, envelope, declared);
            if (self.current_sequence != 0) {
                if (self.runs.get(field(envelope, "run_id"))) |run| try self.reconcileCaptureClaims(run);
            }
        }
    }

    fn correlate(self: *Machine, index: usize, envelope: std.json.Value, declared: []const u8) !bool {
        const request = self.requests.getPtr(field(envelope, "in_reply_to")) orelse {
            try self.add(code_unmatched_response, index);
            return false;
        };
        const failure = std.mem.eql(u8, declared, "error.response");
        if (!failure and !self.answers(request.declared, declared)) {
            try self.add(code_unmatched_response, index);
            return false;
        }
        if (request.responded) {
            try self.add(code_duplicate_response, index);
            return true;
        }
        request.responded = true;
        if (!failure and
            !std.mem.eql(u8, request.declared, "protocol.initialize.request") and
            !std.mem.eql(u8, request.declared, "capabilities.request") and
            request.revision.len != 0 and
            !std.mem.eql(u8, field(envelope, "capability_revision"), request.revision))
        {
            try self.add(code_stale_capability_revision, index);
        }
        if (failure) {
            const session = field(envelope, "session_id");
            const run = field(envelope, "run_id");
            if (request.session.len != 0 and session.len != 0 and !std.mem.eql(u8, session, request.session)) try self.add(code_scope_mismatch, index);
            if (request.run.len != 0 and run.len != 0 and !std.mem.eql(u8, run, request.run)) try self.add(code_scope_mismatch, index);
            return false;
        }
        const payload = member(envelope, "payload") orelse std.json.Value{ .null = {} };
        const scope = if (self.packs.declaredType(declared) != null)
            unknownScope(envelope, payload)
        else
            knownScope(declared, payload, &session_scoped_responses, &run_scoped_responses);
        if (request.session.len != 0 and !std.mem.eql(u8, scope.session, request.session)) try self.add(code_scope_mismatch, index);
        if (request.run.len != 0 and !std.mem.eql(u8, scope.run, request.run)) try self.add(code_scope_mismatch, index);
        if (request.interaction.len != 0 and listedIn(&interaction_scoped, declared)) {
            const named = memberString(payload, "interaction_id");
            if (named.len != 0 and !std.mem.eql(u8, named, request.interaction)) try self.add(code_scope_mismatch, index);
        }
        return false;
    }

    fn requestScope(self: *const Machine, envelope: std.json.Value, declared: []const u8, payload: std.json.Value) Scope {
        if (self.packs.declaredType(declared) != null) return unknownScope(envelope, payload);
        if (std.mem.eql(u8, declared, "action.tools.list.request")) {
            const session = memberString(payload, "session_id");
            return .{ .session = if (session.len == 0) field(envelope, "session_id") else session };
        }
        return knownScope(declared, payload, &session_scoped_requests, &run_scoped_requests);
    }

    fn tolerantRunEvent(self: *const Machine, envelope: std.json.Value, declared: []const u8) bool {
        return self.packs.declaredType(declared) != null and field(envelope, "run_id").len != 0 and member(envelope, "sequence") != null;
    }

    fn checkScope(self: *Machine, index: usize, envelope: std.json.Value, scope: Scope) !void {
        const session = field(envelope, "session_id");
        const run = field(envelope, "run_id");
        if (session.len != 0 and scope.session.len != 0 and !std.mem.eql(u8, session, scope.session)) try self.add(code_scope_mismatch, index);
        if (run.len != 0 and scope.run.len != 0 and !std.mem.eql(u8, run, scope.run)) try self.add(code_scope_mismatch, index);
    }

    fn capabilitiesResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        if (self.current_capability.len != 0 and !std.mem.eql(u8, field(envelope, "capability_revision"), self.current_capability)) return;
        const outgoing = Snapshot{
            .revision = self.current_capability,
            .stale = self.capabilities_stale,
            .models = self.features.get(feature_models_list) orelse "",
            .queue = self.features.get(feature_delivery_queue) orelse "",
            .limits = self.limits,
        };
        self.current_capability = field(envelope, "capability_revision");
        self.capabilities_stale = false;
        self.features.clearRetainingCapacity();
        self.scopes.clearRetainingCapacity();
        self.supports.clearRetainingCapacity();
        self.catalog.clearRetainingCapacity();
        try self.collectFeatures(payload);
        const published = try self.collectCatalog(payload);
        try self.collectSources(payload);
        self.catalog_known = published;
        self.limits = readLimits(member(payload, "limits"));
        try self.checkQueueLimits(index);
        try self.checkAttachModes(index);
        try self.checkProvideLimits(index);
        if (self.duplicate_source.len != 0) try self.add(code_duplicate_tool_source, index);
        try self.checkAttachedCollision(index);
        try self.checkAdvertisement(index, outgoing);
        self.catalog_ambiguous = duplicateToolName(self.catalog.items) != null;
        if (self.catalog_ambiguous) try self.add(code_duplicate_tool_name, index);
        try self.collectOwners(payload);
        try self.checkDescriptorToolSources(index, payload);
        try self.checkPublishedSources(index, payload);
        try self.checkRefreshAgainstProvided(index);
    }

    fn collectOwners(self: *Machine, payload: std.json.Value) !void {
        self.descriptor_owners.clearRetainingCapacity();
        self.descriptor_attribution.clearRetainingCapacity();
        if (self.catalog_ambiguous) return;
        try self.absorbOwners(member(payload, "tools"));
        const layers = member(payload, "layers") orelse return;
        if (layers != .object) return;
        var names = std.ArrayList([]const u8).empty;
        defer names.deinit(self.allocator);
        var layer = layers.object.iterator();
        while (layer.next()) |entry| try names.append(self.allocator, entry.key_ptr.*);
        std.mem.sort([]const u8, names.items, {}, lessThanName);
        for (names.items) |name| {
            try self.absorbOwners(member(layers.object.get(name).?, "tools"));
        }
    }

    fn absorbOwners(self: *Machine, declared: ?std.json.Value) !void {
        const tools = declared orelse return;
        if (tools != .array) return;
        for (tools.array.items) |tool| {
            const source = memberString(tool, "source");
            if (source.len != 0) try self.descriptor_attribution.put(self.allocator, memberString(tool, "name"), source);
            const owner = memberString(tool, "execution_owner");
            if (owner.len == 0) continue;
            try self.descriptor_owners.put(self.allocator, memberString(tool, "name"), owner);
        }
    }

    fn checkDescriptorToolSources(self: *Machine, index: usize, payload: std.json.Value) !void {
        try self.checkDeclaredToolSources(index, member(payload, "tools"));
        const layers = member(payload, "layers") orelse return;
        if (layers != .object) return;
        var names = std.ArrayList([]const u8).empty;
        defer names.deinit(self.allocator);
        var layer = layers.object.iterator();
        while (layer.next()) |entry| try names.append(self.allocator, entry.key_ptr.*);
        std.mem.sort([]const u8, names.items, {}, lessThanName);
        for (names.items) |name| {
            try self.checkDeclaredToolSources(index, member(layers.object.get(name).?, "tools"));
        }
    }

    fn checkSkillsList(self: *Machine, index: usize, payload: std.json.Value) !void {
        const skills = member(payload, "skills") orelse return;
        if (skills != .array) return;
        const session = memberString(payload, "session_id");
        var names: std.StringHashMapUnmanaged(void) = .empty;
        defer names.deinit(self.allocator);
        for (skills.array.items) |skill| {
            const name = memberString(skill, "name");
            const seen = try names.getOrPut(self.allocator, name);
            if (seen.found_existing) try self.add(code_duplicate_skill_name, index);
            if (!memberBool(skill, "enabled")) continue;
            if (self.sessions.get(session)) |holder| {
                if (holder.selection) |selection| {
                    if (selection.skill) |choice| {
                        if (member(choice, "disallowed")) |disallowed| {
                            const excluded = stringList(self.arena.allocator(), disallowed) catch |err| switch (err) {
                                error.NotThePolicy => &.{},
                                else => return err,
                            };
                            if (listedIn(excluded, name)) {
                                try self.add(code_unapplied_control, index);
                                continue;
                            }
                        }
                    }
                }
            }

            for (self.runs.values()) |run| {
                if (run.started and !run.terminal and std.mem.eql(u8, run.session, session) and listedIn(run.controls.excluded_skills, name)) {
                    try self.add(code_unapplied_control, index);
                    break;
                }
            }
        }
    }

    fn checkDeclaredToolSources(self: *Machine, index: usize, declared: ?std.json.Value) !void {
        const tools = declared orelse return;
        if (tools != .array) return;
        for (tools.array.items) |tool| {
            const source = memberString(tool, "source");
            if (source.len != 0 and self.declared_sources.get(source) == null) try self.add(code_unmatched_tool_source, index);
        }
    }

    fn checkListedToolSources(self: *Machine, index: usize, payload: std.json.Value, gated: bool) !void {
        const tools = member(payload, "tools") orelse return;
        if (tools != .array) return;
        const sources = member(payload, "sources");
        for (tools.array.items) |tool| {
            const source = memberString(tool, "source");
            if (source.len == 0) {
                if (!gated) try self.add(code_unmatched_tool_source, index);
                continue;
            }
            if (!declaresSource(sources, source)) try self.add(code_unmatched_tool_source, index);
        }
    }

    fn servedInForce(self: *const Machine, session_id: []const u8) ?*const ToolCatalog {
        const holder = self.sessions.get(session_id) orelse return null;
        if (holder.tool_catalog) |*served| {
            if (std.mem.eql(u8, served.revision, self.current_capability)) return served;
        }
        return null;
    }

    fn checkCallSource(self: *Machine, index: usize, payload: std.json.Value) !void {
        const session_id = memberString(payload, "session_id");
        const name = memberString(payload, "name");
        const source = memberString(payload, "source");
        const served = self.servedInForce(session_id);
        const listed = if (served) |catalog| catalog.attribution.get(name) else self.descriptor_attribution.get(name);
        if (source.len == 0) {
            const level = self.features.get(feature_tools_list) orelse return;
            if (!affirmative(level)) return;
            const attributed = listed orelse return;
            if (attributed.len != 0) try self.add(code_unattributed_call, index);
            return;
        }
        if (listed) |attributed| {
            if (!std.mem.eql(u8, attributed, source)) try self.add(code_unmatched_tool_source, index);
            return;
        }
        if (served) |catalog| {
            if (catalog.sources.get(source) != null) return;
        }
        if (self.sessions.get(session_id)) |holder| {
            if (holder.attached.get(source) != null) return;
        }
        if (self.declared_sources.get(source) != null) return;
        try self.add(code_unmatched_tool_source, index);
    }

    fn servedCatalog(self: *Machine, payload: std.json.Value) !void {
        const session_id = memberString(payload, "session_id");
        if (session_id.len == 0) return;
        const holder = try self.sessionFor(session_id);
        var served = ToolCatalog{ .revision = self.current_capability };
        if (member(payload, "tools")) |tools| {
            if (tools == .array) {
                for (tools.array.items) |tool| {
                    try served.owners.put(self.arena.allocator(), memberString(tool, "name"), memberString(tool, "execution_owner"));
                    try served.attribution.put(self.arena.allocator(), memberString(tool, "name"), memberString(tool, "source"));
                }
            }
        }
        if (member(payload, "sources")) |sources| {
            if (sources == .array) {
                for (sources.array.items) |source| {
                    const id = memberString(source, "id");
                    if (id.len != 0) try served.sources.put(self.arena.allocator(), id, {});
                }
            }
        }
        holder.tool_catalog = served;
    }

    fn ownerInForce(self: *const Machine, session_id: []const u8, name: []const u8) ?[]const u8 {
        if (self.sessions.get(session_id)) |holder| {
            if (holder.provided_owners.get(name)) |owner| return owner;
            if (holder.tool_catalog) |served| {
                if (std.mem.eql(u8, served.revision, self.current_capability)) return served.owners.get(name);
            }
        }
        return self.descriptor_owners.get(name);
    }

    fn checkCallOwner(self: *Machine, index: usize, payload: std.json.Value) !void {
        const name = memberString(payload, "name");
        if (name.len == 0) return;
        const recorded = self.ownerInForce(memberString(payload, "session_id"), name) orelse return;
        if (!std.mem.eql(u8, recorded, memberString(payload, "execution_owner"))) {
            try self.add(code_wrong_tool_owner, index);
        }
    }

    fn checkAttachModes(self: *Machine, index: usize) !void {
        if (self.features.get(feature_tool_sources_attach)) |level| {
            if (affirmative(level) and !self.disclosedMode(feature_tool_sources_attach, mode_session_open)) {
                try self.add(code_undisclosed_attach_modes, index);
            }
        }
        if (self.features.get(feature_providers_attach)) |level| {
            if (affirmative(level) and !self.disclosedMode(feature_providers_attach, mode_session_live)) {
                try self.add(code_undisclosed_attach_modes, index);
            }
        }
        for ([_][]const u8{ feature_session_skill_selection, feature_session_tool_selection }) |key| {
            if (affirmative(self.features.get(key) orelse "") and
                (!std.mem.eql(u8, self.scopes.get(key) orelse "", "session") or !self.disclosedMode(key, mode_session_open)))
            {
                try self.add(code_undisclosed_selection_scope, index);
            }
        }
        if (affirmative(self.features.get(feature_skill_selection) orelse "") and
            !std.mem.eql(u8, self.scopes.get(feature_skill_selection) orelse "", "run"))
        {
            try self.add(code_undisclosed_selection_scope, index);
        }
        if (affirmative(self.features.get("run.tool_selection") orelse "")) {
            const scope = self.scopes.get("run.tool_selection") orelse "";
            if (scope.len != 0 and !lifetimeScope(scope)) try self.add(code_undisclosed_selection_scope, index);
        }
        if (affirmative(self.features.get("run.model_selection") orelse "")) {
            if (!lifetimeScope(self.scopes.get("run.model_selection") orelse "")) try self.add(code_undisclosed_selection_scope, index);
        }
    }

    fn collectFeatures(self: *Machine, payload: std.json.Value) !void {
        if (member(payload, "layers")) |layers| {
            if (layers == .object) {
                var names = std.ArrayList([]const u8).empty;
                defer names.deinit(self.allocator);
                var layer = layers.object.iterator();
                while (layer.next()) |entry| try names.append(self.allocator, entry.key_ptr.*);
                std.mem.sort([]const u8, names.items, {}, lessThanName);
                var at = names.items.len;
                while (at > 0) {
                    at -= 1;
                    try self.absorbFeatures(member(layers.object.get(names.items[at]).?, "features"));
                }
            }
        }
        try self.absorbFeatures(member(payload, "features"));
    }

    fn absorbFeatures(self: *Machine, declared: ?std.json.Value) !void {
        const features = declared orelse return;
        if (features != .object) return;
        var it = features.object.iterator();
        while (it.next()) |entry| {
            const level = memberString(entry.value_ptr.*, "level");
            if (level.len == 0) continue;
            try self.features.put(self.allocator, entry.key_ptr.*, level);
            try self.scopes.put(self.allocator, entry.key_ptr.*, memberString(entry.value_ptr.*, "scope"));
            try self.supports.put(self.allocator, entry.key_ptr.*, entry.value_ptr.*);
        }
    }

    fn gatedRequest(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, key: []const u8, pointer: []const u8) !void {
        const pending = try self.arena.allocator().create(Pending);
        pending.* = .{ .session = memberString(payload, "session_id") };
        defer self.submits.put(self.allocator, field(envelope, "id"), pending) catch {};
        const level = try self.controlDescriptor(index, envelope, key) orelse return;
        if (!affirmative(level)) {
            pending.control = .{
                .rung = rung_capability,
                .key = key,
                .pointer = pointer,
                .code = error_unsupported_feature,
                .reason = reason_unadvertised,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_unavailable_capability,
            };
            return;
        }
        if (std.mem.eql(u8, level, "degraded") and !allowsDegraded(payload, key)) {
            pending.control = .{
                .rung = rung_degradation,
                .key = key,
                .pointer = pointer,
                .code = error_capability_degraded,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_degraded_without_optin,
            };
            return;
        }
        pending.served = true;
    }

    fn reopenGate(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, pending: *Pending) !void {
        if (!memberBool(payload, "reopen")) return;
        pending.reopening = true;
        const key = feature_open_reopen;
        const level = try self.controlDescriptor(index, envelope, key) orelse return;
        if (!affirmative(level)) {
            self.propose(&pending.reopen, .{
                .rung = rung_capability,
                .key = key,
                .pointer = "/payload/reopen",
                .code = error_unsupported_feature,
                .reason = reason_unadvertised,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_unavailable_capability,
            });
            return;
        }
        if (std.mem.eql(u8, level, "degraded") and !allowsDegraded(payload, key)) {
            self.propose(&pending.reopen, .{
                .rung = rung_degradation,
                .key = key,
                .pointer = "/payload/reopen",
                .code = error_capability_degraded,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_degraded_without_optin,
            });
        }
    }

    fn reopenResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const pending = self.submits.get(field(envelope, "in_reply_to")) orelse return;
        if (!pending.reopening or pending.reopen != null) return;
        const recovered = if (member(payload, "recovery")) |recovery| memberBool(recovery, "recovered") else false;
        if (!recovered) try self.add(code_session_state_mismatch, index);
        const carried = if (self.requests.get(field(envelope, "in_reply_to"))) |asked| asked.carries_message else false;
        if (carried) return;
        const listed = member(payload, "active_runs");
        const listing = listed != null and listed.? == .array and listed.?.array.items.len > 0;
        if (memberString(payload, "active_run_id").len != 0 or listing) {
            if (!recovered or memberString(payload, "active_run_id").len != 0 or !allQueued(listed.?)) try self.add(code_session_state_mismatch, index);
        }
    }

    fn settingsGate(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, pending: *Pending, mode: []const u8) !void {
        const settings = [_]struct { key: []const u8, pointer: []const u8, slot: *?Expectation, present: bool }{
            .{ .key = feature_session_reasoning, .pointer = "/payload/reasoning_level", .slot = &pending.reasoning, .present = member(payload, "reasoning_level") != null },
            .{ .key = feature_compaction_policy, .pointer = "/payload/compaction_policy", .slot = &pending.compaction, .present = member(payload, "compaction_policy") != null },
        };
        pending.asked_level = memberString(payload, "reasoning_level");
        pending.asked_policy = member(payload, "compaction_policy");
        for (settings) |setting| {
            if (!setting.present) continue;
            const level = try self.controlDescriptor(index, envelope, setting.key) orelse return;
            if (!affirmative(level) or !self.disclosesMode(setting.key, mode)) {
                self.propose(setting.slot, .{
                    .rung = rung_capability,
                    .key = setting.key,
                    .pointer = setting.pointer,
                    .code = error_unsupported_feature,
                    .reason = reason_unadvertised,
                    .detail_name = "feature",
                    .detail_value = setting.key,
                    .diagnostic = code_unavailable_capability,
                });
                continue;
            }
            if (std.mem.eql(u8, level, "degraded") and !allowsDegraded(payload, setting.key)) {
                self.propose(setting.slot, .{
                    .rung = rung_degradation,
                    .key = setting.key,
                    .pointer = setting.pointer,
                    .code = error_capability_degraded,
                    .detail_name = "feature",
                    .detail_value = setting.key,
                    .diagnostic = code_degraded_without_optin,
                });
            }
        }
    }

    fn selectionGate(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, pending: *Pending) !void {
        pending.selection = SessionSelection.from(payload);
        const held = if (self.sessions.get(pending.session)) |session| session.selection else null;
        for ([_]struct { key: []const u8, pointer: []const u8, raw: ?std.json.Value, prior: ?std.json.Value, slot: *?Expectation }{
            .{ .key = feature_session_skill_selection, .pointer = "/payload/skill_choice", .raw = pending.selection.skill, .prior = if (held) |choice| choice.skill else null, .slot = &pending.skill_selection },
            .{ .key = feature_session_tool_selection, .pointer = "/payload/tool_choice", .raw = pending.selection.tool, .prior = if (held) |choice| choice.tool else null, .slot = &pending.tool_selection },
        }) |choice| {
            const raw = choice.raw orelse continue;
            const level = try self.controlDescriptor(index, envelope, choice.key) orelse break;
            if (!affirmative(level) or !self.disclosesMode(choice.key, mode_session_open)) {
                choice.slot.* = .{ .rung = rung_capability, .key = choice.key, .pointer = choice.pointer, .code = error_unsupported_feature, .reason = reason_unadvertised, .detail_name = "feature", .detail_value = choice.key, .diagnostic = code_unavailable_capability };
            } else if (std.mem.eql(u8, level, "degraded") and !allowsDegraded(payload, choice.key)) {
                choice.slot.* = .{ .rung = rung_degradation, .key = choice.key, .pointer = choice.pointer, .code = error_capability_degraded, .detail_name = "feature", .detail_value = choice.key, .diagnostic = code_degraded_without_optin };
            } else if (pending.reopening) {
                if (held != null and !sameStatement(choice.raw, choice.prior)) choice.slot.* = unsatisfiableAs(choice.key, choice.pointer, "", "");
            } else if (std.mem.eql(u8, choice.key, feature_session_skill_selection)) {
                const a = self.arena.allocator();
                const excluded = member(raw, "disallowed") orelse continue;
                const names = stringList(a, excluded) catch |err| switch (err) {
                    error.NotThePolicy => continue,
                    else => return err,
                };
                if (wire.deniedUnexcludable(names, try self.unexcludable(choice.key))) |name|
                    choice.slot.* = unsatisfiableAs(choice.key, "/payload/skill_choice/disallowed", "skill", name);
            } else {
                const policy = toolChoicePolicy(self.arena.allocator(), raw) catch |err| switch (err) {
                    error.NotThePolicy => {
                        choice.slot.* = unsatisfiableAs(choice.key, choice.pointer, "", "");
                        continue;
                    },
                    else => return err,
                };
                const catalog = try self.sessionCatalog(pending.session, pending.provided);
                if (policy.unsatisfiable(catalog, self.catalog_known and duplicateToolName(catalog) == null, try self.unexcludable(choice.key))) |defect|
                    choice.slot.* = unsatisfiableAs(choice.key, choice.pointer, "tool", defect.tool);
            }
        }
    }

    fn settingsResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const pending = self.submits.get(field(envelope, "in_reply_to")) orelse return;
        if (pending.reasoning != null or pending.compaction != null) return;
        const level = memberString(payload, "reasoning_level");
        if (pending.asked_level.len != 0 and level.len != 0 and !std.mem.eql(u8, level, pending.asked_level)) {
            try self.add(code_session_state_mismatch, index);
        }
        const asked = pending.asked_policy orelse return;
        const reported = member(payload, "compaction_policy") orelse return;
        if (!samePolicy(asked, reported)) try self.add(code_session_state_mismatch, index);
    }

    fn settingsUpdateRequest(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const pending = try self.arena.allocator().create(Pending);
        pending.* = .{ .session = memberString(payload, "session_id") };
        try self.submits.put(self.allocator, field(envelope, "id"), pending);
        try self.settingsGate(index, envelope, payload, pending, mode_session_live);
        const holder = try self.sessionFor(pending.session);
        try holder.settings_updates.put(self.allocator, field(envelope, "id"), .{
            .level = memberString(payload, "reasoning_level"),
            .policy = member(payload, "compaction_policy"),
        });
    }

    fn settingsUpdateResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const request = self.requests.get(field(envelope, "in_reply_to")) orelse return;
        if (!std.mem.eql(u8, request.declared, "session.settings.update.request")) return;
        const session_id = memberString(payload, "session_id");
        if (!std.mem.eql(u8, session_id, memberString(request.payload, "session_id")) or
            (field(envelope, "session_id").len != 0 and !std.mem.eql(u8, field(envelope, "session_id"), session_id)))
        {
            try self.add(code_scope_mismatch, index);
            return;
        }
        if (self.submits.get(field(envelope, "in_reply_to"))) |pending| {
            if (pending.reasoning != null or pending.compaction != null) {
                if (pending.reasoning) |expectation| try self.raise(expectation, index);
                if (pending.compaction) |expectation| try self.raise(expectation, index);
                return;
            }
        }
        const asked_level = memberString(request.payload, "reasoning_level");
        if (asked_level.len != 0 and !std.mem.eql(u8, asked_level, memberString(payload, "reasoning_level"))) {
            try self.add(code_unapplied_control, index);
        }
        if (member(request.payload, "compaction_policy")) |asked| {
            const reported = member(payload, "compaction_policy");
            if (reported == null or !samePolicy(asked, reported.?)) try self.add(code_unapplied_control, index);
        }
        const holder = try self.sessionFor(session_id);
        if (holder.settings_updates.getPtr(field(envelope, "in_reply_to"))) |update| {
            update.accepted = true;
            update.response_index = index;
        }
    }

    fn settingsBeforeRun(self: *Machine, index: usize, session: []const u8) !void {
        const holder = self.sessions.get(session) orelse return;
        for (holder.settings_updates.values()) |*update| {
            if (update.accepted and !update.seen) {
                try self.add(code_session_state_mismatch, index);
                update.seen = true;
            }
        }
    }

    fn disclosesMode(self: *const Machine, key: []const u8, mode: []const u8) bool {
        return self.disclosedMode(key, mode);
    }

    fn subscribeGate(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, pending: *Pending) !void {
        if (!memberBool(payload, "subscribe")) return;
        const key = feature_open_subscribe;
        const level = try self.controlDescriptor(index, envelope, key) orelse return;
        if (!affirmative(level)) {
            self.propose(&pending.subscribe, .{
                .rung = rung_capability,
                .key = key,
                .pointer = "/payload/subscribe",
                .code = error_unsupported_feature,
                .reason = reason_unadvertised,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_unavailable_capability,
            });
            return;
        }
        if (std.mem.eql(u8, level, "degraded") and !allowsDegraded(payload, key)) {
            self.propose(&pending.subscribe, .{
                .rung = rung_degradation,
                .key = key,
                .pointer = "/payload/subscribe",
                .code = error_capability_degraded,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_degraded_without_optin,
            });
            return;
        }
        pending.subscribe_served = true;
    }

    fn sessionOpenRequest(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const sources = member(payload, "tool_sources");
        const tools = member(payload, "tools");
        const attaching = sources != null and sources.? == .array and sources.?.array.items.len > 0;
        const providing = tools != null and tools.? == .array and tools.?.array.items.len > 0;

        const pending = try self.arena.allocator().create(Pending);
        pending.* = .{ .session = memberString(payload, "session_id") };
        defer self.submits.put(self.allocator, field(envelope, "id"), pending) catch {};

        try self.subscribeGate(index, envelope, payload, pending);
        try self.reopenGate(index, envelope, payload, pending);
        try self.settingsGate(index, envelope, payload, pending, mode_session_open);
        if (providing) {
            const names = try self.arena.allocator().alloc([]const u8, tools.?.array.items.len);
            for (tools.?.array.items, 0..) |tool, at| names[at] = memberString(tool, "name");
            pending.provided = names;
            pending.tools = tools;
        }
        try self.selectionGate(index, envelope, payload, pending);
        if (attaching) pending.attachments = sources;
        if (member(payload, "message")) |message| {
            try self.submitControls(index, envelope, message, pending);
            try self.deliveryExpectation(index, envelope, message, pending);
        }
        if (!attaching and !providing) return;
        _ = try self.controlDescriptor(index, envelope, feature_tool_sources_attach) orelse return;
        if (attaching) try self.attachExpectations(payload, sources.?, pending);
        if (providing) try self.provideExpectations(payload, tools.?, sources, pending);
        if (pending.attachment != null) pending.limit_refusal = null;
        if (pending.attachment == null and pending.limit_refusal == null and !pending.unjudged) {
            pending.honour = if (attaching) code_undisclosed_attach_limit else code_undisclosed_provide_limit;
        }
    }

    fn attachExpectations(self: *Machine, payload: std.json.Value, sources: std.json.Value, pending: *Pending) !void {
        const key = feature_tool_sources_attach;
        const level = self.features.get(key) orelse "";
        if (!affirmative(level) or !self.disclosesMode(key, "session_open")) {
            self.propose(&pending.attachment, .{
                .rung = rung_capability,
                .key = key,
                .pointer = "/payload/tool_sources",
                .code = error_unsupported_feature,
                .reason = reason_unadvertised,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_unavailable_capability,
            });
            return;
        }
        if (std.mem.eql(u8, level, "degraded") and !allowsDegraded(payload, key)) {
            self.propose(&pending.attachment, .{
                .rung = rung_degradation,
                .key = key,
                .pointer = "/payload/tool_sources",
                .code = error_capability_degraded,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_degraded_without_optin,
            });
            return;
        }
        var defective = false;
        var seen = std.ArrayList([]const u8).empty;
        defer seen.deinit(self.allocator);
        for (sources.array.items, 0..) |attachment, at| {
            const id = memberString(attachment, "id");
            if (listedIn(seen.items, id) or self.declared_sources.get(id) != null) {
                defective = true;
                self.propose(&pending.attachment, .{
                    .rung = rung_unsatisfiable,
                    .key = key,
                    .pointer = try self.pointerAt("/payload/tool_sources", at, "/id"),
                    .code = error_unsupported_feature,
                    .reason = reason_unsatisfiable,
                    .detail_name = "source",
                    .detail_value = id,
                    .diagnostic = code_duplicate_tool_source,
                });
            }
            try seen.append(self.allocator, id);
            if (std.mem.eql(u8, memberString(attachment, "kind"), "remote") and
                !self.disclosesMode(key, "remote"))
            {
                defective = true;
                self.propose(&pending.attachment, .{
                    .rung = rung_unsatisfiable,
                    .key = key,
                    .pointer = try self.pointerAt("/payload/tool_sources", at, "/kind"),
                    .code = error_unsupported_feature,
                    .reason = reason_unsatisfiable,
                    .detail_name = "source",
                    .detail_value = memberString(attachment, "id"),
                    .diagnostic = code_unavailable_capability,
                });
            }
        }
        if (defective) return;
        try self.attachLimitViolation(key, sources, pending);
    }

    fn attachLimitViolation(self: *Machine, key: []const u8, sources: std.json.Value, pending: *Pending) !void {
        const support = self.supports.get(key) orelse return;
        const limits = member(support, "limits") orelse return;
        if (member(limits, "max_sources")) |declared| {
            if (declared == .integer and declared.integer >= 1 and
                sources.array.items.len > @as(usize, @intCast(declared.integer)))
            {
                const at: usize = @intCast(declared.integer);
                self.propose(&pending.limit_refusal, .{
                    .rung = rung_unsatisfiable,
                    .key = key,
                    .pointer = try self.pointerAt("/payload/tool_sources", at, ""),
                    .code = error_unsupported_feature,
                    .reason = reason_unsatisfiable,
                    .detail_name = "source",
                    .detail_value = memberString(sources.array.items[at], "id"),
                    .diagnostic = code_unavailable_capability,
                });
            }
        }
        const transports = member(limits, "transports") orelse return;
        if (transports != .array) return;
        var bounded = false;
        for (transports.array.items) |entry| {
            if (entry == .string and isToolSourceKind(entry.string)) bounded = true;
        }
        if (!bounded) return;
        for (sources.array.items, 0..) |attachment, at| {
            const kind = memberString(attachment, "kind");
            var disclosed = false;
            for (transports.array.items) |entry| {
                if (entry != .string or !isToolSourceKind(entry.string)) continue;
                if (std.mem.eql(u8, entry.string, kind)) disclosed = true;
            }
            if (disclosed) continue;
            self.propose(&pending.limit_refusal, .{
                .rung = rung_unsatisfiable,
                .key = key,
                .pointer = try self.pointerAt("/payload/tool_sources", at, "/kind"),
                .code = error_unsupported_feature,
                .reason = reason_unsatisfiable,
                .detail_name = "source",
                .detail_value = memberString(attachment, "id"),
                .diagnostic = code_unavailable_capability,
            });
        }
    }

    fn pointerAt(self: *Machine, base: []const u8, at: usize, suffix: []const u8) ![]const u8 {
        return std.fmt.allocPrint(self.arena.allocator(), "{s}/{d}{s}", .{ base, at, suffix });
    }

    fn provideExpectations(self: *Machine, payload: std.json.Value, tools: std.json.Value, sources: ?std.json.Value, pending: *Pending) !void {
        const key = feature_tools_provide;
        const level = self.features.get(key) orelse "";
        if (!affirmative(level)) {
            self.propose(&pending.attachment, .{
                .rung = rung_capability,
                .key = key,
                .pointer = "/payload/tools",
                .code = error_unsupported_feature,
                .reason = reason_unadvertised,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_unavailable_capability,
            });
            return;
        }
        if (std.mem.eql(u8, level, "degraded") and !allowsDegraded(payload, key)) {
            self.propose(&pending.attachment, .{
                .rung = rung_degradation,
                .key = key,
                .pointer = "/payload/tools",
                .code = error_capability_degraded,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_degraded_without_optin,
            });
            return;
        }
        const lists = affirmative(self.features.get(feature_tools_list) orelse "");
        var attached = std.ArrayList([]const u8).empty;
        defer attached.deinit(self.allocator);
        if (sources) |listed| {
            if (listed == .array) {
                for (listed.array.items) |attachment| {
                    try attached.append(self.allocator, memberString(attachment, "id"));
                }
            }
        }
        for (tools.array.items, 0..) |tool, at| {
            const owner = memberString(tool, "execution_owner");
            if (self.control_participant.len != 0 and owner.len != 0 and
                !std.mem.eql(u8, owner, self.control_participant))
            {
                self.propose(&pending.attachment, .{
                    .rung = rung_unsatisfiable,
                    .key = key,
                    .pointer = try self.pointerAt("/payload/tools", at, "/execution_owner"),
                    .code = error_unsupported_feature,
                    .reason = reason_unsatisfiable,
                    .detail_name = "tool",
                    .detail_value = memberString(tool, "name"),
                    .diagnostic = code_wrong_tool_owner,
                });
            }
            const source = memberString(tool, "source");
            if (source.len != 0 and self.declared_sources.get(source) == null and
                !listedIn(attached.items, source))
            {
                self.propose(&pending.attachment, .{
                    .rung = rung_unsatisfiable,
                    .key = key,
                    .pointer = try self.pointerAt("/payload/tools", at, "/source"),
                    .code = error_unsupported_feature,
                    .reason = reason_unsatisfiable,
                    .detail_name = "source",
                    .detail_value = source,
                    .diagnostic = code_unmatched_tool_source,
                });
            } else if (source.len == 0 and lists) {
                self.propose(&pending.attachment, .{
                    .rung = rung_unsatisfiable,
                    .key = key,
                    .pointer = try self.pointerAt("/payload/tools", at, "/source"),
                    .code = error_unsupported_feature,
                    .reason = reason_unsatisfiable,
                    .detail_name = "tool",
                    .detail_value = memberString(tool, "name"),
                    .diagnostic = code_unmatched_tool_source,
                });
            }
        }
        try self.provideLimitViolation(key, tools, pending);
        var seen = std.ArrayList([]const u8).empty;
        defer seen.deinit(self.allocator);
        for (tools.array.items, 0..) |tool, at| {
            const name = memberString(tool, "name");
            if (listedIn(seen.items, name) or (self.catalog_known and listedIn(self.catalog.items, name))) {
                self.propose(&pending.attachment, .{
                    .rung = rung_unsatisfiable,
                    .key = key,
                    .pointer = try self.pointerAt("/payload/tools", at, "/name"),
                    .code = error_unsupported_feature,
                    .reason = reason_unsatisfiable,
                    .detail_name = "tool",
                    .detail_value = name,
                    .diagnostic = code_duplicate_tool_name,
                });
            }
            try seen.append(self.allocator, name);
        }
    }

    fn provideLimitViolation(self: *Machine, key: []const u8, tools: std.json.Value, pending: *Pending) !void {
        const support = self.supports.get(key) orelse return;
        const limits = member(support, "limits") orelse return;
        if (member(limits, "max_tools")) |declared| {
            if (declared == .integer and declared.integer >= 1 and
                tools.array.items.len > @as(usize, @intCast(declared.integer)))
            {
                const at: usize = @intCast(declared.integer);
                self.propose(&pending.limit_refusal, .{
                    .rung = rung_unsatisfiable,
                    .key = key,
                    .pointer = try self.pointerAt("/payload/tools", at, ""),
                    .code = error_unsupported_feature,
                    .reason = reason_unsatisfiable,
                    .detail_name = "tool",
                    .detail_value = memberString(tools.array.items[at], "name"),
                    .diagnostic = code_unavailable_capability,
                });
            }
        }
        if (member(limits, "name_pattern")) |pattern| if (pattern == .string) try self.namePatternViolation(key, pattern.string, tools, pending);
        const dialect = memberString(limits, "schema_dialect");
        if (dialect.len == 0) return;
        for (tools.array.items, 0..) |tool, at| {
            const declared = member(tool, "input_schema") orelse continue;
            const stated = memberString(declared, "$schema");
            if (stated.len == 0 or std.mem.eql(u8, stated, dialect)) continue;
            self.propose(&pending.limit_refusal, .{
                .rung = rung_unsatisfiable,
                .key = key,
                .pointer = try self.pointerAt("/payload/tools", at, "/input_schema"),
                .code = error_unsupported_feature,
                .reason = reason_unsatisfiable,
                .detail_name = "tool",
                .detail_value = memberString(tool, "name"),
                .diagnostic = code_unavailable_capability,
            });
        }
    }

    fn namePatternViolation(self: *Machine, key: []const u8, pattern: []const u8, tools: std.json.Value, pending: *Pending) !void {
        const anchored = try std.fmt.allocPrint(self.allocator, "^(?:{s})$", .{pattern});
        defer self.allocator.free(anchored);
        var compiled = try re2.compile(self.allocator, anchored);
        switch (compiled) {
            .invalid => return,
            .unsupported => {
                pending.unjudged = true;
                return;
            },
            .regex => |*regex| {
                defer regex.deinit();
                for (tools.array.items) |tool| {
                    if (try regex.fullMatch(self.allocator, memberString(tool, "name")) == null) {
                        pending.unjudged = true;
                        return;
                    }
                }
                for (tools.array.items, 0..) |tool, at| {
                    const name = memberString(tool, "name");
                    if ((try regex.fullMatch(self.allocator, name)).?) continue;
                    self.propose(&pending.limit_refusal, .{
                        .rung = rung_unsatisfiable,
                        .key = key,
                        .pointer = try self.pointerAt("/payload/tools", at, "/name"),
                        .code = error_unsupported_feature,
                        .reason = reason_unsatisfiable,
                        .detail_name = "tool",
                        .detail_value = name,
                        .diagnostic = code_unavailable_capability,
                    });
                }
            },
        }
    }

    fn checkProvideLimits(self: *Machine, index: usize) !void {
        const support = self.supports.get(feature_tools_provide) orelse return;
        const limits = member(support, "limits") orelse return;
        const pattern = member(limits, "name_pattern") orelse return;
        if (pattern != .string) return;
        var compiled = try re2.compile(self.allocator, pattern.string);
        switch (compiled) {
            .invalid => try self.add(code_undisclosed_provide_limit, index),
            .regex => |*regex| regex.deinit(),
            .unsupported => {},
        }
    }

    const Surface = enum { control, open };

    fn gatedResponse(self: *Machine, index: usize, envelope: std.json.Value, surface: Surface) !void {
        const pending = self.submits.get(field(envelope, "in_reply_to")) orelse return;
        switch (surface) {
            .control => {
                if (pending.control) |expectation| {
                    if (pending.fired) return;
                    pending.fired = true;
                    try self.raise(expectation, index);
                }
            },
            .open => {
                if (pending.attachment) |expectation| try self.raise(expectation, index);
                if (pending.subscribe) |expectation| try self.raise(expectation, index);
                if (pending.reopen) |expectation| try self.raise(expectation, index);
                if (pending.reasoning) |expectation| try self.raise(expectation, index);
                if (pending.compaction) |expectation| try self.raise(expectation, index);
                if (pending.skill_selection) |expectation| try self.raise(expectation, index);
                if (pending.tool_selection) |expectation| try self.raise(expectation, index);
            },
        }
    }

    fn checkResultImages(self: *Machine, index: usize, declared: []const u8, payload: std.json.Value) !void {
        if (self.isRequestType(declared)) return;
        if (self.advertisedKey(feature_content_image)) return;
        const direct = std.mem.eql(u8, declared, "action.call.completed") and carriesImage(member(payload, "result"));
        if (direct or toolResultImage(payload)) try self.add(code_unavailable_capability, index);
    }

    fn modelsRequest(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        try self.gatedRequest(index, envelope, payload, feature_models_list, "/payload");
        if (self.submits.get(field(envelope, "id"))) |query| query.model_query = true;
    }

    fn sessionListRequest(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        try self.gatedRequest(index, envelope, payload, feature_session_list, "/payload");
        if (self.submits.get(field(envelope, "id"))) |query| query.list_limit = unsigned(payload, "limit") orelse session_list_default_limit;
    }

    fn sessionListResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        try self.featureKeys(index, envelope, &.{feature_session_list});
        var limit: ?u64 = null;
        if (self.submits.get(field(envelope, "in_reply_to"))) |query| {
            limit = query.list_limit;
            if (query.control) |expectation| {
                if (expectation.rung == rung_degradation) try self.add(code_degraded_without_optin, index);
            }
        }
        const listed = member(payload, "sessions") orelse return;
        if (listed != .array) return;
        const entries = listed.array.items;
        if (limit) |bound| {
            if (entries.len > bound) try self.add(code_session_list_over_limit, index);
        }
        var seen: std.StringArrayHashMapUnmanaged(void) = .empty;
        for (entries, 0..) |entry, at| {
            const id = memberString(entry, "session_id");
            if (seen.get(id) != null) {
                try self.add(code_duplicate_session_entry, index);
                continue;
            }
            try seen.put(self.arena.allocator(), id, {});
            if (at == 0) continue;
            const previous = entries[at - 1];
            const was = unsigned(previous, "updated_at_ms") orelse 0;
            const now = unsigned(entry, "updated_at_ms") orelse 0;
            if (was < now or (was == now and std.mem.order(u8, memberString(previous, "session_id"), id) == .gt)) {
                try self.add(code_session_list_order, index);
            }
        }
    }

    fn transcriptLoadRequest(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        try self.gatedRequest(index, envelope, payload, feature_transcript_load, "/payload");
        if (self.submits.get(field(envelope, "id"))) |query| {
            query.list_limit = unsigned(payload, "limit") orelse transcript_load_default_limit;
            query.list_cursor = member(payload, "cursor") != null;
        }
    }

    fn transcriptLoadResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        try self.featureKeys(index, envelope, &.{feature_transcript_load});
        const query = self.submits.get(field(envelope, "in_reply_to"));
        if (query) |asked| {
            if (asked.control) |expectation| {
                if (expectation.rung == rung_degradation) try self.add(code_degraded_without_optin, index);
            }
        }
        const listed = member(payload, "entries") orelse return;
        if (listed != .array) return;
        const entries = listed.array.items;
        if (query) |asked| {
            if (asked.list_limit) |bound| {
                if (entries.len > bound) try self.add(code_transcript_over_limit, index);
            }
        }
        var seen: std.StringArrayHashMapUnmanaged(void) = .empty;
        for (entries) |entry| {
            const id = memberString(entry, "entry_id");
            if (seen.get(id) != null) try self.add(code_duplicate_transcript_entry, index);
            try seen.put(self.arena.allocator(), id, {});
        }
        const gap = member(payload, "gap") orelse return;
        const resumed = memberString(gap, "resumed_at");
        const unasked = if (query) |asked| !asked.list_cursor else false;
        const first = if (entries.len > 0) memberString(entries[0], "entry_id") else "";
        if (unasked or !std.mem.eql(u8, resumed, first)) try self.add(code_transcript_gap_mismatch, index);
    }

    fn modelSwitchResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        try self.gatedResponse(index, envelope, .control);
        const request = self.requests.get(field(envelope, "in_reply_to")) orelse return;
        if (!std.mem.eql(u8, request.declared, "session.model.switch.request")) return;
        const session_id = memberString(payload, "session_id");
        if (!std.mem.eql(u8, session_id, memberString(request.payload, "session_id")) or
            (field(envelope, "session_id").len != 0 and !std.mem.eql(u8, field(envelope, "session_id"), session_id)))
        {
            try self.add(code_scope_mismatch, index);
            return;
        }
        const requested = memberString(request.payload, "model_id");
        const selected = memberString(payload, "model_id");
        if (!std.mem.eql(u8, selected, requested)) {
            try self.add(code_unapplied_control, index);
            return;
        }
        if (std.mem.eql(u8, self.features.get(feature_model_switch) orelse "", "degraded") and
            !allowsDegraded(request.payload, feature_model_switch))
        {
            try self.add(code_degraded_without_optin, index);
        }
        if (self.catalogs.get(session_id)) |served| {
            if (served.binds(self.current_capability) and served.ids.get(selected) == null) {
                try self.add(code_model_not_in_catalog, index);
            }
        }
        const holder = try self.sessionFor(session_id);
        if (holder.switches.getPtr(field(envelope, "in_reply_to"))) |observed| {
            observed.accepted = true;
            observed.response_index = index;
        }
        holder.current_model = selected;
        holder.current_known = true;
        holder.mutated = true;
        holder.guard_default = false;
    }

    fn providerAttachResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        try self.gatedResponse(index, envelope, .control);
        const request = self.requests.get(field(envelope, "in_reply_to")) orelse return;
        if (!std.mem.eql(u8, request.declared, "session.provider.attach.request")) return;
        const attachment = member(request.payload, "provider") orelse return;
        const alias = memberString(attachment, "id");
        const session_id = memberString(payload, "session_id");
        if (!std.mem.eql(u8, session_id, memberString(request.payload, "session_id")) or
            (field(envelope, "session_id").len != 0 and !std.mem.eql(u8, field(envelope, "session_id"), session_id)) or
            !std.mem.eql(u8, memberString(payload, "provider_id"), alias))
        {
            try self.add(code_scope_mismatch, index);
            return;
        }
        const asked = self.submits.get(field(envelope, "in_reply_to"));
        const judged = if (asked) |pending| pending.served or pending.control != null else false;
        if (judged and affirmative(self.features.get(feature_providers_attach) orelse "") and !self.disclosedMode(feature_providers_attach, mode_session_live)) {
            try self.add(code_unavailable_capability, index);
        }
        const holder = try self.sessionFor(session_id);
        const binding = ProviderBinding{
            .provider_id = memberString(attachment, "provider_id"),
            .service_id = memberString(attachment, "service_id"),
        };
        if (holder.attached_providers.get(alias)) |earlier| {
            if (!std.mem.eql(u8, earlier.provider_id, binding.provider_id) or
                !std.mem.eql(u8, earlier.service_id, binding.service_id))
            {
                try self.add(code_duplicate_provider, index);
            }
            return;
        }
        if (self.catalogs.get(session_id)) |served| {
            if (served.binds(self.current_capability) and served.providers.get(alias) != null) {
                try self.add(code_duplicate_provider, index);
                return;
            }
        }
        try holder.attached_providers.put(self.allocator, alias, binding);
        if (self.catalogs.get(session_id)) |served| served.known = false;
    }

    fn modelsResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        try self.featureKeys(index, envelope, &.{feature_models_list});
        if (self.submits.get(field(envelope, "in_reply_to"))) |query| {
            if (query.control) |expectation| {
                if (expectation.rung == rung_degradation) try self.add(code_degraded_without_optin, index);
            }
        }

        const listed = member(payload, "models") orelse std.json.Value{ .null = {} };
        var ids: std.StringArrayHashMapUnmanaged(void) = .empty;
        var defaults: usize = 0;
        var duplicate = false;
        if (listed == .array) {
            for (listed.array.items) |model| {
                const id = memberString(model, "id");
                if (ids.get(id) != null) duplicate = true;
                try ids.put(self.arena.allocator(), id, {});
                if (memberBool(model, "default")) defaults += 1;
            }
        }
        if (duplicate) try self.add(code_duplicate_model_id, index);
        if (defaults > 1) try self.add(code_ambiguous_default_model, index);

        var providers: std.StringArrayHashMapUnmanaged(void) = .empty;
        const provider_list = member(payload, "providers") orelse std.json.Value{ .null = {} };
        if (provider_list == .array) {
            for (provider_list.array.items) |provider| {
                const id = memberString(provider, "id");
                if (providers.get(id) != null) try self.add(code_duplicate_provider, index);
                try providers.put(self.arena.allocator(), id, {});
            }
        }
        if (listed == .array) {
            for (listed.array.items) |model| {
                const provider_id = memberString(model, "provider_id");
                if (provider_id.len != 0 and providers.get(provider_id) == null) {
                    if (provider_list == .array and provider_list.array.items.len > 0) try self.add(code_unmatched_provider, index);
                    try providers.put(self.arena.allocator(), provider_id, {});
                }
            }
        }

        const current = memberString(payload, "current_model_id");
        if (current.len != 0 and ids.get(current) == null) {
            try self.add(code_model_not_in_catalog, index);
        }
        if (member(payload, "as_of_model_event")) |position| {
            const switch_id = memberString(position, "switch_request_id");
            const position_run = memberString(position, "run_id");
            if (switch_id.len == 0 and position_run.len != 0) {
                try self.run_positions.append(self.allocator, .{
                    .session = memberString(payload, "session_id"),
                    .run = position_run,
                    .index = index,
                });
            }
            if (switch_id.len != 0) {
                const holder = try self.sessionFor(memberString(payload, "session_id"));
                try holder.model_anchors.append(self.allocator, .{
                    .request = switch_id,
                    .model = current,
                    .index = index,
                });
            }
        }

        const revision = field(envelope, "capability_revision");
        const level = self.features.get(feature_models_list) orelse "";
        const binding = std.mem.eql(u8, level, "native") or std.mem.eql(u8, level, "emulated");
        if (revision.len == 0 or !std.mem.eql(u8, revision, self.current_capability) or self.capabilities_stale) {
            return;
        }
        const session_id = memberString(payload, "session_id");
        if (self.sessions.get(session_id)) |holder| {
            for (holder.attached_providers.keys()) |alias| {
                var present = false;
                if (provider_list == .array) {
                    for (provider_list.array.items) |provider| {
                        if (std.mem.eql(u8, memberString(provider, "id"), alias)) {
                            present = true;
                            break;
                        }
                    }
                }
                if (!present) try self.add(code_unmatched_provider, index);
            }
        }
        const served = try self.arena.allocator().create(ModelCatalog);
        served.* = .{
            .revision = revision,
            .known = true,
            .binding = binding,
            .models = listed,
            .provider_descriptors = member(payload, "providers"),
            .ids = ids,
            .providers = providers,
        };
        if (binding) {
            if (self.catalogs.get(session_id)) |held| {
                if (held.known and held.binding and std.mem.eql(u8, held.revision, revision) and
                    (!sameCatalog(held.models, served.models) or
                        !sameOptionalCatalog(held.provider_descriptors, served.provider_descriptors)))
                {
                    try self.add(code_unannounced_catalog_change, index);
                }
            }
        }
        try self.catalogs.put(self.allocator, session_id, served);
        try self.reconcileUnjudged(session_id, served);
    }

    fn reconcileUnjudged(self: *Machine, session_id: []const u8, served: *ModelCatalog) !void {
        if (!served.binding or served.revision.len == 0) return;
        const holder = try self.sessionFor(session_id);
        var kept: usize = 0;
        for (holder.unjudged.items) |entry| {
            if (!std.mem.eql(u8, entry.revision, served.revision)) {
                holder.unjudged.items[kept] = entry;
                kept += 1;
                continue;
            }
            const listed = served.ids.get(entry.model) != null;
            if (entry.admitted) {
                if (!listed) try self.add(code_model_not_in_catalog, entry.index);
            } else if (listed) {
                if (std.mem.eql(u8, memberString(entry.refusal, "code"), error_model_not_found)) {
                    try self.add(code_model_not_in_catalog, entry.index);
                }
            } else {
                const details = member(entry.refusal, "details") orelse std.json.Value{ .null = {} };
                const requested = memberString(details, "model_id");
                const named = std.mem.eql(u8, memberString(entry.refusal, "code"), error_model_not_found) and
                    std.mem.eql(u8, requested, entry.model);
                if (!named) try self.add(code_model_not_in_catalog, entry.index);
            }
        }
        holder.unjudged.shrinkRetainingCapacity(kept);
    }

    fn checkRefreshAgainstProvided(self: *Machine, index: usize) !void {
        for (self.sessions.values()) |holder| {
            for (holder.provided.items) |name| {
                if (listedIn(self.catalog.items, name)) try self.add(code_duplicate_tool_name, index);
                const tool = holder.provided_tools.get(name) orelse continue;
                const source = memberString(tool, "source");
                if (source.len == 0) continue;
                if (self.declared_sources.get(source) != null) continue;
                if (holder.attached.get(source) != null) continue;
                try self.add(code_unmatched_tool_source, index);
            }
        }
    }

    fn checkSessionCatalog(self: *Machine, index: usize, payload: std.json.Value) !void {
        const holder = self.sessions.get(memberString(payload, "session_id")) orelse return;
        const sources = member(payload, "sources");
        var attached = holder.attached_sources.iterator();
        while (attached.next()) |entry| {
            const listed = sourceWithId(sources, entry.key_ptr.*) orelse {
                try self.add(code_catalog_mismatch, index);
                continue;
            };
            if (!sameSourceDescription(entry.value_ptr.*, listed)) try self.add(code_catalog_mismatch, index);
        }
        const tools = member(payload, "tools");
        for (holder.provided.items) |name| {
            const supplied = holder.provided_tools.get(name) orelse continue;
            const listed = toolNamed(tools, name) orelse {
                try self.add(code_catalog_mismatch, index);
                continue;
            };
            if (!sameProvidedTool(supplied, listed)) try self.add(code_catalog_mismatch, index);
        }
    }

    fn checkAdvertisement(self: *Machine, index: usize, outgoing: Snapshot) !void {
        if (outgoing.revision.len == 0 or outgoing.stale or
            !std.mem.eql(u8, outgoing.revision, self.current_capability)) return;
        if (!std.mem.eql(u8, self.features.get(feature_models_list) orelse "", outgoing.models)) {
            try self.add(code_unannounced_catalog_change, index);
        }
        if (!std.mem.eql(u8, self.features.get(feature_delivery_queue) orelse "", outgoing.queue)) {
            try self.add(code_stale_capability_revision, index);
        }
        const before = outgoing.limits orelse Limits{};
        const after = self.limits orelse Limits{};
        if (!sameBound(before.max_active, after.max_active)) try self.add(code_stale_capability_revision, index);
        if (!sameBound(before.max_queued, after.max_queued)) try self.add(code_stale_capability_revision, index);
    }

    fn absorbSources(self: *Machine, declared: ?std.json.Value) !void {
        const sources = declared orelse return;
        if (sources != .array) return;
        for (sources.array.items) |source| {
            const id = memberString(source, "id");
            if (id.len == 0) continue;
            if (self.declared_sources.get(id) != null) {
                if (self.duplicate_source.len == 0) self.duplicate_source = id;
                continue;
            }
            try self.declared_sources.put(self.allocator, id, source);
        }
    }

    fn checkPublishedSources(self: *Machine, index: usize, payload: std.json.Value) !void {
        if (!publishedSourcesReadable(payload)) return;
        try self.checkRawSources(index, member(payload, "sources"));
        const layers = member(payload, "layers") orelse return;
        if (layers != .object) return;
        var names = std.ArrayList([]const u8).empty;
        defer names.deinit(self.allocator);
        var layer = layers.object.iterator();
        while (layer.next()) |entry| try names.append(self.allocator, entry.key_ptr.*);
        std.mem.sort([]const u8, names.items, {}, lessThanName);
        for (names.items) |name| {
            try self.checkRawSources(index, member(layers.object.get(name).?, "sources"));
        }
    }

    fn checkRawSources(self: *Machine, index: usize, sources: ?std.json.Value) !void {
        const listed = sources orelse return;
        if (listed != .array) return;
        for (listed.array.items) |source| {
            if (source != .object) continue;
            for (attachment_only_members) |held| {
                if (source.object.get(held) == null) continue;
                try self.add(code_attachment_field_in_catalog, index);
            }
        }
    }

    fn collectSources(self: *Machine, payload: std.json.Value) !void {
        self.declared_sources.clearRetainingCapacity();
        self.duplicate_source = "";
        try self.absorbSources(member(payload, "sources"));
        const layers = member(payload, "layers") orelse return;
        if (layers != .object) return;
        var names = std.ArrayList([]const u8).empty;
        defer names.deinit(self.allocator);
        var layer = layers.object.iterator();
        while (layer.next()) |entry| try names.append(self.allocator, entry.key_ptr.*);
        std.mem.sort([]const u8, names.items, {}, lessThanName);
        for (names.items) |name| {
            try self.absorbSources(member(layers.object.get(name).?, "sources"));
        }
    }

    fn duplicateSourceId(sources: ?std.json.Value) []const u8 {
        const listed = sources orelse return "";
        if (listed != .array) return "";
        for (listed.array.items, 0..) |source, at| {
            const id = memberString(source, "id");
            if (id.len == 0) continue;
            for (listed.array.items[0..at]) |earlier| {
                if (std.mem.eql(u8, memberString(earlier, "id"), id)) return id;
            }
        }
        return "";
    }

    fn checkAttachedCollision(self: *Machine, index: usize) !void {
        var ids = std.ArrayList([]const u8).empty;
        defer ids.deinit(self.allocator);
        try ids.appendSlice(self.allocator, self.sessions.keys());
        std.mem.sort([]const u8, ids.items, {}, lessThanName);
        for (ids.items) |id| {
            const holder = self.sessions.get(id).?;
            for (holder.attached.keys()) |attached| {
                if (self.declared_sources.get(attached) != null) {
                    try self.add(code_duplicate_tool_source, index);
                }
            }
        }
    }

    fn checkPublishedUnion(self: *Machine, index: usize, session: []const u8, published: ?std.json.Value, adopt: bool) !void {
        const holder = self.sessions.get(session) orelse return;
        if (holder.attached.count() == 0) return;
        if (duplicateSourceId(published).len != 0) try self.add(code_duplicate_tool_source, index);
        const listed_sources = published orelse std.json.Value{ .null = {} };

        var expected = std.ArrayList([]const u8).empty;
        defer expected.deinit(self.allocator);
        var declared = self.declared_sources.iterator();
        while (declared.next()) |entry| try expected.append(self.allocator, entry.key_ptr.*);
        var attached = holder.attached.iterator();
        while (attached.next()) |entry| {
            if (self.declared_sources.get(entry.key_ptr.*) != null) continue;
            try expected.append(self.allocator, entry.key_ptr.*);
        }
        std.mem.sort([]const u8, expected.items, {}, lessThanName);

        for (expected.items) |id| {
            const stated = holder.attached_sources.get(id);
            const listed = sourceWithId(listed_sources, id) orelse {
                try self.add(code_session_state_mismatch, index);
                continue;
            };
            const held = stated orelse self.declared_sources.get(id) orelse continue;
            const agrees = if (adopt) describesSource(held, listed) else sameSourceDescription(held, listed);
            if (agrees) continue;
            try self.add(code_session_state_mismatch, index);
        }
        for (publishedSources(listed_sources)) |source| {
            const id = memberString(source, "id");
            if (id.len == 0) continue;
            if (self.declared_sources.get(id) != null) continue;
            if (holder.attached.get(id) != null) continue;
            try self.add(code_session_state_mismatch, index);
        }
    }

    fn collectCatalog(self: *Machine, payload: std.json.Value) !bool {
        var published = member(payload, "tools") != null;
        try self.absorbTools(member(payload, "tools"));
        if (member(payload, "layers")) |layers| {
            if (layers == .object) {
                var names = std.ArrayList([]const u8).empty;
                defer names.deinit(self.allocator);
                var layer = layers.object.iterator();
                while (layer.next()) |entry| try names.append(self.allocator, entry.key_ptr.*);
                std.mem.sort([]const u8, names.items, {}, lessThanName);
                for (names.items) |name| {
                    const declared = member(layers.object.get(name).?, "tools");
                    if (declared != null) published = true;
                    try self.absorbTools(declared);
                }
            }
        }
        return published;
    }

    fn absorbTools(self: *Machine, declared: ?std.json.Value) !void {
        const tools = declared orelse return;
        if (tools != .array) return;
        for (tools.array.items) |tool| {
            try self.catalog.append(self.allocator, memberString(tool, "name"));
        }
    }

    fn disclosedMode(self: *const Machine, key: []const u8, mode: []const u8) bool {
        const support = self.supports.get(key) orelse return false;
        const modes = member(support, "modes") orelse return false;
        if (modes != .array) return false;
        for (modes.array.items) |entry| {
            if (entry == .string and std.mem.eql(u8, entry.string, mode)) return true;
        }
        return false;
    }

    fn checkQueueLimits(self: *Machine, index: usize) !void {
        if (!self.queueOffered()) return;
        const limits = self.limits orelse Limits{};
        const queued = limits.max_queued orelse 0;
        if (queued < 1) {
            try self.add(code_undisclosed_queue_limit, index);
            return;
        }
        if (limits.max_active) |active| {
            if (active < queued + 1) try self.add(code_undisclosed_queue_limit, index);
        }
    }

    fn advertisedLevel(self: *const Machine, key: []const u8) ?[]const u8 {
        if (self.current_capability.len == 0 or self.capabilities_stale) return null;
        return self.features.get(key) orelse "unavailable";
    }

    fn queueOffered(self: *const Machine) bool {
        const level = self.advertisedLevel(feature_delivery_queue) orelse return false;
        return affirmative(level);
    }

    const Counts = struct { active: usize = 0, queued: usize = 0, started: usize = 0 };

    fn queueCounts(self: *const Machine, session: []const u8) Counts {
        const holder = self.sessions.get(session) orelse return .{};
        var counts = Counts{};
        for (holder.order.items) |id| {
            const run = self.runs.get(id) orelse continue;
            if (run.terminal) continue;
            counts.active += 1;
            if (run.admitted_queued and !run.started) counts.queued += 1 else counts.started += 1;
        }
        return counts;
    }

    fn exceeds(window: *const Window, counts: Counts, outstanding: usize) bool {
        if (window.max_active) |bound| {
            if (@as(i64, @intCast(counts.active + outstanding + 1)) > bound) return true;
        }
        if (window.max_queued) |bound| {
            if (@as(i64, @intCast(counts.queued + outstanding + 1)) > bound) return true;
        }
        return false;
    }

    fn openWindows(self: *const Machine, session: []const u8, out: *std.ArrayList(*Window)) !void {
        for (self.windows.values()) |window| {
            if (window.closed) continue;
            if (!std.mem.eql(u8, window.session, session)) continue;
            try out.append(self.allocator, window);
        }
    }

    fn refreshQueueWindows(self: *Machine, session: []const u8) !void {
        var open = std.ArrayList(*Window).empty;
        defer open.deinit(self.allocator);
        try self.openWindows(session, &open);
        if (open.items.len == 0) return;
        const counts = self.queueCounts(session);

        var outstanding: usize = 0;
        for (open.items) |window| {
            if (!self.answered(window.request)) outstanding += 1;
        }
        for (open.items) |window| {
            if (counts.active > 0) window.busy_ever = true;
            if (counts.started > 0) window.started_ever = true;
            if (exceeds(window, counts, 0)) window.reached_strict = true;
            var others = outstanding;
            if (!self.answered(window.request)) others -= 1;
            if (exceeds(window, counts, others)) window.reached_loose = true;
        }
    }

    fn answered(self: *const Machine, request: []const u8) bool {
        const found = self.requests.get(request) orelse return false;
        return found.responded;
    }

    fn feature(self: *Machine, index: usize, envelope: std.json.Value, name: []const u8) !void {
        const allocator = self.arena.allocator();
        const keys = [_][]const u8{
            name,
            try std.fmt.allocPrint(allocator, "session.message.{s}", .{name}),
            try std.fmt.allocPrint(allocator, "agent_control.{s}", .{name}),
            try std.fmt.allocPrint(allocator, "action.{s}", .{name}),
        };
        try self.featureKeys(index, envelope, &keys);
    }

    fn settlesUnderPrevious(self: *Machine, envelope: std.json.Value, declared: []const u8, revision: []const u8) bool {
        if (revision.len == 0) return false;
        if (self.isResponseType(declared)) {
            if (self.requests.get(field(envelope, "in_reply_to"))) |asked| return std.mem.eql(u8, asked.settled_under, revision);
        }
        if (!self.capabilities_stale or !std.mem.eql(u8, revision, self.previous_capability)) return false;
        if (listedIn(&settling_events, declared)) return true;
        if (!listedIn(&settling_requests, declared)) return false;
        if (self.requests.getPtr(field(envelope, "id"))) |request| request.settled_under = revision;
        return true;
    }

    fn featureKeys(self: *Machine, index: usize, envelope: std.json.Value, keys: []const []const u8) !void {
        if (self.settling) return self.featureLevel(index, keys);
        if (self.current_capability.len == 0 or self.capabilities_stale) {
            try self.add(code_unavailable_capability, index);
            return;
        }
        if (!std.mem.eql(u8, field(envelope, "capability_revision"), self.current_capability)) {
            try self.add(code_stale_capability_revision, index);
            return;
        }
        try self.featureLevel(index, keys);
    }

    fn featureLevel(self: *Machine, index: usize, keys: []const []const u8) !void {
        for (keys) |key| {
            const level = self.features.get(key) orelse continue;
            if (!affirmative(level)) try self.add(code_unavailable_capability, index);
            return;
        }
        try self.add(code_unavailable_capability, index);
    }

    fn controlDescriptor(self: *Machine, index: usize, envelope: std.json.Value, key: []const u8) !?[]const u8 {
        if (self.current_capability.len == 0 or self.capabilities_stale) {
            try self.add(code_unavailable_capability, index);
            return null;
        }
        if (!std.mem.eql(u8, field(envelope, "capability_revision"), self.current_capability)) {
            try self.add(code_stale_capability_revision, index);
            return null;
        }
        return self.features.get(key) orelse "unavailable";
    }

    fn submitControls(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, pending: *Pending) !void {
        const carried = [_]struct { key: []const u8, member: []const u8 }{
            .{ .key = feature_model_selection, .member = "model_id" },
            .{ .key = feature_instructions, .member = "instructions" },
            .{ .key = feature_tool_selection, .member = "tool_choice" },
            .{ .key = feature_skill_selection, .member = "skill_choice" },
            .{ .key = feature_structured_output, .member = "output_schema" },
        };
        var any = false;
        for (carried) |control| {
            if (member(payload, control.member) != null) any = true;
        }
        if (!any) return;
        pending.controls.present = true;
        pending.controls.mode = self.scopes.get(feature_model_selection) orelse "";

        for (carried) |control| {
            if (member(payload, control.member) == null) continue;
            const level = try self.controlDescriptor(index, envelope, control.key) orelse continue;
            if (!affirmative(level)) {
                self.propose(&pending.control, .{
                    .rung = rung_capability,
                    .key = control.key,
                    .pointer = controlPointer(control.key),
                    .code = error_unsupported_feature,
                    .reason = reason_unadvertised,
                    .detail_name = "feature",
                    .detail_value = control.key,
                    .diagnostic = code_unavailable_capability,
                });
                continue;
            }
            if (std.mem.eql(u8, level, "degraded") and !allowsDegraded(payload, control.key)) {
                self.propose(&pending.control, .{
                    .rung = rung_degradation,
                    .key = control.key,
                    .pointer = controlPointer(control.key),
                    .code = error_capability_degraded,
                    .detail_name = "feature",
                    .detail_value = control.key,
                    .diagnostic = code_degraded_without_optin,
                });
                continue;
            }
            if (std.mem.eql(u8, memberString(payload, "delivery"), "steer")) {
                self.propose(&pending.control, .{ .rung = rung_unsatisfiable, .key = control.key, .pointer = controlPointer(control.key), .code = error_unsupported_feature, .reason = reason_unsatisfiable, .detail_name = "feature", .detail_value = control.key, .diagnostic = code_unsatisfiable_control });
                continue;
            }
            if (std.mem.eql(u8, control.key, feature_tool_selection)) try self.duplicateToolNames(index, pending);
            if (std.mem.eql(u8, control.key, feature_structured_output)) {
                pending.controls.schema = member(payload, "output_schema");
                const support = self.supports.get(control.key);
                if (support) |declared| {
                    const constraints = member(declared, "constraints");
                    if (constraints) |held| pending.controls.fixed_result = member(held, "fixed_result");
                }
            }
            if (try self.unsatisfiable(control.key, payload, pending)) |defect| {
                self.propose(&pending.control, defect);
                continue;
            }
            if (pending.satisfies) try pending.satisfiable.put(self.arena.allocator(), control.key, {});
        }
    }

    fn duplicateNames(self: *Machine, index: usize, declared: ?std.json.Value) !void {
        const tools = declared orelse return;
        if (tools != .array) return;
        var names = std.ArrayList([]const u8).empty;
        defer names.deinit(self.allocator);
        for (tools.array.items) |tool| try names.append(self.allocator, memberString(tool, "name"));
        if (duplicateToolName(names.items) != null) try self.add(code_duplicate_tool_name, index);
    }

    fn duplicateToolNames(self: *Machine, index: usize, pending: *Pending) !void {
        if (self.catalog_ambiguous) return;
        if (!self.catalog_known) return;
        const catalog = try self.sessionCatalog(pending.session, pending.provided);
        if (duplicateToolName(catalog) != null) {
            try self.add(code_duplicate_tool_name, index);
        }
    }

    fn unsatisfiableAs(control: []const u8, pointer: []const u8, name: []const u8, value: []const u8) Expectation {
        return .{
            .rung = rung_unsatisfiable,
            .key = control,
            .pointer = pointer,
            .code = error_unsupported_feature,
            .reason = reason_unsatisfiable,
            .detail_name = if (value.len == 0) "" else name,
            .detail_value = value,
            .diagnostic = code_unsatisfiable_control,
        };
    }

    fn unsatisfiable(self: *Machine, key: []const u8, payload: std.json.Value, pending: *Pending) !?Expectation {
        pending.satisfies = true;
        if (std.mem.eql(u8, key, feature_model_selection)) {
            pending.controls.model_present = true;
            pending.controls.model = memberString(payload, "model_id");
            if (pending.controls.model.len == 0) {
                pending.satisfies = false;
                return Expectation{
                    .rung = rung_unsatisfiable,
                    .key = key,
                    .pointer = "/payload/model_id",
                    .code = error_model_not_found,
                    .detail_name = "model_id",
                    .detail_value = "",
                    .diagnostic = code_unsatisfiable_control,
                };
            }
            const catalog = self.catalogs.get(pending.session);
            if (catalog == null or !catalog.?.binds(self.current_capability)) {
                pending.model_unjudged = true;
                pending.revision = self.current_capability;
            }
            if (catalog) |listed| {
                if (listed.binds(self.current_capability) and listed.ids.get(pending.controls.model) != null) {
                    pending.model_listed = true;
                }
                if (listed.binds(self.current_capability) and listed.ids.get(pending.controls.model) == null) {
                    pending.satisfies = false;
                    return Expectation{
                        .rung = rung_unsatisfiable,
                        .key = key,
                        .pointer = "/payload/model_id",
                        .code = error_model_not_found,
                        .detail_name = "model_id",
                        .detail_value = pending.controls.model,
                        .diagnostic = code_model_not_in_catalog,
                    };
                }
            }
            return null;
        }
        if (std.mem.eql(u8, key, feature_instructions)) return null;
        if (std.mem.eql(u8, key, feature_skill_selection)) {
            const choice = member(payload, "skill_choice") orelse return null;
            const excluded = member(choice, "disallowed") orelse return null;
            const disallowed = stringList(self.arena.allocator(), excluded) catch |err| switch (err) {
                error.NotThePolicy => return null,
                else => return err,
            };
            if (wire.deniedUnexcludable(disallowed, try self.unexcludable(key))) |name| {
                pending.satisfies = false;
                return unsatisfiableAs(key, "/payload/skill_choice/disallowed", "skill", name);
            }
            pending.controls.excluded_skills = disallowed;
            return null;
        }
        if (std.mem.eql(u8, key, feature_tool_selection)) {
            const raw = member(payload, "tool_choice") orelse return null;
            const policy = toolChoicePolicy(self.arena.allocator(), raw) catch {
                pending.satisfies = false;
                return unsatisfiableAs(key, "/payload/tool_choice", "", "");
            };
            const session_catalog = try self.sessionCatalog(pending.session, pending.provided);
            const known = self.catalog_known and duplicateToolName(session_catalog) == null;
            const mandatory = try self.unexcludable(key);
            if (policy.unsatisfiable(session_catalog, known, mandatory)) |defect| {
                pending.satisfies = false;
                const pointer = if (policy.allowed != null) "/payload/tool_choice/allowed" else "/payload/tool_choice/disallowed";
                return unsatisfiableAs(key, pointer, "tool", defect.tool);
            }
            pending.controls.choice = policy;
            pending.controls.catalog = if (mandatory.len == 0) session_catalog else try std.mem.concat(self.arena.allocator(), []const u8, &.{ session_catalog, mandatory });
            pending.controls.catalog_known = known;
            return null;
        }
        if (std.mem.eql(u8, key, feature_structured_output)) {
            const raw = member(payload, "output_schema") orelse return null;
            if (try outputSchemaDefect(self.allocator, raw)) {
                pending.satisfies = false;
                return unsatisfiableAs(key, "/payload/output_schema", "field", "output_schema");
            }
            if (pending.controls.fixed_result) |fixed| {
                if (!try self.conformsToSchema(raw, fixed)) {
                    pending.satisfies = false;
                    return unsatisfiableAs(key, "/payload/output_schema", "field", "output_schema");
                }
            }
            return null;
        }
        pending.satisfies = false;
        return null;
    }

    fn unexcludable(self: *Machine, key: []const u8) ![]const []const u8 {
        const support = self.supports.get(key) orelse return &.{};
        const constraints = member(support, "constraints") orelse return &.{};
        const raw = member(constraints, "unexcludable") orelse return &.{};
        return stringList(self.arena.allocator(), raw) catch |err| switch (err) {
            error.NotThePolicy => &.{},
            else => return err,
        };
    }

    fn sessionCatalog(self: *Machine, session: []const u8, provided: []const []const u8) ![]const []const u8 {
        var names = std.ArrayList([]const u8).empty;
        defer names.deinit(self.allocator);
        try names.appendSlice(self.allocator, self.catalog.items);
        if (self.sessions.get(session)) |holder| {
            try names.appendSlice(self.allocator, holder.provided.items);
        }
        for (provided) |name| {
            if (!listedIn(names.items, name)) try names.append(self.allocator, name);
        }
        return self.arena.allocator().dupe([]const u8, names.items);
    }

    fn raise(self: *Machine, expectation: Expectation, index: usize) !void {
        if (expectation.diagnostic.len == 0) return;
        try self.add(expectation.diagnostic, index);
    }

    fn propose(self: *Machine, slot: *?Expectation, candidate: Expectation) void {
        _ = self;
        const held = slot.* orelse {
            slot.* = candidate;
            return;
        };
        if (outranks(candidate, held)) slot.* = candidate;
    }

    fn retained(pending: *const Pending, out: *[10]Expectation) []const Expectation {
        var at: usize = 0;
        for ([_]?Expectation{ pending.control, pending.attachment, pending.subscribe, pending.reopen, pending.reasoning, pending.compaction, pending.skill_selection, pending.tool_selection, pending.compact_focus, pending.limit_refusal }) |slot| {
            if (slot) |held| {
                out[at] = held;
                at += 1;
            }
        }
        return out[0..at];
    }

    fn deliveryExpectation(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, pending: *Pending) !void {
        const delivery = memberString(payload, "delivery");
        if (delivery.len == 0 or std.mem.eql(u8, delivery, "auto")) return;
        if (!std.mem.eql(u8, delivery, "queue") and !std.mem.eql(u8, delivery, "steer")) {
            const named = try std.fmt.allocPrint(self.arena.allocator(), "delivery.{s}", .{delivery});
            try self.feature(index, envelope, named);
            return;
        }
        const key = try std.fmt.allocPrint(self.arena.allocator(), "session.message.delivery.{s}", .{delivery});
        const level = try self.controlDescriptor(index, envelope, key) orelse return;
        if (!affirmative(level)) {
            self.propose(&pending.control, .{
                .rung = rung_capability,
                .key = key,
                .pointer = "/payload/delivery",
                .code = error_unsupported_feature,
                .reason = reason_unadvertised,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_unavailable_capability,
            });
            return;
        }
        if (std.mem.eql(u8, level, "degraded") and !allowsDegraded(payload, key)) {
            self.propose(&pending.control, .{
                .rung = rung_degradation,
                .key = key,
                .pointer = "/payload/delivery",
                .code = error_capability_degraded,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_degraded_without_optin,
            });
        }
    }

    fn settleSubmitAdmission(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !Controls {
        const pending = self.submits.get(field(envelope, "in_reply_to")) orelse return .{};
        if (pending.control) |expectation| {
            if (!pending.fired) {
                pending.fired = true;
                try self.raise(expectation, index);
            }
            return .{};
        }
        if (pending.compact_focus) |expectation| {
            if (!pending.fired) {
                pending.fired = true;
                try self.raise(expectation, index);
            }
            return .{};
        }
        if (pending.model_unjudged) {
            const holder = try self.sessionFor(pending.session);
            try holder.unjudged.append(self.allocator, .{
                .model = pending.controls.model,
                .revision = pending.revision,
                .admitted = true,
                .index = index,
                .refusal = .{ .null = {} },
            });
        }
        if (pending.controls.model_present and
            !std.mem.eql(u8, memberString(payload, "model_id"), pending.controls.model))
        {
            try self.add(code_unapplied_control, index);
        }
        return pending.controls;
    }

    fn applyModelControl(self: *Machine, holder: *Session, controls: Controls) void {
        _ = self;
        if (std.mem.eql(u8, controls.mode, "run")) {
            holder.expected_default = holder.current_model;
            holder.guard_default = holder.current_known;
            return;
        }
        if (std.mem.eql(u8, controls.mode, "session")) {
            holder.current_model = controls.model;
            holder.current_known = true;
            holder.mutated = true;
        }
    }

    fn recordCallChoice(self: *Machine, payload: std.json.Value, run: *Run) !void {
        const name = memberString(payload, "name");
        const call = memberString(payload, "tool_call_id");
        if (name.len == 0 or call.len == 0) return;
        var excluded = false;
        if (run.controls.present) {
            if (run.controls.choice) |choice| excluded = !permits(choice, name, run.controls.catalog, run.controls.catalog_known);
        }
        if (!excluded) {
            if (self.sessions.get(run.session)) |holder| {
                if (holder.selection) |selection| {
                    if (selection.tool) |raw| {
                        const policy: ?ToolChoice = toolChoicePolicy(self.arena.allocator(), raw) catch |err| switch (err) {
                            error.NotThePolicy => null,
                            else => return err,
                        };
                        if (policy) |choice| excluded = !choice.permits(name);
                    }
                }
            }
        }
        try run.controls.calls.put(self.arena.allocator(), call, excluded);
    }

    fn checkCallSettlement(self: *Machine, index: usize, payload: std.json.Value, run: *Run) !void {
        const entry = run.controls.calls.fetchSwapRemove(memberString(payload, "tool_call_id")) orelse return;
        const failure = member(payload, "error") orelse std.json.Value{ .null = {} };
        const refused = std.mem.eql(u8, memberString(failure, "code"), refused_by_policy);
        if (entry.value != refused) try self.add(code_unapplied_control, index);
    }

    fn sweepExcludedCalls(self: *Machine, index: usize, run: *Run) !void {
        for (run.controls.calls.values()) |excluded| {
            if (excluded) try self.add(code_unapplied_control, index);
        }
    }

    fn conformsToSchema(self: *Machine, schema: std.json.Value, result: std.json.Value) !bool {
        var registry = jsonschema.Registry{ .allocator = self.allocator };
        defer registry.deinit();
        var validator = jsonschema.Validator.init(self.allocator, &registry);
        defer validator.deinit();
        try validator.overrides.put(self.allocator, output_schema_document, schema);
        return try validator.validateSchema(schema, output_schema_document, result) == null;
    }

    fn checkCompletedControls(self: *Machine, index: usize, payload: std.json.Value, run: *Run) !void {
        const controls = run.controls;
        if (!controls.present) return;
        const reported = memberString(payload, "model_id");
        if (reported.len != 0 and controls.model_present and !std.mem.eql(u8, reported, controls.model)) {
            try self.add(code_unapplied_control, index);
        }
        if (controls.schema) |schema| {
            const result = member(payload, "result");
            if (result == null) {
                try self.add(code_unapplied_control, index);
            } else if (!try self.conformsToSchema(schema, result.?)) {
                try self.add(code_unapplied_control, index);
            } else if (controls.fixed_result) |fixed| {
                if (!valueEql(fixed, result.?)) try self.add(code_unapplied_control, index);
            }
        }
    }

    fn settleControlRefusal(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !bool {
        const request = field(envelope, "in_reply_to");
        const pending = self.submits.get(request) orelse return false;
        const raised = member(payload, "error") orelse std.json.Value{ .null = {} };
        if (pending.subscribe_served and refusesSubscribe(raised)) try self.add(code_unhonoured_capability, index);
        if (pending.catalog_query and pending.served) try self.add(code_unhonoured_capability, index);
        if (self.requests.get(request)) |asked| {
            if (std.mem.eql(u8, asked.declared, "session.open.request") and
                openLevelRefusal(memberString(raised, "code"))) return true;
        }
        var slots: [10]Expectation = undefined;
        const held = retained(pending, &slots);
        if (held.len != 0) {
            var speaker = held[0];
            for (held) |candidate| {
                if (conformingRefusal(raised, candidate)) return true;
                if (outranks(candidate, speaker)) speaker = candidate;
            }
            try self.raise(speaker, index);
        }
        if (pending.honour.len != 0) try self.add(pending.honour, index);
        if (pending.control != null or pending.compact_focus != null) return true;
        if (pending.model_query) {
            if (pending.served) try self.add(code_unhonoured_capability, index);
            return true;
        }
        if (pending.model_listed and
            std.mem.eql(u8, memberString(raised, "code"), error_model_not_found))
        {
            try self.add(code_model_not_in_catalog, index);
        }
        if (pending.model_unjudged) {
            const holder = try self.sessionFor(pending.session);
            try holder.unjudged.append(self.allocator, .{
                .model = pending.controls.model,
                .revision = pending.revision,
                .admitted = false,
                .index = index,
                .refusal = raised,
            });
        }
        const named = memberString(member(raised, "details") orelse std.json.Value{ .null = {} }, "feature");
        if (std.mem.eql(u8, memberString(raised, "code"), error_unsupported_feature) and
            named.len != 0 and pending.satisfiable.get(named) != null)
        {
            try self.add(code_unsatisfiable_control, index);
            return true;
        }
        return false;
    }

    fn openSubmitWindow(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, scope: []const u8, own: bool) !void {
        const session = if (scope.len != 0) scope else memberString(payload, "session_id");
        const counts = self.queueCounts(session);
        var open = std.ArrayList(*Window).empty;
        defer open.deinit(self.allocator);
        try self.openWindows(session, &open);

        const window = try self.arena.allocator().create(Window);
        window.* = .{
            .request = field(envelope, "id"),
            .session = session,
            .delivery = memberString(payload, "delivery"),
            .busy_at_request = counts.active > 0,
            .busy_ever = counts.active > 0,
            .started_ever = counts.started > 0,
            .offered = self.queueOffered(),
            .max_active = if (self.limits) |held| held.max_active else null,
            .max_queued = if (self.limits) |held| held.max_queued else null,
            .mutation = member(payload, "model_id") != null and
                std.mem.eql(u8, self.scopes.get(feature_model_selection) orelse "", "session"),
        };
        window.reached_strict = exceeds(window, counts, 0);
        window.reached_loose = exceeds(window, counts, open.items.len);
        try self.windows.put(self.allocator, window.request, window);
        try self.refreshQueueWindows(session);
        if (!own) return;

        const pending = try self.arena.allocator().create(Pending);
        pending.* = .{ .session = session };
        try self.submitControls(index, envelope, payload, pending);
        try self.deliveryExpectation(index, envelope, payload, pending);
        try self.submits.put(self.allocator, window.request, pending);
    }

    fn closeSubmitWindow(self: *Machine, request: []const u8) !void {
        const window = self.windows.get(request) orelse return;
        if (window.closed) return;
        window.closed = true;
        try self.refreshQueueWindows(window.session);
    }

    fn settleQueueRefusal(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const window = self.windows.get(field(envelope, "in_reply_to")) orelse return;
        const raised = memberString(member(payload, "error") orelse std.json.Value{ .null = {} }, "code");
        switch (stateCondition(window)) {
            .busy_session => {
                if (!std.mem.eql(u8, raised, error_run_active)) {
                    try self.add(code_illegal_run_transition, index);
                }
            },
            .queue_limit => {
                if (window.reached_strict) {
                    if (!std.mem.eql(u8, raised, error_run_active)) {
                        try self.add(code_queue_limit_exceeded, index);
                    }
                } else if (std.mem.eql(u8, raised, error_run_active) and !window.reached_loose and
                    !(window.mutation and window.started_ever))
                {
                    try self.add(code_queue_limit_exceeded, index);
                }
            },
            .none => {},
        }
    }

    fn queueOverlap(self: *Machine, index: usize, payload: std.json.Value) !bool {
        const counts = self.queueCounts(memberString(payload, "session_id"));
        if (counts.active == 0) return false;
        if (std.mem.eql(u8, memberString(payload, "admission"), "queued") and self.queueOffered()) return false;
        try self.add(code_illegal_run_transition, index);
        return true;
    }

    fn queueAdmission(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const window = self.windows.get(field(envelope, "in_reply_to"));
        var requested = memberString(payload, "requested_delivery");
        if (window) |open| {
            if (open.delivery.len != 0) requested = open.delivery;
        }
        const queued = std.mem.eql(u8, memberString(payload, "admission"), "queued");
        if (std.mem.eql(u8, requested, "queue") and !queued) {
            try self.add(code_illegal_run_transition, index);
        } else if (std.mem.eql(u8, requested, "auto") and queued and
            window != null and window.?.busy_at_request and
            !std.mem.eql(u8, memberString(payload, "delivery_resolution"), resolution_session_busy))
        {
            try self.add(code_illegal_run_transition, index);
        }
        if (!queued) return;

        const request = field(envelope, "in_reply_to");
        if (!self.queueAlreadyGated(request)) {
            if (self.advertisedLevel(feature_delivery_queue)) |level| {
                if (!affirmative(level)) {
                    try self.add(code_unavailable_capability, index);
                } else if (std.mem.eql(u8, level, "degraded") and !self.optedIntoQueue(request)) {
                    try self.add(code_degraded_without_optin, index);
                }
            }
        }

        const limits = self.limits orelse return;
        const counts = self.queueCounts(memberString(payload, "session_id"));
        if (limits.max_active) |bound| {
            if (@as(i64, @intCast(counts.active + 1)) > bound) {
                try self.add(code_queue_limit_exceeded, index);
                return;
            }
        }
        if (limits.max_queued) |bound| {
            if (@as(i64, @intCast(counts.queued + 1)) > bound) {
                try self.add(code_queue_limit_exceeded, index);
            }
        }
    }

    fn queueAlreadyGated(self: *const Machine, request: []const u8) bool {
        const pending = self.submits.get(request) orelse return false;
        const expectation = pending.control orelse return false;
        return std.mem.eql(u8, expectation.key, feature_delivery_queue);
    }

    fn optedIntoQueue(self: *const Machine, request: []const u8) bool {
        const asked = self.requests.get(request) orelse return false;
        return allowsDegraded(asked.payload, feature_delivery_queue);
    }

    fn checkQueueOrder(self: *Machine, index: usize, envelope: std.json.Value, run: *Run, declared: []const u8) !void {
        if (!run.admitted or member(envelope, "sequence") == null) return;
        if (isTerminal(declared) and !run.started) return;
        const holder = self.sessions.get(run.session) orelse return;
        for (holder.order.items) |id| {
            const earlier = self.runs.get(id) orelse continue;
            if (std.mem.eql(u8, earlier.id, run.id) or earlier.order >= run.order) continue;
            if (!earlier.terminal) {
                try self.add(code_queue_order_violation, index);
                return;
            }
        }
    }

    fn captureWindowStart(self: *const Machine, index: usize, envelope: std.json.Value) usize {
        return self.ids.get(field(envelope, "in_reply_to")) orelse index;
    }

    fn latestMutationBefore(self: *const Machine, session: []const u8, anchor: ?*Run, window: usize) ?*Run {
        var latest: ?*Run = null;
        for (self.runs.values()) |run| {
            if (!std.mem.eql(u8, run.session, session)) continue;
            if (anchor != null and run == anchor.?) continue;
            if (!run.started or run.started_at > window) continue;
            if (mutationModel(run) == null) continue;
            if (anchor) |held| {
                if (run.started_at <= held.started_at) continue;
            }
            if (latest == null or run.started_at > latest.?.started_at) latest = run;
        }
        return latest;
    }

    fn checkCaptureModel(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, holder: *Session) !void {
        const session_id = memberString(payload, "session_id");
        const reported = memberString(payload, "current_model_id");
        const window = self.captureWindowStart(index, envelope);
        const position = member(member(payload, "as_of") orelse std.json.Value{ .null = {} }, "model_run_sequence") orelse {
            if (self.latestMutationBefore(session_id, null, window)) |latest| {
                if (!std.mem.eql(u8, mutationModel(latest).?, reported)) try self.add(code_premature_session_mutation, index);
            }
            return;
        };
        const run_id = memberString(position, "run_id");
        const sequence = unsigned(position, "sequence") orelse 0;
        if (run_id.len == 0 and sequence == 0) {
            if (self.latestMutationBefore(session_id, null, window) != null) {
                try self.add(code_session_state_mismatch, index);
                return;
            }
            if (holder.opening_known and !std.mem.eql(u8, reported, holder.opening_model)) try self.add(code_premature_session_mutation, index);
            return;
        }
        const run = self.runs.get(run_id) orelse {
            try self.add(code_session_state_mismatch, index);
            return;
        };
        if (!std.mem.eql(u8, run.session, session_id)) {
            try self.add(code_session_state_mismatch, index);
            return;
        }
        if (run.started and run.start_sequence != sequence) {
            try self.add(code_session_state_mismatch, index);
            return;
        }
        if (!run.started) {
            try self.model_claims.append(self.allocator, .{ .session = session_id, .run = run_id, .sequence = sequence, .model = reported, .index = index });
            return;
        }
        const model = mutationModel(run) orelse {
            try self.add(code_session_state_mismatch, index);
            return;
        };
        if (self.latestMutationBefore(session_id, run, window) != null) {
            try self.add(code_session_state_mismatch, index);
            return;
        }
        if (!std.mem.eql(u8, reported, model)) try self.add(code_premature_session_mutation, index);
    }

    fn reconcileModelClaims(self: *Machine, run: *Run) !void {
        for (self.model_claims.items) |*claim| {
            if (claim.done or !std.mem.eql(u8, claim.run, run.id) or run.start_sequence != claim.sequence) continue;
            claim.done = true;
            const model = mutationModel(run) orelse {
                try self.add(code_session_state_mismatch, claim.index);
                continue;
            };
            if (!std.mem.eql(u8, model, claim.model)) try self.add(code_premature_session_mutation, claim.index);
        }
    }

    fn authEnvelope(self: *Machine, index: usize, envelope: std.json.Value, declared: []const u8, payload: std.json.Value) !void {
        const flow_id = memberString(payload, "flow_id");
        if (std.mem.eql(u8, declared, "auth.login.start.response")) {
            const asked = self.requests.get(field(envelope, "in_reply_to")) orelse return;
            if (!std.mem.eql(u8, asked.declared, "auth.login.start.request")) return;
            if (self.auth_flows.contains(flow_id)) {
                try self.add(code_auth_flow_order, index);
                return;
            }
            const flow = try self.arena.allocator().create(AuthFlow);
            flow.* = .{ .provider = memberString(asked.payload, "provider_id"), .index = index };
            try self.auth_flows.put(self.allocator, flow_id, flow);
            return;
        }
        if (std.mem.eql(u8, declared, "auth.login.cancel.response")) {
            const asked = self.requests.get(field(envelope, "in_reply_to")) orelse return;
            if (!std.mem.eql(u8, asked.declared, "auth.login.cancel.request")) return;
            if (!std.mem.eql(u8, flow_id, memberString(asked.payload, "flow_id"))) try self.add(code_scope_mismatch, index);
            return;
        }
        const event = std.mem.eql(u8, declared, "auth.login.event");
        const completed = std.mem.eql(u8, declared, "auth.login.completed");
        if (!event and !completed and !std.mem.eql(u8, declared, "auth.login.cancel.request")) return;
        const flow = self.auth_flows.get(flow_id) orelse {
            try self.add(code_auth_flow_order, index);
            return;
        };
        if (flow.terminal) {
            try self.add(code_event_after_terminal, index);
            return;
        }
        if (!event and !completed) return;
        if (unsigned(envelope, "sequence")) |sequence| {
            if (sequence < flow.next) try self.add(code_sequence_regression, index);
            if (sequence > flow.next) try self.add(code_sequence_gap, index);
            flow.next = sequence + 1;
        }
        if (!std.mem.eql(u8, memberString(payload, "provider_id"), flow.provider)) try self.add(code_scope_mismatch, index);
        if (completed) flow.terminal = true;
    }

    fn steerTarget(self: *Machine, payload: std.json.Value) struct { run: ?*Run, reason: []const u8 } {
        const target = memberString(payload, "target_run_id");
        const session = memberString(payload, "session_id");
        if (target.len != 0) {
            const run = self.runs.get(target) orelse return .{ .run = null, .reason = "unknown_target" };
            const reason: []const u8 = if (!std.mem.eql(u8, run.session, session)) "cross_session" else if (run.terminal) "terminal" else if (std.mem.eql(u8, run.status, "cancelling")) "not_steerable" else if (run.compaction_run and !run.compaction_continue) "no_model_turn" else if (!run.started) "queued" else "";
            return .{ .run = run, .reason = reason };
        }
        for (self.runs.values()) |run| {
            if (std.mem.eql(u8, run.session, session) and run.started and !run.terminal) return .{ .run = run, .reason = if (std.mem.eql(u8, run.status, "cancelling")) "not_steerable" else if (run.compaction_run and !run.compaction_continue) "no_model_turn" else "" };
        }
        return .{ .run = null, .reason = "no_active_run" };
    }

    fn steerAdmission(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        _ = try self.settleSubmitAdmission(index, envelope, payload);
        const request_id = field(envelope, "in_reply_to");
        if (self.submits.get(request_id)) |pending| {
            if (pending.control != null) return;
        }
        const request = self.requests.get(request_id) orelse return;
        const asked = request.message orelse request.payload;
        if (!std.mem.eql(u8, memberString(asked, "delivery"), "steer") or !std.mem.eql(u8, memberString(payload, "effective_delivery"), "steer")) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        const target = self.steerTarget(asked);
        if (target.reason.len != 0) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        const run = target.run.?;
        if (!std.mem.eql(u8, run.id, memberString(payload, "run_id"))) {
            try self.add(code_scope_mismatch, index);
            return;
        }
        const cursor = member(payload, "target_sequence");
        if (cursor == null or exactInteger(cursor.?) != @as(i128, run.next - 1)) try self.add(code_illegal_run_transition, index);
        if (!std.mem.eql(u8, run.status, memberString(payload, "status"))) try self.add(code_illegal_run_transition, index);
        const id = memberString(payload, "submission_id");
        if (run.steers.contains(id)) {
            try self.add(code_duplicate_steer, index);
            return;
        }
        try run.steers.put(self.arena.allocator(), id, .{ .request = request_id, .messages = member(payload, "message_ids"), .admitted_at = index });
    }

    fn steerRefusal(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const id = field(envelope, "in_reply_to");
        const request = self.requests.get(id) orelse return;
        const asked = request.message orelse request.payload;
        if (!std.mem.eql(u8, memberString(asked, "delivery"), "steer")) return;
        if (self.submits.get(id)) |pending| {
            if (pending.control != null) return;
        }
        const target = self.steerTarget(asked);
        if (target.reason.len == 0) return;
        const err = member(payload, "error") orelse return;
        const details = member(err, "details") orelse std.json.Value{ .null = {} };
        if (!std.mem.eql(u8, memberString(err, "code"), "invalid_steer_target") or !std.mem.eql(u8, memberString(details, "reason"), target.reason)) try self.add(code_illegal_run_transition, index);
    }

    fn steerSettlement(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, run: *Run) !void {
        try self.featureKeys(index, envelope, &.{"session.message.delivery.steer"});
        const track = run.steers.getPtr(memberString(payload, "submission_id")) orelse {
            try self.add(code_unmatched_steer, index);
            return;
        };
        if (track.settled_at != null) {
            try self.add(code_duplicate_steer, index);
            return;
        }
        if (!std.mem.eql(u8, track.request, memberString(payload, "request_id"))) try self.add(code_unmatched_steer, index);
        if (std.mem.eql(u8, field(envelope, "type"), "run.steer.applied")) {
            if (track.messages) |messages| {
                const actual = member(payload, "message_ids") orelse std.json.Value{ .null = {} };
                if (!steerMessagesEqual(messages, actual)) try self.add(code_unmatched_steer, index);
            }
        }
        track.settled_at = index;
        if (member(envelope, "sequence")) |seq| {
            if (exactInteger(seq)) |value| {
                if (value >= 0) track.settled_sequence = @intCast(value);
            }
        }
    }

    fn checkRequiredRuns(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const session_id = memberString(payload, "session_id");
        const window = self.ids.get(field(envelope, "in_reply_to")) orelse index;
        const as_of = member(payload, "as_of");
        var excused: std.StringArrayHashMapUnmanaged(void) = .empty;
        defer excused.deinit(self.allocator);
        var anchored: std.StringArrayHashMapUnmanaged(void) = .empty;
        defer anchored.deinit(self.allocator);
        if (as_of) |capture| {
            if (member(capture, "settled")) |settled| {
                if (settled == .array) for (settled.array.items) |entry| try excused.put(self.allocator, memberString(entry, "run_id"), {});
            }
            var claimed: std.ArrayList([]const u8) = .empty;
            defer claimed.deinit(self.allocator);
            if (member(capture, "admitted_submit_requests")) |anchors| {
                if (anchors == .array) for (anchors.array.items) |anchor| {
                    if (anchor != .string) continue;
                    switch (self.namesSubmitRequest(anchor.string, session_id, "")) {
                        .wrong => {
                            try self.add(code_session_state_mismatch, index);
                            continue;
                        },
                        .pending => try claimed.append(self.allocator, anchor.string),
                        .good => {},
                    }
                    try anchored.put(self.allocator, anchor.string, {});
                };
            }
            if (claimed.items.len != 0) {
                var accounted: std.ArrayList([]const u8) = .empty;
                const arena = self.arena.allocator();
                if (member(payload, "active_runs")) |entries| {
                    if (entries == .array) for (entries.array.items) |entry| try accounted.append(arena, memberString(entry, "run_id"));
                }
                for (excused.keys()) |run_id| try accounted.append(arena, run_id);
                const active = memberString(payload, "active_run_id");
                if (active.len != 0) try accounted.append(arena, active);
                for (claimed.items) |request| {
                    try self.admission_claims.append(self.allocator, .{ .session = session_id, .run = "", .request = request, .accounted = accounted.items, .index = index });
                }
            }
        }
        var required: std.ArrayList(*Run) = .empty;
        defer required.deinit(self.allocator);
        for (self.runs.values()) |run| {
            if (!std.mem.eql(u8, run.session, session_id) or run.terminal) continue;
            if (excused.contains(run.id)) continue;
            if (as_of != null and run.admitted_at > window and !anchored.contains(run.submit_request)) continue;
            try required.append(self.allocator, run);
        }
        const listed = member(payload, "active_runs") orelse {
            if (try self.omissionNeedsEntries(required.items)) try self.add(code_session_state_mismatch, index);
            return;
        };
        if (listed != .array) return;
        for (required.items) |run| {
            const present = for (listed.array.items) |entry| {
                if (std.mem.eql(u8, memberString(entry, "run_id"), run.id)) break true;
            } else false;
            if (!present) try self.add(code_session_state_mismatch, index);
        }
        try self.checkListing(index, payload, listed.array.items, &excused, window);
    }

    fn checkEntryAnchor(self: *Machine, index: usize, session_id: []const u8, entry: std.json.Value, run: *const Run) !void {
        const anchors = member(entry, "admitted_submit_requests") orelse return;
        if (anchors != .array) return;
        for (anchors.array.items) |anchor| {
            if (anchor != .string) continue;
            switch (self.namesSubmitRequest(anchor.string, session_id, run.id)) {
                .wrong => try self.add(code_session_state_mismatch, index),
                .pending => try self.admission_claims.append(self.allocator, .{ .session = session_id, .run = run.id, .request = anchor.string, .index = index }),
                .good => {},
            }
        }
    }

    fn namesSubmitRequest(self: *const Machine, id: []const u8, session_id: []const u8, run_id: []const u8) Admission {
        const request = self.requests.get(id) orelse return .wrong;
        if (!std.mem.eql(u8, request.session, session_id) or !admitsMessages(request)) return .wrong;
        if (self.admittedBy(id)) |run| {
            return if (std.mem.eql(u8, run.session, session_id) and (run_id.len == 0 or std.mem.eql(u8, run.id, run_id))) .good else .wrong;
        }
        return if (request.responded) .wrong else .pending;
    }

    fn admittedBy(self: *const Machine, request: []const u8) ?*Run {
        for (self.runs.values()) |run| {
            for (run.steers.values()) |steer| {
                if (std.mem.eql(u8, steer.request, request)) return run;
            }
            if (std.mem.eql(u8, run.submit_request, request)) return run;
        }
        return null;
    }

    fn judgeAdmissionClaim(self: *Machine, claim: AdmissionClaim) !void {
        const run = self.admittedBy(claim.request) orelse {
            try self.add(code_session_state_mismatch, claim.index);
            return;
        };
        if (!std.mem.eql(u8, run.session, claim.session)) return self.add(code_session_state_mismatch, claim.index);
        if (claim.run.len == 0) {
            if (!listedIn(claim.accounted, run.id)) try self.add(code_session_state_mismatch, claim.index);
            return;
        }
        if (!std.mem.eql(u8, run.id, claim.run)) try self.add(code_session_state_mismatch, claim.index);
    }

    fn checkEntryPending(self: *Machine, index: usize, entry: std.json.Value, run: *Run, position: ?u64) !void {
        const listed = member(entry, "pending_interactions");
        const lists_any = listed != null and listed.? == .array and listed.?.array.items.len != 0;
        if (position == null) {
            if (lists_any) {
                try self.add(code_session_state_mismatch, index);
                try self.checkEntryAcknowledged(index, entry, run, null);
                return;
            }
            var unresolved = InteractionSet.empty;
            defer unresolved.deinit(self.allocator);
            for (run.interactions.keys(), run.interactions.values()) |id, held| {
                if (!held.resolved) try unresolved.put(self.allocator, id, {});
            }
            if (!try self.sameKnown(&unresolved, run, listed)) try self.add(code_session_state_mismatch, index);
            try self.checkEntryAcknowledged(index, entry, run, &unresolved);
            return;
        }
        if (position.? + 1 > run.next) {
            try self.capture_claims.append(self.allocator, .{ .run = run.id, .sequence = position.?, .listed = listed, .index = index });
            try self.checkEntryAcknowledged(index, entry, run, null);
            return;
        }
        var want = try self.pendingAt(run, position.?);
        defer want.deinit(self.allocator);
        if (!try self.sameKnown(&want, run, listed)) try self.add(code_session_state_mismatch, index);
        try self.checkEntryAcknowledged(index, entry, run, &want);
    }

    fn pendingAt(self: *Machine, run: *const Run, sequence: u64) !InteractionSet {
        var out = InteractionSet.empty;
        errdefer out.deinit(self.allocator);
        for (run.interactions.keys(), run.interactions.values()) |id, held| {
            if (held.opened_at > sequence) continue;
            if (held.resolved and (held.resolved_at == 0 or held.resolved_at <= sequence)) continue;
            try out.put(self.allocator, id, {});
        }
        return out;
    }

    fn sameKnown(self: *Machine, want: *const InteractionSet, run: *const Run, listed: ?std.json.Value) !bool {
        var named = InteractionSet.empty;
        defer named.deinit(self.allocator);
        if (listed) |ids| {
            if (ids == .array) for (ids.array.items) |id| {
                if (id != .string) continue;
                if (run.prior_unknown and run.interactions.get(id.string) == null) continue;
                try named.put(self.allocator, id.string, {});
            };
        }
        if (named.count() != want.count()) return false;
        for (want.keys()) |id| {
            if (!named.contains(id)) return false;
        }
        return true;
    }

    fn checkEntryAcknowledged(self: *Machine, index: usize, entry: std.json.Value, run: *const Run, want: ?*const InteractionSet) !void {
        const listed = member(entry, "pending_interactions");
        var acknowledged = InteractionSet.empty;
        defer acknowledged.deinit(self.allocator);
        if (member(entry, "acknowledged_interactions")) |ids| {
            if (ids == .array) for (ids.array.items) |id| {
                if (id != .string) continue;
                try acknowledged.put(self.allocator, id.string, {});
                if (!jsonListHas(listed, id.string)) {
                    try self.add(code_session_state_mismatch, index);
                    continue;
                }
                const held = run.interactions.get(id.string);
                if (held == null or (!held.?.unwitnessed and !held.?.acked)) try self.add(code_session_state_mismatch, index);
            };
        }
        const wanted = want orelse return;
        for (wanted.keys()) |id| {
            const held = run.interactions.get(id) orelse continue;
            if (!held.acked or acknowledged.contains(id)) continue;
            try self.add(code_session_state_mismatch, index);
        }
    }

    fn reconcileCaptureClaims(self: *Machine, run: *Run) !void {
        for (self.capture_claims.items) |*claim| {
            if (claim.done or !std.mem.eql(u8, claim.run, run.id) or self.current_sequence < claim.sequence) continue;
            claim.done = true;
            var want = try self.pendingAt(run, claim.sequence);
            defer want.deinit(self.allocator);
            if (!try self.sameKnown(&want, run, claim.listed)) try self.add(code_session_state_mismatch, claim.index);
        }
    }

    fn reconcileQueueClaims(self: *Machine, run: *Run) !void {
        for (self.queue_claims.items) |*claim| {
            if (claim.done or !std.mem.eql(u8, claim.run, run.id)) continue;
            claim.done = true;
            if (claim.queued) {
                if (claim.sequence >= run.start_sequence) try self.add(code_session_state_mismatch, claim.index);
                continue;
            }
            if (!claim.stated or claim.held == (claim.sequence < run.start_sequence)) continue;
            try self.add(code_session_state_mismatch, claim.index);
        }
    }

    fn checkListing(self: *Machine, index: usize, payload: std.json.Value, entries: []const std.json.Value, settled: *const std.StringArrayHashMapUnmanaged(void), window: usize) !void {
        const session_id = memberString(payload, "session_id");
        var seen: std.StringArrayHashMapUnmanaged(void) = .empty;
        defer seen.deinit(self.allocator);
        var started: []const u8 = "";
        var started_entry: std.json.Value = .{ .null = {} };
        var reservation_listed = false;
        var unresolved = false;
        var leads: usize = 0;
        const led_first = self.led_entries.items.len;
        var last_order: ?usize = null;
        var queue_place: u64 = 0;
        for (entries) |entry| {
            const run_id = memberString(entry, "run_id");
            if (seen.contains(run_id)) {
                try self.add(code_session_state_mismatch, index);
                continue;
            }
            try seen.put(self.allocator, run_id, {});
            if (settled.contains(run_id)) continue;
            const known = self.runs.get(run_id);
            if (known == null or !std.mem.eql(u8, known.?.session, session_id)) {
                if (!self.pendingAnchors(entry, session_id)) {
                    try self.add(code_session_state_mismatch, index);
                    continue;
                }
                const lead_at = self.led_entries.items.len;
                var lead: LedEntry = .{ .entry = entry, .payload = payload, .index = index, .queue_ahead = queue_place };
                var kept = true;
                const lead_status = memberString(entry, "status");
                if (terminalStatus(lead_status)) {
                    try self.add(code_session_state_mismatch, index);
                    kept = false;
                } else if (std.mem.eql(u8, lead_status, "queued") or std.mem.eql(u8, lead_status, "cancelling")) {
                    unresolved = true;
                    lead.classify = true;
                } else {
                    try self.markExecuting(index, reservation_listed, &started, &started_entry, entry);
                    lead.resolved = true;
                    if (member(entry, "queue_position") != null) try self.add(code_session_state_mismatch, index);
                }
                for (member(entry, "admitted_submit_requests").?.array.items) |anchor| {
                    try self.admission_claims.append(self.allocator, .{ .session = session_id, .run = run_id, .request = anchor.string, .index = index, .lead = if (kept) lead_at else null });
                }
                if (kept) try self.led_entries.append(self.allocator, lead);
                leads += 1;
                continue;
            }
            const run = known.?;
            const position = unsigned(entry, "as_of_sequence");
            if (run.terminal and run.terminal_at < window) {
                try self.add(code_session_state_mismatch, index);
                continue;
            }
            if (position != null and run.terminal_sequence != null and position.? >= run.terminal_sequence.?) try self.add(code_session_state_mismatch, index);
            if ((last_order != null and run.order <= last_order.?) or leads > 0) try self.add(code_session_state_mismatch, index);
            last_order = run.order;
            const status = memberString(entry, "status");
            const cancelling = std.mem.eql(u8, status, "cancelling");
            const holds_place = cancelling and if (run.started)
                position != null and position.? < run.start_sequence
            else
                position == null or member(entry, "queue_position") != null;
            const reservation = run.admitted_queued and (std.mem.eql(u8, status, "queued") or holds_place);
            const ended = terminalStatus(status);
            const pending = cancelling and !run.started and position != null;
            if (pending and run.admitted_queued) {
                try self.queue_claims.append(self.allocator, .{ .run = run.id, .queued = false, .sequence = position.?, .stated = true, .held = holds_place, .index = index });
            }
            if (run.admitted_queued and !run.started and !reservation and !ended and !pending) {
                try self.queue_claims.append(self.allocator, .{ .run = run.id, .queued = false, .index = index });
            }
            if (!ended and std.mem.eql(u8, status, "queued") and !run.started and position != null) {
                try self.queue_claims.append(self.allocator, .{ .run = run.id, .queued = true, .sequence = position.?, .index = index });
            }
            if (!ended and reservation) {
                queue_place += 1;
                const stated = unsigned(entry, "queue_position");
                if (stated == null or stated.? != queue_place) try self.add(code_session_state_mismatch, index);
            } else if (!ended and member(entry, "queue_position") != null) {
                try self.add(code_session_state_mismatch, index);
            }
            if (reservation) reservation_listed = true;
            if (!reservation and !ended) try self.markExecuting(index, reservation_listed, &started, &started_entry, entry);
            if (ended) {
                try self.add(code_session_state_mismatch, index);
            } else if (std.mem.eql(u8, status, "queued") and run.started and (position == null or position.? >= run.start_sequence)) {
                try self.add(code_session_state_mismatch, index);
            }
            try self.checkEntryPending(index, entry, run, position);
            try self.checkEntryAnchor(index, session_id, entry, run);
        }
        if (self.led_entries.items.len > led_first) {
            const group = self.led_groups.items.len;
            for (self.led_entries.items[led_first..]) |*lead| {
                lead.group = group;
                lead.executing = started;
            }
            try self.led_groups.append(self.allocator, .{ .first = led_first, .len = self.led_entries.items.len - led_first });
        }
        const active = memberString(payload, "active_run_id");
        if (started.len != 0 and !std.mem.eql(u8, active, started)) try self.add(code_session_state_mismatch, index);
        if (started.len == 0 and !unresolved and entries.len != 0 and active.len != 0) try self.add(code_session_state_mismatch, index);
        try self.listedStatus(index, payload, started, started_entry, reservation_listed and !unresolved);
    }

    fn markExecuting(self: *Machine, index: usize, reservation_listed: bool, started: *[]const u8, started_entry: *std.json.Value, entry: std.json.Value) !void {
        if (reservation_listed) try self.add(code_session_state_mismatch, index);
        if (started.*.len != 0) {
            try self.add(code_session_state_mismatch, index);
            return;
        }
        started.* = memberString(entry, "run_id");
        started_entry.* = entry;
    }

    fn pendingAnchors(self: *const Machine, entry: std.json.Value, session_id: []const u8) bool {
        const anchors = member(entry, "admitted_submit_requests") orelse return false;
        if (anchors != .array or anchors.array.items.len == 0) return false;
        for (anchors.array.items) |anchor| {
            if (anchor != .string or self.namesSubmitRequest(anchor.string, session_id, "") != .pending) return false;
        }
        return true;
    }

    fn admitLedEntries(self: *Machine, run: *Run) !void {
        for (self.admission_claims.items) |*claim| {
            if (claim.done or claim.lead == null or !std.mem.eql(u8, claim.request, run.submit_request)) continue;
            claim.done = true;
            if (!std.mem.eql(u8, claim.run, run.id) or !std.mem.eql(u8, run.session, claim.session)) {
                try self.judgeAdmissionClaim(claim.*);
                continue;
            }
            try self.judgeLedEntry(claim.lead.?, run);
        }
    }

    fn judgeLedEntry(self: *Machine, at: usize, run: *Run) !void {
        const lead = self.led_entries.items[at];
        try self.checkEntryPending(lead.index, lead.entry, run, unsigned(lead.entry, "as_of_sequence"));
        self.led_entries.items[at].run = run.id;
        self.led_entries.items[at].order = run.order;
        if (!lead.classify) {
            if (run.admitted_queued and !run.started) try self.queue_claims.append(self.allocator, .{ .run = run.id, .queued = false, .index = lead.index });
            return;
        }
        const status = memberString(lead.entry, "status");
        var reservation = false;
        if (!run.admitted_queued) {
            if (std.mem.eql(u8, status, "queued")) try self.add(code_session_state_mismatch, lead.index);
        } else if (std.mem.eql(u8, status, "queued")) {
            reservation = true;
        } else if (run.started) {
            const position = unsigned(lead.entry, "as_of_sequence");
            reservation = position != null and position.? < run.start_sequence;
        } else {
            const position = unsigned(lead.entry, "as_of_sequence");
            reservation = position == null or member(lead.entry, "queue_position") != null;
            if (position != null) try self.queue_claims.append(self.allocator, .{ .run = run.id, .queued = false, .sequence = position.?, .stated = true, .held = reservation, .index = lead.index });
        }
        if (!reservation and member(lead.entry, "queue_position") != null) try self.add(code_session_state_mismatch, lead.index);
        self.led_entries.items[at].resolved = true;
        self.led_entries.items[at].reservation = reservation;
        try self.settleLedGroup(lead.group, false);
    }

    fn settleLedGroup(self: *Machine, at: usize, final: bool) !void {
        const group = self.led_groups.items[at];
        const claims = self.led_entries.items[group.first .. group.first + group.len];
        var reservations: u64 = 0;
        for (claims, 0..) |*claim, place| {
            if (!claim.resolved or claim.judged) {
                if (claim.resolved and claim.reservation) reservations += 1;
                continue;
            }
            var unknown: u64 = 0;
            for (claims[0..place]) |ahead| {
                if (!ahead.resolved) unknown += 1;
            }
            if (unknown > 0 and !final) continue;
            claim.judged = true;
            if (claim.reservation) {
                const low = claim.queue_ahead + reservations + 1;
                const stated = unsigned(claim.entry, "queue_position");
                if (stated == null or stated.? < low or stated.? > low + unknown) try self.add(code_session_state_mismatch, claim.index);
                reservations += 1;
            }
        }
        if (group.settled) return;
        if (!final) for (claims) |claim| {
            if (!claim.resolved) return;
        };
        self.led_groups.items[at].settled = true;
        try self.judgeLedListing(claims);
    }

    fn judgeLedListing(self: *Machine, claims: []const LedEntry) !void {
        var previous: ?usize = null;
        for (claims) |claim| {
            if (!claim.resolved or claim.run.len == 0) continue;
            if (previous != null and claim.order <= previous.?) {
                try self.add(code_session_state_mismatch, claim.index);
                continue;
            }
            previous = claim.order;
        }
        var executing = claims[0].executing;
        const state = claims[0].payload;
        var started: ?LedEntry = null;
        for (claims) |claim| {
            if (!claim.classify or !claim.resolved or claim.reservation) continue;
            if (executing.len != 0) {
                try self.add(code_session_state_mismatch, claim.index);
                continue;
            }
            executing = claim.run;
            started = claim;
        }
        if (started) |lead| {
            if (!std.mem.eql(u8, executing, claims[0].executing)) {
                if (!std.mem.eql(u8, memberString(state, "active_run_id"), lead.run)) try self.add(code_session_state_mismatch, lead.index);
                try self.listedStatus(lead.index, state, lead.run, lead.entry, false);
                return;
            }
        }
        if (claims[0].executing.len != 0) return;
        const first = claims[0];
        if (memberString(state, "active_run_id").len != 0) try self.add(code_session_state_mismatch, first.index);
        try self.listedStatus(first.index, state, "", first.entry, true);
    }

    fn listedStatus(self: *Machine, index: usize, payload: std.json.Value, started: []const u8, started_entry: std.json.Value, reservation_listed: bool) !void {
        const session_status = memberString(payload, "status");
        if (started.len != 0) {
            const pending = member(started_entry, "pending_interactions");
            const waiting = std.mem.eql(u8, memberString(started_entry, "status"), "waiting_for_input") or
                (pending != null and pending.? == .array and pending.?.array.items.len != 0);
            const running = std.mem.eql(u8, session_status, "running");
            const asking = std.mem.eql(u8, session_status, "waiting_for_input");
            if ((asking and !waiting) or (running and waiting) or (!running and !asking)) try self.add(code_session_state_mismatch, index);
        } else if (reservation_listed and !std.mem.eql(u8, session_status, "queued")) {
            try self.add(code_session_state_mismatch, index);
        }
    }

    fn omissionNeedsEntries(self: *const Machine, required: []const *Run) !bool {
        if (required.len > 1) return true;
        for (required) |run| {
            if (run.admitted_queued and !run.started) return true;
        }
        if (!self.advertisedKey(feature_delivery_queue)) return false;
        for (required) |run| {
            for (run.interactions.values()) |interaction| {
                if (!interaction.resolved) return true;
            }
        }
        return false;
    }

    fn checkSettledClaims(self: *Machine, index: usize, payload: std.json.Value) !void {
        const session_id = memberString(payload, "session_id");
        const settled = member(member(payload, "as_of") orelse std.json.Value{ .null = {} }, "settled") orelse return;
        if (settled != .array) return;
        var claimed: std.StringArrayHashMapUnmanaged(void) = .empty;
        defer claimed.deinit(self.allocator);
        for (settled.array.items) |entry| {
            const run_id = memberString(entry, "run_id");
            const sequence = unsigned(entry, "sequence") orelse 0;
            if (claimed.contains(run_id)) {
                try self.add(code_session_state_mismatch, index);
                continue;
            }
            try claimed.put(self.allocator, run_id, {});
            const run = self.runs.get(run_id) orelse {
                try self.add(code_session_state_mismatch, index);
                continue;
            };
            if (!std.mem.eql(u8, run.session, session_id)) {
                try self.add(code_session_state_mismatch, index);
                continue;
            }
            if (run.terminal) {
                if (run.terminal_sequence) |terminal_sequence| {
                    if (terminal_sequence != sequence) try self.add(code_session_state_mismatch, index);
                }
                continue;
            }
            try self.settled_claims.append(self.allocator, .{ .run = run_id, .sequence = sequence, .index = index });
        }
        const listed = member(payload, "active_runs") orelse return;
        if (listed != .array) return;
        for (listed.array.items) |entry| {
            if (claimed.contains(memberString(entry, "run_id"))) try self.add(code_session_state_mismatch, index);
        }
    }

    fn steerState(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        try self.steer_snapshots.append(self.allocator, .{ .index = index, .envelope = envelope, .payload = payload });
    }

    fn closeSteerSnapshots(self: *Machine) !void {
        for (self.steer_snapshots.items) |snapshot| {
            const index = snapshot.index;
            const entries = member(snapshot.payload, "active_runs") orelse continue;
            if (entries != .array) continue;
            const position = self.ids.get(field(snapshot.envelope, "in_reply_to")) orelse index;
            for (entries.array.items) |entry| {
                const run = self.runs.get(memberString(entry, "run_id")) orelse continue;
                const held = member(entry, "pending_steers");
                if (run.steers.count() == 0 and (held == null or held.? != .array or held.?.array.items.len == 0)) continue;
                var mismatch = false;
                var cursor: u64 = 0;
                if (member(entry, "as_of_sequence")) |seq| {
                    if (exactInteger(seq)) |value| {
                        if (value >= 0) cursor = @intCast(value);
                    }
                    if (cursor >= run.next) continue;
                } else mismatch = true;
                var listed: std.StringArrayHashMapUnmanaged([]const u8) = .empty;
                defer listed.deinit(self.allocator);
                if (held) |pending| {
                    if (pending == .array) for (pending.array.items) |item| {
                        const id = memberString(item, "submission_id");
                        const request = memberString(item, "request_id");
                        const track = run.steers.get(id);
                        if (listed.contains(id) or track == null or !std.mem.eql(u8, track.?.request, request)) mismatch = true;
                        try listed.put(self.allocator, id, request);
                    };
                }
                for (run.steers.keys(), run.steers.values()) |id, track| {
                    var known = track.unwitnessed;
                    if (member(entry, "admitted_submit_requests")) |anchors| {
                        if (anchors == .array) for (anchors.array.items) |anchor| {
                            if (anchor == .string and std.mem.eql(u8, anchor.string, track.request)) {
                                known = true;
                            }
                        };
                    }
                    if (track.admitted_at < position and !known and (track.settled_at == null or track.settled_at.? >= position)) mismatch = true;
                    const pending = known and (track.settled_at == null or track.settled_sequence > cursor);
                    const actual = listed.get(id);
                    if (pending != (actual != null and std.mem.eql(u8, actual.?, track.request))) mismatch = true;
                }
                if (mismatch) try self.add(code_session_state_mismatch, index);
            }
        }
    }

    fn admit(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        if (!memberBool(payload, "accepted")) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        if (std.mem.eql(u8, memberString(payload, "admission"), "steered")) {
            try self.steerAdmission(index, envelope, payload);
            return;
        }
        if (self.requests.get(field(envelope, "in_reply_to"))) |request| {
            if (std.mem.eql(u8, memberString(request.message orelse request.payload, "delivery"), "steer")) {
                _ = try self.settleSubmitAdmission(index, envelope, payload);
                try self.add(code_illegal_run_transition, index);
                return;
            }
        }
        const run_id = memberString(payload, "run_id");
        if (run_id.len == 0) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        if (!admissionShape(
            memberString(payload, "admission"),
            memberString(payload, "effective_delivery"),
            memberString(payload, "status"),
        )) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        if (self.runs.get(run_id) != null) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        const session_id = memberString(payload, "session_id");
        const holder = try self.sessionFor(session_id);
        const queued = std.mem.eql(u8, memberString(payload, "admission"), "queued");

        const overlap = try self.queueOverlap(index, payload);
        if (!overlap) try self.queueAdmission(index, envelope, payload);
        const controls = try self.settleSubmitAdmission(index, envelope, payload);
        if (controls.present and controls.model_present and !queued) self.applyModelControl(holder, controls);

        const run = try self.arena.allocator().create(Run);
        run.* = .{
            .id = run_id,
            .session = session_id,
            .admitted = true,
            .last_index = index,
            .admitted_at = index,
            .submit_request = field(envelope, "in_reply_to"),
            .admitted_queued = queued,
            .order = holder.order.items.len,
            .admitted_model = memberString(payload, "model_id"),
            .controls = controls,
            .deferred_controls = queued and controls.present and controls.model_present,
            .status = "queued",
        };
        try self.runs.put(self.allocator, run_id, run);
        try holder.order.append(self.allocator, run_id);

        try self.refreshQueueWindows(session_id);
        if (!queued) {
            if (holder.active.len == 0) {
                holder.active = run_id;
            } else if (self.runs.get(holder.active)) |previous| {
                if (previous.terminal) holder.active = run_id;
            } else {
                holder.active = run_id;
            }
        }
        try self.admitLedEntries(run);
    }

    fn compactRequest(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        try self.featureKeys(index, envelope, &.{"session.compact"});
        const session_id = memberString(payload, "session_id");
        if (field(envelope, "session_id").len != 0 and !std.mem.eql(u8, field(envelope, "session_id"), session_id)) {
            try self.add(code_scope_mismatch, index);
        }
        try self.openSubmitWindow(index, envelope, payload, "", false);
        const pending = try self.arena.allocator().create(Pending);
        pending.* = .{ .session = session_id };
        const delivery = memberString(payload, "delivery");
        if (delivery.len == 0 or std.mem.eql(u8, delivery, "auto")) {} else if (std.mem.eql(u8, delivery, "queue")) {
            if (self.advertisedLevel(feature_delivery_queue)) |level| {
                if (!affirmative(level)) self.propose(&pending.control, .{
                    .rung = rung_capability,
                    .key = feature_delivery_queue,
                    .pointer = "/payload/delivery",
                    .code = error_unsupported_feature,
                    .reason = reason_unadvertised,
                    .detail_name = "feature",
                    .detail_value = feature_delivery_queue,
                    .diagnostic = code_unavailable_capability,
                });
            }
        } else {
            const key = try std.fmt.allocPrint(self.arena.allocator(), "session.message.delivery.{s}", .{delivery});
            self.propose(&pending.control, .{
                .rung = rung_capability,
                .key = key,
                .pointer = "/payload/delivery",
                .code = error_unsupported_feature,
                .detail_name = "feature",
                .detail_value = key,
                .diagnostic = code_illegal_run_transition,
            });
        }
        if (member(payload, "focus") != null) {
            if (self.advertisedLevel("session.compact")) |level| {
                if (std.mem.eql(u8, level, "degraded") and !allowsDegraded(payload, "session.compact")) {
                    pending.compact_focus = .{
                        .rung = rung_degradation,
                        .key = "session.compact",
                        .pointer = "/payload/focus",
                        .code = error_capability_degraded,
                        .detail_name = "feature",
                        .detail_value = "session.compact",
                        .diagnostic = code_degraded_without_optin,
                    };
                }
            }
        }
        try self.submits.put(self.allocator, field(envelope, "id"), pending);
    }

    fn compactResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const request = self.requests.get(field(envelope, "in_reply_to")) orelse return;
        if (!std.mem.eql(u8, request.declared, "session.compact.request")) return;
        const session_id = memberString(payload, "session_id");
        if (!std.mem.eql(u8, session_id, memberString(request.payload, "session_id"))) {
            try self.add(code_scope_mismatch, index);
        }
        if (field(envelope, "session_id").len != 0 and !std.mem.eql(u8, field(envelope, "session_id"), session_id)) {
            try self.add(code_scope_mismatch, index);
        }
        const payload_run = memberString(payload, "run_id");
        if (field(envelope, "run_id").len != 0 and !std.mem.eql(u8, field(envelope, "run_id"), payload_run)) {
            try self.add(code_scope_mismatch, index);
        }
        const asked = memberString(request.payload, "delivery");
        const requested = if (asked.len == 0) "auto" else asked;
        if (!std.mem.eql(u8, memberString(payload, "requested_delivery"), requested)) {
            try self.add(code_scope_mismatch, index);
        }
        if (!std.mem.eql(u8, requested, "auto") and !std.mem.eql(u8, requested, "queue")) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        if (!memberBool(payload, "accepted")) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        const run_id = memberString(payload, "run_id");
        if (run_id.len == 0) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        const admission = memberString(payload, "admission");
        const queued = std.mem.eql(u8, admission, "queued");
        if (!std.mem.eql(u8, admission, "started") and !queued) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        if (!admissionShape(admission, memberString(payload, "effective_delivery"), memberString(payload, "status"))) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        if (self.runs.get(run_id) != null) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        const holder = try self.sessionFor(session_id);
        const overlap = try self.queueOverlap(index, payload);
        if (!overlap) try self.queueAdmission(index, envelope, payload);
        _ = try self.settleSubmitAdmission(index, envelope, payload);
        const run = try self.arena.allocator().create(Run);
        run.* = .{
            .id = run_id,
            .session = session_id,
            .admitted = true,
            .last_index = index,
            .admitted_at = index,
            .submit_request = field(envelope, "in_reply_to"),
            .admitted_queued = queued,
            .order = holder.order.items.len,
            .status = "queued",
            .compaction_run = true,
            .compaction_continue = memberBool(request.payload, "continue"),
        };
        try self.runs.put(self.allocator, run_id, run);
        try holder.order.append(self.allocator, run_id);
        try self.refreshQueueWindows(session_id);
        if (!queued) {
            if (holder.active.len == 0) {
                holder.active = run_id;
            } else if (self.runs.get(holder.active)) |previous| {
                if (previous.terminal) holder.active = run_id;
            } else {
                holder.active = run_id;
            }
        }
    }

    fn compactionOpening(self: *Machine, index: usize, declared: []const u8, run: *Run) !void {
        if (!run.compaction_run or !run.started or run.compaction_opened) return;
        if (std.mem.eql(u8, declared, "run.started") or std.mem.eql(u8, declared, "run.compaction.started")) return;
        if (isTerminal(declared)) return;
        try self.add(code_compaction_run_mismatch, index);
    }

    fn compactionEvent(self: *Machine, index: usize, declared: []const u8, payload: std.json.Value, run: *Run) !void {
        const id = memberString(payload, "compaction_id");
        if (std.mem.eql(u8, declared, "run.compaction.started")) {
            if (run.compaction_run != std.mem.eql(u8, memberString(payload, "reason"), "requested")) {
                try self.add(code_compaction_run_mismatch, index);
            }
            if (run.open_compaction.len != 0 or run.compactions.get(id) != null) {
                try self.add(code_compaction_unpaired, index);
                return;
            }
            run.open_compaction = id;
            run.compaction_opened = true;
            try run.compactions.put(self.arena.allocator(), id, .{
                .reason = memberString(payload, "reason"),
                .started_at = index,
            });
            return;
        }
        if (std.mem.eql(u8, memberString(payload, "outcome"), "failed") and member(payload, "error") == null) {
            try self.add(code_compaction_failed_without_error, index);
        }
        const track = run.compactions.getPtr(id);
        if (track == null or !std.mem.eql(u8, run.open_compaction, id)) {
            try self.add(code_compaction_ended_without_start, index);
            return;
        }
        track.?.ended_at = index;
        track.?.outcome = memberString(payload, "outcome");
        run.open_compaction = "";
    }

    fn redeliveryHeld(self: *Machine, payload: std.json.Value) !void {
        const held = member(payload, "held") orelse return;
        if (held != .array) return;
        const a = self.arena.allocator();
        var seen: std.StringArrayHashMapUnmanaged(void) = .empty;
        for (held.array.items) |entry| {
            const session = memberString(entry, "session_id");
            const holder = try self.sessionFor(session);
            if (!seen.contains(session)) {
                holder.redelivery_held = .empty;
                try seen.put(a, session, {});
            }
            try holder.redelivery_held.?.append(a, memberString(entry, "run_id"));
        }
    }

    fn redeliveryResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const session = memberString(payload, "session_id");
        const holder = try self.sessionFor(session);
        const recovery = member(payload, "recovery") orelse std.json.Value{ .null = {} };
        const stated = member(recovery, "redelivered_runs");
        const records: []const std.json.Value = if (stated != null and stated.? == .array) stated.?.array.items else &.{};
        if (!memberBool(recovery, "recovered")) {
            if (records.len > 0) try self.add(code_session_state_mismatch, index);
            return;
        }
        const request = self.requests.get(field(envelope, "in_reply_to"));
        const restarting = records.len > 0 or (if (request) |asked| memberBool(asked.payload, "reopen") else false);
        const carried = if (request) |asked| asked.carries_message else false;
        if (!restarting) return;
        const a = self.arena.allocator();
        var held: std.ArrayList([]const u8) = holder.redelivery_held orelse .empty;
        if (holder.redelivery_held == null) {
            for (holder.order.items) |id| {
                const run = self.runs.get(id) orelse continue;
                if (!run.terminal and !run.started) try held.append(a, id);
            }
        }
        var bad = false;
        if (holder.redelivery_held != null or held.items.len > 0) {
            if (held.items.len != records.len) bad = true;
            for (held.items, 0..) |id, n| {
                if (n >= records.len or !std.mem.eql(u8, memberString(records[n], "previous_run_id"), id)) bad = true;
            }
        }
        var previous: std.StringArrayHashMapUnmanaged(void) = .empty;
        var roots: std.StringArrayHashMapUnmanaged(void) = .empty;
        const listed = member(payload, "active_runs");
        const active: []const std.json.Value = if (listed != null and listed.? == .array) listed.?.array.items else &.{};
        var paired: std.StringArrayHashMapUnmanaged(void) = .empty;
        for (records) |entry| {
            if (!memberBool(entry, "withdrawn")) try paired.put(a, memberString(entry, "run_id"), {});
        }
        var message_runs: usize = 0;
        for (active) |entry| {
            const id = memberString(entry, "run_id");
            if (restarting and !paired.contains(id)) {
                if (carried and !self.runs.contains(id)) {
                    if (holder.redelivery_closed.contains(id) or holder.redelivery_heads.contains(id)) bad = true;
                    message_runs += 1;
                    if (message_runs > 1) bad = true;
                    try holder.redelivery_roots.put(a, id, id);
                    try holder.redelivery_heads.put(a, id, id);
                } else if (std.mem.eql(u8, memberString(entry, "status"), "queued")) {
                    bad = true;
                }
            }
        }
        var last: usize = 0;
        var prior_order: ?usize = null;
        for (records) |entry| {
            const prev = memberString(entry, "previous_run_id");
            const root = memberString(entry, "root_run_id");
            const next = memberString(entry, "run_id");
            if (previous.contains(prev) or roots.contains(root) or holder.redelivery_closed.contains(prev)) bad = true;
            try previous.put(a, prev, {});
            try roots.put(a, root, {});
            var expected = holder.redelivery_roots.get(prev);
            if (holder.redelivery_heads.get(root)) |head| {
                if (!std.mem.eql(u8, head, prev)) bad = true;
            }
            if (self.runs.get(prev)) |run| {
                if (prior_order) |order| {
                    if (run.order <= order) bad = true;
                }
                prior_order = run.order;
                if (!std.mem.eql(u8, run.session, session) or run.started) bad = true;
                if (expected == null and !run.recovered) expected = prev;
            }
            if (expected) |known| {
                if (!std.mem.eql(u8, root, known)) bad = true;
            }
            var position: usize = 0;
            for (active, 0..) |run, n| {
                const id = memberString(run, "run_id");
                if (std.mem.eql(u8, id, prev) or std.mem.eql(u8, id, root)) bad = true;
                if (std.mem.eql(u8, id, next) and std.mem.eql(u8, memberString(run, "status"), "queued")) position = n + 1;
            }
            if (!memberBool(entry, "withdrawn")) {
                if (self.runs.contains(next) or holder.redelivery_closed.contains(next) or holder.redelivery_heads.contains(next) or position == 0 or position <= last) bad = true;
                last = position;
            }
        }
        for (records) |entry| {
            if (previous.contains(memberString(entry, "root_run_id")) and !std.mem.eql(u8, memberString(entry, "root_run_id"), memberString(entry, "previous_run_id"))) bad = true;
        }
        if (bad) try self.add(code_session_state_mismatch, index);
        for (held.items) |id| {
            if (self.runs.get(id)) |run| {
                if (!run.started) {
                    run.terminal = true;
                    run.terminal_at = index;
                }
            }
        }
        for (records) |entry| {
            try holder.redelivery_closed.put(a, memberString(entry, "previous_run_id"), {});
            try holder.redelivery_heads.put(a, memberString(entry, "root_run_id"), memberString(entry, "run_id"));
            if (!memberBool(entry, "withdrawn")) {
                try holder.redelivery_roots.put(a, memberString(entry, "run_id"), memberString(entry, "root_run_id"));
            }
        }
        holder.redelivery_held = null;
    }

    fn openResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const session_id = memberString(payload, "session_id");
        try self.redeliveryResponse(index, envelope, payload);
        try self.gatedResponse(index, envelope, .open);
        try self.checkPublishedSources(index, payload);
        const attachment_refused = if (self.submits.get(field(envelope, "in_reply_to"))) |opened|
            opened.attachment != null
        else
            false;
        {
            const holder = try self.sessionFor(session_id);
            if (self.submits.get(field(envelope, "in_reply_to"))) |opened| {
                if (opened.skill_selection == null and opened.tool_selection == null) {
                    if (!opened.reopening) {
                        holder.selection = opened.selection;
                    } else if (holder.selection == null) {
                        holder.selection = SessionSelection.from(payload);
                    }
                    if (!holder.selection.?.matches(payload)) try self.add(code_session_state_mismatch, index);
                }

                if (opened.attachment == null) {
                    for (opened.provided) |name| {
                        if (listedIn(holder.provided.items, name)) continue;
                        try holder.provided.append(self.allocator, name);
                    }
                    if (opened.tools) |listed| {
                        for (listed.array.items) |tool| {
                            const provided_name = memberString(tool, "name");
                            try holder.provided_tools.put(self.arena.allocator(), provided_name, tool);
                            try holder.provided_owners.put(
                                self.arena.allocator(),
                                memberString(tool, "name"),
                                memberString(tool, "execution_owner"),
                            );
                        }
                    }
                    if (opened.attachments) |listed| {
                        if (listed == .array) {
                            for (listed.array.items) |attachment| {
                                const id = memberString(attachment, "id");
                                if (id.len != 0) try holder.attached.put(self.allocator, id, {});
                                if (id.len != 0) try holder.attached_sources.put(self.arena.allocator(), id, attachment);
                            }
                        }
                    }
                }
            }
            if (!attachment_refused) {
                if (member(payload, "sources")) |published| {
                    var adopted = holder.attached_sources.iterator();
                    while (adopted.next()) |entry| {
                        if (sourceWithId(published, entry.key_ptr.*)) |described| {
                            if (describesSource(entry.value_ptr.*, described)) entry.value_ptr.* = described;
                        }
                    }
                }
            }
            const reported = memberString(payload, "current_model_id");
            try self.checkCaptureModel(index, envelope, payload, holder);
            if (reported.len != 0) {
                holder.current_model = reported;
                holder.current_known = true;
                noteOpening(holder, reported);
            }
        }
        if (member(payload, "recovery")) |recovery| {
            const gap = std.mem.eql(u8, memberString(recovery, "reason"), "replay_gap");
            if (gap and memberString(recovery, "resume_cursor").len == 0) try self.add(code_undeclared_replay_gap, index);
            if (memberBool(recovery, "recovered")) {
                const created = try self.arena.allocator().create(Recovery);
                created.* = .{
                    .run = memberString(recovery, "previous_run_id"),
                    .gap = gap,
                    .open_index = index,
                };
                const cursor = memberString(recovery, "resume_cursor");
                if (cursor.len != 0) {
                    if (resumeCursor(cursor)) |parsed| {
                        created.cursor = parsed;
                        created.cursor_set = true;
                    } else try self.add(code_undeclared_replay_gap, index);
                }
                try self.recoveries.put(self.allocator, session_id, created);
                try self.bootstrapRecoveredRuns(index, session_id, payload);
            }
        }
        if (!attachment_refused) try self.checkPublishedUnion(index, session_id, member(payload, "sources"), true);
        try self.compoundOpen(index, envelope, payload, session_id);
        try self.applyStateDocument(index, envelope, payload);
        try self.checkSettledClaims(index, payload);
        try self.checkRequiredRuns(index, envelope, payload);
    }

    fn compoundOpen(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, session_id: []const u8) !void {
        const request = self.requests.getPtr(field(envelope, "in_reply_to")) orelse return;
        if (!request.carries_message) return;
        if (request.session.len == 0) request.session = session_id;
        if (self.submits.get(field(envelope, "in_reply_to"))) |held| {
            if (!std.mem.eql(u8, held.session, session_id)) {
                held.session = session_id;
                if (self.windows.get(field(envelope, "in_reply_to"))) |window| window.session = session_id;
                try self.refreshQueueWindows(session_id);
            }
        }

        const listed = member(payload, "active_runs") orelse return;
        if (listed != .array) return;
        var found: ?std.json.Value = null;
        var count: usize = 0;
        for (listed.array.items) |entry| {
            if (self.runs.get(memberString(entry, "run_id")) != null) continue;
            found = entry;
            count += 1;
        }
        if (count != 1) return;
        const entry = found.?;
        const status = memberString(entry, "status");

        var synthesized: std.json.ObjectMap = .empty;
        const allocator = self.arena.allocator();
        try synthesized.put(allocator, "session_id", .{ .string = session_id });
        try synthesized.put(allocator, "accepted", .{ .bool = true });
        try synthesized.put(allocator, "run_id", .{ .string = memberString(entry, "run_id") });
        try synthesized.put(allocator, "status", .{ .string = status });
        try synthesized.put(allocator, "admission", .{ .string = admissionFor(status) });
        try synthesized.put(allocator, "effective_delivery", .{ .string = effectiveFor(status) });
        if (self.requests.get(field(envelope, "in_reply_to"))) |asked| {
            if (asked.message) |message| {
                const delivery = memberString(message, "delivery");
                if (delivery.len != 0) try synthesized.put(allocator, "requested_delivery", .{ .string = delivery });
            }
        }
        var selected: []const u8 = "";
        if (self.requests.get(field(envelope, "in_reply_to"))) |asked| {
            if (asked.message) |message| selected = memberString(message, "model_id");
        }
        const attributed = if (selected.len != 0) selected else memberString(payload, "current_model_id");
        if (attributed.len != 0) try synthesized.put(allocator, "model_id", .{ .string = attributed });
        try self.admit(index, envelope, .{ .object = synthesized });
    }

    fn bootstrapRecoveredRuns(self: *Machine, index: usize, session_id: []const u8, payload: std.json.Value) !void {
        const recovery = self.recoveries.get(session_id);
        const holder = try self.sessionFor(session_id);
        var listed: usize = 0;
        if (member(payload, "active_runs")) |entries| {
            if (entries == .array) {
                for (entries.array.items) |entry| {
                    listed += 1;
                    const run_id = memberString(entry, "run_id");
                    if (run_id.len == 0 or self.runs.get(run_id) != null) continue;
                    const status = memberString(entry, "status");
                    const queued = std.mem.eql(u8, status, "queued") or
                        (std.mem.eql(u8, status, "cancelling") and cancellingHoldsItsPlace(entry));
                    try self.introduceRecovered(index, holder, run_id, session_id, .{
                        .queued = queued,
                        .started = !queued,
                        .next = resumeSequence(recovery, run_id, unsigned(entry, "as_of_sequence")),
                        .status = status,
                        .pending = member(entry, "pending_interactions"),
                        .pending_steers = member(entry, "pending_steers"),
                    });
                }
            }
        }
        const active = memberString(payload, "active_run_id");
        if (active.len != 0 and self.runs.get(active) == null) {
            try self.introduceRecovered(index, holder, active, session_id, .{
                .started = true,
                .next = resumeSequence(recovery, active, null),
                .status = "running",
                .prior_unknown = true,
            });
        }
    }

    const Recovered = struct {
        started: bool,
        next: u64,
        status: []const u8,
        queued: bool = false,
        prior_unknown: bool = false,
        pending: ?std.json.Value = null,
        pending_steers: ?std.json.Value = null,
    };

    fn introduceRecovered(self: *Machine, index: usize, holder: *Session, run_id: []const u8, session_id: []const u8, shape: Recovered) !void {
        const run = try self.arena.allocator().create(Run);
        run.* = .{
            .id = run_id,
            .session = session_id,
            .admitted = true,
            .started = shape.started,
            .next = shape.next,
            .last_index = index,
            .admitted_at = index,
            .recovered = true,
            .admitted_queued = shape.queued,
            .order = holder.order.items.len,
            .status = shape.status,
            .prior_unknown = shape.prior_unknown,
        };
        if (shape.pending) |listed| {
            if (listed == .array) {
                for (listed.array.items) |entry| {
                    if (entry != .string) continue;
                    _ = try self.unwitnessedInteraction(run, entry.string);
                }
            }
        }
        if (shape.pending_steers) |pending| {
            if (pending == .array) for (pending.array.items) |entry| {
                try run.steers.put(self.arena.allocator(), memberString(entry, "submission_id"), .{ .request = memberString(entry, "request_id"), .messages = null, .admitted_at = index, .unwitnessed = true });
            };
        }
        try self.runs.put(self.allocator, run_id, run);
        try holder.order.append(self.allocator, run_id);
        try self.refreshQueueWindows(session_id);
    }

    fn applyStateDocument(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const active = memberString(payload, "active_run_id");
        if (active.len != 0 and std.mem.eql(u8, memberString(payload, "status"), "idle")) try self.add(code_session_state_mismatch, index);
        const holder = try self.sessionFor(memberString(payload, "session_id"));
        const previous = holder.active;
        if (previous.len != 0 and !claimsSettled(payload, previous)) {
            if (self.runs.get(previous)) |run| {
                if (!run.terminal and !std.mem.eql(u8, active, previous)) {
                    if (run.started_at <= (self.ids.get(field(envelope, "in_reply_to")) orelse index)) try self.add(code_session_state_mismatch, index);
                    return;
                }
            }
        }
        holder.active = active;
    }

    fn stateDocument(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, updated: bool) !void {
        const session_id = memberString(payload, "session_id");
        {
            const holder = try self.sessionFor(session_id);
            if (holder.selection) |selection| {
                if (!selection.matches(payload)) try self.add(code_session_state_mismatch, index);
            }

            const reported = memberString(payload, "current_model_id");
            try self.checkCaptureModel(index, envelope, payload, holder);
            if (holder.guard_default and !std.mem.eql(u8, reported, holder.expected_default)) {
                try self.add(code_unapplied_control, index);
            }
            if (updated) {
                for (holder.switches.values()) |*observed| {
                    if (std.mem.eql(u8, observed.model, reported)) observed.seen = true;
                }
                const level = memberString(payload, "reasoning_level");
                const policy = member(payload, "compaction_policy");
                for (holder.settings_updates.values()) |*update| {
                    const level_held = update.level.len == 0 or level.len == 0 or std.mem.eql(u8, level, update.level);
                    const policy_held = update.policy == null or policy == null or samePolicy(update.policy.?, policy.?);
                    if (level_held and policy_held) update.seen = true;
                }
            }
            holder.current_model = reported;
            holder.current_known = true;
            noteOpening(holder, reported);
        }
        try self.checkPublishedUnion(index, session_id, member(payload, "sources"), false);
        try self.checkPublishedSources(index, payload);
        try self.recoverFromState(index, session_id, payload);
        try self.applyStateDocument(index, envelope, payload);
        try self.checkSettledClaims(index, payload);
        try self.checkRequiredRuns(index, envelope, payload);
    }

    fn recoverFromState(self: *Machine, index: usize, session_id: []const u8, payload: std.json.Value) !void {
        const recovery = self.recoveries.get(session_id) orelse return;
        if (recovery.state_checked) return;
        recovery.state_checked = true;
        if (recovery.gap and member(payload, "recovery") == null) try self.add(code_undeclared_replay_gap, index);
        if (recovery.gap) return;
        const active = memberString(payload, "active_run_id");
        if (active.len == 0 or self.runs.get(active) != null) return;
        const holder = try self.sessionFor(session_id);
        try self.introduceRecovered(index, holder, active, session_id, .{
            .started = true,
            .next = resumeSequence(recovery, active, null),
            .status = "running",
            .prior_unknown = true,
        });
    }

    fn cancelRequest(self: *Machine, envelope: std.json.Value, payload: std.json.Value) !void {
        const run = self.runs.get(memberString(payload, "run_id")) orelse return;
        if (!run.terminal or std.mem.eql(u8, run.terminal_type, "run.cancelled")) return;
        try self.late_cancels.put(self.allocator, field(envelope, "id"), {});
    }

    fn cancelResponse(self: *Machine, index: usize, in_reply_to: []const u8, payload: std.json.Value) !void {
        if (!memberBool(payload, "accepted")) return;
        const run_id = memberString(payload, "run_id");
        const run = self.runs.get(run_id);
        if (run == null or self.late_cancels.contains(in_reply_to)) {
            try self.add(code_illegal_run_transition, index);
            return;
        }
        if (!run.?.terminal) {
            run.?.cancel_accepted = true;
            run.?.status = "cancelling";
        }
    }

    fn admitTriggered(self: *Machine, index: usize, envelope: std.json.Value, run_id: []const u8) !*Run {
        const session_id = field(envelope, "session_id");
        const holder = try self.sessionFor(session_id);
        for (self.runs.values()) |running| {
            if (!std.mem.eql(u8, running.session, session_id) or !running.started or running.terminal) continue;
            try self.add(code_illegal_run_transition, index);
            break;
        }
        var position = holder.order.items.len;
        for (holder.order.items, 0..) |id, at| {
            const waiting = self.runs.get(id) orelse continue;
            if (waiting.started or waiting.terminal) continue;
            position = at;
            break;
        }
        for (holder.order.items[position..]) |id| {
            if (self.runs.get(id)) |later| later.order += 1;
        }
        const run = try self.arena.allocator().create(Run);
        run.* = .{ .id = run_id, .session = session_id, .admitted = true, .last_index = index, .admitted_at = index, .order = position, .status = "queued" };
        try self.runs.put(self.allocator, run_id, run);
        try holder.order.insert(self.allocator, position, run_id);
        return run;
    }

    fn runEvent(self: *Machine, index: usize, envelope: std.json.Value, declared: []const u8) !void {
        const scoped = member(envelope, "payload") orelse std.json.Value{ .null = {} };
        try self.checkScope(index, envelope, .{ .session = memberString(scoped, "session_id"), .run = memberString(scoped, "run_id") });
        const run_id = field(envelope, "run_id");
        var run = self.runs.get(run_id);
        const triggered = std.mem.eql(u8, declared, "run.started") and member(scoped, "trigger") != null;
        if (triggered and run != null) try self.add(code_illegal_run_transition, index);
        if (triggered and run == null) run = try self.admitTriggered(index, envelope, run_id);
        if (run == null) {
            try self.add(code_illegal_run_transition, index);
            const created = try self.arena.allocator().create(Run);
            created.* = .{ .id = run_id, .session = field(envelope, "session_id") };
            try self.runs.put(self.allocator, run_id, created);
            run = created;
        }
        const state = run.?;
        state.last_index = index;

        const sequence = unsigned(envelope, "sequence");
        for (self.settled_claims.items) |*claim| {
            if (claim.done or !std.mem.eql(u8, claim.run, run_id)) continue;
            claim.done = true;
            if (!isTerminal(declared) or sequence == null or sequence.? != claim.sequence) try self.add(code_session_state_mismatch, claim.index);
        }
        if (self.recoveries.get(state.session)) |recovery| {
            if (!recovery.gap and !recovery.first_replay_seen and std.mem.eql(u8, run_id, recovery.run)) {
                recovery.first_replay_seen = true;
                if (recovery.cursor_set and (sequence == null or sequence.? != recovery.cursor + 1)) {
                    try self.add(code_sequence_gap, index);
                }
            }
        }

        if (sequence) |value| {
            if (value < state.next) {
                try self.add(code_sequence_regression, index);
            } else if (value > state.next) {
                try self.add(code_sequence_gap, index);
            }
            if (value >= state.next) state.next = value + 1;
        }

        if (state.terminal) {
            if (isTerminal(declared)) {
                if (std.mem.eql(u8, declared, "run.cancelled") and !state.cancel_accepted and !state.recovered) {
                    try self.add(code_illegal_run_transition, index);
                }
                try self.add(code_duplicate_run_terminal, index);
            } else {
                try self.add(code_event_after_terminal, index);
            }
            return;
        }
        if (std.mem.eql(u8, declared, "run.steer.applied") or std.mem.eql(u8, declared, "run.steer.dropped")) try self.steerSettlement(index, envelope, member(envelope, "payload") orelse std.json.Value{ .null = {} }, state);
        if (std.mem.eql(u8, declared, "run.compaction.started") or std.mem.eql(u8, declared, "run.compaction.ended")) {
            try self.compactionEvent(index, declared, member(envelope, "payload") orelse std.json.Value{ .null = {} }, state);
        }
        try self.compactionOpening(index, declared, state);
        try self.checkQueueOrder(index, envelope, state, declared);

        if (std.mem.eql(u8, declared, "run.started")) {
            if (state.started) {
                try self.add(code_illegal_run_transition, index);
            } else {
                state.started = true;
                state.status = "running";
                state.started_at = index;
                state.start_sequence = unsigned(envelope, "sequence") orelse 0;
                try self.reconcileModelClaims(state);
                try self.reconcileQueueClaims(state);
                try self.settingsBeforeRun(index, state.session);
                if (triggered) try self.refreshQueueWindows(state.session);
                if (state.admitted_model.len != 0) {
                    const reported = memberString(member(envelope, "payload") orelse std.json.Value{ .null = {} }, "model_id");
                    if (reported.len == 0 and state.controls.model_present) {
                        try self.add(code_unapplied_control, index);
                    } else if (reported.len != 0 and !std.mem.eql(u8, reported, state.admitted_model)) {
                        try self.add(code_unapplied_control, index);
                    }
                }
                if (self.sessions.get(state.session)) |holder| {
                    holder.active = state.id;
                    if (state.deferred_controls) {
                        state.deferred_controls = false;
                        self.applyModelControl(holder, state.controls);
                    }
                }
            }
            return;
        }

        if (!state.started and !preStartSettlement(declared)) {
            try self.add(code_missing_run_started, index);
        }

        if (std.mem.eql(u8, declared, "run.status.updated")) {
            const payload = member(envelope, "payload") orelse std.json.Value{ .null = {} };
            const next_status = memberString(payload, "status");
            if (!legalRunStatusTransition(state.status, next_status)) {
                try self.add(code_illegal_run_transition, index);
            } else {
                state.status = next_status;
            }
        }

        if (runEventFeature(declared)) |name| try self.feature(index, envelope, name);

        const body = member(envelope, "payload") orelse std.json.Value{ .null = {} };
        if (std.mem.eql(u8, declared, "content.delta")) {
            const message = memberString(body, "message_id");
            if (message.len != 0 and state.completed_messages.contains(message)) try self.add(code_content_after_completion, index);
        }
        if (std.mem.eql(u8, declared, "content.completed")) {
            const message = memberString(body, "message_id");
            if (state.completed_messages.contains(message)) try self.add(code_duplicate_message_completion, index);
            try state.completed_messages.put(self.arena.allocator(), message, {});
        }
        if (callStatusOf(declared)) |next| {
            try self.toolTransition(index, body, state, next);
            switch (next) {
                .requested => {
                    try self.recordCallChoice(body, state);
                    try self.checkCallSource(index, body);
                    try self.checkCallOwner(index, body);
                    try self.controlCallRequested(index, body, state);
                },
                .progress => {},
                .started => try self.controlCallEvent(index, envelope, body, state, next),
                .completed, .failed, .cancelled => {
                    try self.controlCallEvent(index, envelope, body, state, next);
                    try self.checkCallSettlement(index, body, state);
                },
            }
        }
        if (interactionOpening(declared)) |kind| try self.interactionRequested(index, body, state, kind);
        if (interactionClosing(declared)) |kind| try self.interactionResolved(index, envelope, body, state, kind);

        if (isTerminal(declared)) {
            if (std.mem.eql(u8, declared, "run.cancelled") and !state.cancel_accepted and !state.recovered) {
                try self.add(code_illegal_run_transition, index);
            }
            if (std.mem.eql(u8, declared, "run.completed")) {
                try self.checkCompletedControls(index, body, state);
            }
            try self.sweepExcludedCalls(index, state);
            for (state.steers.values()) |track| {
                if (track.settled_at == null) {
                    try self.add(code_pending_steer_at_terminal, index);
                    break;
                }
            }
            if (state.open_compaction.len != 0) try self.add(code_compaction_open_at_terminal, index);
            if (state.compaction_run and state.started) {
                if (state.compactions.count() != 1) {
                    try self.add(code_compaction_run_mismatch, index);
                } else if (!state.compaction_continue and std.mem.eql(u8, declared, "run.completed")) {
                    var settled = false;
                    var completed = true;
                    for (state.compactions.values()) |track| {
                        settled = true;
                        if (!std.mem.eql(u8, track.outcome, "completed")) completed = false;
                    }
                    if (settled and completed and !std.mem.eql(u8, memberString(body, "stop_reason"), "compacted")) {
                        try self.add(code_compaction_stop_reason_mismatch, index);
                    }
                }
            }
            try self.checkPendingAtTerminal(index, state);
            state.terminal = true;
            state.terminal_at = index;
            state.terminal_sequence = sequence;
            state.terminal_type = declared;
            if (std.mem.eql(u8, declared, "run.completed")) state.status = "completed";
            if (std.mem.eql(u8, declared, "run.failed")) state.status = "failed";
            if (std.mem.eql(u8, declared, "run.cancelled")) state.status = "cancelled";
            if (self.sessions.get(state.session)) |holder| {
                if (std.mem.eql(u8, holder.active, state.id)) holder.active = "";
            }
            try self.refreshQueueWindows(state.session);
        }
    }

    fn toolTransition(self: *Machine, index: usize, payload: std.json.Value, run: *Run, next: CallStatus) !void {
        const call = memberString(payload, "tool_call_id");
        if (run.tools.getPtr(call)) |track| {
            const source = memberString(payload, "source");
            if (source.len != 0 and !std.mem.eql(u8, source, track.source)) try self.add(code_unmatched_tool_source, index);
            const legal = switch (next) {
                .requested => false,
                .started => track.status == .requested,
                .progress, .completed, .failed => track.status == .started or track.status == .progress,
                .cancelled => !callTerminal(track.status),
            };
            if (!legal) try self.add(code_illegal_tool_transition, index);
            if (track.owner.len != 0 and !std.mem.eql(u8, memberString(payload, "execution_owner"), track.owner)) try self.add(code_scope_mismatch, index);
            track.status = next;
            return;
        }
        if (next != .requested and !run.recovered) try self.add(code_unmatched_tool, index);
        try run.tools.put(self.arena.allocator(), call, .{ .status = next, .source = memberString(payload, "source"), .owner = memberString(payload, "execution_owner") });
    }

    fn controlOwned(self: *const Machine, owner: []const u8) bool {
        return self.control_participant.len != 0 and std.mem.eql(u8, owner, self.control_participant);
    }

    fn controlCallRequested(self: *Machine, index: usize, payload: std.json.Value, run: *Run) !void {
        if (!self.controlOwned(memberString(payload, "execution_owner"))) return;
        const id = memberString(payload, "interaction_id");
        const responder = memberString(payload, "responded_by");
        if (id.len == 0 or responder.len == 0) {
            try self.add(code_illegal_tool_transition, index);
            return;
        }
        try self.participant(index, responder);
        if (self.agent_participant.len != 0 and !std.mem.eql(u8, memberString(payload, "requested_by"), self.agent_participant)) {
            try self.add(code_scope_mismatch, index);
        }
        if (run.interactions.get(id) != null) {
            try self.add(code_duplicate_interaction, index);
            return;
        }
        const opened = try self.arena.allocator().create(Interaction);
        opened.* = .{
            .kind = .tool_call,
            .requested_by = memberString(payload, "requested_by"),
            .responded_by = responder,
            .tool_call = memberString(payload, "tool_call_id"),
            .opened_at = self.current_sequence,
        };
        try run.interactions.put(self.arena.allocator(), id, opened);
        if (run.tools.getPtr(memberString(payload, "tool_call_id"))) |track| track.interaction = id;
    }

    fn controlCallEvent(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, run: *Run, next: CallStatus) !void {
        const held = callInteraction(run, payload) orelse return;
        const id = field(envelope, "id");
        if (held.unwitnessed) {
            if (self.controlOwned(memberString(payload, "execution_owner")) and callTerminal(next)) {
                try self.settleControlCall(held, id);
            }
            return;
        }
        if (held.kind != .tool_call) return;
        switch (next) {
            .started => {
                if (!held.acked and held.accepted_arm == null) {
                    try self.add(code_illegal_tool_transition, index);
                    return;
                }
                try self.checkDerivedRequest(index, payload, held);
            },
            .completed, .failed => {
                const arm: Arm = if (next == .completed) .result else .@"error";
                if (!acceptedAs(held, arm)) {
                    try self.add(code_illegal_tool_transition, index);
                } else {
                    try self.checkDerivedRequest(index, payload, held);
                    try self.checkResolutionPayload(index, payload, held, arm);
                }
                try self.settleControlCall(held, id);
            },
            .cancelled => try self.settleControlCall(held, id),
            .requested, .progress => {},
        }
    }

    fn settleControlCall(self: *Machine, held: *Interaction, id: []const u8) !void {
        held.settled = true;
        held.resolved = true;
        if (held.resolved_at == 0) held.resolved_at = self.current_sequence;
        try held.settlements.put(self.arena.allocator(), id, {});
    }

    fn checkDerivedRequest(self: *Machine, index: usize, payload: std.json.Value, held: *const Interaction) !void {
        if (held.resolve_requests.get(memberString(payload, "request_id")) == null) {
            try self.add(code_unmatched_interaction, index);
        }
    }

    fn checkResolutionPayload(self: *Machine, index: usize, payload: std.json.Value, held: *const Interaction, arm: Arm) !void {
        const stated = if (arm == .result) held.accepted_result else held.accepted_error;
        const carried = member(payload, if (arm == .result) "result" else "error");
        if (!sameStatement(stated, carried)) try self.add(code_resolution_payload_mismatch, index);
    }

    fn unwitnessedInteraction(self: *Machine, run: *Run, id: []const u8) !*Interaction {
        const opened = try self.arena.allocator().create(Interaction);
        opened.* = .{ .unwitnessed = true };
        try run.interactions.put(self.arena.allocator(), id, opened);
        return opened;
    }

    fn callAgreement(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const named = field(envelope, "tool_call_id");
        if (named.len != 0 and !std.mem.eql(u8, named, memberString(payload, "tool_call_id"))) try self.add(code_scope_mismatch, index);
    }

    fn resolveRequest(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const pending = try self.judgeResolve(index, envelope, payload);
        try self.resolves.put(self.allocator, field(envelope, "id"), pending);
    }

    fn judgeResolve(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !PendingResolve {
        var pending = PendingResolve{
            .run = requestRun(envelope, payload),
            .interaction = memberString(payload, "interaction_id"),
            .arm = resolveArm(payload),
        };
        const run = self.runs.get(pending.run);
        const known = if (run) |owner| owner.interactions.get(pending.interaction) else null;
        const held = known orelse {
            if (run) |owner| {
                if (owner.prior_unknown) {
                    _ = try self.unwitnessedInteraction(owner, pending.interaction);
                    pending.judged = false;
                    return pending;
                }
            }
            pending.reason = .unknown_interaction;
            return pending;
        };
        if (held.unwitnessed) {
            pending.judged = false;
            return pending;
        }
        if (held.kind != .tool_call) {
            try self.add(code_unmatched_interaction, index);
            pending.judged = false;
            return pending;
        }
        try held.resolve_requests.put(self.arena.allocator(), field(envelope, "id"), {});
        if (!std.mem.eql(u8, memberString(payload, "tool_call_id"), held.tool_call)) try self.add(code_scope_mismatch, index);
        pending.reason = resolveLadder(payload, held, pending.arm);
        return pending;
    }

    fn resolveResponse(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value) !void {
        const pending = self.resolves.get(field(envelope, "in_reply_to")) orelse return;
        const run = self.runs.get(pending.run);
        const known = if (run) |owner| owner.interactions.get(pending.interaction) else null;
        if (known) |held| {
            if (held.unwitnessed) return;
        }
        if (!pending.judged) return;
        const accepted = memberBool(payload, "accepted");
        const stated = memberString(payload, "reason");
        const held = known orelse {
            if (!std.mem.eql(u8, stated, @tagName(Reason.unknown_interaction))) {
                try self.add(code_unmatched_interaction, index);
            }
            return;
        };
        if (accepted) {
            if (pending.reason) |reason| try self.add(reasonDiagnostic(reason), index);
            try self.acceptResolution(envelope, pending, held);
            return;
        }
        const reason = pending.reason orelse {
            try self.add(code_unmatched_interaction, index);
            return;
        };
        if (!std.mem.eql(u8, stated, @tagName(reason))) {
            try self.add(reasonDiagnostic(reason), index);
            return;
        }
        if (reason == .already_resolved) {
            const details = member(payload, "details") orelse std.json.Value{ .null = {} };
            if (held.settlements.get(memberString(details, "settlement_id")) == null) {
                try self.add(code_unmatched_interaction, index);
            }
        }
    }

    fn acceptResolution(self: *Machine, envelope: std.json.Value, pending: PendingResolve, held: *Interaction) !void {
        const arm = pending.arm orelse return;
        const asked = if (self.requests.get(field(envelope, "in_reply_to"))) |request| request.payload else std.json.Value{ .null = {} };
        switch (arm) {
            .started => held.acked = true,
            .result => {
                held.accepted_arm = .result;
                held.accepted_result = member(asked, "result");
                try held.settlements.put(self.arena.allocator(), field(envelope, "id"), {});
            },
            .@"error" => {
                held.accepted_arm = .@"error";
                held.accepted_error = member(asked, "error");
                try held.settlements.put(self.arena.allocator(), field(envelope, "id"), {});
            },
        }
    }

    fn participant(self: *Machine, index: usize, named: []const u8) !void {
        if (self.initialized and !self.participants.contains(named)) try self.add(code_unknown_participant, index);
    }

    fn interactionRequested(self: *Machine, index: usize, payload: std.json.Value, run: *Run, kind: InteractionKind) !void {
        try self.participant(index, memberString(payload, "requested_by"));
        try self.participant(index, memberString(payload, "responded_by"));
        const id = memberString(payload, "interaction_id");
        if (run.interactions.get(id) != null) try self.add(code_duplicate_interaction, index);
        const opened = try self.arena.allocator().create(Interaction);
        opened.* = .{
            .kind = kind,
            .requested_by = memberString(payload, "requested_by"),
            .responded_by = memberString(payload, "responded_by"),
            .allow_cancel = kind == .input and memberBool(payload, "allow_cancel"),
            .choices = if (kind == .permission) member(payload, "choices") else null,
            .questions = if (kind == .input) member(payload, "questions") else null,
            .tool_call = memberString(payload, "tool_call_id"),
            .opened_at = self.current_sequence,
        };
        try run.interactions.put(self.arena.allocator(), id, opened);
    }

    fn interactionResolved(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, run: *Run, kind: InteractionKind) !void {
        const id = memberString(payload, "interaction_id");
        const held = run.interactions.get(id) orelse blk: {
            if (!run.prior_unknown) {
                try self.add(code_unmatched_interaction, index);
                return;
            }
            break :blk try self.unwitnessedInteraction(run, id);
        };
        if (held.resolved) try self.add(code_duplicate_interaction, index);
        if (held.resolved_at == 0) held.resolved_at = self.current_sequence;
        if (held.unwitnessed) {
            held.resolved = true;
            return;
        }
        if (!sameParticipants(payload, held)) try self.add(code_wrong_interaction_responder, index);
        if (held.kind != kind) try self.add(code_unmatched_interaction, index);
        if (kind == .input and std.mem.eql(u8, memberString(payload, "status"), "submitted")) {
            try self.checkAnswers(index, held.questions, member(payload, "answers"));
        }
        if (kind == .permission and std.mem.eql(u8, memberString(payload, "outcome"), "resolved")) {
            const choice = memberString(payload, "choice_id");
            if (choice.len != 0 and !offersChoice(held.choices, choice)) try self.add(code_unmatched_interaction, index);
        }
        for ([_][]const u8{ field(envelope, "tool_call_id"), memberString(payload, "tool_call_id") }) |named| {
            if (named.len != 0 and !std.mem.eql(u8, named, held.tool_call)) try self.add(code_scope_mismatch, index);
        }
        held.resolved = true;
    }

    fn resolutionRequest(self: *Machine, index: usize, envelope: std.json.Value, payload: std.json.Value, declared: []const u8, kind: InteractionKind) !void {
        const id = memberString(payload, "interaction_id");
        const run = self.runs.get(requestRun(envelope, payload));
        const known = if (run) |owner| owner.interactions.get(id) else null;
        const held = known orelse {
            if (run) |owner| {
                if (owner.prior_unknown) {
                    _ = try self.unwitnessedInteraction(owner, id);
                    return;
                }
            }
            try self.add(code_unmatched_interaction, index);
            return;
        };
        if (held.unwitnessed) return;
        if (held.kind != kind) try self.add(code_unmatched_interaction, index);
        if (std.mem.eql(u8, declared, "user.input.cancel.request") and !held.allow_cancel) {
            try self.add(code_unmatched_interaction, index);
        }
        if (std.mem.eql(u8, declared, "action.permission.resolve.request")) {
            const choice = memberString(payload, "choice_id");
            if (choice.len != 0 and !offersChoice(held.choices, choice)) try self.add(code_unmatched_interaction, index);
        }
        if (std.mem.eql(u8, declared, "user.input.resolve.request")) {
            try self.checkAnswers(index, held.questions, member(payload, "answers"));
        }
        if (!sameParticipants(payload, held)) try self.add(code_wrong_interaction_responder, index);
    }

    fn checkAnswers(self: *Machine, index: usize, questions: ?std.json.Value, submitted: ?std.json.Value) !void {
        var covered: std.StringArrayHashMapUnmanaged(void) = .empty;
        defer covered.deinit(self.allocator);
        const given = submitted orelse std.json.Value{ .null = {} };
        if (given == .array) {
            for (given.array.items) |answer| {
                const named = memberString(answer, "question_id");
                const question = questionNamed(questions, named) orelse {
                    try self.add(code_unmatched_interaction, index);
                    continue;
                };
                if (covered.get(named) != null) {
                    try self.add(code_unmatched_interaction, index);
                    continue;
                }
                try covered.put(self.allocator, named, {});
                const kind = memberString(question, "kind");
                if (std.mem.eql(u8, kind, "text")) {
                    if (member(answer, "text") == null or (memberBool(question, "required") and memberString(answer, "text").len == 0)) try self.add(code_unmatched_interaction, index);
                    continue;
                }
                const single = std.mem.eql(u8, kind, "single_choice");
                if (!single and !std.mem.eql(u8, kind, "multi_choice")) continue;
                const selected = member(answer, "selected_option_ids") orelse std.json.Value{ .null = {} };
                const picks: []const std.json.Value = if (selected == .array) selected.array.items else &.{};
                if (picks.len == 0) try self.add(code_unmatched_interaction, index);
                if (single and picks.len > 1) try self.add(code_unmatched_interaction, index);
                for (picks) |pick| {
                    if (pick != .string or !offersOption(question, pick.string)) try self.add(code_unmatched_interaction, index);
                }
            }
        }
        const offered = questions orelse return;
        if (offered != .array) return;
        for (offered.array.items) |question| {
            if (memberBool(question, "required") and covered.get(memberString(question, "id")) == null) {
                try self.add(code_unmatched_interaction, index);
            }
        }
    }

    fn checkPendingAtTerminal(self: *Machine, index: usize, run: *const Run) !void {
        for (run.tools.values()) |track| {
            if (!callTerminal(track.status)) try self.add(code_pending_tool_at_terminal, index);
        }
        for (run.interactions.values()) |held| {
            if (!held.resolved) try self.add(code_pending_interaction_at_terminal, index);
        }
    }

    pub fn close(self: *Machine) !void {
        try self.closeSteerSnapshots();
        for (self.settled_claims.items) |claim| {
            if (!claim.done) try self.add(code_session_state_mismatch, claim.index);
        }
        for (self.model_claims.items) |claim| {
            if (!claim.done) try self.add(code_session_state_mismatch, claim.index);
        }
        for (self.queue_claims.items) |claim| {
            if (!claim.done and !claim.queued and !claim.held) try self.add(code_session_state_mismatch, claim.index);
        }
        for (self.capture_claims.items) |claim| {
            if (!claim.done) try self.add(code_session_state_mismatch, claim.index);
        }
        for (self.admission_claims.items) |claim| {
            if (!claim.done) try self.judgeAdmissionClaim(claim);
        }
        for (0..self.led_groups.items.len) |group| try self.settleLedGroup(group, true);
        for (self.run_positions.items) |position| {
            const run = self.runs.get(position.run) orelse continue;
            if (!std.mem.eql(u8, run.session, position.session)) try self.add(code_scope_mismatch, position.index);
        }
        for (self.auth_flows.values()) |flow| {
            if (!flow.terminal) try self.add(code_missing_auth_terminal, flow.index);
        }
        for (self.recoveries.values()) |recovery| {
            if (recovery.gap and !recovery.state_checked) try self.add(code_undeclared_replay_gap, recovery.open_index);
        }
        for (self.sessions.keys(), self.sessions.values()) |session_id, holder| {
            for (holder.model_anchors.items) |anchor| {
                const request = self.requests.get(anchor.request) orelse continue;
                if (!std.mem.eql(u8, request.declared, "session.model.switch.request")) continue;
                if (!std.mem.eql(u8, memberString(request.payload, "session_id"), session_id)) {
                    try self.add(code_scope_mismatch, anchor.index);
                    continue;
                }
                const observed = holder.switches.get(anchor.request) orelse continue;
                if (observed.accepted and anchor.model.len != 0 and
                    !std.mem.eql(u8, observed.model, anchor.model))
                {
                    try self.add(code_session_state_mismatch, anchor.index);
                }
            }
            for (holder.switches.values()) |observed| {
                if (observed.accepted and !observed.seen) {
                    try self.add(code_session_state_mismatch, observed.response_index);
                }
            }
            for (holder.settings_updates.values()) |update| {
                if (update.accepted and !update.seen) {
                    try self.add(code_session_state_mismatch, update.response_index);
                }
            }
        }
        for (self.runs.values()) |run| {
            if (run.admitted and !run.started and !run.terminal) {
                try self.add(code_missing_run_started, run.last_index);
            }
            if (run.admitted and !run.terminal) {
                try self.add(
                    if (run.cancel_accepted) code_cancel_not_settled else code_missing_run_terminal,
                    run.last_index,
                );
            }
        }
        for (self.requests.values()) |request| {
            if (!request.responded) try self.add(code_missing_response, request.index);
        }
    }
};

pub const feature_delivery_queue = "session.message.delivery.queue";
const output_schema_document = "output-schema";
const feature_model_selection = "run.model_selection";
const feature_models_list = "models.list";
const feature_session_list = "session.list";
const session_list_default_limit: u64 = 50;
const feature_transcript_load = "transcript.load";
const transcript_load_default_limit: u64 = 100;
const feature_model_switch = "session.model.switch";
const feature_content_image = "content.image";
const feature_providers_attach = "action.providers.attach";
const feature_tools_list = "action.tools.list";
const feature_skills_list = "skills.list";
const feature_tool_sources_attach = "action.tool_sources.attach";
const mode_session_open = "session_open";
const mode_session_live = "session_live";
const feature_tools_provide = "action.tools.provide";

const max_resume_cursor: u64 = (1 << 53) - 1;

fn resumeCursor(text: []const u8) ?u64 {
    for (text) |digit| if (!std.ascii.isDigit(digit)) return null;
    const cursor = std.fmt.parseUnsigned(u64, text, 10) catch return null;
    return if (cursor <= max_resume_cursor) cursor else null;
}
const feature_open_subscribe = "session.open.subscribe";

fn refusesSubscribe(raised: std.json.Value) bool {
    const code = memberString(raised, "code");
    if (!std.mem.eql(u8, code, error_unsupported_feature) and !std.mem.eql(u8, code, error_capability_degraded)) return false;
    const details = member(raised, "details") orelse return true;
    const named = member(details, "feature") orelse return true;
    if (named != .string) return true;
    return std.mem.eql(u8, named.string, feature_open_subscribe);
}
const feature_open_reopen = "session.open.reopen";
const feature_session_reasoning = "session.reasoning";
const feature_compaction_policy = "session.compaction.policy";
const feature_instructions = "run.instructions";
const feature_tool_selection = "run.tool_selection";
const feature_skill_selection = "run.skill_selection";
const feature_session_skill_selection = "session.skill_selection";
const feature_session_tool_selection = "session.tool_selection";
const feature_structured_output = "run.structured_output";
const error_unsupported_feature = "unsupported_feature";
const error_capability_degraded = "capability_degraded";
const error_model_not_found = "model_not_found";
const reason_unadvertised = "unadvertised";

const reason_unsatisfiable = "unsatisfiable";

fn openLevelRefusal(code: []const u8) bool {
    return listedIn(&.{ "session_exists", "unknown_adapter", "session_closed", "stale_capabilities", "unknown_session" }, code);
}

fn lastWithId(listed: std.json.Value, id: []const u8) ?std.json.Value {
    var found: ?std.json.Value = null;
    for (listed.array.items) |model| {
        if (std.mem.eql(u8, memberString(model, "id"), id)) found = model;
    }
    return found;
}

fn firstOccurrence(listed: std.json.Value, at: usize, id: []const u8) bool {
    for (listed.array.items[0..at]) |earlier| {
        if (std.mem.eql(u8, memberString(earlier, "id"), id)) return false;
    }
    return true;
}

fn distinctIds(listed: std.json.Value) usize {
    var count: usize = 0;
    for (listed.array.items, 0..) |model, at| {
        if (firstOccurrence(listed, at, memberString(model, "id"))) count += 1;
    }
    return count;
}

fn carriesImage(result: ?std.json.Value) bool {
    const held = result orelse return false;
    if (held != .array or held.array.items.len == 0) return false;
    var image = false;
    for (held.array.items) |part| {
        if (part != .object or part.object.count() != 2) return false;
        const kind = memberString(part, "type");
        if (std.mem.eql(u8, kind, "image")) {
            if (!imageSource(part.object.get("image"))) return false;
            image = true;
        } else if (!std.mem.eql(u8, kind, "text") or (part.object.get("text") orelse return false) != .string) return false;
    }
    return image;
}

fn imageSource(value: ?std.json.Value) bool {
    const source = value orelse return false;
    if (source != .object) return false;
    return switch (source.object.count()) {
        1 => filledString(source, "url"),
        2 => filledString(source, "data") and filledString(source, "media_type"),
        else => false,
    };
}

fn filledString(object: std.json.Value, key: []const u8) bool {
    const held = object.object.get(key) orelse return false;
    return held == .string and held.string.len > 0;
}

fn toolResultImage(node: std.json.Value) bool {
    switch (node) {
        .object => |object| {
            if (std.mem.eql(u8, memberString(node, "type"), "tool_result") and carriesImage(object.get("result"))) return true;
            for (object.values()) |child| {
                if (toolResultImage(child)) return true;
            }
        },
        .array => |array| for (array.items) |child| {
            if (toolResultImage(child)) return true;
        },
        else => {},
    }
    return false;
}

fn sameCatalog(a: ?std.json.Value, b: ?std.json.Value) bool {
    const left = a orelse return b == null;
    const right = b orelse return false;
    if (left != .array or right != .array) return valueEql(left, right);
    if (distinctIds(left) != distinctIds(right)) return false;
    for (left.array.items, 0..) |model, at| {
        const id = memberString(model, "id");
        if (!firstOccurrence(left, at, id)) continue;
        const mine = lastWithId(left, id) orelse return false;
        const theirs = lastWithId(right, id) orelse return false;
        if (!valueEql(mine, theirs)) return false;
    }
    return true;
}

fn sameOptionalCatalog(a: ?std.json.Value, b: ?std.json.Value) bool {
    if (a == null) return b == null or (b.? == .array and b.?.array.items.len == 0);
    if (b == null) return a.? == .array and a.?.array.items.len == 0;
    return sameCatalog(a, b);
}

fn sameBound(a: ?i64, b: ?i64) bool {
    if (a == null or b == null) return a == null and b == null;
    return a.? == b.?;
}

fn allQueued(runs: std.json.Value) bool {
    if (runs != .array) return false;
    for (runs.array.items) |entry| {
        if (!std.mem.eql(u8, memberString(entry, "status"), "queued")) return false;
    }
    return true;
}

fn exemptFromRevision(declared: []const u8) bool {
    return std.mem.eql(u8, declared, "protocol.initialize.request") or
        std.mem.eql(u8, declared, "capabilities.request") or
        std.mem.eql(u8, declared, "capabilities.updated") or
        std.mem.eql(u8, declared, "error.response");
}

fn permits(choice: ToolChoice, name: []const u8, catalog: []const []const u8, known: bool) bool {
    if (known and !listedIn(catalog, name)) return false;
    return choice.permits(name);
}

fn numeric(value: std.json.Value) ?f64 {
    return switch (value) {
        .integer => |n| @floatFromInt(n),
        .float => |n| n,
        .number_string => |text| std.fmt.parseFloat(f64, text) catch null,
        else => null,
    };
}

fn exactInteger(value: std.json.Value) ?i128 {
    return switch (value) {
        .integer => |n| n,
        .float => |n| integralFloat(n),
        .number_string => |text| std.fmt.parseInt(i128, text, 10) catch null,
        else => null,
    };
}

fn integralFloat(value: f64) ?i128 {
    if (!std.math.isFinite(value)) return null;
    if (@trunc(value) != value) return null;
    if (value >= 0x1p127 or value < -0x1p127) return null;
    return @intFromFloat(value);
}

fn valueEql(a: std.json.Value, b: std.json.Value) bool {
    if (exactInteger(a)) |left| {
        if (exactInteger(b)) |right| return left == right;
    }
    if (numeric(a)) |left| {
        const right = numeric(b) orelse return false;
        return left == right;
    }
    if (numeric(b) != null) return false;
    return switch (a) {
        .null => b == .null,
        .bool => |x| b == .bool and b.bool == x,
        .integer, .float, .number_string => unreachable,
        .string => |x| b == .string and std.mem.eql(u8, b.string, x),
        .array => |x| blk: {
            if (b != .array or b.array.items.len != x.items.len) break :blk false;
            for (x.items, b.array.items) |left, right| {
                if (!valueEql(left, right)) break :blk false;
            }
            break :blk true;
        },
        .object => |x| blk: {
            if (b != .object or b.object.count() != x.count()) break :blk false;
            var it = x.iterator();
            while (it.next()) |entry| {
                const other = b.object.get(entry.key_ptr.*) orelse break :blk false;
                if (!valueEql(entry.value_ptr.*, other)) break :blk false;
            }
            break :blk true;
        },
    };
}

fn knownScope(declared: []const u8, payload: std.json.Value, sessions: []const []const u8, runs: []const []const u8) Scope {
    if (listedIn(sessions, declared)) return .{ .session = memberString(payload, "session_id") };
    if (listedIn(runs, declared)) return .{ .session = memberString(payload, "session_id"), .run = memberString(payload, "run_id") };
    return .{};
}

fn unknownScope(envelope: std.json.Value, payload: std.json.Value) Scope {
    const session = memberString(payload, "session_id");
    const run = memberString(payload, "run_id");
    return .{
        .session = if (session.len == 0) field(envelope, "session_id") else session,
        .run = if (run.len == 0) field(envelope, "run_id") else run,
    };
}

const InteractionSet = std.StringArrayHashMapUnmanaged(void);

fn claimsSettled(payload: std.json.Value, run_id: []const u8) bool {
    const settled = member(member(payload, "as_of") orelse std.json.Value{ .null = {} }, "settled") orelse return false;
    if (settled != .array) return false;
    for (settled.array.items) |entry| {
        if (std.mem.eql(u8, memberString(entry, "run_id"), run_id)) return true;
    }
    return false;
}

fn admitsMessages(request: Request) bool {
    if (std.mem.eql(u8, request.declared, "session.message.submit.request")) return true;
    return std.mem.eql(u8, request.declared, "session.open.request") and request.carries_message;
}

fn jsonListHas(list: ?std.json.Value, wanted: []const u8) bool {
    const items = list orelse return false;
    if (items != .array) return false;
    for (items.array.items) |item| {
        if (item == .string and std.mem.eql(u8, item.string, wanted)) return true;
    }
    return false;
}

fn terminalStatus(status: []const u8) bool {
    return std.mem.eql(u8, status, "completed") or std.mem.eql(u8, status, "failed") or std.mem.eql(u8, status, "cancelled");
}

fn listedIn(names: []const []const u8, wanted: []const u8) bool {
    for (names) |name| {
        if (std.mem.eql(u8, name, wanted)) return true;
    }
    return false;
}

fn duplicateToolName(catalog: []const []const u8) ?[]const u8 {
    for (catalog, 0..) |name, at| {
        for (catalog[0..at]) |earlier| {
            if (std.mem.eql(u8, earlier, name)) return name;
        }
    }
    return null;
}

const ToolChoiceDefect = error{NotThePolicy};

fn stringList(allocator: std.mem.Allocator, value: std.json.Value) !([]const []const u8) {
    if (value != .array) return ToolChoiceDefect.NotThePolicy;
    const out = try allocator.alloc([]const u8, value.array.items.len);
    for (value.array.items, 0..) |entry, at| {
        if (entry != .string) return ToolChoiceDefect.NotThePolicy;
        out[at] = entry.string;
    }
    return out;
}

fn toolChoicePolicy(allocator: std.mem.Allocator, raw: std.json.Value) !ToolChoice {
    if (raw != .object) return ToolChoiceDefect.NotThePolicy;
    var policy = ToolChoice{};
    var it = raw.object.iterator();
    while (it.next()) |entry| {
        const key = entry.key_ptr.*;
        if (!std.mem.eql(u8, key, "allowed") and !std.mem.eql(u8, key, "disallowed")) {
            return ToolChoiceDefect.NotThePolicy;
        }
    }
    const allowed = raw.object.get("allowed");
    const disallowed = raw.object.get("disallowed");
    if (allowed == null and disallowed == null) return ToolChoiceDefect.NotThePolicy;
    if (allowed != null and disallowed != null) return ToolChoiceDefect.NotThePolicy;
    if (allowed) |value| {
        policy.allowed = try stringList(allocator, value);
    }
    if (disallowed) |value| {
        policy.disallowed = try stringList(allocator, value);
    }
    return policy;
}

fn outputSchemaDefect(allocator: std.mem.Allocator, raw: std.json.Value) !bool {
    if (raw != .object) return true;
    if (raw.object.get("type")) |declared| {
        switch (declared) {
            .string => |name| if (!std.mem.eql(u8, name, "object")) return true,
            .array => |names| {
                if (names.items.len == 0) return true;
                for (names.items) |entry| {
                    if (entry != .string or !std.mem.eql(u8, entry.string, "object")) return true;
                }
            },
            else => return true,
        }
    }
    return (try jsonschema.schemaDefect(allocator, raw, raw)) != null;
}

fn runEventFeature(declared: []const u8) ?[]const u8 {
    if (std.mem.startsWith(u8, declared, "run.compaction.")) return "run.compaction";
    if (std.mem.startsWith(u8, declared, "action.call.")) return "tools";
    if (std.mem.startsWith(u8, declared, "action.permission.")) return "permissions";
    if (std.mem.startsWith(u8, declared, "user.input.")) return "user_input";
    return null;
}

fn interactionFeature(declared: []const u8) ?[]const u8 {
    if (std.mem.eql(u8, declared, "action.permission.resolve.request") or
        std.mem.eql(u8, declared, "action.permission.resolve.response")) return "permissions";
    if (std.mem.eql(u8, declared, "user.input.resolve.request") or
        std.mem.eql(u8, declared, "user.input.resolve.response") or
        std.mem.eql(u8, declared, "user.input.cancel.request") or
        std.mem.eql(u8, declared, "user.input.cancel.response")) return "user_input";
    return null;
}

fn resolutionKind(declared: []const u8) ?InteractionKind {
    if (std.mem.eql(u8, declared, "action.permission.resolve.request")) return .permission;
    if (std.mem.eql(u8, declared, "user.input.resolve.request") or
        std.mem.eql(u8, declared, "user.input.cancel.request")) return .input;
    return null;
}

fn interactionOpening(declared: []const u8) ?InteractionKind {
    if (std.mem.eql(u8, declared, "action.permission.requested")) return .permission;
    if (std.mem.eql(u8, declared, "user.input.requested")) return .input;
    return null;
}

fn interactionClosing(declared: []const u8) ?InteractionKind {
    if (std.mem.eql(u8, declared, "action.permission.resolved")) return .permission;
    if (std.mem.eql(u8, declared, "user.input.resolved")) return .input;
    return null;
}

fn callStatusOf(declared: []const u8) ?CallStatus {
    const prefix = "action.call.";
    if (!std.mem.startsWith(u8, declared, prefix)) return null;
    return std.meta.stringToEnum(CallStatus, declared[prefix.len..]);
}

fn callTerminal(status: CallStatus) bool {
    return status == .completed or status == .failed or status == .cancelled;
}

fn callInteraction(run: *Run, payload: std.json.Value) ?*Interaction {
    if (run.tools.get(memberString(payload, "tool_call_id"))) |track| {
        if (track.interaction.len != 0) return run.interactions.get(track.interaction);
    }
    const named = memberString(payload, "interaction_id");
    if (named.len == 0) return null;
    return run.interactions.get(named);
}

fn requestRun(envelope: std.json.Value, payload: std.json.Value) []const u8 {
    const named = memberString(payload, "run_id");
    if (named.len != 0) return named;
    return field(envelope, "run_id");
}

fn resolveArm(payload: std.json.Value) ?Arm {
    var arm: ?Arm = null;
    var count: usize = 0;
    inline for (.{ Arm.started, Arm.result, Arm.@"error" }) |candidate| {
        if (member(payload, @tagName(candidate)) != null) {
            arm = candidate;
            count += 1;
        }
    }
    return if (count == 1) arm else null;
}

fn armIs(arm: ?Arm, wanted: Arm) bool {
    const held = arm orelse return false;
    return held == wanted;
}

fn acceptedAs(held: *const Interaction, arm: Arm) bool {
    return armIs(held.accepted_arm, arm);
}

fn sameParticipants(payload: std.json.Value, held: *const Interaction) bool {
    return std.mem.eql(u8, memberString(payload, "responded_by"), held.responded_by) and
        std.mem.eql(u8, memberString(payload, "requested_by"), held.requested_by);
}

fn outranking(held: ?Reason, candidate: Reason) Reason {
    const current = held orelse return candidate;
    return if (@backingInt(candidate) < @backingInt(current)) candidate else current;
}

fn resolveLadder(payload: std.json.Value, held: *const Interaction, arm: ?Arm) ?Reason {
    var highest: ?Reason = null;
    if (!sameParticipants(payload, held)) highest = outranking(highest, .wrong_responder);
    const acknowledgement = armIs(arm, .started);
    if (held.settled) {
        highest = outranking(highest, .already_resolved);
    } else if (held.accepted_arm != null) {
        highest = outranking(highest, if (acknowledgement) .late_acknowledgement else .already_resolved);
    }
    if (acknowledgement and held.acked) highest = outranking(highest, .repeated_acknowledgement);
    return highest;
}

fn reasonDiagnostic(reason: Reason) []const u8 {
    return switch (reason) {
        .wrong_responder => code_wrong_interaction_responder,
        .already_resolved, .repeated_acknowledgement => code_duplicate_interaction,
        .unknown_interaction, .late_acknowledgement => code_unmatched_interaction,
    };
}

fn sameStatement(stated: ?std.json.Value, carried: ?std.json.Value) bool {
    const left = stated orelse return carried == null;
    const right = carried orelse return false;
    return valueEql(left, right);
}

fn offersChoice(choices: ?std.json.Value, id: []const u8) bool {
    const listed = choices orelse return false;
    if (listed != .array) return false;
    for (listed.array.items) |choice| {
        if (std.mem.eql(u8, memberString(choice, "id"), id)) return true;
    }
    return false;
}

fn questionNamed(questions: ?std.json.Value, id: []const u8) ?std.json.Value {
    const listed = questions orelse return null;
    if (listed != .array) return null;
    var found: ?std.json.Value = null;
    for (listed.array.items) |question| {
        if (std.mem.eql(u8, memberString(question, "id"), id)) found = question;
    }
    return found;
}

fn offersOption(question: std.json.Value, id: []const u8) bool {
    const options = member(question, "options") orelse return false;
    if (options != .array) return false;
    for (options.array.items) |option| {
        if (std.mem.eql(u8, memberString(option, "id"), id)) return true;
    }
    return false;
}

fn controlPointer(key: []const u8) []const u8 {
    if (std.mem.eql(u8, key, feature_model_selection)) return "/payload/model_id";
    if (std.mem.eql(u8, key, feature_instructions)) return "/payload/instructions";
    if (std.mem.eql(u8, key, feature_tool_selection)) return "/payload/tool_choice";
    if (std.mem.eql(u8, key, feature_skill_selection)) return "/payload/skill_choice";
    if (std.mem.eql(u8, key, feature_structured_output)) return "/payload/output_schema";
    return "/payload";
}

fn samePolicy(asked: std.json.Value, reported: std.json.Value) bool {
    if (!std.mem.eql(u8, memberString(asked, "kind"), memberString(reported, "kind"))) return false;
    for ([_][]const u8{ "share_percent", "tokens" }) |name| {
        const left = member(asked, name);
        const right = member(reported, name);
        if ((left == null) != (right == null)) return false;
        if (left) |value| {
            if (value != .integer or right.? != .integer or value.integer != right.?.integer) return false;
        }
    }
    return true;
}

fn allowsDegraded(payload: std.json.Value, key: []const u8) bool {
    const allowed = member(payload, "allow_degraded_features") orelse return false;
    if (allowed != .array) return false;
    for (allowed.array.items) |entry| {
        if (entry == .string and std.mem.eql(u8, entry.string, key)) return true;
    }
    return false;
}

fn outranks(candidate: Expectation, held: Expectation) bool {
    if (candidate.rung != held.rung) return candidate.rung < held.rung;
    if (!std.mem.eql(u8, candidate.key, held.key)) {
        return std.mem.order(u8, candidate.key, held.key) == .lt;
    }
    return pointerLess(candidate.pointer, held.pointer);
}

fn pointerIndex(segment: []const u8) ?usize {
    return std.fmt.parseUnsigned(usize, segment, 10) catch null;
}

fn pointerLess(a: []const u8, b: []const u8) bool {
    var left = std.mem.tokenizeScalar(u8, a, '/');
    var right = std.mem.tokenizeScalar(u8, b, '/');
    while (true) {
        const here = left.next();
        const there = right.next();
        if (here == null or there == null) return here == null and there != null;
        if (std.mem.eql(u8, here.?, there.?)) continue;
        if (pointerIndex(here.?)) |one| {
            if (pointerIndex(there.?)) |other| return one < other;
        }
        return std.mem.order(u8, here.?, there.?) == .lt;
    }
}

fn conformingRefusal(raised: std.json.Value, expectation: Expectation) bool {
    if (!std.mem.eql(u8, memberString(raised, "code"), expectation.code)) return false;
    const details = member(raised, "details") orelse std.json.Value{ .null = {} };
    if (std.mem.eql(u8, expectation.code, error_unsupported_feature)) {
        if (!std.mem.eql(u8, memberString(details, "feature"), expectation.key)) return false;
    }
    if (expectation.reason.len != 0) {
        if (!std.mem.eql(u8, memberString(details, "reason"), expectation.reason)) return false;
    }
    if (expectation.detail_name.len != 0) {
        if (!std.mem.eql(u8, memberString(details, expectation.detail_name), expectation.detail_value)) return false;
    }
    return true;
}
const error_run_active = "run_active";
const resolution_session_busy = "session_busy";

fn publishedSources(sources: std.json.Value) []const std.json.Value {
    if (sources != .array) return &.{};
    return sources.array.items;
}

fn sourceWithId(sources: ?std.json.Value, id: []const u8) ?std.json.Value {
    const listed = sources orelse return null;
    if (listed != .array) return null;
    for (listed.array.items) |source| {
        if (std.mem.eql(u8, memberString(source, "id"), id)) return source;
    }
    return null;
}

fn toolNamed(tools: ?std.json.Value, name: []const u8) ?std.json.Value {
    const listed = tools orelse return null;
    if (listed != .array) return null;
    for (listed.array.items) |tool| {
        if (std.mem.eql(u8, memberString(tool, "name"), name)) return tool;
    }
    return null;
}

fn sameSourceDescription(attached: std.json.Value, listed: std.json.Value) bool {
    for ([_][]const u8{ "id", "kind", "protocol", "endpoint", "display_name" }) |name| {
        if (!std.mem.eql(u8, memberString(attached, name), memberString(listed, name))) return false;
    }
    return true;
}

fn describesSource(attached: std.json.Value, published: std.json.Value) bool {
    for ([_][]const u8{ "id", "kind" }) |name| {
        if (!std.mem.eql(u8, memberString(attached, name), memberString(published, name))) return false;
    }
    for ([_][]const u8{ "display_name", "protocol", "endpoint" }) |name| {
        const stated = memberString(attached, name);
        if (stated.len != 0 and !std.mem.eql(u8, stated, memberString(published, name))) return false;
    }
    return true;
}

fn sameProvidedTool(supplied: std.json.Value, listed: std.json.Value) bool {
    for ([_][]const u8{ "description", "execution_owner", "source" }) |name| {
        if (!std.mem.eql(u8, memberString(supplied, name), memberString(listed, name))) return false;
    }
    return sameStatement(member(supplied, "input_schema"), member(listed, "input_schema"));
}

fn declaresSource(sources: ?std.json.Value, id: []const u8) bool {
    const listed = sources orelse return false;
    if (listed != .array) return false;
    for (listed.array.items) |source| {
        if (std.mem.eql(u8, memberString(source, "id"), id)) return true;
    }
    return false;
}

fn mutationModel(run: *const Run) ?[]const u8 {
    if (!run.controls.present or !run.controls.model_present or !std.mem.eql(u8, run.controls.mode, "session")) return null;
    return run.controls.model;
}

fn noteOpening(holder: *Session, reported: []const u8) void {
    if (holder.mutated or holder.opening_known) return;
    holder.opening_model = reported;
    holder.opening_known = true;
}

fn lifetimeScope(scope: []const u8) bool {
    return std.mem.eql(u8, scope, "run") or std.mem.eql(u8, scope, "session");
}

fn affirmative(level: []const u8) bool {
    return std.mem.eql(u8, level, "native") or
        std.mem.eql(u8, level, "emulated") or
        std.mem.eql(u8, level, "degraded");
}

fn readLimits(declared: ?std.json.Value) ?Limits {
    const limits = declared orelse return null;
    if (limits != .object) return null;
    return .{
        .max_active = boundOf(limits, "max_active_runs_per_session"),
        .max_queued = boundOf(limits, "max_queued_runs_per_session"),
    };
}

fn boundOf(limits: std.json.Value, name: []const u8) ?i64 {
    const value = member(limits, name) orelse return null;
    return switch (value) {
        .integer => |n| n,
        else => null,
    };
}

const Condition = enum { none, busy_session, queue_limit };

fn stateCondition(window: *const Window) Condition {
    if (window.delivery.len != 0 and
        !std.mem.eql(u8, window.delivery, "auto") and
        !std.mem.eql(u8, window.delivery, "queue")) return .none;
    const explicit = std.mem.eql(u8, window.delivery, "queue");
    if (window.offered and (explicit or window.busy_ever)) return .queue_limit;
    if (!window.offered and !explicit and window.busy_ever) return .busy_session;
    return .none;
}

fn isToolSourceKind(kind: []const u8) bool {
    for ([_][]const u8{ "native", "local", "process", "remote", "hosted" }) |name| {
        if (std.mem.eql(u8, name, kind)) return true;
    }
    return false;
}

fn lessThanName(_: void, a: []const u8, b: []const u8) bool {
    return std.mem.order(u8, a, b) == .lt;
}

fn sourceListReadable(sources: ?std.json.Value) bool {
    const listed = sources orelse return true;
    if (listed == .null) return true;
    if (listed != .array) return false;
    for (listed.array.items) |source| {
        if (source == .null) continue;
        if (source != .object) return false;
    }
    return true;
}

fn publishedSourcesReadable(payload: std.json.Value) bool {
    if (!sourceListReadable(member(payload, "sources"))) return false;
    const layers = member(payload, "layers") orelse return true;
    if (layers == .null) return true;
    if (layers != .object) return false;
    var layer = layers.object.iterator();
    while (layer.next()) |entry| {
        if (entry.value_ptr.* == .null) continue;
        if (entry.value_ptr.* != .object) return false;
        if (!sourceListReadable(member(entry.value_ptr.*, "sources"))) return false;
    }
    return true;
}

fn cancellingHoldsItsPlace(entry: std.json.Value) bool {
    return member(entry, "as_of_sequence") == null or member(entry, "queue_position") != null;
}

fn resumeSequence(recovery: ?*Recovery, run_id: []const u8, as_of: ?u64) u64 {
    if (as_of) |value| return value + 1;
    if (recovery) |found| {
        if (!found.gap and found.cursor_set and (found.run.len == 0 or std.mem.eql(u8, found.run, run_id))) {
            return found.cursor + 1;
        }
    }
    return 1;
}

fn admissionFor(status: []const u8) []const u8 {
    if (std.mem.eql(u8, status, "queued")) return "queued";
    return "started";
}

fn effectiveFor(status: []const u8) []const u8 {
    if (std.mem.eql(u8, status, "queued")) return "queue";
    return "start";
}

fn codesOf(allocator: std.mem.Allocator, trace: []const u8) ![]const []const u8 {
    return collectCodes(allocator, trace, true);
}

fn pairedCodesOf(allocator: std.mem.Allocator, trace: []const u8) ![]const []const u8 {
    return collectCodes(allocator, trace, false);
}

fn pairing(code: []const u8) bool {
    return std.mem.eql(u8, code, code_unmatched_response) or
        std.mem.eql(u8, code, code_missing_response) or
        std.mem.eql(u8, code, code_duplicate_response);
}

fn collectCodes(allocator: std.mem.Allocator, trace: []const u8, fragment: bool) ![]const []const u8 {
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, trace, .{});
    defer parsed.deinit();

    var machine = Machine.init(allocator);
    defer machine.deinit();
    for (parsed.value.array.items, 0..) |envelope, index| try machine.apply(index, envelope);
    try machine.close();

    var out = std.ArrayList([]const u8).empty;
    for (machine.diagnostics.items) |diagnostic| {
        if (fragment and pairing(diagnostic.code)) continue;
        try out.append(allocator, diagnostic.code);
    }
    return out.toOwnedSlice(allocator);
}

fn expectPairedCodes(trace: []const u8, want: []const []const u8) !void {
    const got = try pairedCodesOf(std.testing.allocator, trace);
    defer std.testing.allocator.free(got);
    try std.testing.expectEqual(want.len, got.len);
    for (want, got) |expected, actual| try std.testing.expectEqualStrings(expected, actual);
}

const paired_head =
    \\[{"type":"capabilities.request","id":"q0","payload":{}},
    \\{"type":"capabilities.response","id":"a0","in_reply_to":"q0","capability_revision":"r1","payload":{"capability_revision":"r1"}},
;

test "a response to no earlier request is unmatched" {
    try expectPairedCodes(paired_head ++
        \\{"type":"session.state.response","id":"a1","in_reply_to":"nobody","payload":{}}]
    , &.{code_unmatched_response});
}

test "a response of another request's type is unmatched" {
    try expectPairedCodes(paired_head ++
        \\{"type":"session.state.request","id":"q1","payload":{"session_id":"s"}},
        \\{"type":"session.close.response","id":"a1","in_reply_to":"q1","payload":{}},
        \\{"type":"session.state.response","id":"a2","in_reply_to":"q1","payload":{"session_id":"s"}}]
    , &.{code_unmatched_response});
}

test "a second response to one request is a duplicate, and an error answer counts as the first" {
    try expectPairedCodes(paired_head ++
        \\{"type":"session.state.request","id":"q1","payload":{"session_id":"s"}},
        \\{"type":"error.response","id":"a1","in_reply_to":"q1","payload":{"error":{"code":"unknown_session","message":"x"}}},
        \\{"type":"session.state.response","id":"a2","in_reply_to":"q1","payload":{}}]
    , &.{code_duplicate_response});
}

test "a request the trace never answers is missing its response" {
    try expectPairedCodes(paired_head ++
        \\{"type":"session.state.request","id":"q1","payload":{"session_id":"s"}}]
    , &.{code_missing_response});
}

fn expectCodes(trace: []const u8, want: []const []const u8) !void {
    const allocator = std.testing.allocator;
    const got = try codesOf(allocator, trace);
    defer allocator.free(got);
    const matched = want.len == got.len and blk: {
        for (want, got) |expected, actual| {
            if (!std.mem.eql(u8, expected, actual)) break :blk false;
        }
        break :blk true;
    };
    if (!matched) {
        std.debug.print("\nwant:", .{});
        for (want) |code| std.debug.print(" {s}", .{code});
        std.debug.print("\ngot: ", .{});
        for (got) |code| std.debug.print(" {s}", .{code});
        std.debug.print("\n", .{});
        return error.DiagnosticsDiffer;
    }
}

const admitted =
    \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","payload":
    \\{"session_id":"s","accepted":true,"run_id":"run","admission":"started",
    \\"effective_delivery":"start","status":"running"}}
;

test "an admitted run that starts and completes raises nothing" {
    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"content.delta","id":"e2","run_id":"run","session_id":"s","sequence":2,"payload":{}},
        \\{"type":"run.completed","id":"e3","run_id":"run","session_id":"s","sequence":3,"payload":{}}]
    , &.{});
}

const triggered_start =
    \\{"type":"run.started","id":"t1","run_id":"fired","session_id":"s","sequence":1,"payload":{"session_id":"s","run_id":"fired","trigger":{"kind":"background_task"}}}
;

test "a triggered run on an idle session needs no admission" {
    try expectCodes(
        \\[
    ++ triggered_start ++
        \\,
        \\{"type":"run.completed","id":"t2","run_id":"fired","session_id":"s","sequence":2,"payload":{}}]
    , &.{});
}

test "a triggered run may not start while a run executes" {
    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
    ++ triggered_start ++
        \\,
        \\{"type":"run.completed","id":"e2","run_id":"run","session_id":"s","sequence":2,"payload":{}},
        \\{"type":"run.completed","id":"t2","run_id":"fired","session_id":"s","sequence":2,"payload":{}}]
    , &.{ code_illegal_run_transition, code_queue_order_violation });
}

test "a trigger may not name a run a submit reserved" {
    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{"session_id":"s","run_id":"run","trigger":{"kind":"other"}}},
        \\{"type":"run.completed","id":"e2","run_id":"run","session_id":"s","sequence":2,"payload":{}}]
    , &.{code_illegal_run_transition});
}

test "the sequence must be contiguous in both directions" {
    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"content.delta","id":"e2","run_id":"run","session_id":"s","sequence":4,"payload":{}},
        \\{"type":"run.completed","id":"e3","run_id":"run","session_id":"s","sequence":5,"payload":{}}]
    , &.{"sequence_gap"});

    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"content.delta","id":"e2","run_id":"run","session_id":"s","sequence":2,"payload":{}},
        \\{"type":"content.delta","id":"e3","run_id":"run","session_id":"s","sequence":2,"payload":{}},
        \\{"type":"run.completed","id":"e4","run_id":"run","session_id":"s","sequence":3,"payload":{}}]
    , &.{"sequence_regression"});
}

test "a run settles once, and nothing follows the settlement" {
    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"run","session_id":"s","sequence":2,"payload":{}},
        \\{"type":"run.completed","id":"e3","run_id":"run","session_id":"s","sequence":3,"payload":{}}]
    , &.{"duplicate_run_terminal"});

    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"run","session_id":"s","sequence":2,"payload":{}},
        \\{"type":"content.delta","id":"e3","run_id":"run","session_id":"s","sequence":3,"payload":{}}]
    , &.{"event_after_terminal"});
}

test "an admitted run owes a start and a terminal" {
    try expectCodes(
        \\[
    ++ admitted ++
        \\]
    , &.{ "missing_run_started", "missing_run_terminal" });

    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}}]
    , &.{"missing_run_terminal"});
}

test "a cancellation settles the run it was accepted for" {
    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"run.cancelled","id":"e2","run_id":"run","session_id":"s","sequence":2,"payload":{}}]
    , &.{"illegal_run_transition"});

    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"run.cancel.request","id":"c1","payload":{"session_id":"s","run_id":"run"}},
        \\{"type":"run.cancel.response","id":"c2","in_reply_to":"c1","payload":{"session_id":"s","run_id":"run","accepted":true}}]
    , &.{"cancel_not_settled"});
}

test "an admission must name a run and resolve to one shape" {
    try expectCodes(
        \\[{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"run","admission":"started",
        \\"effective_delivery":"queue","status":"running"}}]
    , &.{"illegal_run_transition"});

    try expectCodes(
        \\[{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","payload":
        \\{"session_id":"s","accepted":false,"error":{"code":"run_active"}}}]
    , &.{"illegal_run_transition"});
}

test "a run event with no admission behind it is a transition the trace never took" {
    try expectCodes(
        \\[{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"run","session_id":"s","sequence":2,"payload":{}}]
    , &.{"illegal_run_transition"});
}

test "an envelope id is spent once" {
    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"run.completed","id":"e1","run_id":"run","session_id":"s","sequence":2,"payload":{}}]
    , &.{ "duplicate_envelope_id", "missing_run_terminal" });
}

test "a status update may only move where the lifecycle allows" {
    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"run.status.updated","id":"e2","run_id":"run","session_id":"s","sequence":2,"payload":{"status":"waiting_for_input"}},
        \\{"type":"run.status.updated","id":"e3","run_id":"run","session_id":"s","sequence":3,"payload":{"status":"queued"}},
        \\{"type":"run.completed","id":"e4","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{"illegal_run_transition"});
}

const queue_capabilities =
    \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
    \\{"session.message.delivery.queue":{"level":"native"}},
    \\"limits":{"max_active_runs_per_session":5,"max_queued_runs_per_session":2}}}
;

test "a second run may only join a busy session as a reservation the endpoint offers" {
    try expectCodes(
        \\[{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"session.message.submit.response","id":"r2","in_reply_to":"q2","payload":
        \\{"session_id":"s","accepted":true,"run_id":"b","admission":"started","effective_delivery":"start","status":"running"}}]
    , &.{ "illegal_run_transition", "missing_run_terminal", "missing_run_started", "missing_run_terminal" });
}

test "an explicit queue request is admitted as a reservation or not at all" {
    try expectCodes(
        \\[{"type":"session.message.submit.request","id":"q1","payload":{"session_id":"s","delivery":"queue"}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}}]
    , &.{ "unavailable_capability", "illegal_run_transition", "missing_run_started", "missing_run_terminal" });
}

test "an auto submission a busy session reserved must say what produced the reservation" {
    try expectCodes(
        \\[
    ++ queue_capabilities ++
        \\,
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q0","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"session.message.submit.request","id":"q1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.response","id":"r2","in_reply_to":"q1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"b","admission":"queued","effective_delivery":"queue","status":"queued"}}]
    , &.{ "illegal_run_transition", "missing_run_terminal", "missing_run_started", "missing_run_terminal" });
}

test "a later admission may not publish while an earlier one is still open" {
    try expectCodes(
        \\[
    ++ queue_capabilities ++
        \\,
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"session.message.submit.response","id":"r2","in_reply_to":"q2","payload":
        \\{"session_id":"s","accepted":true,"run_id":"b","admission":"queued","effective_delivery":"queue","status":"queued"}},
        \\{"type":"run.started","id":"e2","run_id":"b","session_id":"s","sequence":1,"payload":{}}]
    , &.{ "queue_order_violation", "missing_run_terminal", "missing_run_terminal" });
}

test "a queue is advertised with a bound a submission could reach" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"session.message.delivery.queue":{"level":"native"}}}}]
    , &.{"undisclosed_queue_limit"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"session.message.delivery.queue":{"level":"native"}},
        \\"limits":{"max_active_runs_per_session":2,"max_queued_runs_per_session":2}}}]
    , &.{"undisclosed_queue_limit"});

    try expectCodes(
        \\[
    ++ queue_capabilities ++
        \\]
    , &.{});
}

test "a reservation past the disclosed bound is the bound exceeded" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"session.message.delivery.queue":{"level":"native"}},
        \\"limits":{"max_active_runs_per_session":9,"max_queued_runs_per_session":1}}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"queued","effective_delivery":"queue","status":"queued"}},
        \\{"type":"session.message.submit.response","id":"r2","in_reply_to":"q2","payload":
        \\{"session_id":"s","accepted":true,"run_id":"b","admission":"queued","effective_delivery":"queue","status":"queued"}}]
    , &.{ "queue_limit_exceeded", "missing_run_started", "missing_run_terminal", "missing_run_started", "missing_run_terminal" });
}

test "a refusal at a bound the session had not reached reports a bound that does not exist" {
    try expectCodes(
        \\[
    ++ queue_capabilities ++
        \\,
        \\{"type":"session.message.submit.request","id":"q1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"session.message.submit.request","id":"q2","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"error.response","id":"x1","in_reply_to":"q2","payload":{"error":{"code":"run_active"}}}]
    , &.{ "queue_limit_exceeded", "missing_run_terminal" });
}

test "a sibling that opens after a window moves the bound that window is judged against" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"session.message.delivery.queue":{"level":"native"}},
        \\"limits":{"max_active_runs_per_session":5,"max_queued_runs_per_session":1}}},
        \\{"type":"session.message.submit.request","id":"q0","capability_revision":"v1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.response","id":"r0","in_reply_to":"q0","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.request","id":"q2","capability_revision":"v1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"error.response","id":"x1","in_reply_to":"q1","payload":{"error":{"code":"run_active"}}}]
    , &.{"missing_run_terminal"});
}

test "an outstanding sibling moves the bound a refusal is judged against" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"session.message.delivery.queue":{"level":"native"}},
        \\"limits":{"max_active_runs_per_session":5,"max_queued_runs_per_session":2}}},
        \\{"type":"session.message.submit.request","id":"q1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.request","id":"q2","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.request","id":"q3","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"queued","effective_delivery":"queue","status":"queued"}},
        \\{"type":"error.response","id":"x1","in_reply_to":"q2","payload":{"error":{"code":"run_active"}}}]
    , &.{ "missing_run_started", "missing_run_terminal" });
}

test "a bound below one is no bound at all" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],"limits":{"max_sources":-1}}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"a","kind":"process"}]}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":{"session_id":"s","status":"idle","sources":[{"id":"a","kind":"process"}]}}]
    , &.{});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],"limits":{"max_sources":0}}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"a","kind":"process"}]}},
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"internal_error"}}}]
    , &.{"undisclosed_attach_limit"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],"limits":{"max_sources":1}}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"a","kind":"process"},{"id":"b","kind":"process"}]}},
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"internal_error"}}}]
    , &.{"unavailable_capability"});
}

test "an open records what it provided even when another surface refused" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tools.provide":{"level":"native"}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"subscribe":true,"tools":[{"name":"echo"}]}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":{"session_id":"s"}},
        \\{"type":"capabilities.updated","id":"k2","capability_revision":"v2","payload":{"previous_revision":"v1"}},
        \\{"type":"capabilities.response","id":"k3","capability_revision":"v2","payload":{"features":
        \\{"action.tools.provide":{"level":"native"}},"tools":[{"name":"echo"}]}}]
    , &.{ "unavailable_capability", "duplicate_tool_name" });
}

test "a rejected submission is one refusal, not a verdict on the controls it carried" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s","model_id":"m"}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1",
        \\"payload":{"session_id":"s","accepted":false}}]
    , &.{"illegal_run_transition"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s","model_id":"m"}},
        \\{"type":"error.response","id":"r1","in_reply_to":"q1","payload":{"error":{"code":"internal_error"}}}]
    , &.{"unavailable_capability"});
}

test "a tool catalog an advertising endpoint refuses is unhonoured, and one it never advertised is unavailable" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tools.list":{"level":"native"}}}},
        \\{"type":"action.tools.list.request","id":"t1","capability_revision":"v1","payload":{"session_id":"s"}},
        \\{"type":"error.response","id":"t2","in_reply_to":"t1","payload":{"error":{"code":"unsupported_feature",
        \\"details":{"feature":"action.tools.list"}}}}]
    , &.{code_unhonoured_capability});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"action.tools.list.request","id":"t1","capability_revision":"v1","payload":{"session_id":"s"}},
        \\{"type":"error.response","id":"t2","in_reply_to":"t1","payload":{"error":{"code":"internal_error"}}}]
    , &.{"unavailable_capability"});
}

test "a settled run reports the settlement it broke, not the capability it also wanted" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":{}},
        \\{"type":"action.call.requested","id":"e3","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1",
        \\"payload":{"call_id":"c","name":"echo"}}]
    , &.{"event_after_terminal"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"action.call.requested","id":"e3","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"call_id":"c","name":"echo"}},
        \\{"type":"run.completed","id":"e2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":{}}]
    , &.{ "unavailable_capability", "pending_tool_at_terminal" });
}

test "a defect on one surface speaks before a bound the other surface merely reached" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],"limits":{"max_sources":1}},
        \\"action.tools.provide":{"level":"native"}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"a","kind":"process"},{"id":"b","kind":"process"}],
        \\"tools":[{"name":"echo"},{"name":"echo"}]}},
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"internal_error"}}}]
    , &.{"duplicate_tool_name"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],"limits":{"max_sources":1}},
        \\"action.tools.provide":{"level":"native"}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"a","kind":"process"},{"id":"b","kind":"process"}],
        \\"tools":[{"name":"echo"}]}},
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"internal_error"}}}]
    , &.{"unavailable_capability"});
}

test "a bound the endpoint honoured is not raised against the open it admitted" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],
        \\"limits":{"transports":["process"]}}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"a","kind":"http"}]}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":{"session_id":"s","status":"idle","sources":[{"id":"a","kind":"http"}]}}]
    , &.{});
}

test "the layer that wins a feature wins its mode too, including the mode it omits" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"layers":{
        \\"alpha":{"features":{"run.model_selection":{"level":"native","scope":"session"}}},
        \\"beta":{"features":{"session.message.delivery.queue":{"level":"native"}}}},
        \\"limits":{"max_active_runs_per_session":5,"max_queued_runs_per_session":2}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"session.message.submit.request","id":"q2","capability_revision":"v1",
        \\"payload":{"session_id":"s","delivery":"auto","model_id":"m"}},
        \\{"type":"error.response","id":"x1","in_reply_to":"q2","payload":{"error":{"code":"run_active"}}}]
    , &.{"missing_run_terminal"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"layers":{
        \\"alpha":{"features":{"run.model_selection":{"level":"native"}}},
        \\"beta":{"features":{"run.model_selection":{"level":"native","scope":"session"},
        \\"session.message.delivery.queue":{"level":"native"}}}},
        \\"limits":{"max_active_runs_per_session":5,"max_queued_runs_per_session":2}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"session.message.submit.request","id":"q2","capability_revision":"v1",
        \\"payload":{"session_id":"s","delivery":"auto","model_id":"m"}},
        \\{"type":"error.response","id":"x1","in_reply_to":"q2","payload":{"error":{"code":"run_active"}}}]
    , &.{ code_undisclosed_selection_scope, "queue_limit_exceeded", "missing_run_terminal" });
}

test "an open surface's refusal does not answer for the queue" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"message":{},"tools":[{"name":"echo"}]}},
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"internal_error"}}}]
    , &.{ "unavailable_capability", "illegal_run_transition", "missing_run_terminal" });
}

test "a compound open attributes the model the message asked for, judged or not" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"message":{"model_id":"mx"}}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"status":"running","active_run_id":"r1","current_model_id":"m0","active_runs":[{"run_id":"r1","status":"running"}]}},
        \\{"type":"run.started","id":"e1","run_id":"r1","session_id":"s","sequence":1,"capability_revision":"v1",
        \\"payload":{"model_id":"mx"}},
        \\{"type":"run.completed","id":"e2","run_id":"r1","session_id":"s","sequence":2,"capability_revision":"v1","payload":{}}]
    , &.{"unavailable_capability"});
}

test "a transports list naming no kind at all is no bound" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],"limits":{"transports":[]}}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"a","kind":"process"}]}},
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"internal_error"}}}]
    , &.{"undisclosed_attach_limit"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],"limits":{"transports":["carrier-pigeon"]}}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"a","kind":"process"}]}},
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"internal_error"}}}]
    , &.{"undisclosed_attach_limit"});
}

test "an update continues the revision it replaces, and introduces a different one" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"capabilities.updated","id":"k2","capability_revision":"v2","payload":{"previous_revision":"v1"}}]
    , &.{});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"capabilities.updated","id":"k2","capability_revision":"v2","payload":{"previous_revision":"v9"}}]
    , &.{"stale_capability_revision"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"capabilities.updated","id":"k2","capability_revision":"v1","payload":{"previous_revision":"v1"}}]
    , &.{"stale_capability_revision"});
}

test "an output schema referring to a definition it does not carry is a schema nothing can satisfy" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native"}}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"$ref":"#/$defs/missing"}}}}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1","payload":{}}]
    , &.{"unsatisfiable_control"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native"}}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"$ref":"#/$defs/ok"}},
        \\"$defs":{"ok":{"type":"integer"}}}}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":1}}}]
    , &.{});
}

test "a refusal naming the tool the filter could not resolve discharges the expectation" {
    const advertised =
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.tool_selection":{"level":"native"}},"tools":[{"name":"echo"}]}}
    ;
    const submitted =
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","tool_choice":{"allowed":["ghost"]}}}
    ;
    try expectCodes(
        \\[
    ++ advertised ++
        \\,
    ++ submitted ++
        \\,
        \\{"type":"error.response","id":"x1","in_reply_to":"q1","payload":{"error":{"code":"unsupported_feature",
        \\"details":{"feature":"run.tool_selection","reason":"unsatisfiable","tool":"ghost"}}}}]
    , &.{});

    try expectCodes(
        \\[
    ++ advertised ++
        \\,
    ++ submitted ++
        \\,
        \\{"type":"error.response","id":"x1","in_reply_to":"q1","payload":{"error":{"code":"unsupported_feature",
        \\"details":{"feature":"run.tool_selection","reason":"unsatisfiable","tool":""}}}}]
    , &.{"unsatisfiable_control"});
}

test "a fixed result is compared exactly, past the width a double carries" {
    const descriptor =
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native","constraints":{"fixed_result":{"n":9007199254740993}}}}}}
    ;
    const submitted =
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object"}}}
    ;
    const admitted_run =
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}}
    ;
    try expectCodes(
        \\[
    ++ descriptor ++ "," ++ submitted ++ "," ++ admitted_run ++
        \\,
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":9007199254740992.0}}}]
    , &.{"unapplied_control"});

    try expectCodes(
        \\[
    ++ descriptor ++ "," ++ submitted ++ "," ++ admitted_run ++
        \\,
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":9007199254740993}}}]
    , &.{});
}

test "an escaped pointer token resolves to the member whose name carries the slash" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native"}}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"$ref":"#/$defs/a~1b~0c"}},
        \\"$defs":{"a/b~c":{"type":"integer"}}}}},
        \\{"type":"error.response","id":"x1","in_reply_to":"q1","payload":{"error":{"code":"internal_error"}}}]
    , &.{});
}

test "an open past the tool count the endpoint disclosed is refused for that bound" {
    const bounded =
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tools.provide":{"level":"native","limits":{"max_tools":1}}}}}
    ;
    const opened =
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tools":[{"name":"one"},{"name":"two"}]}}
    ;
    try expectCodes(
        \\[
    ++ bounded ++ "," ++ opened ++
        \\,
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"unsupported_feature",
        \\"details":{"feature":"action.tools.provide","reason":"unsatisfiable","tool":"two"}}}}]
    , &.{});

    try expectCodes(
        \\[
    ++ bounded ++ "," ++ opened ++
        \\,
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"internal_error"}}}]
    , &.{"unavailable_capability"});
}

test "a magnitude past what an i128 holds is not an exact integer" {
    try std.testing.expect(integralFloat(0x1p127) == null);
    try std.testing.expect(integralFloat(-0x1p127).? == std.math.minInt(i128));
    try std.testing.expect(integralFloat(0x1p126).? == 1 << 126);
    try std.testing.expect(integralFloat(1.5) == null);
    try std.testing.expect(integralFloat(std.math.inf(f64)) == null);

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native","constraints":{"fixed_result":
        \\{"n":170141183460469231731687303715884105728.0}}}}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object"}}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":170141183460469231731687303715884105728.0}}}]
    , &.{});
}

test "the bound that speaks is the one earliest in the payload, counting indices as numbers" {
    try std.testing.expect(pointerLess("/payload/tools/2", "/payload/tools/10"));
    try std.testing.expect(!pointerLess("/payload/tools/10", "/payload/tools/2"));
    try std.testing.expect(pointerLess("/payload/tool_sources/0/kind", "/payload/tool_sources/2"));
    try std.testing.expect(pointerLess("/payload/tool_sources/2", "/payload/tool_sources/2/kind"));

    const bounded =
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],
        \\"limits":{"max_sources":2,"transports":["process"]}}}}}
    ;
    const opened =
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"a","kind":"hosted"},{"id":"b","kind":"process"},{"id":"c","kind":"process"}]}}
    ;
    try expectCodes(
        \\[
    ++ bounded ++ "," ++ opened ++
        \\,
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"unsupported_feature",
        \\"details":{"feature":"action.tool_sources.attach","reason":"unsatisfiable","source":"a"}}}}]
    , &.{});

    try expectCodes(
        \\[
    ++ bounded ++ "," ++ opened ++
        \\,
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"unsupported_feature",
        \\"details":{"feature":"action.tool_sources.attach","reason":"unsatisfiable","source":"c"}}}}]
    , &.{"unavailable_capability"});

    const wide =
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],
        \\"limits":{"max_sources":10,"transports":["process"]}}}}}
    ;
    const many =
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"s0","kind":"process"},{"id":"s1","kind":"process"},{"id":"s2","kind":"hosted"},{"id":"s3","kind":"process"},{"id":"s4","kind":"process"},{"id":"s5","kind":"process"},{"id":"s6","kind":"process"},{"id":"s7","kind":"process"},{"id":"s8","kind":"process"},{"id":"s9","kind":"process"},{"id":"s10","kind":"process"}]}}
    ;
    try expectCodes(
        \\[
    ++ wide ++ "," ++ many ++
        \\,
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"unsupported_feature",
        \\"details":{"feature":"action.tool_sources.attach","reason":"unsatisfiable","source":"s2"}}}}]
    , &.{});

    try expectCodes(
        \\[
    ++ wide ++ "," ++ many ++
        \\,
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"unsupported_feature",
        \\"details":{"feature":"action.tool_sources.attach","reason":"unsatisfiable","source":"s10"}}}}]
    , &.{"unavailable_capability"});
}

test "a completion is judged against the schema its own definitions describe" {
    const declared =
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native"}}}}
    ;
    const submitted =
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","required":["n"],
        \\"properties":{"n":{"$ref":"#/$defs/count"}},"$defs":{"count":{"type":"integer"}}}}}
    ;
    const started =
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}}
    ;
    try expectCodes(
        \\[
    ++ declared ++ "," ++ submitted ++ "," ++ started ++
        \\,
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":1}}}]
    , &.{});

    try expectCodes(
        \\[
    ++ declared ++ "," ++ submitted ++ "," ++ started ++
        \\,
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":"one"}}}]
    , &.{"unapplied_control"});
}

test "a reservation the endpoint never advertised a queue for is the capability missing" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"queued","effective_delivery":"queue","status":"queued"}}]
    , &.{ "unavailable_capability", "missing_run_started", "missing_run_terminal" });

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"session.message.delivery.queue":{"level":"degraded"}}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s","delivery":"auto"}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"queued","effective_delivery":"queue","status":"queued"}}]
    , &.{ "undisclosed_queue_limit", "degraded_without_optin", "missing_run_started", "missing_run_terminal" });

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"session.message.delivery.queue":{"level":"degraded"}},
        \\"limits":{"max_active_runs_per_session":5,"max_queued_runs_per_session":2}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","allow_degraded_features":["session.message.delivery.queue"]}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"queued","effective_delivery":"queue","status":"queued"}}]
    , &.{ "missing_run_started", "missing_run_terminal" });
}

test "a schema this interpreter cannot fully evaluate is refused, not waved through" {
    {
        var plain = try std.json.parseFromSlice(std.json.Value, std.testing.allocator,
            \\{"type":"object","properties":{"n":{"type":"string"}}}
        , .{});
        defer plain.deinit();
        try std.testing.expect(try jsonschema.schemaDefect(std.testing.allocator, plain.value, plain.value) == null);
    }
    {
        var bounded = try std.json.parseFromSlice(std.json.Value, std.testing.allocator,
            \\{"type":"object","properties":{"n":{"type":"string","maxLength":2}}}
        , .{});
        defer bounded.deinit();
        try std.testing.expect(try jsonschema.schemaDefect(std.testing.allocator, bounded.value, bounded.value) == null);
    }
    {
        var unsupported = try std.json.parseFromSlice(std.json.Value, std.testing.allocator,
            \\{"type":"object","maxProperties":2}
        , .{});
        defer unsupported.deinit();
        const found = try jsonschema.schemaDefect(std.testing.allocator, unsupported.value, unsupported.value);
        try std.testing.expectEqualStrings("maxProperties", found.?);
    }

    const declared =
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native"}}}}
    ;
    const tail =
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":"xxxxxxxx"}}}]
    ;
    try expectCodes(
        \\[
    ++ declared ++
        \\,
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"type":"string","maxLength":2}}}}},
    ++ tail, &.{"unapplied_control"});

    try expectCodes(
        \\[
    ++ declared ++
        \\,
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","maxProperties":2}}},
    ++ tail, &.{"unsatisfiable_control"});

    try expectCodes(
        \\[
    ++ declared ++
        \\,
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"type":"string"}}}}},
    ++ tail, &.{});

    try expectCodes(
        \\[
    ++ declared ++
        \\,
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"type":"string","pattern":"^x+$"}}}}},
    ++ tail, &.{"unsatisfiable_control"});

    try expectCodes(
        \\[
    ++ declared ++
        \\,
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"items":[{"type":"string"}]}}}}},
    ++ tail, &.{"unsatisfiable_control"});

    try expectCodes(
        \\[
    ++ declared ++
        \\,
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"enum":"notalist"}}}}},
    ++ tail, &.{"unsatisfiable_control"});
}

const MetaschemaCase = struct {
    schema: []const u8,
    result: []const u8 = "\"xxxxxxxx\"",
    codes: []const []const u8,
};

test "a keyword value the metaschema rejects is refused at submission, as the oracle refuses it" {
    const head =
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native"}}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":
    ;
    const middle =
        \\}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":
    ;
    const tail =
        \\}}}]
    ;
    const refused: []const []const u8 = &.{"unsatisfiable_control"};
    const unapplied: []const []const u8 = &.{"unapplied_control"};
    const clean: []const []const u8 = &.{};
    const cases = [_]MetaschemaCase{
        .{ .schema =
        \\{"type":"object","properties":{"n":{"minimum":"x"}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"type":"nonsense"}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"maxLength":-1}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"required":"nope"}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":"notanobject"}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"pattern":"("}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"$ref":"https://example.com/x"}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"$ref":"#/$defs/missing"}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"array"}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"minimum":1}}}
        , .codes = clean },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"type":["string","string"]}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"required":["a","a"]}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"allOf":[]}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"uniqueItems":"yes"}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"title":5}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"items":5}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"$defs":{"z":5}}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"minItems":1.5}}}
        , .codes = refused },
        .{ .schema =
        \\{"type":"object","properties":{"n":{"$ref":"#/title"}},"title":"hello"}
        , .codes = refused },
        .{
            .schema =
            \\{"type":"object","properties":{"n":{"minItems":1.0}}}
            ,
            .result = "[1,2]",
            .codes = clean,
        },
        .{
            .schema =
            \\{"type":"object","anyOf":[{"type":"object"}],"properties":{"n":{"$ref":"#/anyOf/0"}}}
            ,
            .result = "1",
            .codes = unapplied,
        },
        .{ .schema =
        \\{"type":"object","properties":{"n":true}}
        , .codes = clean },
        .{
            .schema =
            \\{"type":"object","properties":{"n":{"oneOf":[{"$ref":"#/$defs/a"}]}},
            \\"$defs":{"a":{"$ref":"#/$defs/b"},"b":{"$ref":"#/$defs/a"}}}
            ,
            .result =
            \\{"type":"x"}
            ,
            .codes = unapplied,
        },
        .{
            .schema =
            \\{"type":"object","properties":{"n":{"oneOf":[false]}}}
            ,
            .result =
            \\{"type":"x"}
            ,
            .codes = unapplied,
        },
    };
    for (cases) |entry| {
        const trace = try std.mem.concat(
            std.testing.allocator,
            u8,
            &.{ head, entry.schema, middle, entry.result, tail },
        );
        defer std.testing.allocator.free(trace);
        expectCodes(trace, entry.codes) catch |raised| {
            std.debug.print("case: {s}\n", .{entry.schema});
            return raised;
        };
    }
}

test "a reference that closes a cycle is walked once, not forever" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native"}}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"$ref":"#/$defs/a"}},
        \\"$defs":{"a":{"$ref":"#/$defs/b"},"b":{"$ref":"#/$defs/a"}}}}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":1}}}]
    , &.{"unapplied_control"});
}

test "a reference into a keyword that holds data is judged as the schema it names" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native"}}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"$ref":"#/const/x"}},
        \\"const":{"x":{"enum":5}}}}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":1}}}]
    , &.{"unsatisfiable_control"});
}

test "an advertised attach capability discloses the mode an open elects" {
    const tail =
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto"}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1","payload":{}}]
    ;
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"]}}}},
    ++ tail, &.{});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native"}}}},
    ++ tail, &.{"undisclosed_attach_modes"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["remote"]}}}},
    ++ tail, &.{"undisclosed_attach_modes"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"unavailable"}}}},
    ++ tail, &.{});
}

test "an escaped reference resolves the same way on both sides of the boundary" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native"}}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"$ref":"#/$defs/a~1b"}},
        \\"$defs":{"a/b":{"type":"integer"}}}}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":1}}}]
    , &.{});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"run.structured_output":{"level":"native"}}}},
        \\{"type":"session.message.submit.request","id":"q1","capability_revision":"v1","payload":{"session_id":"s",
        \\"delivery":"auto","output_schema":{"type":"object","properties":{"n":{"$ref":"#/$defs/a~1b"}},
        \\"$defs":{"a/b":{"type":"integer"}}}}},
        \\{"type":"session.message.submit.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","payload":
        \\{"session_id":"s","accepted":true,"run_id":"a","admission":"started","effective_delivery":"start","status":"running"}},
        \\{"type":"run.started","id":"e1","run_id":"a","session_id":"s","sequence":1,"capability_revision":"v1","payload":{}},
        \\{"type":"run.completed","id":"e2","run_id":"a","session_id":"s","sequence":2,"capability_revision":"v1",
        \\"payload":{"result":{"n":"one"}}}]
    , &.{"unapplied_control"});
}

test "a defect silences the bound beside it" {
    const bounded =
        \\{"type":"protocol.initialize.request","id":"i1","payload":{"participant":{"id":"control"}}},
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tools.provide":{"level":"native","limits":{"max_tools":1}}}}}
    ;
    const refused =
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"internal_error"}}}]
    ;
    try expectCodes(
        \\[
    ++ bounded ++
        \\,
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tools":[{"name":"one","execution_owner":"someone-else"},{"name":"two"}]}},
    ++ refused, &.{"wrong_tool_owner"});

    try expectCodes(
        \\[
    ++ bounded ++
        \\,
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tools":[{"name":"one","source":"nowhere"},{"name":"two"}]}},
    ++ refused, &.{"unmatched_tool_source"});

    try expectCodes(
        \\[
    ++ bounded ++
        \\,
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tools":[{"name":"one","execution_owner":"control"},{"name":"two"}]}},
    ++ refused, &.{"unavailable_capability"});
}

test "an attachment reusing an id the session already resolves outranks the bound" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"],"limits":{"max_sources":1}}},
        \\"sources":[{"id":"already","kind":"process"}]}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"already","kind":"process"},{"id":"fresh","kind":"process"}]}},
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"internal_error"}}}]
    , &.{"duplicate_tool_source"});
}

test "a descriptor, a catalog and a snapshot each name their own duplicate source" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"]}},
        \\"sources":[{"id":"twice","kind":"process"},{"id":"twice","kind":"process"}]}}]
    , &.{"duplicate_tool_source"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tools.list":{"level":"native"}},"sources":[{"id":"one","kind":"process"}]}},
        \\{"type":"action.tools.list.request","id":"t1","capability_revision":"v1","payload":{}},
        \\{"type":"action.tools.list.response","id":"t2","in_reply_to":"t1","capability_revision":"v1",
        \\"payload":{"sources":[{"id":"twice","kind":"process"},{"id":"twice","kind":"process"}],"tools":[]}}]
    , &.{"duplicate_tool_source"});

    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"]}},"sources":[]}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"files","kind":"process"}]}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":
        \\{"session_id":"s","sources":[{"id":"files","kind":"process"},{"id":"files","kind":"process"}]}}]
    , &.{"duplicate_tool_source"});
}

test "an open the endpoint refused publishes nothing the union check should judge" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"]}},"sources":[]}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"files","kind":"process"}]}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":
        \\{"session_id":"s","sources":[{"id":"files","kind":"process"}]}},
        \\{"type":"session.open.request","id":"o3","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"dup","kind":"process"},{"id":"dup","kind":"process"}]}},
        \\{"type":"session.open.response","id":"o4","in_reply_to":"o3","capability_revision":"v1","payload":
        \\{"session_id":"s","sources":[{"id":"files","kind":"process"},{"id":"files","kind":"process"}]}}]
    , &.{"duplicate_tool_source"});
}

test "a state snapshot declaring one source twice is a collision the open did not make" {
    const opened =
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"]}},"sources":[]}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"files","kind":"process"}]}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":
        \\{"session_id":"s","sources":[{"id":"files","kind":"process"}]}},
        \\{"type":"session.state.request","id":"q1","session_id":"s","payload":{"session_id":"s"}},
        \\{"type":"session.state.response","id":"q2","in_reply_to":"q1","session_id":"s","payload":
        \\{"session_id":"s","status":"idle","updated_at_ms":1,"sources":
    ;
    try expectCodes(opened ++
        \\[{"id":"files","kind":"process"},{"id":"files","kind":"process"}]}}]
    , &.{"duplicate_tool_source"});
    try expectCodes(opened ++
        \\[{"id":"files","kind":"process"}]}}]
    , &.{});
}

test "a refreshed descriptor claiming an attached id is a collision, not a redeclaration" {
    const opened =
        \\[{"type":"capabilities.request","id":"c1","payload":{}},
        \\{"type":"capabilities.response","id":"k1","in_reply_to":"c1","capability_revision":"v1","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"]}},"sources":[]}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tool_sources":[{"id":"files","kind":"process"}]}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":
        \\{"session_id":"s","sources":[{"id":"files","kind":"process"}]}},
        \\{"type":"capabilities.updated","id":"u1","capability_revision":"v2","payload":{"previous_revision":"v1"}},
        \\{"type":"capabilities.request","id":"c2","payload":{}},
        \\{"type":"capabilities.response","id":"k2","in_reply_to":"c2","capability_revision":"v2","payload":{"features":
        \\{"action.tool_sources.attach":{"level":"native","modes":["session_open"]}},"sources":
    ;
    try expectCodes(opened ++
        \\[{"id":"files","kind":"process"}]}}]
    , &.{"duplicate_tool_source"});

    try expectCodes(opened ++
        \\[{"id":"other","kind":"process"}]}}]
    , &.{});
}

fn countingWith(allocator: std.mem.Allocator, trace: []const u8, types: []const PackedType) !usize {
    var parsed = try std.json.parseFromSlice(std.json.Value, allocator, trace, .{});
    defer parsed.deinit();
    var machine = Machine.init(allocator);
    defer machine.deinit();
    machine.packs = .{ .types = types };
    for (parsed.value.array.items, 0..) |envelope, index| try machine.apply(index, envelope);
    try machine.close();
    var stale: usize = 0;
    for (machine.diagnostics.items) |diagnostic| {
        if (std.mem.eql(u8, diagnostic.code, code_stale_capability_revision)) stale += 1;
    }
    return stale;
}

test "a packed exchange is correlated by the reply its pack declares" {
    const storage = [_]PackedType{
        .{ .name = "x", .role = "request", .response = "x.done" },
        .{ .name = "x.done", .role = "response" },
    };
    const trace =
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"x","id":"q1","capability_revision":"v1","payload":{}},
        \\{"type":"x.done","id":"r1","in_reply_to":"q1","capability_revision":"v2","payload":{}}]
    ;
    const allocator = std.testing.allocator;
    const unwired = try countingWith(allocator, trace, &.{});
    const wired = try countingWith(allocator, trace, &storage);
    try std.testing.expectEqual(unwired + 1, wired);
}

test "a session records a provided name once, however many opens supply it" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tools.provide":{"level":"native"}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tools":[{"name":"echo"}]}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":{"session_id":"s"}},
        \\{"type":"session.open.request","id":"o3","capability_revision":"v1","payload":{"session_id":"s",
        \\"tools":[{"name":"echo"}]}},
        \\{"type":"session.open.response","id":"o4","in_reply_to":"o3","capability_revision":"v1","payload":{"session_id":"s"}},
        \\{"type":"capabilities.updated","id":"k2","capability_revision":"v2","payload":{"previous_revision":"v1"}},
        \\{"type":"capabilities.response","id":"k3","capability_revision":"v2","payload":{"features":
        \\{"action.tools.provide":{"level":"native"}},"tools":[{"name":"echo"}]}}]
    , &.{"duplicate_tool_name"});
}

test "the earliest defect speaks" {
    const declared =
        \\{"type":"protocol.initialize.request","id":"i1","payload":{"participant":{"id":"control"}}},
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"action.tools.provide":{"level":"native"}}}}
    ;
    const answered =
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":{"session_id":"s","status":"idle"}}]
    ;
    try expectCodes(
        \\[
    ++ declared ++
        \\,
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tools":[{"name":"a","source":"nowhere"},{"name":"a"}]}},
    ++ answered, &.{"unmatched_tool_source"});

    try expectCodes(
        \\[
    ++ declared ++
        \\,
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tools":[{"name":"a"},{"name":"a"},{"name":"b","source":"nowhere"}]}},
    ++ answered, &.{"duplicate_tool_name"});

    try expectCodes(
        \\[
    ++ declared ++
        \\,
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tools":[{"name":"a","execution_owner":"mallory"},{"name":"a"}]}},
    ++ answered, &.{"wrong_tool_owner"});
}

test "a catalog is compared by the ids it resolves, not the rows it printed" {
    const advertised =
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"models.list":{"level":"native"}}}}
    ;
    try expectCodes(
        \\[
    ++ advertised ++
        \\,
        \\{"type":"models.response","id":"m1","capability_revision":"v1","payload":{"models":[{"id":"a"},{"id":"a"}]}},
        \\{"type":"models.response","id":"m2","capability_revision":"v1","payload":{"models":[{"id":"a"},{"id":"b"}]}}]
    , &.{ "duplicate_model_id", "unannounced_catalog_change" });

    try expectCodes(
        \\[
    ++ advertised ++
        \\,
        \\{"type":"models.response","id":"m1","capability_revision":"v1","payload":{"models":[{"id":"a"},{"id":"a"}]}},
        \\{"type":"models.response","id":"m2","capability_revision":"v1","payload":{"models":[{"id":"a"}]}}]
    , &.{"duplicate_model_id"});
}

test "accepted model switches require matching canonical updates but unchanged switches are idempotent" {
    const advertised =
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"session.model.switch":{"level":"native"}}}},
        \\{"type":"session.open.response","id":"o1","capability_revision":"v1","payload":
        \\{"session_id":"s","current_model_id":"m1"}},
    ;
    const switch_request =
        \\{"type":"session.model.switch.request","id":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","model_id":"m2"}},
    ;
    const switch_response =
        \\{"type":"session.model.switch.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","model_id":"m2"}}
    ;
    try expectCodes(advertised ++ switch_request ++ switch_response ++
        \\,{"type":"session.state.updated","id":"u1","session_id":"s","payload":{"session_id":"s","current_model_id":"m1"}}]
    , &.{"session_state_mismatch"});
    try expectCodes(advertised ++ switch_request ++ switch_response ++
        \\,{"type":"session.state.updated","id":"u1","session_id":"s","payload":{"session_id":"s","current_model_id":"m2"}}]
    , &.{});
    try expectCodes(advertised ++ switch_request ++
        \\{"type":"session.model.switch.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","session_id":"other","payload":
        \\{"session_id":"other","model_id":"m2"}}]
    , &.{ "scope_mismatch", "scope_mismatch" });
    try expectCodes(advertised ++
        \\{"type":"session.model.switch.request","id":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","model_id":"m1"}},
        \\{"type":"session.model.switch.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","model_id":"m1"}}]
    , &.{});
}

test "core model switch needs no optional capability gate" {
    try expectCodes(
        \\[{"type":"session.open.response","id":"o1","payload":{"session_id":"s","current_model_id":"m1"}},
        \\{"type":"session.model.switch.request","id":"q1","session_id":"s","payload":{"session_id":"s","model_id":"m1"}},
        \\{"type":"session.model.switch.response","id":"r1","in_reply_to":"q1","session_id":"s","payload":{"session_id":"s","model_id":"m1"}}]
    , &.{});
}

test "switch anchored catalog checks the named model and session" {
    const prefix =
        \\[{"type":"capabilities.response","id":"c1","capability_revision":"v1","payload":{"features":{"models.list":{"level":"native"}}}},
        \\{"type":"session.open.response","id":"o1","payload":{"session_id":"s","current_model_id":"m1"}},
        \\{"type":"session.model.switch.request","id":"q1","session_id":"s","payload":{"session_id":"s","model_id":"m2"}},
        \\{"type":"session.model.switch.response","id":"r1","in_reply_to":"q1","session_id":"s","payload":{"session_id":"s","model_id":"m2"}},
        \\{"type":"session.state.updated","id":"u1","session_id":"s","payload":{"session_id":"s","current_model_id":"m2"}},
    ;
    try expectCodes(prefix ++
        \\{"type":"models.response","id":"m1","capability_revision":"v1","payload":{"session_id":"s","current_model_id":"m1","as_of_model_event":{"switch_request_id":"q1"},"models":[{"id":"m1"},{"id":"m2"}]}}]
    , &.{"session_state_mismatch"});
    try expectCodes(prefix ++
        \\{"type":"models.response","id":"m1","capability_revision":"v1","payload":{"session_id":"other","current_model_id":"m2","as_of_model_event":{"switch_request_id":"q1"},"models":[{"id":"m1"},{"id":"m2"}]}}]
    , &.{"scope_mismatch"});
}

test "provider attachment protects existing aliases and licenses catalog expansion" {
    const advertised =
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"models.list":{"level":"native"},"action.providers.attach":{"level":"native","modes":["session_live"]}}}},
        \\{"type":"models.response","id":"m1","capability_revision":"v1","payload":{"session_id":"s",
        \\"models":[{"id":"m1","provider_id":"p1"}],"providers":[{"id":"p1"}]}},
    ;
    const expanded =
        \\{"type":"models.response","id":"m2","capability_revision":"v1","payload":{"session_id":"s",
        \\"models":[{"id":"m1","provider_id":"p1"}],"providers":[{"id":"p1"},{"id":"p2"}]}}]
    ;
    try expectCodes(advertised ++ expanded, &.{"unannounced_catalog_change"});
    try expectCodes(advertised ++
        \\{"type":"session.provider.attach.request","id":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","provider":{"id":"p2","provider_id":"upstream"}}},
        \\{"type":"session.provider.attach.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","provider_id":"p2"}},
    ++ expanded, &.{});
    try expectCodes(advertised ++
        \\{"type":"session.provider.attach.request","id":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","provider":{"id":"p2","provider_id":"upstream"}}},
        \\{"type":"session.provider.attach.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","provider_id":"p2"}},
        \\{"type":"models.response","id":"m2","capability_revision":"v1","payload":{"session_id":"s",
        \\"models":[{"id":"m1","provider_id":"p1"}],"providers":[{"id":"p1"}]}}]
    , &.{"unmatched_provider"});
    try expectCodes(advertised ++
        \\{"type":"session.provider.attach.request","id":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","provider":{"id":"p1","provider_id":"upstream"}}},
        \\{"type":"session.provider.attach.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","provider_id":"p1"}}]
    , &.{"duplicate_provider"});
    try expectCodes(advertised ++
        \\{"type":"session.provider.attach.request","id":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","provider":{"id":"p2","provider_id":"upstream"}}},
        \\{"type":"session.provider.attach.response","id":"r1","in_reply_to":"q1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","provider_id":"different"}}]
    , &.{"scope_mismatch"});
}

const interactive =
    \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
    \\{"tools":{"level":"native"},"permissions":{"level":"native"},"user_input":{"level":"native"}}}},
++ admitted ++
    \\,
    \\{"type":"run.started","id":"e0","run_id":"run","session_id":"s","sequence":1,"payload":{}},
;

test "a tool call is requested once, starts once, and settles once" {
    try expectCodes(interactive ++
        \\{"type":"action.call.requested","id":"c1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":{"tool_call_id":"t","name":"echo","execution_owner":"agent"}},
        \\{"type":"action.call.started","id":"c2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":{"tool_call_id":"t","execution_owner":"agent"}},
        \\{"type":"action.call.progress","id":"c3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":{"tool_call_id":"t","execution_owner":"agent","progress":{}}},
        \\{"type":"action.call.completed","id":"c4","run_id":"run","session_id":"s","sequence":5,"capability_revision":"v1","payload":{"tool_call_id":"t","execution_owner":"agent","result":{}}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":6,"payload":{}}]
    , &.{});

    try expectCodes(interactive ++
        \\{"type":"action.call.requested","id":"c1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":{"tool_call_id":"t","name":"echo","execution_owner":"agent"}},
        \\{"type":"action.call.requested","id":"c2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":{"tool_call_id":"t","name":"echo","execution_owner":"agent"}},
        \\{"type":"action.call.cancelled","id":"c3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":{"tool_call_id":"t","execution_owner":"agent"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":5,"payload":{}}]
    , &.{"illegal_tool_transition"});

    try expectCodes(interactive ++
        \\{"type":"action.call.requested","id":"c1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":{"tool_call_id":"t","name":"echo","execution_owner":"agent"}},
        \\{"type":"action.call.started","id":"c2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":{"tool_call_id":"t","execution_owner":"agent"}},
        \\{"type":"action.call.started","id":"c3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":{"tool_call_id":"t","execution_owner":"agent"}},
        \\{"type":"action.call.completed","id":"c4","run_id":"run","session_id":"s","sequence":5,"capability_revision":"v1","payload":{"tool_call_id":"t","execution_owner":"agent","result":{}}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":6,"payload":{}}]
    , &.{"illegal_tool_transition"});

    try expectCodes(interactive ++
        \\{"type":"action.call.requested","id":"c1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":{"tool_call_id":"t","name":"echo","execution_owner":"agent"}},
        \\{"type":"action.call.started","id":"c2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":{"tool_call_id":"t","execution_owner":"agent"}},
        \\{"type":"action.call.completed","id":"c3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":{"tool_call_id":"t","execution_owner":"agent","result":{}}},
        \\{"type":"action.call.cancelled","id":"c4","run_id":"run","session_id":"s","sequence":5,"capability_revision":"v1","payload":{"tool_call_id":"t","execution_owner":"agent"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":6,"payload":{}}]
    , &.{"illegal_tool_transition"});
}

const permission_asked =
    \\{"type":"action.permission.requested","id":"p1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":
    \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","title":"Allow?","choices":[{"id":"allow","label":"Allow"}]}},
;

test "an interaction is requested once and resolved once" {
    try expectCodes(interactive ++ permission_asked ++
        \\{"type":"action.permission.requested","id":"p2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","title":"Allow?","choices":[{"id":"allow","label":"Allow"}]}},
        \\{"type":"action.permission.resolved","id":"p3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":5,"payload":{}}]
    , &.{"duplicate_interaction"});

    try expectCodes(interactive ++ permission_asked ++
        \\{"type":"action.permission.resolved","id":"p2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"action.permission.resolved","id":"p3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":5,"payload":{}}]
    , &.{"duplicate_interaction"});
}

test "a resolution event answers a pending interaction of its own kind" {
    try expectCodes(interactive ++
        \\{"type":"action.permission.resolved","id":"p1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":3,"payload":{}}]
    , &.{"unmatched_interaction"});

    try expectCodes(interactive ++
        \\{"type":"user.input.requested","id":"u1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","title":"Name?","questions":[{"id":"name","kind":"text","prompt":"Name?"}]}},
        \\{"type":"action.permission.resolved","id":"p1","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","outcome":"resolved"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{"unmatched_interaction"});
}

test "a resolution event repeats the requester and responder its request declared" {
    try expectCodes(interactive ++ permission_asked ++
        \\{"type":"action.permission.resolved","id":"p2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"someone","responded_by":"user","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{"wrong_interaction_responder"});

    try expectCodes(interactive ++ permission_asked ++
        \\{"type":"action.permission.resolved","id":"p2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"intruder","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{"wrong_interaction_responder"});
}

test "a resolved permission picks a choice its request offered" {
    try expectCodes(interactive ++ permission_asked ++
        \\{"type":"action.permission.resolved","id":"p2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","outcome":"resolved","choice_id":"deny"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{"unmatched_interaction"});
}

const input_asked =
    \\{"type":"user.input.requested","id":"u1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":
    \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","title":"About you","questions":[
    \\{"id":"name","kind":"text","prompt":"Name?","required":true},
    \\{"id":"color","kind":"single_choice","prompt":"Color?","options":[{"id":"red","label":"Red"},{"id":"blue","label":"Blue"}]},
    \\{"id":"tags","kind":"multi_choice","prompt":"Tags?","options":[{"id":"a","label":"A"},{"id":"b","label":"B"}]}]}},
;

const input_withdrawn =
    \\{"type":"user.input.resolved","id":"u2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
    \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","status":"cancelled"}},
    \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
;

test "a resolution request answers a pending interaction of its own kind" {
    const granted =
        \\{"type":"action.permission.resolve.request","id":"q1","run_id":"run","session_id":"s","capability_revision":"v1","payload":
        \\{"interaction_id":"i","run_id":"run","session_id":"s","requested_by":"agent","responded_by":"user","granted":true}},
    ;
    try expectCodes(interactive ++ granted ++
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":2,"payload":{}}]
    , &.{"unmatched_interaction"});

    try expectCodes(interactive ++ input_asked ++ granted ++ input_withdrawn, &.{"unmatched_interaction"});
}

test "only a prompt opened for cancellation may be cancelled" {
    const cancel =
        \\{"type":"user.input.cancel.request","id":"q1","run_id":"run","session_id":"s","capability_revision":"v1","payload":
        \\{"interaction_id":"i","run_id":"run","session_id":"s","requested_by":"agent","responded_by":"user"}},
    ;
    try expectCodes(interactive ++ input_asked ++ cancel ++ input_withdrawn, &.{"unmatched_interaction"});

    try expectCodes(interactive ++
        \\{"type":"user.input.requested","id":"u1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","title":"Name?","allow_cancel":true,
        \\"questions":[{"id":"name","kind":"text","prompt":"Name?"}]}},
    ++ cancel ++ input_withdrawn, &.{});
}

test "a resolution request names the requester and responder its interaction declared" {
    const resolved =
        \\{"type":"action.permission.resolved","id":"p2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    ;
    try expectCodes(interactive ++ permission_asked ++
        \\{"type":"action.permission.resolve.request","id":"q1","run_id":"run","session_id":"s","capability_revision":"v1","payload":
        \\{"interaction_id":"i","run_id":"run","session_id":"s","requested_by":"agent","responded_by":"intruder","granted":true,"choice_id":"allow"}},
    ++ resolved, &.{"wrong_interaction_responder"});

    try expectCodes(interactive ++ permission_asked ++
        \\{"type":"action.permission.resolve.request","id":"q1","run_id":"run","session_id":"s","capability_revision":"v1","payload":
        \\{"interaction_id":"i","run_id":"run","session_id":"s","requested_by":"someone","responded_by":"user","granted":true,"choice_id":"allow"}},
    ++ resolved, &.{"wrong_interaction_responder"});
}

test "a resolution request is scoped by the run its payload names" {
    try expectCodes(interactive ++ permission_asked ++
        \\{"type":"action.permission.resolve.request","id":"q1","session_id":"s","capability_revision":"v1","payload":
        \\{"interaction_id":"i","run_id":"run","session_id":"s","requested_by":"agent","responded_by":"user","granted":true,"choice_id":"allow"}},
        \\{"type":"action.permission.resolved","id":"p2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{});
}

const answering =
    \\{"type":"user.input.resolve.request","id":"q1","run_id":"run","session_id":"s","capability_revision":"v1","payload":
    \\{"interaction_id":"i","run_id":"run","session_id":"s","requested_by":"agent","responded_by":"user","answers":
;

test "an answer names a question its prompt asked, and answers it once" {
    try expectCodes(interactive ++ input_asked ++ answering ++
        \\[{"question_id":"name","text":"Ada"},{"question_id":"color","selected_option_ids":["red"]},
        \\{"question_id":"tags","selected_option_ids":["a","b"]}]}},
    ++ input_withdrawn, &.{});

    try expectCodes(interactive ++ input_asked ++ answering ++
        \\[{"question_id":"name","text":"Ada"},{"question_id":"age","text":"36"}]}},
    ++ input_withdrawn, &.{"unmatched_interaction"});

    try expectCodes(interactive ++ input_asked ++ answering ++
        \\[{"question_id":"name","text":"Ada"},{"question_id":"name","text":"Bea"}]}},
    ++ input_withdrawn, &.{"unmatched_interaction"});
}

test "an answer takes the shape its question asks for" {
    try expectCodes(interactive ++ input_asked ++ answering ++
        \\[{"question_id":"name","text":""}]}},
    ++ input_withdrawn, &.{"unmatched_interaction"});

    try expectCodes(interactive ++ input_asked ++ answering ++
        \\[{"question_id":"name","text":"Ada"},{"question_id":"color","text":"red"}]}},
    ++ input_withdrawn, &.{"unmatched_interaction"});

    try expectCodes(interactive ++ input_asked ++ answering ++
        \\[{"question_id":"name","text":"Ada"},{"question_id":"color","selected_option_ids":["red","blue"]}]}},
    ++ input_withdrawn, &.{"unmatched_interaction"});

    try expectCodes(interactive ++ input_asked ++ answering ++
        \\[{"question_id":"name","text":"Ada"},{"question_id":"tags","selected_option_ids":["a","z"]}]}},
    ++ input_withdrawn, &.{"unmatched_interaction"});
}

test "a required question must be answered" {
    try expectCodes(interactive ++ input_asked ++ answering ++
        \\[{"question_id":"color","selected_option_ids":["red"]}]}},
    ++ input_withdrawn, &.{"unmatched_interaction"});
}

test "a submitted resolution event is held to the same answers as a request" {
    try expectCodes(interactive ++ input_asked ++
        \\{"type":"user.input.resolved","id":"u2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","status":"submitted",
        \\"answers":[{"question_id":"name","text":"Ada"},{"question_id":"age","text":"36"}]}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{"unmatched_interaction"});
}

const controlled =
    \\[{"type":"protocol.initialize.request","id":"i0","payload":{"participant":{"id":"control"}}},
    \\{"type":"protocol.initialize.response","id":"i1","in_reply_to":"i0","payload":{"endpoint":{"id":"agent"}}},
    \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
    \\{"tools":{"level":"native"},"permissions":{"level":"native"}}}},
++ admitted ++
    \\,
    \\{"type":"run.started","id":"e0","run_id":"run","session_id":"s","sequence":1,"payload":{}},
;

const control_call =
    \\{"type":"action.call.requested","id":"c1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":
    \\{"tool_call_id":"t1","name":"echo","execution_owner":"control","interaction_id":"x","requested_by":"agent","responded_by":"control"}},
;

const control_result =
    \\{"type":"action.call.resolve.request","id":"rq","run_id":"run","session_id":"s","capability_revision":"v1","payload":
    \\{"interaction_id":"x","run_id":"run","session_id":"s","tool_call_id":"t1","requested_by":"agent","responded_by":"control","result":{"ok":true}}},
;

const control_accepted =
    \\{"type":"action.call.resolve.response","id":"rs","in_reply_to":"rq","run_id":"run","session_id":"s","capability_revision":"v1","payload":
    \\{"interaction_id":"x","run_id":"run","session_id":"s","tool_call_id":"t1","accepted":true}},
;

test "a call to a control-owned tool opens an interaction no other call holds" {
    try expectCodes(controlled ++ control_call ++
        \\{"type":"action.call.requested","id":"c2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t2","name":"echo","execution_owner":"control","interaction_id":"x","requested_by":"agent","responded_by":"control"}},
        \\{"type":"action.call.cancelled","id":"c3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","interaction_id":"x"}},
        \\{"type":"action.call.cancelled","id":"c4","run_id":"run","session_id":"s","sequence":5,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t2","execution_owner":"control","interaction_id":"x"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":6,"payload":{}}]
    , &.{"duplicate_interaction"});
}

test "an event derived from a resolution names the request it came from" {
    try expectCodes(controlled ++ control_call ++ control_result ++ control_accepted ++
        \\{"type":"action.call.started","id":"c2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","interaction_id":"x"}},
        \\{"type":"action.call.completed","id":"c3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","interaction_id":"x","request_id":"rq","result":{"ok":true}}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":5,"payload":{}}]
    , &.{"unmatched_interaction"});
}

test "a call resolution answers only a tool-call interaction" {
    try expectCodes(controlled ++
        \\{"type":"action.permission.requested","id":"p1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":
        \\{"interaction_id":"x","requested_by":"agent","responded_by":"control","title":"Allow?","choices":[{"id":"allow","label":"Allow"}]}},
    ++ control_result ++ control_accepted ++
        \\{"type":"action.permission.resolved","id":"p2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"x","requested_by":"agent","responded_by":"control","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{"unmatched_interaction"});
}

test "the later events of a control call answer to the interaction its request opened, named or not" {
    try expectCodes(controlled ++ control_call ++ control_result ++ control_accepted ++
        \\{"type":"action.call.started","id":"c2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","request_id":"rq"}},
        \\{"type":"action.call.completed","id":"c3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","request_id":"rq","result":{"ok":true}}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":5,"payload":{}}]
    , &.{});

    try expectCodes(controlled ++ control_call ++
        \\{"type":"action.call.started","id":"c2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control"}},
        \\{"type":"action.call.cancelled","id":"c3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":5,"payload":{}}]
    , &.{"illegal_tool_transition"});
}

test "an already-resolved refusal may name the acceptance that settled the call, whichever arm it took" {
    const retry_refused =
        \\{"type":"action.call.resolve.response","id":"rs2","in_reply_to":"rq2","run_id":"run","session_id":"s","capability_revision":"v1","payload":
        \\{"interaction_id":"x","run_id":"run","session_id":"s","tool_call_id":"t1","accepted":false,"reason":"already_resolved",
        \\"details":{"settlement_id":"rs"}}},
        \\{"type":"action.call.started","id":"c2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","interaction_id":"x","request_id":"rq"}},
    ;
    try expectCodes(controlled ++ control_call ++ control_result ++ control_accepted ++
        \\{"type":"action.call.resolve.request","id":"rq2","run_id":"run","session_id":"s","capability_revision":"v1","payload":
        \\{"interaction_id":"x","run_id":"run","session_id":"s","tool_call_id":"t1","requested_by":"agent","responded_by":"control","result":{"ok":true}}},
    ++ retry_refused ++
        \\{"type":"action.call.completed","id":"c3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","interaction_id":"x","request_id":"rq","result":{"ok":true}}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":5,"payload":{}}]
    , &.{});

    try expectCodes(controlled ++ control_call ++
        \\{"type":"action.call.resolve.request","id":"rq","run_id":"run","session_id":"s","capability_revision":"v1","payload":
        \\{"interaction_id":"x","run_id":"run","session_id":"s","tool_call_id":"t1","requested_by":"agent","responded_by":"control",
        \\"error":{"code":"tool_error","message":"boom"}}},
    ++ control_accepted ++
        \\{"type":"action.call.resolve.request","id":"rq2","run_id":"run","session_id":"s","capability_revision":"v1","payload":
        \\{"interaction_id":"x","run_id":"run","session_id":"s","tool_call_id":"t1","requested_by":"agent","responded_by":"control",
        \\"error":{"code":"tool_error","message":"boom"}}},
    ++ retry_refused ++
        \\{"type":"action.call.failed","id":"c3","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","interaction_id":"x","request_id":"rq","error":{"code":"tool_error","message":"boom"}}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":5,"payload":{}}]
    , &.{});
}

test "a resolution that arrives before its interaction opens is judged unknown" {
    try expectCodes(controlled ++ control_result ++ control_call ++ control_accepted ++
        \\{"type":"action.call.cancelled","id":"c2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","interaction_id":"x"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{"unmatched_interaction"});
}

test "a resolution of an unknown interaction is refused as unknown" {
    const refused =
        \\{"type":"action.call.resolve.response","id":"rs","in_reply_to":"rq","run_id":"run","session_id":"s","capability_revision":"v1","payload":
        \\{"interaction_id":"x","run_id":"run","session_id":"s","tool_call_id":"t1","accepted":false,"reason":
    ;
    const settled =
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":2,"payload":{}}]
    ;
    try expectCodes(controlled ++ control_result ++ refused ++
        \\"unknown_interaction"}},
    ++ settled, &.{});

    try expectCodes(controlled ++ control_result ++ refused ++
        \\"wrong_responder"}},
    ++ settled, &.{"unmatched_interaction"});

    try expectCodes(controlled ++ control_result ++ control_accepted ++ settled, &.{"unmatched_interaction"});
}

test "a call a permission gates is not held to the control-call rules" {
    try expectCodes(controlled ++
        \\{"type":"action.call.requested","id":"c1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","name":"echo","execution_owner":"agent"}},
        \\{"type":"action.permission.requested","id":"p1","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"p","tool_call_id":"t1","requested_by":"agent","responded_by":"control","title":"Allow?","choices":[{"id":"allow","label":"Allow"}]}},
        \\{"type":"action.permission.resolved","id":"p2","run_id":"run","session_id":"s","sequence":4,"capability_revision":"v1","payload":
        \\{"interaction_id":"p","requested_by":"agent","responded_by":"control","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"action.call.started","id":"c2","run_id":"run","session_id":"s","sequence":5,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"agent","interaction_id":"p"}},
        \\{"type":"action.call.completed","id":"c3","run_id":"run","session_id":"s","sequence":6,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"agent","interaction_id":"p","result":{}}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":7,"payload":{}}]
    , &.{});
}

const reattached =
    \\{"type":"session.open.request","id":"o1","payload":{"session_id":"s","recovery":
    \\{"recovered":true,"previous_run_id":"run","resume_cursor":"41"}}},
;

test "a run recovered without its history tolerates call resolutions it cannot place" {
    try expectCodes(
        \\[{"type":"protocol.initialize.request","id":"i0","payload":{"participant":{"id":"control"}}},
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{"tools":{"level":"native"}}}},
    ++ reattached ++
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","payload":{"session_id":"s","status":"running",
        \\"active_run_id":"run","recovery":{"recovered":true,"previous_run_id":"run","resume_cursor":"41"}}},
    ++ control_result ++ control_accepted ++
        \\{"type":"action.call.completed","id":"c1","run_id":"run","session_id":"s","sequence":42,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","interaction_id":"x","request_id":"rq","result":{"ok":true}}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":43,"payload":{}}]
    , &.{});
}

test "a run a recovered snapshot introduces tolerates resolutions it cannot place" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{"permissions":{"level":"native"}}}},
    ++ reattached ++
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","payload":{"session_id":"s","status":"running",
        \\"recovery":{"recovered":true,"previous_run_id":"run","resume_cursor":"41"}}},
        \\{"type":"session.state.request","id":"t1","payload":{"session_id":"s"}},
        \\{"type":"session.state.response","id":"t2","in_reply_to":"t1","payload":{"session_id":"s","status":"running","active_run_id":"run"}},
        \\{"type":"action.permission.resolved","id":"p1","run_id":"run","session_id":"s","sequence":42,"capability_revision":"v1","payload":
        \\{"interaction_id":"i","requested_by":"agent","responded_by":"user","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":43,"payload":{}}]
    , &.{});
}

const grep_catalogued =
    \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
    \\{"tools":{"level":"native"},"action.tools.list":{"level":"native"}},"sources":[{"id":"native","kind":"native"}],
    \\"tools":[{"name":"grep","execution_owner":"agent","source":"native","input_schema":{"type":"object"}}]}},
    \\{"type":"action.tools.list.request","id":"l1","capability_revision":"v1","payload":{"session_id":"s"}},
    \\{"type":"action.tools.list.response","id":"l2","in_reply_to":"l1","capability_revision":"v1","session_id":"s","payload":
    \\{"session_id":"s","sources":[{"id":"native","kind":"native"}],
    \\"tools":[{"name":"grep","execution_owner":"control","source":"native","input_schema":{"type":"object"}}]}},
;

fn grepCall(comptime owner: []const u8, comptime revision: []const u8) []const u8 {
    return "{\"type\":\"action.call.requested\",\"id\":\"c1\",\"run_id\":\"run\",\"session_id\":\"s\",\"sequence\":2," ++
        "\"capability_revision\":\"" ++ revision ++ "\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"run\"," ++
        "\"tool_call_id\":\"t1\",\"name\":\"grep\",\"execution_owner\":\"" ++ owner ++ "\",\"source\":\"native\"}}," ++
        "{\"type\":\"action.call.cancelled\",\"id\":\"c2\",\"run_id\":\"run\",\"session_id\":\"s\",\"sequence\":3," ++
        "\"capability_revision\":\"" ++ revision ++ "\",\"payload\":{\"tool_call_id\":\"t1\",\"execution_owner\":\"" ++ owner ++ "\"}}," ++
        "{\"type\":\"run.completed\",\"id\":\"e9\",\"run_id\":\"run\",\"session_id\":\"s\",\"sequence\":4,\"payload\":{}}]";
}

const started_run = admitted ++
    \\,
    \\{"type":"run.started","id":"e0","run_id":"run","session_id":"s","sequence":1,"payload":{}},
;

test "a call is held to the owner recorded by the tool its session provided" {
    try expectCodes(
        \\[{"type":"protocol.initialize.request","id":"i0","payload":{"participant":{"id":"control"}}},
        \\{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"tools":{"level":"native"},"action.tools.provide":{"level":"native"}},"sources":[{"id":"native","kind":"native"}]}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"tools":[{"name":"grep","execution_owner":"control","input_schema":{"type":"object"}}]}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":{"session_id":"s"}},
    ++ started_run ++ comptime grepCall("agent", "v1"), &.{"wrong_tool_owner"});
}

test "a session catalog in force outranks the descriptor on the owner of a call" {
    try expectCodes(grep_catalogued ++ started_run ++ comptime grepCall("agent", "v1"), &.{"wrong_tool_owner"});
}

test "a capability update retires the catalogs the owner of a call was judged against" {
    try expectCodes(grep_catalogued ++
        \\{"type":"capabilities.updated","id":"k2","capability_revision":"v2","payload":{"previous_revision":"v1"}},
    ++ started_run ++ comptime grepCall("bystander", "v2"), &.{ "unavailable_capability", "unmatched_tool_source", "unavailable_capability" });
}

fn findCall(comptime revision: []const u8) []const u8 {
    return "{\"type\":\"action.call.requested\",\"id\":\"c1\",\"run_id\":\"run\",\"session_id\":\"s\",\"sequence\":2," ++
        "\"capability_revision\":\"" ++ revision ++ "\",\"payload\":{\"session_id\":\"s\",\"run_id\":\"run\"," ++
        "\"tool_call_id\":\"t1\",\"name\":\"find\",\"execution_owner\":\"agent\",\"source\":\"extra\"}}," ++
        "{\"type\":\"action.call.cancelled\",\"id\":\"c2\",\"run_id\":\"run\",\"session_id\":\"s\",\"sequence\":3," ++
        "\"capability_revision\":\"" ++ revision ++ "\",\"payload\":{\"tool_call_id\":\"t1\",\"execution_owner\":\"agent\"}}," ++
        "{\"type\":\"run.completed\",\"id\":\"e9\",\"run_id\":\"run\",\"session_id\":\"s\",\"sequence\":4,\"payload\":{}}]";
}

test "a capability update retires the sources the descriptor declared" {
    const declaring =
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":
        \\{"tools":{"level":"native"}},"sources":[{"id":"native","kind":"native"},{"id":"extra","kind":"process"}],
        \\"tools":[{"name":"grep","execution_owner":"agent","source":"native","input_schema":{"type":"object"}}]}},
    ;
    try expectCodes(declaring ++ started_run ++ comptime findCall("v1"), &.{});
    try expectCodes(declaring ++
        \\{"type":"capabilities.updated","id":"k2","capability_revision":"v2","payload":{"previous_revision":"v1"}},
    ++ started_run ++ comptime findCall("v2"), &.{ "unavailable_capability", "unmatched_tool_source", "unavailable_capability" });
}

test "a descriptor listing a tool twice records no owner for it" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{"tools":{"level":"native"}},
        \\"sources":[{"id":"native","kind":"native"}],
        \\"tools":[{"name":"grep","execution_owner":"agent","input_schema":{"type":"object"}},
        \\{"name":"grep","execution_owner":"control","input_schema":{"type":"object"}}]}},
    ++ started_run ++ comptime grepCall("bystander", "v1"), &.{"duplicate_tool_name"});
}

const attachment_free =
    \\[{"type":"capabilities.request","id":"k0","payload":{}},
    \\{"type":"capabilities.response","id":"k1","in_reply_to":"k0","capability_revision":"v1","payload":{"features":
    \\{"tools":{"level":"native"},"action.tools.list":{"level":"native"},"session.open":{"level":"native"}},
    \\"sources":[{"id":"native","kind":"native"}],
    \\"layers":{"action":{"sources":[{"id":"files","kind":"process","protocol":"mcp"}]}}}}
;

test "a published source carrying an attachment member is a catalog defect" {
    try expectCodes(
        \\[{"type":"capabilities.request","id":"k0","payload":{}},
        \\{"type":"capabilities.response","id":"k1","in_reply_to":"k0","capability_revision":"v1","payload":{"features":
        \\{"tools":{"level":"native"}},
        \\"sources":[{"id":"native","kind":"native","environment":["T=secret"]}]}}]
    , &.{code_attachment_field_in_catalog});

    try expectCodes(
        \\[{"type":"capabilities.request","id":"k0","payload":{}},
        \\{"type":"capabilities.response","id":"k1","in_reply_to":"k0","capability_revision":"v1","payload":{"features":
        \\{"tools":{"level":"native"}},
        \\"layers":{"action":{"sources":[{"id":"files","kind":"process","command":"/bin/tool"}]}}}}]
    , &.{code_attachment_field_in_catalog});

    try expectCodes(attachment_free ++
        \\,
        \\{"type":"action.tools.list.request","id":"l1","capability_revision":"v1","payload":{"session_id":"s"}},
        \\{"type":"action.tools.list.response","id":"l2","in_reply_to":"l1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","sources":[{"id":"native","kind":"native","args":["--flag"]}]}}]
    , &.{code_attachment_field_in_catalog});

    try expectCodes(attachment_free ++
        \\,
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s"}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","capability_revision":"v1","payload":{"session_id":"s",
        \\"sources":[{"id":"files","kind":"process","environment":["T=secret"]}]}}]
    , &.{code_attachment_field_in_catalog});
}

test "a source with no attachment member is left alone in every published position" {
    try expectCodes(attachment_free ++ "]", &.{});
}

test "a source list this rule cannot read is not judged, the way Go's decode is not" {
    try expectCodes(
        \\[{"type":"capabilities.request","id":"k0","payload":{}},
        \\{"type":"capabilities.response","id":"k1","in_reply_to":"k0","capability_revision":"v1","payload":{"features":
        \\{"tools":{"level":"native"}},
        \\"sources":[{"id":"native","kind":"native"},"not-an-object"]}}]
    , &.{});

    try expectCodes(
        \\[{"type":"capabilities.request","id":"k0","payload":{}},
        \\{"type":"capabilities.response","id":"k1","in_reply_to":"k0","capability_revision":"v1","payload":{"features":
        \\{"tools":{"level":"native"}},
        \\"sources":[{"id":"native","kind":"native","command":"/bin/tool"}],
        \\"layers":"not-an-object"}}]
    , &.{});

    try expectCodes(attachment_free ++
        \\,
        \\{"type":"action.tools.list.request","id":"l1","capability_revision":"v1","payload":{"session_id":"s"}},
        \\{"type":"action.tools.list.response","id":"l2","in_reply_to":"l1","capability_revision":"v1","session_id":"s","payload":
        \\{"session_id":"s","sources":{"not":"an array"}}}]
    , &.{});
}

test "a null container is an absent one, and the sources beside it are still judged" {
    try expectCodes(
        \\[{"type":"capabilities.request","id":"k0","payload":{}},
        \\{"type":"capabilities.response","id":"k1","in_reply_to":"k0","capability_revision":"v1","payload":{"features":
        \\{"tools":{"level":"native"}},
        \\"sources":[{"id":"native","kind":"native","command":"/bin/tool"}],"layers":null}}]
    , &.{code_attachment_field_in_catalog});

    try expectCodes(
        \\[{"type":"capabilities.request","id":"k0","payload":{}},
        \\{"type":"capabilities.response","id":"k1","in_reply_to":"k0","capability_revision":"v1","payload":{"features":
        \\{"tools":{"level":"native"}},
        \\"sources":[{"id":"native","kind":"native","command":"/bin/tool"}],
        \\"layers":{"action":null,"other":{"sources":[{"id":"files","kind":"process","args":["--f"]}]}}}}]
    , &.{ code_attachment_field_in_catalog, code_attachment_field_in_catalog });
}

fn steerMessagesEqual(a: std.json.Value, b: std.json.Value) bool {
    if (a != .array or b != .array or a.array.items.len != b.array.items.len) return false;
    for (a.array.items, b.array.items) |left, right| {
        if (left != .string or right != .string or !std.mem.eql(u8, left.string, right.string)) return false;
    }
    return true;
}

fn gapOpened(comptime cursor: []const u8) []const u8 {
    return
    \\[{"type":"session.open.request","id":"o1","payload":{"session_id":"s"}},
    \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","payload":{"session_id":"s","status":"idle",
    \\"recovery":{"recovered":true,"reason":"replay_gap"
    ++ cursor ++
        \\}}}
    ;
}

const gap_state =
    \\,{"type":"session.state.request","id":"t1","payload":{"session_id":"s"}},
    \\{"type":"session.state.response","id":"t2","in_reply_to":"t1","payload":{"session_id":"s","status":"idle","recovery":{"recovered":true,"reason":"replay_gap","resume_cursor":"7"}}}]
;

test "a replay gap that names its retained boundary and is followed by recovered state is declared" {
    try expectCodes(comptime gapOpened(",\"resume_cursor\":\"7\"") ++ gap_state, &.{});
}

test "a replay gap without a resume cursor is undeclared" {
    try expectCodes(comptime gapOpened("") ++ gap_state, &.{code_undeclared_replay_gap});
}

test "a replay gap whose cursor is not an unsigned sequence is undeclared" {
    try expectCodes(comptime gapOpened(",\"resume_cursor\":\"later\"") ++ gap_state, &.{code_undeclared_replay_gap});
}

test "authoritative state after a replay gap that drops the recovery is undeclared" {
    try expectCodes(comptime gapOpened(",\"resume_cursor\":\"7\"") ++
        \\,{"type":"session.state.request","id":"t1","payload":{"session_id":"s"}},
        \\{"type":"session.state.response","id":"t2","in_reply_to":"t1","payload":{"session_id":"s","status":"idle"}}]
    , &.{code_undeclared_replay_gap});
}

test "a replay gap the trace never follows with authoritative state is undeclared" {
    try expectCodes(comptime gapOpened(",\"resume_cursor\":\"7\"") ++ "]", &.{code_undeclared_replay_gap});
}

test "a catalog query refused by an endpoint advertising models.list is unhonoured" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"c1","capability_revision":"v1","payload":{"features":{"models.list":{"level":"native"}}}},
        \\{"type":"models.request","id":"m1","capability_revision":"v1","payload":{}},
        \\{"type":"error.response","id":"m2","in_reply_to":"m1","payload":{"error":{"code":"internal_error","message":"x"}}}]
    , &.{code_unhonoured_capability});
}

test "a catalog query refused by an endpoint not advertising models.list is not unhonoured" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"c1","capability_revision":"v1","payload":{"features":{}}},
        \\{"type":"models.request","id":"m1","capability_revision":"v1","payload":{}},
        \\{"type":"error.response","id":"m2","in_reply_to":"m1","payload":{"error":{"code":"unsupported_feature","message":"x","details":{"feature":"models.list","reason":"unadvertised"}}}}]
    , &.{});
}

test "a subscribe an endpoint advertises, refused inside an open, is unhonoured" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{"session.open.subscribe":{"level":"native"}}}},
        \\{"type":"session.open.request","id":"o1","capability_revision":"v1","payload":{"session_id":"s","subscribe":true}},
        \\{"type":"error.response","id":"o2","in_reply_to":"o1","payload":{"error":{"code":"unsupported_feature","message":"x","details":{"feature":"session.open.subscribe"}}}}]
    , &.{code_unhonoured_capability});
}

test "a snapshot may claim settled a run it introduces, and the run's terminal bears the claim out" {
    try expectCodes(
        \\[{"type":"session.open.request","id":"o1","payload":{"session_id":"s"}},
        \\{"type":"session.open.response","id":"o2","in_reply_to":"o1","payload":{"session_id":"s","status":"running",
        \\"recovery":{"recovered":true,"previous_run_id":"r","resume_cursor":"1"}}},
        \\{"type":"session.state.request","id":"t1","payload":{"session_id":"s"}},
        \\{"type":"session.state.response","id":"t2","in_reply_to":"t1","payload":{"session_id":"s","status":"running","active_run_id":"r",
        \\"as_of":{"settled":[{"run_id":"r","sequence":2}]}}},
        \\{"type":"run.completed","id":"e9","run_id":"r","session_id":"s","sequence":2,"payload":{}}]
    , &.{});
}

test "a model selection advertised without a lifetime, or a tool selection with an unknown one, is undisclosed" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{"run.model_selection":{"level":"native"}}}}]
    , &.{code_undisclosed_selection_scope});
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{"run.tool_selection":{"level":"native","scope":"forever"}}}}]
    , &.{code_undisclosed_selection_scope});
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{"run.tool_selection":{"level":"native"},"run.model_selection":{"level":"emulated","scope":"run"}}}}]
    , &.{});
}

test "a model naming a provider a non-empty provider list does not declare is unmatched" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{"models.list":{"level":"native"}}}},
        \\{"type":"models.response","id":"m1","capability_revision":"v1","payload":{"providers":[{"id":"zai"}],"models":[{"id":"a","provider_id":"zai"},{"id":"b","provider_id":"kimi"},{"id":"c","provider_id":"kimi"}]}}]
    , &.{code_unmatched_provider});
}

const auth_started =
    \\[{"type":"auth.login.start.request","id":"a1","payload":{"provider_id":"zai"}},
    \\{"type":"auth.login.start.response","id":"a2","in_reply_to":"a1","payload":{"flow_id":"f"}},
;

test "an auth flow that starts, reports and completes in order is clean" {
    try expectCodes(auth_started ++
        \\{"type":"auth.login.event","id":"a3","sequence":1,"payload":{"flow_id":"f","provider_id":"zai"}},
        \\{"type":"auth.login.completed","id":"a4","sequence":2,"payload":{"flow_id":"f","provider_id":"zai"}}]
    , &.{});
}

test "an auth event before its flow starts is out of order" {
    try expectCodes(
        \\[{"type":"auth.login.event","id":"a3","sequence":1,"payload":{"flow_id":"f","provider_id":"zai"}}]
    , &.{code_auth_flow_order});
}

test "a start that reuses an active flow id is out of order" {
    try expectCodes(auth_started ++
        \\{"type":"auth.login.start.request","id":"b1","payload":{"provider_id":"zai"}},
        \\{"type":"auth.login.start.response","id":"b2","in_reply_to":"b1","payload":{"flow_id":"f"}},
        \\{"type":"auth.login.completed","id":"a4","sequence":1,"payload":{"flow_id":"f","provider_id":"zai"}}]
    , &.{code_auth_flow_order});
}

test "an accepted auth flow with no completion is missing its terminal" {
    try expectCodes(auth_started ++
        \\{"type":"auth.login.event","id":"a3","sequence":1,"payload":{"flow_id":"f","provider_id":"zai"}}]
    , &.{code_missing_auth_terminal});
}

test "an auth flow judges its sequence, its provider and anything after its terminal" {
    try expectCodes(auth_started ++
        \\{"type":"auth.login.event","id":"a3","sequence":2,"payload":{"flow_id":"f","provider_id":"other"}},
        \\{"type":"auth.login.completed","id":"a4","sequence":3,"payload":{"flow_id":"f","provider_id":"zai"}},
        \\{"type":"auth.login.event","id":"a5","sequence":4,"payload":{"flow_id":"f","provider_id":"zai"}}]
    , &.{ code_sequence_gap, code_scope_mismatch, code_event_after_terminal });
}

test "an interaction naming a participant initialization never declared is unknown" {
    try expectCodes(controlled ++
        \\{"type":"action.permission.requested","id":"p1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":
        \\{"interaction_id":"x","requested_by":"stranger","responded_by":"control","title":"Allow?","choices":[{"id":"allow","label":"Allow"}]}},
        \\{"type":"action.permission.resolved","id":"p2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"x","requested_by":"stranger","responded_by":"control","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{code_unknown_participant});
}

test "participants are not judged before initialization declares any" {
    try expectCodes(
        \\[{"type":"capabilities.response","id":"k1","capability_revision":"v1","payload":{"features":{"permissions":{"level":"native"}}}},
    ++ admitted ++
        \\,{"type":"run.started","id":"e0","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"action.permission.requested","id":"p1","run_id":"run","session_id":"s","sequence":2,"capability_revision":"v1","payload":
        \\{"interaction_id":"x","requested_by":"stranger","responded_by":"user","title":"Allow?","choices":[{"id":"allow","label":"Allow"}]}},
        \\{"type":"action.permission.resolved","id":"p2","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"interaction_id":"x","requested_by":"stranger","responded_by":"user","outcome":"resolved","choice_id":"allow"}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{});
}

test "an error answer naming another session than its request is out of scope" {
    try expectCodes(
        \\[{"type":"session.state.request","id":"q1","session_id":"s","payload":{"session_id":"s"}},
        \\{"type":"error.response","id":"a1","in_reply_to":"q1","session_id":"other","payload":{"error":{"code":"unknown_session","message":"x"}}}]
    , &.{code_scope_mismatch});
}

test "a request whose envelope and payload name different sessions is out of scope" {
    try expectCodes(
        \\[{"type":"session.state.request","id":"q1","session_id":"other","payload":{"session_id":"s"}},
        \\{"type":"session.state.response","id":"a1","in_reply_to":"q1","session_id":"s","payload":{"session_id":"s","status":"idle"}}]
    , &.{code_scope_mismatch});
}

test "an entry captured between a control call's request and its settlement still lists the call" {
    const settled_after =
        \\{"type":"action.call.cancelled","id":"c3","run_id":"run","session_id":"s","sequence":3,"capability_revision":"v1","payload":
        \\{"tool_call_id":"t1","execution_owner":"control","interaction_id":"x"}},
    ;
    try expectCodes(controlled ++ control_call ++ settled_after ++
        \\{"type":"session.state.updated","id":"u1","session_id":"s","payload":{"session_id":"s","status":"waiting_for_input",
        \\"active_run_id":"run","active_runs":[{"run_id":"run","status":"running","as_of_sequence":2,"pending_interactions":["x"]}]}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{});
    try expectCodes(controlled ++ control_call ++ settled_after ++
        \\{"type":"session.state.updated","id":"u1","session_id":"s","payload":{"session_id":"s","status":"running",
        \\"active_run_id":"run","active_runs":[{"run_id":"run","status":"running","as_of_sequence":2}]}},
        \\{"type":"run.completed","id":"e9","run_id":"run","session_id":"s","sequence":4,"payload":{}}]
    , &.{"session_state_mismatch"});
}

test "an idle snapshot names no active run" {
    try expectCodes(
        \\[
    ++ admitted ++
        \\,
        \\{"type":"run.started","id":"e1","run_id":"run","session_id":"s","sequence":1,"payload":{}},
        \\{"type":"session.state.request","id":"t1","payload":{"session_id":"s"}},
        \\{"type":"session.state.response","id":"t2","in_reply_to":"t1","payload":{"session_id":"s","status":"idle","active_run_id":"run"}},
        \\{"type":"run.completed","id":"e3","run_id":"run","session_id":"s","sequence":2,"payload":{}}]
    , &.{"session_state_mismatch"});
}

test {
    _ = re2;
}
