package serve_test

import (
	"context"
	"testing"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

func TestTwoHubStartsWithTaggedIDsIssueDifferentRunIDsForTheSameSession(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), testTimeout)
	defer cancel()
	firstRun := func() protocol.RunID {
		registry, err := serve.DefaultRegistryWith(serve.RegistryOptions{IDs: serve.TaggedIDs()})
		if err != nil {
			t.Fatal(err)
		}
		hub := serve.New(registry, serve.Options{})
		session, _, err := hub.Open(ctx, "memory", base.OpenRequest{SessionID: "same-session"})
		if err != nil {
			t.Fatal(err)
		}
		defer session.Close(ctx)
		admission, err := session.Submit(ctx, base.SubmitRequest{Request: protocol.MessageSubmitRequest{
			SessionID: "same-session", Delivery: protocol.DeliveryAuto,
			Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("x")}},
		}})
		if err != nil {
			t.Fatal(err)
		}
		return admission.RunID
	}
	before, after := firstRun(), firstRun()
	if before == after {
		t.Fatalf("both starts issued %s, want a restarted hub never to reuse a run id", before)
	}
}
