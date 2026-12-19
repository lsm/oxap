package sdk

import (
	"context"
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
	"testing"
	"time"
)

func oxapFakeReply(request *frame, kind string, payload any) *frame {
	reply := oxapHostFrame(request.Profile, kind, payload)
	reply.InReplyTo = request.ID
	return reply
}

func oxapHostFrame(profile, kind string, payload any) *frame {
	return &frame{Protocol: oxapProtocol, Version: oxapVersion, Profile: profile,
		Type: kind, ID: newULID(), Payload: mustMarshal(payload)}
}

func runOXAPHost(scenario string) {
	reader := newFrameReader(os.Stdin)
	providedTool, openSettings := "", ""
	opened := map[string]bool{}
	for {
		request, err := nextTestFrame(reader)
		if err != nil {
			return
		}
		if scenario == scenarioExitMidRequest && request.Type != "protocol.initialize.request" && request.Type != "capabilities.request" {
			os.Exit(0)
		}
		if request.Profile == oxapAgent && request.Type != "protocol.initialize.request" && request.Type != "capabilities.request" && request.CapabilityRevision != "fake-rev-1" {
			fakeEmit(oxapFakeReply(request, "error.response", map[string]any{"error": map[string]any{"code": "stale_capabilities", "message": "missing capability revision"}}))
			continue
		}
		switch request.Type {
		case "protocol.initialize.request":
			switch scenario {
			case scenarioSilent:
				continue
			case scenarioHandshakeError:
				fakeEmit(oxapFakeReply(request, "error.response", map[string]any{"error": map[string]any{"code": "startup_failed", "message": "runtime could not start"}}))
				continue
			}
			version := "0.2"
			if scenario == scenarioBadVersion {
				version = "9.9"
			}
			fakeEmit(oxapFakeReply(request, "protocol.initialize.response", map[string]any{
				"protocol_version": version, "profile": oxapAgent, "endpoint": map[string]any{"id": "fake"},
			}))
		case "capabilities.request":
			response := oxapFakeReply(request, "capabilities.response", map[string]any{"endpoint": map[string]any{"id": "oxap.agent"},
				"features": map[string]any{"action.tools.provide": map[string]any{"level": "native"}},
				"sources":  []map[string]any{{"id": "attached-files", "kind": "process"}, {"id": "oxap", "kind": "native"}}})
			response.CapabilityRevision = "fake-rev-1"
			fakeEmit(response)
			switch scenario {
			case scenarioExitAfterReady:
				os.Exit(0)
			case scenarioIgnoreStdin:
				blockForever()
			}
		case "provider.models.list.request":
			if selected, ok := selectedCatalogModel(); ok {
				fakeEmit(oxapFakeReply(request, "provider.models.list.response", map[string]any{"models": []map[string]any{selected}}))
				break
			}
			fakeEmit(oxapFakeReply(request, "provider.models.list.response", map[string]any{"models": []map[string]any{{
				"model_ref": "fixture/other:test@ok", "model_id": "ok", "provider_id": "fixture", "wire": "other",
				"auth_status": "authenticated", "lifecycle": "stable", "source": "fallback",
				"capabilities":     []string{"chat", "streaming"},
				"cost":             map[string]any{"input": 3, "output": 15, "cache_read": 0.3, "cache_write": 3.75},
				"input_modalities": []string{"text", "image"}, "reasoning_levels": []string{"low", "medium", "high"},
				"release_date": "2025-09-29", "family": "claude-sonnet",
			}}, "catalog": map[string]any{"observed_at_ms": 1_759_100_000_000, "complete": true}}))
		case "inference.create.request":
			response := oxapFakeReply(request, "inference.create.response", map[string]any{"accepted": true})
			response.InferenceID = "inference-1"
			fakeEmit(response)
			if request.payload().str("model_ref") == "fixture/other:test@silent" {
				continue
			}
			if request.payload().str("model_ref") == "fixture/other:test@thinks" {
				time.Sleep(fakeThinkingPause)
			}
			if request.payload().str("model_ref") == "fixture/other:test@headers" {
				completed := oxapHostFrame(oxapProvider, "inference.completed", map[string]any{
					"message":     map[string]any{"role": "assistant", "content": request.payload().obj("headers").str("x-opencode-session")},
					"stop_reason": "stop",
				})
				completed.InferenceID = "inference-1"
				fakeEmit(completed)
				continue
			}
			if request.payload().str("model_ref") == "fixture/other:test@parts" {
				completed := oxapHostFrame(oxapProvider, "inference.completed", map[string]any{
					"message": map[string]any{"role": "assistant", "content": []map[string]any{
						{"type": "text", "text": "before "},
						{"type": "reasoning", "reasoning": "thought", "carry": "sig"},
						{"type": "image", "image": map[string]any{"url": "https://example.invalid/image.png"}},
						{"type": "tool_call", "tool_call_id": "call-1", "name": "weather", "arguments_json": map[string]any{"city": "SF"}, "carry": "opaque"},
					}}, "stop_reason": "tool_use",
				})
				completed.InferenceID = "inference-1"
				fakeEmit(completed)
				continue
			}
			if request.payload().str("model_ref") == "fixture/other:test@auth-once" {
				failure := oxapHostFrame(oxapProvider, "inference.failed", map[string]any{"error": map[string]any{
					"code": "credential_missing", "message": "login required",
				}})
				failure.InferenceID = "inference-1"
				fakeEmit(failure)
				continue
			}
			for _, item := range []struct {
				kind    string
				payload any
			}{
				{"inference.started", map[string]any{"model_ref": "fixture/other:test@ok"}},
				{"inference.part.started", map[string]any{"part_index": 0, "part_kind": "text"}},
				{"inference.part.delta", map[string]any{"part_index": 0, "delta": "hello"}},
				{"inference.completed", map[string]any{"message": map[string]any{"role": "assistant", "content": "hello"}, "stop_reason": "stop"}},
			} {
				event := oxapHostFrame(oxapProvider, item.kind, item.payload)
				event.InferenceID = "inference-1"
				fakeEmit(event)
			}
		case "session.open.request":
			sessionID := request.payload().str("session_id")
			if sessionID == "" {
				sessionID = "session-1"
			}
			if opened[sessionID] {
				fakeEmit(oxapFakeReply(request, "error.response", map[string]any{"error": map[string]any{"code": "session_exists", "message": "session already exists"}}))
				continue
			}
			opened[sessionID] = true
			opening := request.payload()
			if tools, ok := opening["tools"].([]any); ok && len(tools) > 0 {
				first, _ := tools[0].(map[string]any)
				providedTool = fmt.Sprintf("%v owned by %v from %v", first["name"], first["execution_owner"], first["source"])
			}
			oxapSettings := opening.obj("metadata").obj("oxap")
			openSettings = fmt.Sprintf("reasoning=%v output=%v user_input=%v permission_mode=%v", opening["reasoning_level"], oxapSettings["output"], oxapSettings["user_input"], oxapSettings["permission_mode"])
			response := oxapFakeReply(request, "session.open.response", map[string]any{"session_id": sessionID, "status": "idle"})
			response.SessionID = sessionID
			fakeEmit(response)
		case "session.model.switch.request":
			p := request.payload()
			switched := map[string]any{"session_id": p.str("session_id"), "model_id": p.str("model_id")}
			if allowed, ok := p["allow_degraded_features"].([]any); ok && len(allowed) == 1 && allowed[0] == "session.model.switch" {
				switched["previous_model_id"] = "allowed degraded"
			}
			response := oxapFakeReply(request, "session.model.switch.response", switched)
			response.SessionID = p.str("session_id")
			fakeEmit(response)
		case "models.request":
			entry := map[string]any{"id": "fixture/other:test@ok", "default": true}
			if allowed, ok := request.payload()["allow_degraded_features"].([]any); ok && len(allowed) == 1 && allowed[0] == "models.list" {
				entry["display_name"] = "allowed degraded"
			}
			fakeEmit(oxapFakeReply(request, "models.response", map[string]any{
				"session_id": request.payload().str("session_id"), "models": []map[string]any{entry},
			}))
		case "session.message.submit.request":
			sessionID := request.payload().str("session_id")
			selectedModel := request.payload().str("model_id")
			if selectedModel == "" {
				selectedModel = "fixture/other:test@ok"
			}
			response := oxapFakeReply(request, "session.message.submit.response", map[string]any{"accepted": true, "run_id": "run-1", "model_id": selectedModel})
			response.SessionID = sessionID
			fakeEmit(response)
			if selectedModel == "fixture/other:test@tool" || selectedModel == "fixture/other:test@settings" {
				started := oxapHostFrame(oxapAgent, "run.started", map[string]any{"session_id": sessionID, "run_id": "run-1"})
				started.SessionID, started.RunID = sessionID, "run-1"
				fakeEmit(started)
				event := oxapHostFrame(oxapAgent, "action.call.requested", map[string]any{"session_id": sessionID, "run_id": "run-1",
					"tool_call_id": "call-1", "name": "lookup", "execution_owner": "sdk", "interaction_id": "interaction-1",
					"requested_by": "fake", "responded_by": "sdk", "arguments_json": map[string]any{"word": "oxap"}})
				if selectedModel == "fixture/other:test@settings" {
					event = oxapHostFrame(oxapAgent, "run.completed", map[string]any{"session_id": sessionID, "run_id": "run-1",
						"final_response": map[string]any{"role": "assistant", "content": openSettings}, "stop_reason": "stop"})
				}
				event.SessionID, event.RunID = sessionID, "run-1"
				fakeEmit(event)
				continue
			}
			if selectedModel == "fixture/other:test@thinks" {
				for index, item := range []struct {
					kind    string
					payload any
				}{
					{"run.started", map[string]any{"session_id": sessionID, "run_id": "run-1"}},
					{"content.delta", map[string]any{"session_id": sessionID, "run_id": "run-1", "part": map[string]any{"type": "text", "text": "thought"}}},
					{"run.completed", map[string]any{"session_id": sessionID, "run_id": "run-1", "final_response": map[string]any{"role": "assistant", "content": "thought"}, "stop_reason": "stop"}},
				} {
					if index == 1 {
						time.Sleep(fakeThinkingPause)
					}
					event := oxapHostFrame(oxapAgent, item.kind, item.payload)
					event.SessionID, event.RunID = sessionID, "run-1"
					fakeEmit(event)
				}
				continue
			}
			if strings.HasPrefix(selectedModel, "fixture/other:test@permission") {
				offered := []map[string]any{{"id": "approve", "label": "Approve"}, {"id": "approve_always", "label": "Always"}, {"id": "deny", "label": "Deny"}}
				switch selectedModel {
				case "fixture/other:test@permission-codex":
					offered = []map[string]any{{"id": "acceptForSession", "label": "Always"}, {"id": "accept", "label": "Accept"}, {"id": "decline", "label": "Decline"}, {"id": "cancel", "label": "Cancel"}}
				case "fixture/other:test@permission-opencode":
					offered = []map[string]any{{"id": "always", "label": "Always"}, {"id": "once", "label": "Once"}, {"id": "reject", "label": "Reject"}}
				case "fixture/other:test@permission-unknown":
					offered = []map[string]any{{"id": "yes", "label": "Yes"}, {"id": "no", "label": "No"}}
				}
				for _, item := range []struct {
					kind    string
					payload any
				}{
					{"run.started", map[string]any{"session_id": sessionID, "run_id": "run-1"}},
					{"action.call.requested", map[string]any{"session_id": sessionID, "run_id": "run-1", "tool_call_id": "call-1", "name": "Shell", "execution_owner": "fake", "arguments_json": map[string]any{"command": "ls"}}},
					{"action.permission.requested", map[string]any{"session_id": sessionID, "run_id": "run-1", "tool_call_id": "call-1", "interaction_id": "permission-1",
						"requested_by": "fake", "responded_by": "sdk", "title": "Run ls", "arguments_json": map[string]any{"command": "ls"},
						"choices": offered}},
				} {
					event := oxapHostFrame(oxapAgent, item.kind, item.payload)
					event.SessionID, event.RunID = sessionID, "run-1"
					fakeEmit(event)
				}
				continue
			}
			if selectedModel == "fixture/other:test@quiet" {
				for i, item := range []struct {
					kind    string
					payload any
				}{
					{"run.started", map[string]any{"session_id": sessionID, "run_id": "run-1"}},
					{"content.delta", map[string]any{"session_id": sessionID, "run_id": "run-1", "message_id": "message-1", "part": map[string]any{"type": "text", "text": "agent"}}},
					{"run.completed", map[string]any{"session_id": sessionID, "run_id": "run-1", "final_response": map[string]any{"role": "assistant", "content": "agent"}, "stop_reason": "stop"}},
				} {
					if i == 1 {
						time.Sleep(600 * time.Millisecond)
					}
					event := oxapHostFrame(oxapAgent, item.kind, item.payload)
					event.SessionID, event.RunID = sessionID, "run-1"
					fakeEmit(event)
				}
				continue
			}
			if selectedModel == "fixture/other:test@every-run-event" {
				for _, item := range []struct {
					kind    string
					payload any
				}{
					{"run.started", map[string]any{"session_id": sessionID, "run_id": "run-1"}},
					{"run.compaction.started", map[string]any{"session_id": sessionID, "run_id": "run-1", "compaction_id": "compaction-1", "reason": "threshold"}},
					{"run.compaction.ended", map[string]any{"session_id": sessionID, "run_id": "run-1", "compaction_id": "compaction-1", "outcome": "completed"}},
					{"content.delta", map[string]any{"session_id": sessionID, "run_id": "run-1", "message_id": "message-1", "part": map[string]any{"type": "text", "text": "agent"}}},
					{"content.completed", map[string]any{"session_id": sessionID, "run_id": "run-1", "message_id": "message-1"}},
					{"action.call.requested", map[string]any{"session_id": sessionID, "run_id": "run-1", "tool_call_id": "call-1", "name": "Shell", "execution_owner": "fake", "arguments_json": map[string]any{"command": "ls"}}},
					{"action.call.started", map[string]any{"session_id": sessionID, "run_id": "run-1", "tool_call_id": "call-1", "name": "Shell", "execution_owner": "fake"}},
					{"action.call.progress", map[string]any{"session_id": sessionID, "run_id": "run-1", "tool_call_id": "call-1", "execution_owner": "fake"}},
					{"action.call.completed", map[string]any{"session_id": sessionID, "run_id": "run-1", "tool_call_id": "call-1", "execution_owner": "fake", "result": "ok"}},
					{"run.steer.applied", map[string]any{"session_id": sessionID, "run_id": "run-1", "request_id": "steer-0"}},
					{"run.steer.dropped", map[string]any{"session_id": sessionID, "run_id": "run-1", "request_id": "steer-1", "reason": "run_settled"}},
					{"run.status.updated", map[string]any{"session_id": sessionID, "run_id": "run-1", "status": "running"}},
					{"session.state.updated", map[string]any{"session_id": sessionID, "status": "running"}},
					{"user.input.requested", map[string]any{"session_id": sessionID, "run_id": "run-1", "interaction_id": "input-1", "requested_by": "fake", "responded_by": "someone-else", "questions": []any{}}},
					{"user.input.resolved", map[string]any{"session_id": sessionID, "run_id": "run-1", "interaction_id": "input-1", "status": "cancelled"}},
					{"run.completed", map[string]any{"session_id": sessionID, "run_id": "run-1", "final_response": map[string]any{"role": "assistant", "content": "agent"}, "stop_reason": "stop"}},
				} {
					event := oxapHostFrame(oxapAgent, item.kind, item.payload)
					event.SessionID, event.RunID = sessionID, "run-1"
					fakeEmit(event)
				}
				continue
			}
			if selectedModel == "fixture/other:test@auth-once" {
				started := oxapHostFrame(oxapAgent, "run.started", map[string]any{"session_id": sessionID, "run_id": "run-1", "model_id": selectedModel})
				started.SessionID, started.RunID = sessionID, "run-1"
				fakeEmit(started)
				failure := oxapHostFrame(oxapAgent, "run.failed", map[string]any{"session_id": sessionID, "run_id": "run-1", "error": map[string]any{
					"code": "credential_missing", "message": "login required",
				}})
				failure.SessionID, failure.RunID = sessionID, "run-1"
				fakeEmit(failure)
				continue
			}
			for _, item := range []struct {
				kind    string
				payload any
			}{
				{"run.started", map[string]any{"session_id": sessionID, "run_id": "run-1"}},
				{"content.delta", map[string]any{"session_id": sessionID, "run_id": "run-1", "part": map[string]any{"type": "text", "text": "agent"}}},
				{"run.completed", map[string]any{"session_id": sessionID, "run_id": "run-1", "final_response": map[string]any{"role": "assistant", "content": "agent"}, "model_id": "fixture/other:test@ok", "stop_reason": "stop"}},
			} {
				event := oxapHostFrame(oxapAgent, item.kind, item.payload)
				event.SessionID = sessionID
				event.RunID = "run-1"
				fakeEmit(event)
			}
		case "auth.providers.request":
			fakeEmit(oxapFakeReply(request, "auth.providers.response", map[string]any{"providers": []map[string]any{
				{"id": "fixture", "name": "Fixture", "auth_kinds": []string{"api_key", "oauth"}, "auth_status": "login_required"},
				{"id": "weird", "name": "Weird", "auth_kinds": []string{"api_key", "passkey"}, "auth_status": "login_required", "override_host": "proxy.example"},
				{"id": "old", "name": "Old", "auth_status": "login_required"},
			}}))
		case "auth.login.start.request":
			fakeEmit(oxapFakeReply(request, "auth.login.start.response", map[string]any{"flow_id": "flow-1"}))
			providerID := request.payload().str("provider_id")
			for index, eventPayload := range []map[string]any{
				{"flow_id": "flow-1", "provider_id": providerID, "kind": "url", "url": "https://example.invalid/auth"},
				{"flow_id": "flow-1", "provider_id": providerID, "kind": "progress", "message": "Login completed in browser"},
			} {
				if providerID == "manual" && index == 1 {
					eventPayload = map[string]any{"flow_id": "flow-1", "provider_id": providerID, "kind": "prompt", "prompt_id": "prompt-1", "message": "Enter code", "allow_empty": false}
				}
				event := oxapHostFrame(oxapAgent, "auth.login.event", eventPayload)
				event.Sequence = int64(index + 1)
				fakeEmit(event)
			}
			if providerID == "manual" {
				continue
			}
			terminal := oxapHostFrame(oxapAgent, "auth.login.completed", map[string]any{
				"flow_id": "flow-1", "provider_id": "fixture", "status": "success",
			})
			terminal.Sequence = 3
			fakeEmit(terminal)
		case "auth.login.reply.request":
			return
		case "auth.login.cancel.request":
			fakeEmit(oxapFakeReply(request, "auth.login.cancel.response", map[string]any{"flow_id": "flow-1", "accepted": true}))
		case "action.call.resolve.request":
			p := request.payload()
			sessionID := p.str("session_id")
			response := oxapFakeReply(request, "action.call.resolve.response", map[string]any{"interaction_id": p.str("interaction_id"),
				"session_id": sessionID, "run_id": "run-1", "tool_call_id": p.str("tool_call_id"), "accepted": true})
			response.SessionID = sessionID
			fakeEmit(response)
			said := fmt.Sprintf("%s said %v (error %v) as %s", providedTool, p["result"], p.obj("error")["message"], p.str("responded_by"))
			for _, item := range []struct {
				kind    string
				payload any
			}{
				{"action.call.started", map[string]any{"session_id": sessionID, "run_id": "run-1", "tool_call_id": "call-1", "name": "lookup"}},
				{"action.call.completed", map[string]any{"session_id": sessionID, "run_id": "run-1", "tool_call_id": "call-1", "name": "lookup", "result": p["result"]}},
				{"run.completed", map[string]any{"session_id": sessionID, "run_id": "run-1", "final_response": map[string]any{"role": "assistant", "content": said}, "stop_reason": "stop"}},
			} {
				event := oxapHostFrame(oxapAgent, item.kind, item.payload)
				event.SessionID, event.RunID = sessionID, "run-1"
				fakeEmit(event)
			}
		case "action.permission.resolve.request":
			p := request.payload()
			sessionID := p.str("session_id")
			response := oxapFakeReply(request, "action.permission.resolve.response", map[string]any{"interaction_id": p.str("interaction_id"),
				"session_id": sessionID, "run_id": "run-1", "accepted": true})
			response.SessionID = sessionID
			fakeEmit(response)
			said := fmt.Sprintf("%s granted=%v by %s", p.str("choice_id"), p["granted"], p.str("responded_by"))
			for _, item := range []struct {
				kind    string
				payload any
			}{
				{"action.permission.resolved", map[string]any{"session_id": sessionID, "run_id": "run-1", "interaction_id": p.str("interaction_id"), "outcome": "resolved", "choice_id": p.str("choice_id"), "granted": p["granted"]}},
				{"run.completed", map[string]any{"session_id": sessionID, "run_id": "run-1", "final_response": map[string]any{"role": "assistant", "content": said}, "stop_reason": "stop"}},
			} {
				event := oxapHostFrame(oxapAgent, item.kind, item.payload)
				event.SessionID, event.RunID = sessionID, "run-1"
				fakeEmit(event)
			}
		case "run.cancel.request", "inference.cancel.request":
		default:
			fakeEmit(oxapFakeReply(request, "error.response", map[string]any{"error": map[string]any{"code": "unsupported_feature", "message": request.Type}}))
		}
	}
}

