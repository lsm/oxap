package inferenceserve

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"
	"sync"
	"time"

	"github.com/lsm/oxap/go/internal/jsonwalk"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/providercatalog"
)

type usageCache struct {
	entries sync.Map
}

type usageKey struct {
	provider string
	digest   [32]byte
}

type usageSnapshot struct {
	mu     sync.Mutex
	next   time.Time
	failed bool
	meters []protocol.Meter
}

func (r *Runner) Usage(ctx context.Context, id string) protocol.ProviderUsage {
	out := protocol.ProviderUsage{ProviderID: id, UsageStatus: "unsupported", Meters: []protocol.Meter{}}
	row, ok := catalogRow(r.Catalog, id)
	if !ok || row.Usage == nil {
		return out
	}
	out.UsageStatus = "unavailable"
	if row.Usage.Shape != "opencode_go" || !row.UsageAllowed(r.Environment) {
		return out
	}
	cred, ok := providercatalog.APIKeyForProvider(r.Catalog, r.Environment, id)
	if !ok {
		cred, ok = providercatalog.LookupCredential(r.Catalog, nil, r.stored(id), id)
	}
	if !ok || cred.Source == providercatalog.SourceOAuth {
		return out
	}
	if strings.ContainsAny(cred.Key, "\r\n") {
		out.UsageStatus = "error"
		return out
	}

	key := usageKey{id, sha256.Sum256([]byte(cred.Key))}
	entry, _ := r.usage.entries.LoadOrStore(key, new(usageSnapshot))
	s := entry.(*usageSnapshot)
	s.mu.Lock()
	defer s.mu.Unlock()
	now := r.usageTime()
	if !now.Before(s.next) {
		s.next = now.Add(time.Minute)
		meters, err := r.fetchUsage(ctx, row.Usage.URL, cred.Key)
		s.refresh(meters, err, r.usageTime())
	}
	return s.reading(out)
}

func (s *usageSnapshot) refresh(meters []protocol.Meter, err error, now time.Time) {
	s.failed = err != nil
	if s.failed {
		return
	}
	observed := now.UTC().Format(time.RFC3339)
	for i := range meters {
		meters[i].ObservedAt = observed
	}
	s.meters = meters
}

func (s *usageSnapshot) reading(out protocol.ProviderUsage) protocol.ProviderUsage {
	out.UsageStatus = "ok"
	if s.failed {
		out.UsageStatus = "error"
	}
	for _, m := range s.meters {
		m.Stale = s.failed
		if m.UsedPercent != nil {
			m.UsedPercent = new(*m.UsedPercent)
		}
		out.Meters = append(out.Meters, m)
	}
	return out
}

func (r *Runner) usageTime() time.Time {
	if r.Now != nil {
		return time.UnixMilli(r.Now())
	}
	return time.Now()
}

func (r *Runner) fetchUsage(ctx context.Context, endpoint, key string) ([]protocol.Meter, error) {
	client := http.Client{Timeout: 5 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	if r.Client != nil {
		client.Transport = r.Client.Transport
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, endpoint, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Authorization", "Bearer "+key)
	res, err := client.Do(req)
	if err != nil {
		return nil, err
	}
	defer res.Body.Close()
	if res.StatusCode != http.StatusOK {
		return nil, errors.New("usage endpoint returned a non-200 status")
	}
	const limit = 65536
	body, err := io.ReadAll(io.LimitReader(res.Body, limit+1))
	if err != nil {
		return nil, err
	}
	if len(body) > limit {
		return nil, errors.New("usage response too large")
	}
	return openCodeGo(body)
}

var errWindow = errors.New("invalid OpenCode Go window")

func openCodeGo(body []byte) ([]protocol.Meter, error) {
	if err := jsonwalk.RejectDuplicateKeys(body); err != nil {
		return nil, err
	}
	var root, windows map[string]json.RawMessage
	if json.Unmarshal(body, &root) != nil || json.Unmarshal(root["usage"], &windows) != nil {
		return nil, errWindow
	}
	var meters []protocol.Meter
	for _, name := range []string{"rolling", "weekly", "monthly"} {
		var fields map[string]json.RawMessage
		if json.Unmarshal(windows[name], &fields) != nil {
			return nil, errWindow
		}
		m, err := openCodeWindow(name, fields)
		if err != nil {
			return nil, err
		}
		meters = append(meters, m)
	}
	return meters, nil
}

func openCodeWindow(id string, fields map[string]json.RawMessage) (protocol.Meter, error) {
	var percent *uint8
	var reset, status string
	if json.Unmarshal(fields["percent"], &percent) != nil || percent == nil || *percent > 100 ||
		json.Unmarshal(fields["status"], &status) != nil || json.Unmarshal(fields["resetsAt"], &reset) != nil {
		return protocol.Meter{}, errWindow
	}
	layout := "2006-01-02T15:04:05Z"
	if len(reset) == 24 {
		layout = "2006-01-02T15:04:05.000Z"
	}
	if t, err := time.Parse(layout, reset); err != nil || t.Year() < 1970 || t.Format(layout) != reset {
		return protocol.Meter{}, errWindow
	}
	if status == "rate-limited" {
		status = "exhausted"
	} else if status != "ok" {
		return protocol.Meter{}, errWindow
	}
	if id == "rolling" {
		id = "five_hour"
	}
	return protocol.Meter{ID: id, Kind: "window", Unit: "percent", Source: "endpoint", Status: status, ResetsAt: reset, UsedPercent: new(float64(*percent))}, nil
}
