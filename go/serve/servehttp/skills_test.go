package servehttp

import (
	"context"
	"net/http"
	"testing"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
)

type memoryWithSkillSupport struct {
	*base.Memory
	level protocol.SupportLevel
}

func (m memoryWithSkillSupport) Probe(ctx context.Context) (base.Descriptor, error) {
	descriptor, err := m.Memory.Probe(ctx)
	if err != nil {
		return descriptor, err
	}
	for _, key := range []string{protocol.FeatureSkillsList, protocol.FeatureSkillSelection} {
		if m.level == "" {
			delete(descriptor.Capabilities.Features, key)
		} else {
			support := descriptor.Capabilities.Features[key]
			support.Level = m.level
			descriptor.Capabilities.Features[key] = support
		}
	}
	return descriptor, nil
}

func TestSkillRequestsRespectTheAdvertisedLevel(t *testing.T) {
	for _, test := range []struct {
		name        string
		level       protocol.SupportLevel
		optIn       bool
		listCode    string
		steerCode   string
		steerReason string
	}{
		{name: "absent", listCode: "unsupported_feature", steerCode: "unsupported_feature", steerReason: base.ControlUnadvertised},
		{name: "unavailable", level: protocol.SupportUnavailable, listCode: "unsupported_feature", steerCode: "unsupported_feature", steerReason: base.ControlUnadvertised},
		{name: "degraded", level: protocol.SupportDegraded, listCode: "capability_degraded", steerCode: "capability_degraded"},
		{name: "opted in", level: protocol.SupportDegraded, optIn: true, steerCode: "unsupported_feature", steerReason: base.ControlUnsatisfiable},
	} {
		t.Run(test.name, func(t *testing.T) {
			registry := memoryRegistry(8)
			if err := registry.Register("skills", memoryWithSkillSupport{Memory: base.NewMemory(base.Config{}), level: test.level}); err != nil {
				t.Fatal(err)
			}
			_, server := newServer(t, registry, Options{})
			status, opened := postEnvelope(t, server, "/adapters/skills/sessions", requestEnvelope(
				t, protocol.TypeSessionOpenRequest, "open-skills", protocol.SessionOpenRequest{SessionID: "example"}, "example", "", "",
			))
			if status != http.StatusOK {
				t.Fatalf("open: %d %s", status, opened.Payload)
			}
			listPath := "/sessions/example/skills"
			steer := protocol.MessageSubmitRequest{
				SessionID: "example", Delivery: protocol.DeliverySteer,
				Messages:    []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("steer")}},
				SkillChoice: &protocol.SkillChoice{Disallowed: []string{"scripted_skill"}},
			}
			if test.optIn {
				listPath += "?allow_degraded=skills.list"
				steer.AllowDegradedFeatures = []string{protocol.FeatureSkillSelection}
			}
			var catalog protocol.Envelope
			status = getJSON(t, server, listPath, &catalog)
			if test.listCode == "" {
				if status != http.StatusOK || catalog.Type != protocol.TypeSkillsListResponse {
					t.Fatalf("skills: %d %s", status, catalog.Payload)
				}
			} else {
				assertSkillRefusal(t, status, catalog, test.listCode, protocol.FeatureSkillsList)
			}

			status, refused := postEnvelope(t, server, "/sessions/example/submit", requestEnvelope(
				t, protocol.TypeSessionMessageSubmitRequest, "steer-skills", steer, "example", "", "",
			))
			failure := assertSkillRefusal(t, status, refused, test.steerCode, protocol.FeatureSkillSelection)
			if test.steerReason != "" && failure.Details["reason"] != test.steerReason {
				t.Fatalf("steer reason: got %v, want %s", failure.Details["reason"], test.steerReason)
			}
		})
	}
}

func assertSkillRefusal(t *testing.T, status int, envelope protocol.Envelope, code, feature string) protocol.ProtocolError {
	t.Helper()
	var failure protocol.ErrorResponse
	if err := envelope.DecodePayload(&failure); err != nil {
		t.Fatal(err)
	}
	if status != http.StatusBadRequest || failure.Error.Code != code || failure.Error.Details["feature"] != feature {
		t.Fatalf("expected 400 %s for %s, got %d %s", code, feature, status, envelope.Payload)
	}
	return failure.Error
}