func TestOXAPAgentOpensASessionOnceAndKeepsWhatItWasOpenedWith(t *testing.T) {
	client := newTestClient(t, scenarioOXAP)
	ctx := context.Background()
	answering := func(answer string) []Tool {
		return []Tool{{Name: "lookup", ParametersSchemaJSON: `{"type":"object"}`, Execute: func(context.Context, ToolInvocation) (string, error) { return answer, nil }}}
	}
	run := func(tools []Tool, options RunOptions, permit PermissionHandler) (string, error) {
		options.SessionID = "kept"
		response, err := client.Agent.Run(ctx, AgentRequest{ModelRef: "fixture/other:test@tool", Messages: []Message{UserMessage("hi")}, Tools: tools, Options: &options, Permit: permit})
		if err != nil {
			return "", err
		}
		return response.Message.Text, nil
	}
	for _, turn := range []struct {
		tools []Tool
		want  string
	}{{answering("one"), "one"}, {nil, "one"}, {answering("two"), "two"}} {
		said, err := run(turn.tools, RunOptions{}, nil)
		if err != nil || !strings.Contains(said, "said "+turn.want+" ") {
			t.Fatalf("want %s: %v, %q", turn.want, err, said)
		}
	}
	limit := 10
	renamed := answering("x")
	renamed[0].Name = "other"
	for name, changed := range map[string]func() (string, error){
		"tools":     func() (string, error) { return run(renamed, RunOptions{}, nil) },
		"reasoning": func() (string, error) { return run(nil, RunOptions{ReasoningEffort: ReasoningHigh}, nil) },
		"output":    func() (string, error) { return run(nil, RunOptions{MaxTokens: &limit}, nil) },
		"permit": func() (string, error) {
			return run(nil, RunOptions{}, func(context.Context, PermissionRequest) bool { return true })
		},
	} {
		_, err := changed()
		var refused *ProtocolError
		if !errors.As(err, &refused) || refused.Code != "unsupported_feature" {
			t.Fatalf("%s: %v", name, err)
		}
	}
}

