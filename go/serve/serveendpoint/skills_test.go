package serveendpoint

import (
	"context"
	"encoding/json"
	"strings"
	"testing"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
	"github.com/lsm/oxap/go/validation"
)

func TestEndpointRefusesStagedSkills(t *testing.T) {
	registry, err := serve.DefaultRegistryWith(serve.RegistryOptions{RawMemory: true})
	if err != nil {
		t.Fatal(err)
	}
	server, err := New(serve.New(registry, serve.Options{}), Options{Adapter: "memory"})
	if err != nil {
		t.Fatal(err)
	}
	requests := []string{
		requestLine(t, protocol.TypeCapabilitiesRequest, "caps", protocol.CapabilitiesRequest{}, ""),
		requestLine(t, protocol.TypeSessionOpenRequest, "open", protocol.SessionOpenRequest{SessionID: "demo"}, "demo"),
		requestLine(t, protocol.TypeSkillsListRequest, "skills", protocol.SkillsListRequest{SessionID: "demo"}, "demo"),
		requestLine(t, protocol.TypeSessionMessageSubmitRequest, "submit", protocol.MessageSubmitRequest{
			SessionID: "demo", Delivery: protocol.DeliveryAuto,
			Messages:    []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("go")}},
			SkillChoice: &protocol.SkillChoice{Disallowed: []string{"scripted_skill"}},
		}, "demo"),
	}
	for i := 2; i < len(requests); i++ {
		requests[i] = strings.TrimSuffix(requests[i], "}") + `,"capability_revision":"` + adapter.RawMemoryRevision + `"}`
	}
	out := &syncBuffer{}
	if err := server.Run(context.Background(), strings.NewReader(strings.Join(requests, "\n")+"\n"), out); err != nil {
		t.Fatal(err)
	}
	if out := out.String(); strings.Contains(out, `"skills.list":`) || strings.Contains(out, `"run.skill_selection":`) {
		t.Fatal("endpoint advertised staged skills")
	}
	replies := strings.Split(strings.TrimSpace(out.String()), "\n")
	if len(replies) != len(requests) {
		t.Fatalf("endpoint wrote %d replies for %d requests", len(replies), len(requests))
	}
	var trace []json.RawMessage
	for i, request := range requests {
		trace = append(trace, json.RawMessage(request), json.RawMessage(replies[i]))
	}
	wire, err := json.Marshal(trace)
	if err != nil {
		t.Fatal(err)
	}
	if result := validation.MustNew().ValidateBytes(wire, "staged-skills"); !result.Valid() {
		t.Fatalf("invalid refusal trace: %v", result.Diagnostics)
	}
}
