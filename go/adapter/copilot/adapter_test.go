package copilot

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/adaptertest"
	"github.com/lsm/oxap/go/protocol"
)

func factoryConfig(t *testing.T, mode string) Config {
	t.Helper()
	p := syntheticProcessConfig(t, mode)
	return Config{Executable: p.Path, Args: p.Args, Environment: p.Env, WorkingDirectory: p.Dir, RequestTimeout: time.Second}
}

func openRequest() base.OpenRequest {
	return base.OpenRequest{SessionID: "s1", Participant: protocol.Participant{ID: "user"}}
}

func TestPublicAdapterOpensThePinnedSyntheticServerAndRuns(t *testing.T) {
	a, err := New(factoryConfig(t, "early"))
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	d, err := a.Probe(ctx)
	if err != nil || d.CapabilityRevision != CapabilityRevision || d.Capabilities.Endpoint.Version != PinnedVersion {
		t.Fatalf("probe %+v %v", d, err)
	}
	if d.Capabilities.Features["session.message.delivery.queue"].Level != protocol.SupportEmulated || d.Capabilities.Features["action.tools"].Level != protocol.SupportNative || d.InteractiveGates {
		t.Fatalf("descriptor %+v", d)
	}
	s, err := a.Open(ctx, openRequest())
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close(context.Background())
	request := helloRequest()
	ack, stream, err := s.Submit(ctx, request)
	if err != nil {
		t.Fatal(err)
	}
	events := adaptertest.Drain(t, stream, time.Second)
	adaptertest.AssertProtocolValidWithSubmit(t, request.Request, ack, d, events)
	if len(events) != 3 {
		t.Fatalf("missing public events: %+v", events)
	}
	if s.(base.NativeSession).NativeSessionID() != "ses" {
		t.Fatal("native session reference missing")
	}
}

func TestCancelIsRefusedAsUnadvertisedAndWritesNothingNative(t *testing.T) {
	methodLog := filepath.Join(t.TempDir(), "methods.log")
	config := factoryConfig(t, "")
	config.Environment = append(config.Environment, "OXAP_COPILOT_METHOD_LOG="+methodLog)
	a, err := New(config)
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	descriptor, err := a.Probe(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if descriptor.CancellationTarget != "none" || descriptor.CancellationImplementation != "unavailable" {
		t.Fatalf("descriptor advertises cancellation as target %q implementation %q", descriptor.CancellationTarget, descriptor.CancellationImplementation)
	}
	s, err := a.Open(ctx, openRequest())
	if err != nil {
		t.Fatal(err)
	}
	request := helloRequest()
	ack, stream, err := s.Submit(ctx, request)
	if err != nil {
		t.Fatal(err)
	}
	adaptertest.Drain(t, stream, time.Second)
	_, err = s.Cancel(ctx, ack.RunID)
	var refusal *base.UnsupportedControlError
	if !errors.As(err, &refusal) || refusal.Feature != "run.cancel" || refusal.Reason != base.ControlUnadvertised {
		t.Fatalf("cancel error = %v, want the explicit unadvertised refusal", err)
	}
	if err := s.Close(ctx); err != nil {
		t.Fatal(err)
	}
	logged, err := os.ReadFile(methodLog)
	if err != nil {
		t.Fatal(err)
	}
	known := map[string]bool{"ping": true, "status.get": true, "session.create": true, "session.send": true}
	for _, method := range strings.Split(strings.TrimSpace(string(logged)), "\n") {
		if !known[method] {
			t.Fatalf("cancel wrote native method %q the pinned server has no interrupt for", method)
		}
	}
}

func TestPublicOpenRejectsMismatchedPins(t *testing.T) {
	for _, mode := range []string{"bad-protocol", "bad-version"} {
		t.Run(mode, func(t *testing.T) {
			a, err := New(factoryConfig(t, mode))
			if err != nil {
				t.Fatal(err)
			}
			ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
			defer cancel()
			if s, err := a.Open(ctx, openRequest()); err == nil {
				_ = s.Close(ctx)
				t.Fatal("mismatched pin opened")
			}
		})
	}
}

func TestPublicOpenAllowsEachHandshakeReplyWithinItsRequestDeadline(t *testing.T) {
	a, err := New(factoryConfig(t, "slow-handshake"))
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	s, err := a.Open(ctx, openRequest())
	if err != nil {
		t.Fatalf("timely individual handshake replies failed to open: %v", err)
	}
	defer s.Close(context.Background())
	state, err := s.State(ctx)
	if err != nil || state.Status != protocol.SessionIdle {
		t.Fatalf("opened state: %+v %v", state, err)
	}
}

func TestOpenRefusesUnavailableFeaturesBeforeStartingAProcess(t *testing.T) {
	a, err := New(Config{Executable: filepath.Join(t.TempDir(), "missing-executable"), WorkingDirectory: t.TempDir()})
	if err != nil {
		t.Fatal(err)
	}
	requests := []base.OpenRequest{openRequest(), openRequest(), openRequest(), openRequest(), openRequest()}
	requests[0].Reopen = true
	requests[1].NativeSessionID = "native"
	requests[2].ReasoningLevel = "high"
	requests[3].CompactionPolicy = &protocol.CompactionPolicy{}
	requests[4].Tools = []protocol.ToolDefinition{{Name: "synthetic"}}
	for _, request := range requests {
		_, err := a.Open(context.Background(), request)
		var refusal *base.UnsupportedControlError
		if !errors.As(err, &refusal) {
			t.Fatalf("feature reached process startup: %v", err)
		}
	}
}

func TestConfigurationRequiresAnExecutableAndAbsoluteDirectory(t *testing.T) {
	for _, c := range []Config{{}, {Executable: "copilot"}, {Executable: "copilot", WorkingDirectory: "relative"}, {Executable: "copilot", WorkingDirectory: t.TempDir(), Args: []string{"--"}}} {
		if _, err := New(c); err == nil {
			t.Fatalf("invalid configuration accepted: %+v", c)
		}
	}
}

func TestOneAdapterMintsSeparateOXAPSessionIdentities(t *testing.T) {
	a, err := New(factoryConfig(t, ""))
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	request := openRequest()
	request.SessionID = ""
	first, err := a.Open(ctx, request)
	if err != nil {
		t.Fatal(err)
	}
	defer first.Close(context.Background())
	second, err := a.Open(ctx, request)
	if err != nil {
		t.Fatal(err)
	}
	defer second.Close(context.Background())
	x, err := first.State(ctx)
	if err != nil {
		t.Fatal(err)
	}
	y, err := second.State(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if x.SessionID == "" || x.SessionID == y.SessionID {
		t.Fatalf("session identities %q / %q", x.SessionID, y.SessionID)
	}
}
