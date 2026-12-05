package servehttp

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
	"github.com/lsm/oxap/go/validation"
)

func readAll(t *testing.T, response *http.Response) []byte {
	t.Helper()
	data, err := io.ReadAll(response.Body)
	if err != nil {
		t.Fatal(err)
	}
	return data
}

func writeConfig(t *testing.T, document string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "oxap.json")
	if err := os.WriteFile(path, []byte(document), 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

func staticEnviron(values map[string]string) func(string) (string, bool) {
	return func(name string) (string, bool) {
		value, ok := values[name]
		return value, ok
	}
}

func TestValidationGatedLifecycleMemory(t *testing.T) {
	registry := memoryRegistry(64)
	testValidationGatedLifecycle(t, registry, "memory")
}

func TestValidationGatedLifecycleFakeAdapter(t *testing.T) {
	testValidationGatedLifecycle(t, fakeRegistry(64, 0, 0), "fake")
}

func testValidationGatedLifecycle(t *testing.T, registry *serve.Registry, adapterName string) {
	t.Helper()
	_, server := newServer(t, registry, Options{})
	sessionID := "lifecycle-" + adapterName
	var trace []protocol.Envelope

	capsResponse := getCapabilities(t, server, adapterName)
	capsRequest := requestEnvelope(t, protocol.TypeCapabilitiesRequest, string(capsResponse.InReplyTo), protocol.CapabilitiesRequest{}, "", "", "")
	trace = append(trace, capsRequest, capsResponse)
	revision := capsResponse.CapabilityRevision

	openRequest := requestEnvelope(t, protocol.TypeSessionOpenRequest, "lifecycle-open", protocol.SessionOpenRequest{SessionID: protocol.SessionID(sessionID)}, sessionID, "", "")
	status, openResponse := postEnvelope(t, server, "/adapters/"+adapterName+"/sessions", openRequest)
	if status != 200 {
		t.Fatalf("open status %d", status)
	}
	trace = append(trace, openRequest, openResponse)

	submitRequest := requestEnvelope(t, protocol.TypeSessionMessageSubmitRequest, "lifecycle-submit", protocol.MessageSubmitRequest{
		SessionID: protocol.SessionID(sessionID), Delivery: protocol.DeliveryAuto,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("drive the lifecycle")}},
	}, sessionID, "", revision)
	stream := connectSSE(t, server, "/sessions/"+sessionID+"/events", "")
	status, admissionEnvelope := postEnvelope(t, server, "/sessions/"+sessionID+"/submit", submitRequest)
	if status != 200 {
		t.Fatalf("submit status %d", status)
	}
	if admissionEnvelope.CapabilityRevision != revision {
		t.Fatalf("admission revision %q, want %q", admissionEnvelope.CapabilityRevision, revision)
	}
	var admission protocol.MessageSubmitResponse
	if err := admissionEnvelope.DecodePayload(&admission); err != nil {
		t.Fatal(err)
	}
	trace = append(trace, submitRequest, admissionEnvelope)

	initial := stream.drainUntil(protocol.TypeActionPermissionRequested)
	trace = append(trace, initial...)
	permission := permissionRequestAt(t, initial)
	permissionRequest := requestEnvelope(t, protocol.TypeActionPermissionResolveRequest, "lifecycle-resolve-permission", protocol.PermissionResolveRequest{
		InteractionID: permission.InteractionID, RequestedBy: permission.RequestedBy, RespondedBy: permission.RespondedBy,
		SessionID: protocol.SessionID(sessionID), RunID: permission.RunID, ChoiceID: "approve", Granted: true,
	}, sessionID, string(permission.RunID), revision)
	status, permissionResponse := postEnvelope(t, server, "/sessions/"+sessionID+"/resolve", permissionRequest)
	if status != 200 {
		t.Fatalf("permission resolve status %d", status)
	}
	trace = append(trace, permissionRequest, permissionResponse)

	middle := stream.drainUntil(protocol.TypeRunStatusUpdated)
	trace = append(trace, middle...)
	input := inputRequestAt(t, middle)
	inputRequest := requestEnvelope(t, protocol.TypeUserInputResolveRequest, "lifecycle-resolve-input", protocol.UserInputResolveRequest{
		InteractionID: input.InteractionID, RequestedBy: input.RequestedBy, RespondedBy: input.RespondedBy,
		SessionID: protocol.SessionID(sessionID), RunID: input.RunID,
		Answers: []protocol.InputAnswer{{QuestionID: "choice", SelectedOptionIDs: []string{"yes"}}},
	}, sessionID, string(input.RunID), revision)
	status, inputResponse := postEnvelope(t, server, "/sessions/"+sessionID+"/resolve", inputRequest)
	if status != 200 {
		t.Fatalf("input resolve status %d", status)
	}
	trace = append(trace, inputRequest, inputResponse)
	trace = append(trace, stream.drainUntil(protocol.TypeRunCompleted)...)

	stateResponse := getState(t, server, sessionID)
	stateRequest := requestEnvelope(t, protocol.TypeSessionStateRequest, string(stateResponse.InReplyTo), protocol.SessionStateRequest{SessionID: protocol.SessionID(sessionID)}, sessionID, "", "")
	trace = append(trace, stateRequest, stateResponse)

	rejected := requestEnvelope(t, protocol.TypeSessionMessageSubmitRequest, "lifecycle-rejected", protocol.MessageSubmitRequest{
		SessionID: protocol.SessionID(sessionID), Delivery: protocol.DeliveryAuto, ModelID: protocol.ControlValue("model-the-catalog-lacks"),
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("x")}},
	}, sessionID, "", revision)
	status, errorEnvelope := postEnvelope(t, server, "/sessions/"+sessionID+"/submit", rejected)
	if status != 400 {
		t.Fatalf("rejected submit status %d", status)
	}
	requireEnvelopeType(t, errorEnvelope, protocol.TypeErrorResponse)
	var refusal protocol.ErrorResponse
	if err := errorEnvelope.DecodePayload(&refusal); err != nil {
		t.Fatal(err)
	}
	if refusal.Error.Code != "model_not_found" || refusal.Error.Details["model_id"] != "model-the-catalog-lacks" {
		t.Fatalf("control refusal = %+v, want model_not_found naming the requested id", refusal.Error)
	}
	trace = append(trace, rejected, errorEnvelope)

	result := validation.MustNew().ValidateBytes(mustMarshal(t, trace), "serve-lifecycle-"+adapterName)
	if !result.Valid() {
		t.Fatalf("daemon lifecycle trace failed OXAP validation: %v\ntrace: %s", result.Diagnostics, mustMarshal(t, trace))
	}
}