func TestOXAPAgentRunsOneRunAtATimeInASession(t *testing.T) {
	client := newTestClient(t, scenarioOXAP)
	ctx := context.Background()
	request := AgentRequest{Messages: []Message{UserMessage("hi")}, Options: &RunOptions{SessionID: "one"}}
	first, err := client.Agent.Stream(ctx, request)
	if err != nil {
		t.Fatal(err)
	}
	var refused *ProtocolError
	if _, err := client.Agent.Stream(ctx, request); !errors.As(err, &refused) || refused.Code != CodeAgentBusy {
		t.Fatalf("overlapping run: %v", err)
	}
	for first.Next() {
	}
	if err := first.Err(); err != nil {
		t.Fatal(err)
	}
	second, err := client.Agent.Stream(ctx, request)
	if err != nil {
		t.Fatalf("after the first run ended: %v", err)
	}
	if err := second.Close(); err != nil {
		t.Fatal(err)
	}
	if _, err := client.Agent.Run(ctx, request); err != nil {
		t.Fatalf("after the second stream closed: %v", err)
	}
}

func TestOXAPAgentSessionKeepsTheOutputLimitItWasOpenedWithWhenTheCallersVariableChanges(t *testing.T) {
	client := newTestClient(t, scenarioOXAP)
	ctx := context.Background()
	limit := 10
	request := AgentRequest{Messages: []Message{UserMessage("hi")}, Options: &RunOptions{SessionID: "limited", MaxTokens: &limit}}
	if _, err := client.Agent.Run(ctx, request); err != nil {
		t.Fatal(err)
	}
	limit = 20
	var refused *ProtocolError
	if _, err := client.Agent.Run(ctx, request); !errors.As(err, &refused) || refused.Code != "unsupported_feature" {
		t.Fatalf("changed limit: %v", err)
	}
}

