package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"
)

func TestBackendsMatchRustHub(t *testing.T) {
	rust := os.Getenv("OAP_RUST_HUB_BIN")
	if rust == "" {
		t.Skip("set OAP_RUST_HUB_BIN to an oap-rust-hub binary to compare its served backends with goap's")
	}
	if !filepath.IsAbs(rust) {
		t.Fatalf("OAP_RUST_HUB_BIN must be absolute, got %q", rust)
	}
	goap := oapBinary(t)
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
			goScenario := scenario
			if backend == "memory" {
				goScenario = memoryRequestsAt(scenario, goMemoryRevision)
			}
			goExchange := exchangeWithChild(t, dir, backend, goScenario, goap, false)
			if len(goExchange.envelopes) < len(scenario) {
				t.Fatalf("goap wrote %d lines for %d requests; the fixture does not start", len(goExchange.envelopes), len(scenario))
			}
			rustScenario := scenario
			if backend == "memory" {
				rustScenario = memoryRequestsAt(scenario, rustMemoryRevision)
			}
			rustExchange := exchangeWithChild(t, dir, backend, rustScenario, rust, false)
			if backend == "memory" {
				goExchange.envelopes, rustExchange.envelopes = stagedMemoryParity(t, goExchange.envelopes, rustExchange.envelopes, rustMemoryRevision)
			}
			compareBackendExchanges(t, "oap-rust-hub", goExchange, rustExchange)
		})
	}
	if compared == 0 {
		t.Fatal("no parity fixture serves only adapters oap-rust-hub has, so nothing was compared")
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
