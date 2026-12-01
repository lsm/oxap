package servehttp

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"time"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

const (
	sseEventOverflow   = "oxap-overflow"
	sseEventReplayGap  = "oxap-replay-gap"
	sseEventSubscribed = "oxap-subscribed"
	sseKeepalive       = ": keepalive\n\n"
)

const DefaultKeepalive = 15 * time.Second

func (s *Server) streamSubscription(w io.Writer, flusher http.Flusher, subscription *serve.Subscription) {
	for {
		envelope, err := subscription.NextWithin(s.keepalive)
		if errors.Is(err, serve.ErrQuiet) {
			if _, err := io.WriteString(w, sseKeepalive); err != nil {
				return
			}
			flusher.Flush()
			continue
		}
		if err != nil {
			var overflow *serve.OverflowError
			if errors.As(err, &overflow) {
				writeSSESignal(w, flusher, sseEventOverflow, map[string]any{
					"run_id":        string(overflow.RunID),
					"last_sequence": overflow.LastSequence,
					"message":       "event stream consumer fell behind; reconnect with a cursor after this sequence",
				})
			}

			return
		}
		if err := writeSSE(w, envelope); err != nil {
			return
		}
		flusher.Flush()
	}
}

func writeSSESubscribed(w io.Writer, flusher http.Flusher, subscription *serve.Subscription) {
	run, joined, mid := subscription.JoinedAt()
	if !mid {
		return
	}
	writeSSESignal(w, flusher, sseEventSubscribed, map[string]any{
		"run_id":       string(run),
		"joined_after": joined,
		"message":      "the subscription begins after this sequence; resubscribe with a cursor at or before it to replay what preceded this point",
	})
}

func writeSSEGap(w io.Writer, flusher http.Flusher, gap *base.ReplayGap) {
	writeSSESignal(w, flusher, sseEventReplayGap, map[string]any{
		"requested_after":  gap.RequestedAfter,
		"oldest_available": gap.OldestAvailable,
		"latest_available": gap.LatestAvailable,
		"message":          "requested replay cursor is no longer retained; reconnect with a cursor at or after oldest_available - 1",
	})
}

func writeSSESignal(w io.Writer, flusher http.Flusher, event string, data any) {
	body, err := json.Marshal(data)
	if err != nil {
		return
	}
	fmt.Fprintf(w, "event: %s\ndata: %s\n\n", event, body)
	flusher.Flush()
}

func splitEventID(id string) (run, position string) {
	at := strings.LastIndexByte(id, ':')
	switch {
	case at < 0:
		return "", id
	case at == 0:
		return "", ""
	}
	return id[:at], id[at+1:]
}

func eventID(run protocol.RunID, sequence uint64) (string, bool) {
	if strings.ContainsAny(string(run), "\r\n\x00") {
		return "", false
	}
	if run == "" {
		return fmt.Sprint(sequence), true
	}
	return fmt.Sprintf("%s:%d", run, sequence), true
}

func writeSSE(w io.Writer, envelope protocol.Envelope) error {
	data, err := json.Marshal(envelope)
	if err != nil {
		return err
	}
	if envelope.RunID != "" && envelope.Sequence != nil {
		if id, writable := eventID(envelope.RunID, *envelope.Sequence); writable {
			if _, err := fmt.Fprintf(w, "id: %s\n", id); err != nil {
				return err
			}
		}
	}
	_, err = fmt.Fprintf(w, "data: %s\n\n", data)
	return err
}

func startSSE(w http.ResponseWriter, flusher http.Flusher) {
	w.Header().Set("Content-Type", "text/event-stream")
	w.Header().Set("Cache-Control", "no-cache")
	w.WriteHeader(http.StatusOK)
	flusher.Flush()
}