func TestOXAPAgentOpenSessionTurnsOffTheQuestionsTheSDKCannotAnswer(t *testing.T) {
	client := newTestClient(t, scenarioOXAP)
	ctx := context.Background()
	sessionID, err := client.Agent.OpenSession(ctx, "asked")
	if err != nil {
		t.Fatal(err)
	}
	response, err := client.Agent.Run(ctx, AgentRequest{ModelRef: "fixture/other:test@settings", Messages: []Message{UserMessage("hi")}, Options: &RunOptions{SessionID: sessionID}})
	if err != nil || !strings.Contains(response.Message.Text, "user_input=false") {
		t.Fatalf("%v, %+v", err, response)
	}
}

func TestOXAPAgentAnswersAPermissionWithTheHandlersDecisionAndDeniesWithoutOne(t *testing.T) {
	client := newTestClient(t, scenarioOXAP)
	ctx := context.Background()
	var asked PermissionRequest
	response, err := client.Agent.Run(ctx, AgentRequest{ModelRef: "fixture/other:test@permission", Messages: []Message{UserMessage("hi")},
		Permit: func(_ context.Context, request PermissionRequest) bool {
			asked = request
			return request.ToolName == "Shell"
		}})
	if err != nil || response.Message.Text != "approve granted=true by sdk" {
		t.Fatalf("permitted: %v, %+v", err, response)
	}
	if asked.ToolCallID != "call-1" || asked.ToolName != "Shell" || asked.Title != "Run ls" || asked.ArgumentsJSON != `{"command":"ls"}` {
		t.Fatalf("the handler was not asked about the endpoint's call: %+v", asked)
	}
	response, err = client.Agent.Run(ctx, AgentRequest{ModelRef: "fixture/other:test@permission", Messages: []Message{UserMessage("hi")}})
	if err != nil || response.Message.Text != "deny granted=false by sdk" {
		t.Fatalf("no handler: %v, %+v", err, response)
	}
	for _, endpoint := range []struct{ model, granted, denied string }{
		{"fixture/other:test@permission-codex", "accept granted=true by sdk", "decline granted=false by sdk"},
		{"fixture/other:test@permission-opencode", "once granted=true by sdk", "reject granted=false by sdk"},
	} {
		response, err = client.Agent.Run(ctx, AgentRequest{ModelRef: endpoint.model, Messages: []Message{UserMessage("hi")},
			Permit: func(context.Context, PermissionRequest) bool { return true }})
		if err != nil || response.Message.Text != endpoint.granted {
			t.Fatalf("%s granted: %v, %+v", endpoint.model, err, response)
		}
		response, err = client.Agent.Run(ctx, AgentRequest{ModelRef: endpoint.model, Messages: []Message{UserMessage("hi")}})
		if err != nil || response.Message.Text != endpoint.denied {
			t.Fatalf("%s denied: %v, %+v", endpoint.model, err, response)
		}
	}
	stream, err := client.Agent.Stream(ctx, AgentRequest{ModelRef: "fixture/other:test@permission-unknown", Messages: []Message{UserMessage("hi")}})
	if err != nil {
		t.Fatal(err)
	}
	for stream.Next() {
	}
	if err := stream.Err(); err == nil || !strings.Contains(err.Error(), "offers none of") {
		t.Fatalf("an unrecognisable choice list was answered: %v", err)
	}
	if stream.state.settled {
		t.Fatal("a run left waiting on an unanswered permission reads as settled, so Close would not cancel it")
	}
	_ = stream.Close()
	response, err = client.Agent.Run(ctx, AgentRequest{ModelRef: "fixture/other:test@settings", Messages: []Message{UserMessage("hi")},
		Permit: func(context.Context, PermissionRequest) bool { return false }})
	if err != nil || response.Message.Text != "reasoning=<nil> output=<nil> user_input=false permission_mode=ask" {
		t.Fatalf("a handler did not open the loop in ask mode: %v, %+v", err, response)
	}
}

