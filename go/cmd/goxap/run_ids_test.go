package main

import (
	"context"
	"path/filepath"
	"regexp"
	"testing"
	"time"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

func firstRunID(t *testing.T, historyPath string) protocol.RunID {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	registry, err := loadRegistry("", historyPath, false)
	if err != nil {
		t.Fatal(err)
	}
	hub := serve.New(registry, serve.Options{})
	session, _, err := hub.Open(ctx, "memory", base.OpenRequest{SessionID: "s"})
	if err != nil {
		t.Fatal(err)
	}
	defer session.Close(ctx)
	admission, err := session.Submit(ctx, base.SubmitRequest{Request: protocol.MessageSubmitRequest{
		SessionID: "s", Delivery: protocol.DeliveryAuto,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("x")}},
	}})
	if err != nil {
		t.Fatal(err)
	}
	return admission.RunID
}

func TestAGoxapHubWithASessionHistoryTagsRunIDsPerStartAndOneWithoutKeepsThemPlain(t *testing.T) {
	history := filepath.Join(t.TempDir(), "sessions.jsonl")
	tagged := regexp.MustCompile(`^run-[0-9a-f]{8}-[0-9]+$`)
	before, after := firstRunID(t, history), firstRunID(t, history)
	if !tagged.MatchString(string(before)) || !tagged.MatchString(string(after)) || before == after {
		t.Fatalf("run ids with a history = %s then %s, want two different run-<8 hex>-<n> ids", before, after)
	}
	if plain := firstRunID(t, ""); !regexp.MustCompile(`^run-[0-9]+$`).MatchString(string(plain)) {
		t.Fatalf("run id without a history = %s, want run-<n>", plain)
	}
}
