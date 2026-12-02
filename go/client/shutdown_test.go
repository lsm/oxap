package client

import (
	"context"
	"encoding/json"
	"fmt"
	"testing"

	"github.com/lsm/oxap/go/protocol"
)

func TestAStreamDeliversTheUnsequencedShutdownAnnouncementWithoutMovingItsCursor(t *testing.T) {
	announcement, err := protocol.NewEnvelope(protocol.TypeEndpointShutdownStarted, "shutdown-1", protocol.EndpointShutdownStarted{
		Mode: protocol.ShutdownGraceful,
		Held: []protocol.ShutdownQueuedRun{{SessionID: "wire", RunID: "queued-run"}},
	})
	if err != nil {
		t.Fatal(err)
	}
	announced, err := announcement.MarshalJSON()
	if err != nil {
		t.Fatal(err)
	}
	body := fmt.Sprintf("id: wire-run:1\ndata: %s\n\ndata: %s\n\nid: wire-run:2\ndata: %s\n\n",
		validEventEnvelope(t, protocol.TypeRunStatusUpdated, 1), announced, validEventEnvelope(t, protocol.TypeRunStatusUpdated, 2))
	stream := openDefectSession(t, defectServer(t, body)).Events(context.Background())

	first, err := stream.Next()
	if err != nil || first.Sequence == nil || *first.Sequence != 1 {
		t.Fatalf("first event %+v, %v; want sequence 1", first, err)
	}
	second, err := stream.Next()
	if err != nil {
		t.Fatalf("shutdown announcement refused: %v", err)
	}
	var started protocol.EndpointShutdownStarted
	if err := json.Unmarshal(second.Payload, &started); err != nil {
		t.Fatal(err)
	}
	if second.Type != protocol.TypeEndpointShutdownStarted || second.Sequence != nil || started.Mode != protocol.ShutdownGraceful || len(started.Held) != 1 || started.Held[0].RunID != "queued-run" {
		t.Fatalf("second event %s sequence %v payload %+v, want the graceful announcement holding queued-run", second.Type, second.Sequence, started)
	}
	third, err := stream.Next()
	if err != nil || third.Sequence == nil || *third.Sequence != 2 {
		t.Fatalf("third event %+v, %v; want sequence 2 right after 1", third, err)
	}
}