func TestOXAPAgentStreamPassesTheRunEventsItDoesNotSurface(t *testing.T) {
	client := newTestClient(t, scenarioOXAP)
	response, err := client.Agent.Run(context.Background(), AgentRequest{ModelRef: "fixture/other:test@every-run-event", Messages: []Message{UserMessage("hi")}})
	if err != nil || response.Message.Text != "agent" {
		t.Fatalf("a run carrying every event the stream skips failed: %v, %+v", err, response)
	}
}

func TestOXAPAgentRunOutlastsTheRequestTimeoutBetweenEvents(t *testing.T) {
	client, err := newTestClientWithOptions(t, &Options{BinaryPath: os.Args[0], Env: fakeHostEnv(scenarioOXAP), RequestTimeout: 200 * time.Millisecond})
	if err != nil {
		t.Fatal(err)
	}
	response, err := client.Agent.Run(context.Background(), AgentRequest{ModelRef: "fixture/other:test@quiet", Messages: []Message{UserMessage("hi")}})
	if err != nil || response.Message.Text != "agent" {
		t.Fatalf("a run quiet for longer than RequestTimeout failed: %v, %+v", err, response)
	}
}

func TestOXAPManualAuthNeverSendsAnAnswer(t *testing.T) {
	client := newTestClient(t, scenarioOXAP)
	err := client.Auth.Login(context.Background(), "manual", LoginHandlers{})
	var auth *AuthError
	if !errors.As(err, &auth) || auth.Code != "auth_input_unavailable" {
		t.Fatalf("manual OXAP login = %v", err)
	}
}

