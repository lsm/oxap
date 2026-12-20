package main

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"os"
	"reflect"
	"strings"
	"time"

	"github.com/lsm/oxap/go/internal/inferenceserve"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/providercatalog"
	"github.com/lsm/oxap/providers"
)

type replay struct {
	url, auth, body string
	calls           int
}

func (p *replay) RoundTrip(req *http.Request) (*http.Response, error) {
	if req.Method != "GET" || req.URL.String() != p.url || req.Header.Get("Authorization") != p.auth {
		panic("unexpected usage request")
	}
	p.calls++
	return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(p.body))}, nil
}

func recording(name string) string {
	b, err := os.ReadFile(".claude/skills/verify/scripts/" + name + "-usage.json")
	if err != nil {
		panic(err)
	}
	return string(b)
}

func window(id string, percent float64, reset string) protocol.Meter {
	return protocol.Meter{ID: id, Kind: "window", Unit: "percent", UsedPercent: &percent, ResetsAt: reset, Status: "ok"}
}

func main() {
	catalog, err := providercatalog.Load(providers.Files)
	if err != nil {
		panic(err)
	}
	urls := map[string]string{}
	for _, row := range catalog.Providers {
		if row.Usage != nil {
			urls[row.ID] = row.Usage.URL
		}
	}
	p := new(replay)
	key := "recorded"
	var now int64
	runner := inferenceserve.Runner{Catalog: catalog, Client: &http.Client{Transport: p}, Now: func() int64 { return now },
		Stored: func(string) *providercatalog.StoredCredential { return &providercatalog.StoredCredential{APIKey: &key} }}
	reads := 0
	check := func(id, body, status string, calls int, want ...protocol.Meter) {
		p.url, p.body, p.auth = urls[id], body, "Bearer "+key
		if id == "zai-coding-plan" {
			p.auth = key
		}
		got := runner.Usage(context.Background(), id)
		reads++
		fmt.Printf("%s %s meters=%d requests=%d\n", id, got.UsageStatus, len(got.Meters), p.calls)
		if got.ProviderID != id || got.UsageStatus != status || p.calls != calls || len(got.Meters) != len(want) {
			panic("unexpected reading")
		}
		for i, m := range want {
			m.Source = "endpoint"
			m.ObservedAt = time.UnixMilli(0).UTC().Format(time.RFC3339)
			m.Stale = status == "error"
			if !reflect.DeepEqual(got.Meters[i], m) {
				panic("unexpected meter " + m.ID)
			}
		}
	}
	mini := []protocol.Meter{window("five_hour", 8, "2026-12-08T12:00:15.319Z"), window("weekly", 19, "2026-12-14T18:52:32.477Z")}
	check("minimax-coding-plan", recording("minimax"), "ok", 1, mini...)
	check("openrouter", recording("openrouter"), "ok", 2, protocol.Meter{ID: "key", Kind: "spend", Unit: "usd", Used: "25.5", Limit: "100", Remaining: "74.5", Status: "ok"})
	check("deepseek", recording("deepseek"), "ok", 3, protocol.Meter{ID: "balance_cny", Kind: "balance", Unit: "cny", Remaining: "110.00", Status: "ok"})
	tools := window("mcp_monthly", 100, "2026-10-03T04:00:00.000Z")
	tools.Status, tools.Unit, tools.Used, tools.Limit = "exhausted", "requests", "1000", "1000"
	check("zai-coding-plan", recording("zai"), "ok", 4, tools, window("weekly", 25, "2026-09-21T14:13:20.000Z"), window("five_hour", 42, "2026-09-10T00:26:40.000Z"))
	key = "bare"
	check("zai-coding-plan", `{"data":{"limits":[{"type":"TOKENS_LIMIT","percentage":7}]}}`, "ok", 5, window("five_hour", 7, ""))
	check("openrouter", `{"data":{"limit":null,"limit_remaining":null,"limit_reset":null,"usage":2.5e-7}}`, "ok", 6, protocol.Meter{ID: "key", Kind: "spend", Unit: "usd", Used: "0.00000025", Status: "unlimited"})
	key = "daily"
	check("openrouter", `{"data":{"limit":10,"limit_remaining":0,"limit_reset":"daily","usage":99,"usage_daily":10.00}}`, "ok", 7, protocol.Meter{ID: "key", Kind: "spend", Unit: "usd", Used: "10.00", Limit: "10", Remaining: "0", Status: "exhausted"})
	check("deepseek", `{"is_available":true,"balance_infos":[{"currency":"USD","total_balance":"1"},{"currency":"USD","total_balance":"2"}]}`, "error", 8)
	check("zai-coding-plan", `{"data":{"limits":[{"type":"TOKENS_LIMIT","percentage":7},{"type":"CREDIT_LIMIT","percentage":9}]}}`, "error", 9)
	key = "planless"
	check("minimax-coding-plan", `{"base_resp":{"status_code":0,"status_msg":"success"}}`, "ok", 10)
	key = "recorded"
	now = 59999
	check("minimax-coding-plan", "{}", "ok", 10, mini...)
	now = 60000
	check("minimax-coding-plan", `{"model_remains":[],"base_resp":{"status_code":1016}}`, "error", 11, mini...)
	fmt.Printf("PASS: %d readings, %d requests, 2 stale windows\n", reads, p.calls)
}
