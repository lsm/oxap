# Cancel a Go run after its first event

Run this consumer from the repository root with a fresh `$EVIDENCE` directory.
Forward one memory event and omit the admission ID so the caller has to learn
which run to reconcile from that event. Expect one observation, matching
nonempty run IDs, and exit 0.

```sh
cat > "$EVIDENCE/cancel.go" <<'GO'
package main

import (
	"context"
	"errors"
	"fmt"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
)

type firstEvent struct{ adapter.Session }

func (s firstEvent) Submit(ctx context.Context, req adapter.SubmitRequest) (protocol.MessageSubmitResponse, adapter.EventStream, error) {
	reply, events, err := s.Session.Submit(ctx, req)
	if err != nil {
		return reply, nil, err
	}
	reply.RunID = ""
	stream := make(chan adapter.Result, 1)
	select {
	case event := <-events:
		stream <- event
	case <-ctx.Done():
		return reply, nil, ctx.Err()
	}
	return reply, stream, nil
}

func main() {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	s, err := adapter.NewMemory(adapter.Config{}).Open(ctx, adapter.OpenRequest{
		SessionID: "demo", Participant: protocol.Participant{ID: "user"},
	})
	if err != nil {
		panic(err)
	}
	defer s.Close(context.Background())
	req := protocol.MessageSubmitRequest{SessionID: "demo", Delivery: protocol.DeliveryAuto,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("go")}}}
	var id protocol.RunID
	seen := 0
	out, err := adapter.RunToTerminal(ctx, firstEvent{s}, req, adapter.RunOptions{
		Observe: func(e protocol.Envelope) {
			seen++
			id = e.RunID
			cancel()
		},
	})
	fmt.Printf("seen=%d event=%q outcome=%q err=%v\n", seen, id, out.RunID, err)
	if seen != 1 || id == "" || out.RunID != id || !errors.Is(err, context.Canceled) {
		panic("lost the cancelled run")
	}
}
GO
go run "$EVIDENCE/cancel.go"
```
