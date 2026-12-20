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
	"github.com/lsm/oxap/go/internal/provider"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/providercatalog"
	"github.com/lsm/oxap/providers"
)

type replay struct {
	posts, gets   int
	authorization string
}

func (p *replay) RoundTrip(req *http.Request) (*http.Response, error) {
	res := &http.Response{StatusCode: 200, Header: make(http.Header), Body: http.NoBody}
	if req.Method == "GET" {
		p.gets++
		if p.gets == 1 {
			body, err := os.ReadFile(".claude/skills/verify/scripts/openrouter-usage.json")
			if err != nil {
				panic(err)
			}
			res.Body = io.NopCloser(strings.NewReader(string(body)))
		} else {
			res.StatusCode = 503
		}
		return res, nil
	}
	p.posts++
	p.authorization = req.Header.Get("Authorization")
	h := res.Header
	if strings.HasSuffix(req.URL.Path, "/messages") {
		res.StatusCode = 429
		h.Set("anthropic-ratelimit-requests-limit", "50")
		h.Set("anthropic-ratelimit-requests-remaining", "0")
		h.Set("anthropic-ratelimit-requests-reset", "2026-01-01T00:00:05Z")
		h.Set("anthropic-ratelimit-input-tokens-limit", "40000")
		h.Set("anthropic-ratelimit-input-tokens-remaining", "39000")
		h.Set("anthropic-ratelimit-output-tokens-remaining", "7000")
		h.Set("anthropic-ratelimit-output-tokens-limit", "-5")
		h.Set("anthropic-ratelimit-output-tokens-reset", "2026-02-30T00:00:00Z")
	} else {
		h.Set("X-RateLimit-Limit-Requests", "60")
		h.Set("x-ratelimit-remaining-requests", "59")
		h.Set("x-ratelimit-reset-requests", "1s500ms")
		h.Set("x-ratelimit-limit-tokens", "150000")
		h.Set("x-ratelimit-remaining-tokens", "149984")
		h.Set("x-ratelimit-reset-tokens", "1m2s")
		res.Body = io.NopCloser(strings.NewReader("data: [DONE]\n\n"))
	}
	return res, nil
}

func main() {
	catalog, err := providercatalog.Load(providers.Files)
	if err != nil {
		panic(err)
	}
	checkGrants(catalog)
	p := new(replay)
	key := "first"
	var elapsed int64
	start := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC).UnixMilli()
	r := inferenceserve.Runner{Catalog: catalog, Client: &http.Client{Transport: p}, Now: func() int64 { return start + elapsed },
		Stored: func(string) *providercatalog.StoredCredential { return &providercatalog.StoredCredential{APIKey: &key} }}
	ctx := context.Background()
	create := func(id, wire, ref string) {
		model := provider.Model{ID: "model", Provider: id, API: wire, BaseURL: "https://recorded.invalid", HasBaseURL: true, MaxTokens: 100}
		r.Models = append(r.Models, provider.ListedModel{Model: model})
		req := inferenceserve.CreateRequest{ModelRef: id + "/" + ref + "@model", Messages: []inferenceserve.RequestMessage{{Role: "user", Content: []byte(`"hello"`)}}}
		r.Create(ctx, id, req, func(inferenceserve.Envelope) {})
	}
	read := func(id, status string, count int) []protocol.Meter {
		out := r.Usage(ctx, id)
		if out.UsageStatus != status || len(out.Meters) != count {
			panic(fmt.Sprintf("%s +%dms: %s %d meters", id, elapsed, out.UsageStatus, len(out.Meters)))
		}
		for _, m := range out.Meters {
			if m.Stale != (status == "error") {
				panic("wrong freshness")
			}
			if m.Source == "headers" && (m.Kind != "rate" || m.ObservedAt != "2026-01-01T00:00:00.000Z") {
				panic("wrong observation")
			}
		}
		return out.Meters
	}
	read("openai", "unavailable", 0)
	create("anthropic", provider.AnthropicWire, provider.AnthropicWire)
	create("openai", "openai-completions", "openai-chat-completions")
	create("openrouter", "openai-completions", "openai-chat-completions")
	key = "second"
	read("openai", "unavailable", 0)
	key = "first"
	a := read("anthropic", "ok", 3)
	o := read("openai", "ok", 2)
	if a[0].Status != "exhausted" || a[0].Remaining != "0" || a[1].ID != "input_tokens" || a[1].Remaining != "39000" || a[2].ID != "output_tokens" || a[2].Limit != "" || a[2].ResetsAt != "" {
		panic("wrong Anthropic limits")
	}
	if o[0].ResetsAt != "2026-01-01T00:00:01.500Z" || o[0].Unit != "requests" || o[1].Remaining != "149984" || o[1].Unit != "tokens" {
		panic("wrong OpenAI limits")
	}
	if read("openrouter", "ok", 3)[0].Kind != "spend" {
		panic("missing endpoint meter")
	}
	for _, step := range []struct {
		ms                int64
		anthropic, openai int
	}{{0, 3, 2}, {1499, 3, 2}, {1500, 3, 1}, {4999, 3, 1}, {5000, 2, 1}, {59999, 2, 1}, {60000, 0, 1}, {62000, 0, 0}} {
		elapsed = step.ms
		check := func(id string, n int) {
			status := "ok"
			if n == 0 {
				status = "unavailable"
			}
			read(id, status, n)
		}
		check("anthropic", step.anthropic)
		check("openai", step.openai)
		if elapsed < 60000 {
			read("openrouter", "ok", 1+step.openai)
		} else {
			read("openrouter", "error", 1+step.openai)
		}
		fmt.Printf("+%dms: %d Anthropic, %d OpenAI\n", elapsed, step.anthropic, step.openai)
	}
	if p.posts != 3 || p.gets != 2 {
		panic("unexpected traffic")
	}
	fmt.Printf("PASS: %d inferences, %d endpoint reads\n", p.posts, p.gets)
}