func getCapabilities(t *testing.T, server *httptest.Server, adapterName string) protocol.Envelope {
	t.Helper()
	response, err := server.Client().Get(server.URL + "/adapters/" + adapterName + "/capabilities")
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	data := readAll(t, response)
	envelope, err := protocol.ParseEnvelope(data)
	if err != nil {
		t.Fatal(err)
	}
	requireEnvelopeType(t, envelope, protocol.TypeCapabilitiesResponse)
	return envelope
}

func requireSessionUnknown(t *testing.T, server *httptest.Server, sessionID string) {
	t.Helper()
	response, err := server.Client().Get(server.URL + "/sessions/" + sessionID + "/state")
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	envelope, err := protocol.ParseEnvelope(readAll(t, response))
	if err != nil {
		t.Fatal(err)
	}
	requireErrorResponse(t, response.StatusCode, http.StatusNotFound, envelope, "unknown_session")
}

func getState(t *testing.T, server *httptest.Server, sessionID string) protocol.Envelope {
	t.Helper()
	response, err := server.Client().Get(server.URL + "/sessions/" + sessionID + "/state")
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	envelope, err := protocol.ParseEnvelope(readAll(t, response))
	if err != nil {
		t.Fatal(err)
	}
	requireEnvelopeType(t, envelope, protocol.TypeSessionStateResponse)
	return envelope
}

func TestCloseSessionsSettlesActiveRuns(t *testing.T) {
	daemon, server := newServer(t, memoryRegistry(64), Options{})
	openSession(t, server, "memory", "shutdown-idle")
	openSession(t, server, "memory", "shutdown-active")
	stream := connectSSE(t, server, "/sessions/shutdown-active/events", "")
	submitRun(t, server, "shutdown-active", "submit-shutdown")

	daemon.CloseSessions(context.Background())

	envelopes := stream.drainUntil(protocol.TypeRunCancelled)
	if len(envelopes) == 0 {
		t.Fatal("active run produced no events before cancellation")
	}

	for _, sessionID := range []string{"shutdown-idle", "shutdown-active"} {
		requireSessionUnknown(t, server, sessionID)
	}
}

func TestDaemonOutputNeverCarriesEnvironmentValues(t *testing.T) {
	const secret = "super-secret-value"
	registry, err := serve.LoadRegistry(writeConfig(t,
		`{"adapters": {"claude": {"type": "claude", "executable": "/bin/claude", "environment": ["OXAP_SECRET"], "working_directory": "/tmp", "unrestricted_tools": true}}}`),
		staticEnviron(map[string]string{"OXAP_SECRET": secret}))
	if err != nil {
		t.Fatal(err)
	}
	_, server := newServer(t, registry, Options{})

	var listing struct {
		Adapters []adapterInfo `json:"adapters"`
	}
	getJSON(t, server, "/adapters", &listing)
	for _, info := range listing.Adapters {
		blob := string(mustMarshal(t, info))
		if strings.Contains(blob, secret) {
			t.Fatalf("adapter listing leaked environment value: %s", blob)
		}
	}

	_, err = serve.LoadRegistry(writeConfig(t,
		`{"adapters": {"broken": {"type": "nope", "environment": ["OXAP_SECRET"]}}}`),
		staticEnviron(map[string]string{"OXAP_SECRET": secret}))
	if err == nil {
		t.Fatal("broken entry must fail to load")
	}
	if strings.Contains(err.Error(), secret) {
		t.Fatalf("load error leaked environment value: %v", err)
	}
}

var _ base.Adapter = (*fakeAdapter)(nil)
