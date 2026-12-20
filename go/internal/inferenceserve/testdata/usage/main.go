package main

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"os"
	"strings"
	"time"

	"github.com/lsm/oxap/go/internal/inferenceserve"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/providercatalog"
	"github.com/lsm/oxap/providers"
)

type replay struct {
	url, key, body string
	calls          int
}

func (p *replay) RoundTrip(req *http.Request) (*http.Response, error) {
	p.calls++
	if req.Method != "GET" || req.URL.String() != p.url || req.Header.Get("Authorization") != "Bearer "+p.key {
		panic("unexpected usage request")
	}
	res := &http.Response{StatusCode: 200, Header: make(http.Header), Body: io.NopCloser(strings.NewReader(p.body))}
	if p.calls == 2 {
		res.StatusCode = 302
		res.Header.Set("Location", "https://elsewhere.invalid/")
	}
	return res, nil
}

func main() {
	const id = "opencode-go"
	catalog, err := providercatalog.Load(providers.Files)
	if err != nil {
		panic(err)
	}
	data, err := os.ReadFile(".claude/skills/verify/scripts/opencode-go-usage.json")
	if err != nil {
		panic(err)
	}
	recorded := string(data)
	p := &replay{body: recorded}
	for _, row := range catalog.Providers {
		if row.ID == id {
			p.url = row.Usage.URL
			row.ID = "another-plan"
			catalog.Providers = append(catalog.Providers, row)
			break
		}
	}
	start := time.Date(2026, 11, 21, 12, 0, 0, 0, time.UTC)
	now := start
	r := &inferenceserve.Runner{Catalog: catalog, Client: &http.Client{Transport: p}, Now: func() int64 { return now.UnixMilli() },
		Stored: func(group string) *providercatalog.StoredCredential {
			if group != "opencode" || p.key == "" {
				return nil
			}
			return &providercatalog.StoredCredential{APIKey: &p.key}
		}}
	reads := 0
	read := func(ms int, status string, calls int, observed string) []protocol.Meter {
		reads++
		now = start.Add(time.Duration(ms) * time.Millisecond)
		got := r.Usage(context.Background(), id)
		fmt.Printf("%dms %s windows=%d requests=%d\n", ms, got.UsageStatus, len(got.Meters), p.calls)
		if got.ProviderID != id || got.UsageStatus != status || calls != p.calls || got.Meters == nil {
			panic("unexpected reading")
		}
		if observed == "" {
			if len(got.Meters) != 0 {
				panic("unexpected observations")
			}
			return nil
		}
		if len(got.Meters) != 3 {
			panic("missing windows")
		}
		for i, m := range got.Meters {
			if m.ID != [3]string{"five_hour", "weekly", "monthly"}[i] || m.Unit != "percent" || m.Kind != "window" || m.Source != "endpoint" ||
				m.UsedPercent == nil || *m.UsedPercent != [3]float64{30, 100, 50}[i] || m.Status != [3]string{"ok", "exhausted", "ok"}[i] ||
				m.ResetsAt != [3]string{"2026-11-21T15:00:00.000Z", "2026-11-23T00:00:00.000Z", "2026-12-01T00:00:00.000Z"}[i] ||
				m.ObservedAt != observed || m.Stale != (status == "error") {
				panic("window changed")
			}
		}
		return got.Meters
	}
	read(0, "unavailable", 0, "")
	p.key = "first"
	r.Environment = []providercatalog.EnvironmentValue{{Name: providercatalog.GlobalBaseURLEnv, Value: "https://elsewhere.invalid"}}
	read(0, "unavailable", 0, "")
	r.Environment = nil
	first := start.Format(time.RFC3339)
	fresh := read(0, "ok", 1, first)
	*fresh[0].UsedPercent = 0
	read(59999, "ok", 1, first)
	p.key = "second"
	read(59999, "error", 2, "")
	p.key = "first"
	p.body = strings.Replace(recorded, "2026-11-21", "2026-02-30", 1)
	read(60000, "error", 3, first)
	p.body = recorded
	read(119999, "error", 3, first)
	read(120000, "ok", 4, start.Add(2*time.Minute).Format(time.RFC3339))
	p.body = "{}"
	other := r.Usage(context.Background(), "another-plan")
	if other.UsageStatus != "error" || len(other.Meters) != 0 || p.calls != 5 {
		panic("crossed providers")
	}
	reads++
	read(120001, "ok", 5, start.Add(2*time.Minute).Format(time.RFC3339))
	fmt.Printf("PASS: %d readings, %d requests, 3 recovered windows\n", reads, p.calls)
}