func TestOXAPCombinedFakeHost(t *testing.T) {
	client := newTestClient(t, scenarioOXAP)
	ctx := context.Background()
	models, err := client.Models.List(ctx, ListModelsRequest{})
	if err != nil || len(models.Models) != 1 {
		t.Fatalf("models: %v, %+v", err, models)
	}
	if models.Models[0].Source == nil || *models.Models[0].Source != SourceStaticFallback {
		t.Fatalf("fallback source was not normalized: %v", models.Models[0].Source)
	}
	response, err := client.Provider.Complete(ctx, CompletionRequest{ModelRef: models.Models[0].ModelRef, Messages: []Message{UserMessage("hi")}})
	if err != nil || response.Message.Text != "hello" {
		t.Fatalf("provider: %v, %+v", err, response)
	}
	sessionID, err := client.Agent.OpenSession(ctx, "session-1")
	if err != nil || sessionID != "session-1" {
		t.Fatalf("open: %v, %q", err, sessionID)
	}
	plain, err := client.Agent.SwitchModel(ctx, sessionID, models.Models[0].ModelRef)
	if err != nil || plain.PreviousModelID != "" {
		t.Fatalf("a plain switch carried a degrade allowance: %v, %+v", err, plain)
	}
	allowed, err := client.Agent.SwitchSessionModel(ctx, SessionModelSwitchRequest{SessionID: sessionID, ModelID: models.Models[0].ModelRef, AllowDegradedFeatures: []string{"session.model.switch"}})
	if err != nil || allowed.PreviousModelID != "allowed degraded" {
		t.Fatalf("degraded switch: %v, %+v", err, allowed)
	}
	available, _, err := client.Agent.ListSessionModels(ctx, sessionID)
	if err != nil || len(available) != 1 {
		t.Fatalf("agent models: %v, %+v", err, available)
	}
	if available[0].DisplayName != "" {
		t.Fatalf("a plain models request carried a degrade allowance: %+v", available)
	}
	degraded, _, err := client.Agent.SessionModels(ctx, SessionModelsRequest{SessionID: sessionID, AllowDegradedFeatures: []string{"models.list"}})
	if err != nil || len(degraded) != 1 || degraded[0].DisplayName != "allowed degraded" {
		t.Fatalf("degraded models: %v, %+v", err, degraded)
	}
	response, err = client.Agent.Run(ctx, AgentRequest{Messages: []Message{UserMessage("hi")}, Options: &RunOptions{SessionID: sessionID}})
	if err != nil || response.Message.Text != "agent" {
		t.Fatalf("agent: %v, %+v", err, response)
	}
	var invoked ToolInvocation
	response, err = client.Agent.Run(ctx, AgentRequest{ModelRef: "fixture/other:test@tool", Messages: []Message{UserMessage("hi")},
		Tools: []Tool{{Name: "lookup", ParametersSchemaJSON: "{}", Execute: func(_ context.Context, call ToolInvocation) (string, error) {
			invoked = call
			return "hello", nil
		}}}})
	if err != nil || response.Message.Text != "lookup owned by sdk from oxap said hello (error <nil>) as sdk" {
		t.Fatalf("provided tool: %v, %+v", err, response)
	}
	if invoked.ToolCallID != "call-1" || invoked.ToolName != "lookup" || invoked.ArgumentsJSON != `{"word":"oxap"}` {
		t.Fatalf("the tool was not called with the endpoint's call: %+v", invoked)
	}
	response, err = client.Agent.Run(ctx, AgentRequest{ModelRef: "fixture/other:test@settings", Messages: []Message{UserMessage("hi")},
		Options: &RunOptions{MaxTokens: MaxTokens(10), ReasoningEffort: ReasoningUltra}})
	if err != nil || response.Message.Text != "reasoning=ultra output=10 user_input=false permission_mode=<nil>" {
		t.Fatalf("agent settings did not reach the open: %v, %+v", err, response)
	}
	for _, options := range []*RunOptions{{MaxTokens: MaxTokens(0)}, {ReasoningEffort: ReasoningMinimal}} {
		_, err = client.Agent.Run(ctx, AgentRequest{ModelRef: "fixture/other:test@settings", Messages: []Message{UserMessage("hi")}, Options: options})
		var refused *ProtocolError
		if !errors.As(err, &refused) {
			t.Fatalf("expected %+v refused before the open, got %v", options, err)
		}
	}
	temperature := 0.5
	_, err = client.Agent.Run(ctx, AgentRequest{ModelRef: models.Models[0].ModelRef,
		Messages: []Message{UserMessage("hi")}, Options: &RunOptions{Temperature: &temperature}})
	var protocol *ProtocolError
	if !errors.As(err, &protocol) || protocol.Code != "unsupported_feature" {
		t.Fatalf("expected explicit temperature refusal, got %v", err)
	}
	_, err = client.Agent.AttachProvider(ctx, sessionID, ProviderAttachment{ID: "alias", ProviderID: "fixture"})
	var stream *StreamError
	if !errors.As(err, &stream) || stream.Code != "unsupported_feature" {
		t.Fatalf("expected explicit attachment refusal, got %v", err)
	}
	_, err = client.Provider.Complete(ctx, CompletionRequest{ModelRef: "fixture/other:test@auth-once", Messages: []Message{UserMessage("hi")}})
	var auth *AuthRequiredError
	if !errors.As(err, &auth) || auth.ProviderID != "fixture" {
		t.Fatalf("expected typed provider auth failure, got %v", err)
	}
	headed, err := client.Provider.Complete(ctx, CompletionRequest{ModelRef: "fixture/other:test@headers", Messages: []Message{UserMessage("hi")},
		Options: &RunOptions{Headers: map[string]string{"x-opencode-session": "video-7"}}})
	if err != nil || headed.Message.Text != "video-7" {
		t.Fatalf("the provider call's headers should reach inference.create.request, got %+v, %v", headed, err)
	}
	structured, err := client.Provider.Complete(ctx, CompletionRequest{ModelRef: "fixture/other:test@parts", Messages: []Message{UserMessage("hi")}})
	if err != nil {
		t.Fatal(err)
	}
	parts := structured.Message.Parts
	if structured.Message.Text != "before " || structured.StopReason != "tool_use" || len(parts) != 4 ||
		parts[1].Type != PartThinking || parts[1].Thinking != "thought" || parts[1].ThinkingSignature != "sig" ||
		parts[2].Type != PartImage || parts[2].ImageURL != "https://example.invalid/image.png" ||
		parts[3].Type != PartToolCall || parts[3].ToolCallID != "call-1" || parts[3].Name != "weather" ||
		parts[3].ArgumentsJSON != `{"city":"SF"}` || parts[3].ToolCallCarry != "opaque" {
		t.Fatalf("structured OXAP completion lost content: %+v", structured)
	}
	replayed, err := oxapMessages([]Message{{Role: RoleAssistant, Parts: parts}})
	if err != nil {
		t.Fatalf("replay structured content: %v", err)
	}
	replayParts := replayed[0]["content"].([]map[string]any)
	if replayParts[1]["type"] != "reasoning" || replayParts[1]["carry"] != "sig" ||
		replayParts[2]["image"].(map[string]any)["url"] != "https://example.invalid/image.png" ||
		replayParts[3]["carry"] != "opaque" {
		t.Fatalf("structured OXAP content did not round-trip: %+v", replayParts)
	}
	_, err = client.Agent.Run(ctx, AgentRequest{ModelRef: "fixture/other:test@auth-once", Messages: []Message{UserMessage("hi")}})
	if !errors.As(err, &auth) || auth.ProviderID != "fixture" {
		t.Fatalf("expected typed agent auth failure, got %v", err)
	}
	providers, err := client.Auth.ListProviders(ctx)
	if err != nil || len(providers) != 3 {
		t.Fatalf("auth providers: %v, %+v", err, providers)
	}
	var events []AuthEventType
	err = client.Auth.Login(ctx, "fixture", LoginHandlers{
		OnEvent: func(event AuthEvent) { events = append(events, event.Type) },
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(events) != 3 || events[0] != AuthEventURL || events[1] != AuthEventProgress || events[2] != AuthEventSuccess {
		t.Fatalf("auth events: %+v", events)
	}
}

func TestOXAPCombinedHostWire(t *testing.T) {
	binary := "../../zig/zig-out/bin/oxap"
	if _, err := os.Stat(binary); err != nil {
		t.Skip("built oxap not available")
	}
	client, err := New(context.Background(), &Options{BinaryPath: binary})
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	models, err := client.Models.List(context.Background(), ListModelsRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if len(models.Models) == 0 {
		t.Fatal("OXAP provider returned no models")
	}
	sessionID, err := client.Agent.OpenSession(context.Background(), "sdk-go-live-smoke")
	if err != nil {
		t.Fatal(err)
	}
	available, _, err := client.Agent.ListSessionModels(context.Background(), sessionID)
	if err != nil || len(available) == 0 {
		t.Fatalf("agent models: %v, %+v", err, available)
	}
	switched, err := client.Agent.SwitchModel(context.Background(), sessionID, available[0].ID)
	if err != nil || switched.ModelID != available[0].ID {
		t.Fatalf("switch: %v, %+v", err, switched)
	}
	providers, err := client.Auth.ListProviders(context.Background())
	if err != nil || len(providers) == 0 {
		t.Fatalf("auth providers: %v, %+v", err, providers)
	}
}

func selectedCatalogModel() (map[string]any, bool) {
	sourceShape, lifecycleShape, authShape := "", "", ""
	for _, entry := range os.Environ() {
		if value, ok := strings.CutPrefix(entry, "OXAP_TEST_CATALOG_SOURCE="); ok {
			sourceShape = value
		}
		if value, ok := strings.CutPrefix(entry, "OXAP_TEST_CATALOG_LIFECYCLE="); ok {
			lifecycleShape = value
		}
		if value, ok := strings.CutPrefix(entry, "OXAP_TEST_CATALOG_AUTH="); ok {
			authShape = value
		}
	}
	if sourceShape == "" && lifecycleShape == "" && authShape == "" {
		return nil, false
	}
	identity := firstNonEmpty(lifecycleShape, sourceShape, authShape)
	model := map[string]any{
		"model_ref": "fixture/other:selected@" + lifecycleShape + sourceShape + authShape,
		"model_id":  identity, "provider_id": "fixture",
		"wire":         "other",
		"capabilities": []string{"chat", "streaming"},
	}
	if authShape != "" {
		switch authShape {
		case "authenticated":
			model["auth_status"] = "authenticated"
		case "login_required":
			model["auth_status"] = "login_required"
		case "expired":
			model["auth_status"] = "expired"
		case "refreshing":
			model["auth_status"] = "refreshing"
		case "login_in_progress":
			model["auth_status"] = "login_in_progress"
		case "failed":
			model["auth_status"] = "failed"
		case "unknown":
			model["auth_status"] = "unknown"
		case "absent":
			delete(model, "auth_status")
		case "null":
			model["auth_status"] = nil
		case "number":
			model["auth_status"] = float64(7)
		case "invented":
			model["auth_status"] = "retired"
		default:
			fmt.Fprintf(os.Stderr, "unsupported OXAP_TEST_CATALOG_AUTH selector %q\n", authShape)
			os.Exit(3)
		}
		model["model_ref"] = "fixture/other:selected@" + identity
	}
	if lifecycleShape != "" {
		switch lifecycleShape {
		case "absent":
		case "stable", "preview", "deprecated":
			model["lifecycle"] = lifecycleShape
		case "null":
			model["lifecycle"] = nil
		case "empty":
			model["lifecycle"] = ""
		case "number", "wrong-type":
			model["lifecycle"] = float64(7)
		case "invented":
			model["lifecycle"] = "retired"
		}
	}
	if sourceShape != "" {
		switch sourceShape {
		case "absent":
		case "discovered", "fallback":
			model["source"] = sourceShape
		case "null":
			model["source"] = nil
		case "empty":
			model["source"] = ""
		case "wrong-type":
			model["source"] = float64(7)
		case "invented":
			model["source"] = "invented-source"
		case "shared-alias-dynamic":
			model["source"] = "dynamic"
		case "shared-alias-static-fallback":
			model["source"] = "static_fallback"
		}
	}
	return model, true
}

func TestOXAPOpenRefusesWhatTheEndpointWouldIgnore(t *testing.T) {
	bare := &transport{agentEndpoint: "oxap.agent-control", agentFeatures: map[string]bool{}}
	for name, req := range map[string]AgentRequest{
		"tools":      {Tools: []Tool{{Name: "lookup", ParametersSchemaJSON: "{}"}}},
		"max tokens": {Options: &RunOptions{MaxTokens: MaxTokens(10)}},
		"headers":    {Options: &RunOptions{Headers: map[string]string{"x-opencode-session": "video-7"}}},
	} {
		_, err := oxapOpenPayload(bare, "session-1", req)
		var refused *ProtocolError
		if !errors.As(err, &refused) || refused.Code != "unsupported_feature" {
			t.Fatalf("%s: an endpoint that would ignore it should be refused client-side, got %v", name, err)
		}
	}
	payload, err := oxapOpenPayload(bare, "session-1", AgentRequest{})
	if err != nil || payload["metadata"] != nil {
		t.Fatalf("an endpoint other than oxap.agent was sent oxap settings: %v, %+v", err, payload)
	}
}

const fakeThinkingPause = 600 * time.Millisecond

func TestOXAPInferenceOutlastsTheRequestTimeoutOnceAccepted(t *testing.T) {
	client, err := newTestClientWithOptions(t, &Options{BinaryPath: os.Args[0], Env: fakeHostEnv(scenarioOXAP), RequestTimeout: 200 * time.Millisecond})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	stream, err := client.Provider.Stream(context.Background(), CompletionRequest{ModelRef: "fixture/other:test@thinks", Messages: []Message{UserMessage("hi")}})
	if err != nil {
		t.Fatalf("Stream: %v", err)
	}
	for stream.Next() {
	}
	if err := stream.Err(); err != nil {
		t.Fatalf("an accepted inference silent for %s under a %s request timeout failed: %v", fakeThinkingPause, 200*time.Millisecond, err)
	}
}

func TestOXAPAgentRunEndsWhenSilentLongerThanTheIdleTimeout(t *testing.T) {
	client, err := newTestClientWithOptions(t, &Options{BinaryPath: os.Args[0], Env: fakeHostEnv(scenarioOXAP), IdleTimeout: 200 * time.Millisecond})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	_, err = client.Agent.Run(context.Background(), AgentRequest{ModelRef: "fixture/other:test@thinks", Messages: []Message{UserMessage("hi")}})
	if err == nil || !strings.Contains(err.Error(), "timed out waiting for OXAP agent run after 200ms") {
		t.Fatalf("a run silent for %s under a %s idle limit = %v; want the idle limit to end it", fakeThinkingPause, 200*time.Millisecond, err)
	}
}

func TestOXAPUsageReadsTheCacheAndReasoningCountsAndKeepsAnAbsentOneUnknown(t *testing.T) {
	count := func(value *uint64) string {
		if value == nil {
			return "unknown"
		}
		return strconv.FormatUint(*value, 10)
	}
	got, err := oxapUsage(payloadObject([]byte(`{"usage":{"input_tokens":100,"cache_read_input_tokens":400,"cache_write_input_tokens":0,"output_tokens":30,"total_tokens":530}}`)))
	if err != nil {
		t.Fatal(err)
	}
	if got.Input == nil || *got.Input != 100 || got.Output == nil || *got.Output != 30 {
		t.Fatalf("input, output = %v, %v, want 100, 30", got.Input, got.Output)
	}
	if count(got.CacheRead) != "400" || count(got.CacheWrite) != "0" || count(got.Reasoning) != "unknown" {
		t.Fatalf("cache read, cache write, reasoning = %s, %s, %s, want 400, a measured 0, and unknown", count(got.CacheRead), count(got.CacheWrite), count(got.Reasoning))
	}
}
