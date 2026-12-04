package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"
)

func TestBackendsMatchRustHub(t *testing.T) {
	rust := os.Getenv("OXAP_RUST_HUB_BIN")
	if rust == "" {
		t.Skip("set OXAP_RUST_HUB_BIN to an oxap-rust-hub binary to compare its served backends with goxap's")
	}
	if !filepath.IsAbs(rust) {
		t.Fatalf("OXAP_RUST_HUB_BIN must be absolute, got %q", rust)
	}
	goxap := goxapBinary(t)
	cases, err := filepath.Glob(filepath.Join("testdata", "parity", "*"))
	if err != nil {
		t.Fatal(err)
	}
	compared := 0
	for _, dir := range cases {
		if !rustHubServes(t, dir) {
			continue
		}
		compared++
		backend := fixtureBackend(t, dir)
		t.Run(filepath.Base(dir), func(t *testing.T) {
			scenario := readLines(t, filepath.Join(dir, "scenario.jsonl"))
			goExchange := exchangeWithChild(t, dir, backend, scenario, goxap, false)
			if len(goExchange.envelopes) < len(scenario) {
				t.Fatalf("goxap wrote %d lines for %d requests; the fixture does not start", len(goExchange.envelopes), len(scenario))
			}
			rustExchange := exchangeWithChild(t, dir, backend, scenario, rust, false)
			if backend == "memory" {
				assertMemoryFrames(t, goExchange.envelopes)
				assertMemoryFrames(t, rustExchange.envelopes)
			}
			compareBackendExchanges(t, "oxap-rust-hub", goExchange, rustExchange)
		})
	}
	if compared == 0 {
		t.Fatal("no parity fixture serves only adapters oxap-rust-hub has, so nothing was compared")
	}
}

func rustHubServes(t *testing.T, dir string) bool {
	t.Helper()
	return servesOnly(t, dir, "memory", "acp", "deepseek", "codex", "copilot", "hermes", "claude")
}

func servesOnly(t *testing.T, dir string, served ...string) bool {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(dir, "registry.json"))
	if err != nil {
		t.Fatal(err)
	}
	var registry struct {
		Adapters map[string]struct {
			Type string `json:"type"`
		} `json:"adapters"`
	}
	if err := json.Unmarshal(data, &registry); err != nil {
		t.Fatalf("parse %s/registry.json: %v", dir, err)
	}
	for name, entry := range registry.Adapters {
		kind := entry.Type
		if kind == "" {
			kind = name
		}
		if !slices.Contains(served, kind) {
			return false
		}
	}
	return len(registry.Adapters) > 0
}