func checkGrants(catalog providercatalog.Catalog) {
	p := new(replay)
	now := int64(1000)
	model := provider.Model{ID: "model", Provider: "openrouter", API: "openai-completions", BaseURL: "https://recorded.invalid", HasBaseURL: true, MaxTokens: 100}
	r := inferenceserve.Runner{Catalog: catalog, Client: &http.Client{Transport: p}, Now: func() int64 { return now },
		Models: []provider.ListedModel{{Model: model}},
		Stored: func(string) *providercatalog.StoredCredential { panic("configured credential lookup") },
		Grant: func(ref string) (inferenceserve.Grant, bool) {
			return inferenceserve.Grant{ProviderID: "openrouter", Key: ref, ExpiresAtMillis: 2000}, ref == "first" || ref == "second"
		}}
	ctx := context.Background()
	check := func(id, ref, status, code string, count int) {
		out, got := r.UsageFor(ctx, protocol.ProviderUsageRequest{ProviderID: id, CredentialRef: ref})
		if got != code || out.UsageStatus != status || len(out.Meters) != count {
			panic(fmt.Sprintf("grant read: %s %s %d", got, out.UsageStatus, len(out.Meters)))
		}
		for _, m := range out.Meters {
			if m.Source != "headers" {
				panic("non-header meter")
			}
		}
	}
	req := inferenceserve.CreateRequest{ModelRef: "openrouter/openai-chat-completions@model", CredentialRef: "first", Messages: []inferenceserve.RequestMessage{{Role: "user", Content: []byte(`"hello"`)}}}
	r.Create(ctx, "grant", req, func(inferenceserve.Envelope) {})
	check("openrouter", "first", "ok", "", 2)
	check("openrouter", "second", "unavailable", "", 0)
	check("openrouter", "missing", "", "credential_missing", 0)
	check("openai", "first", "", "credential_missing", 0)
	now = 2000
	check("openrouter", "first", "", "credential_missing", 0)
	if p.posts != 1 || p.gets != 0 || p.authorization != "Bearer first" {
		panic("unexpected grant traffic")
	}
	fmt.Println("PASS: 5 grant reads, 1 inference, 0 endpoint reads")
}
