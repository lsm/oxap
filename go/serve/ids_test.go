package serve_test

import (
	"context"
	"regexp"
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

func TestTaggedOpencodeMessageIDsMatchOpencodesMessageGrammarAndDifferAcrossStarts(t *testing.T) {
	grammar := regexp.MustCompile(`^msg_[A-Za-z0-9_-]+$`)
	before, after := serve.TaggedIDs().NewID("opencode-message"), serve.TaggedIDs().NewID("opencode-message")
	for _, id := range []string{before, after} {
		if !grammar.MatchString(id) {
			t.Fatalf("opencode message id %q, want one opencode accepts as a message id", id)
		}
	}
	if before == after {
		t.Fatalf("both starts issued %s, want a restarted hub never to reuse an opencode message id", before)
	}
}
