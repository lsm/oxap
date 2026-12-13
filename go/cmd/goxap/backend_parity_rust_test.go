package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/harnesses"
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
			compareRustBackendExchanges(t, dir, goExchange, rustExchange)
		})
	}
	if compared == 0 {
		t.Fatal("no parity fixture serves only adapters oxap-rust-hub has, so nothing was compared")
	}
}

func compareRustBackendExchanges(t *testing.T, dir string, goExchange, rustExchange backendExchange) {
	t.Helper()
	if filepath.Base(dir) == "opencode" {
		goExchange = openCodeFixtureExchange(t, goExchange, true)
		rustExchange = openCodeFixtureExchange(t, rustExchange, false)
	}
	compareBackendExchanges(t, "oxap-rust-hub", rustParityExpectations(t, dir, goExchange), rustExchange)
}

func rustParityExpectations(t *testing.T, dir string, goExchange backendExchange) backendExchange {
	t.Helper()
	if filepath.Base(dir) == "codex" {
		goExchange.envelopes = codexExpectations(t, goExchange.envelopes, false)
	}
	if filepath.Base(dir) != "pi-two-open-calls" {
		return goExchange
	}
	revision := harnesses.Current("pi").CapabilityRevision
	shared := []string{
		"action.tools", "capabilities", "protocol.initialize", "run.streaming",
		"session.message.delivery.auto", "session.message.submit", "session.open", "session.state",
		protocol.FeatureSessionToolSelection,
	}
	expected := make([]string, 0, len(goExchange.envelopes))
	for _, line := range goExchange.envelopes {
		var frame map[string]any
		if err := json.Unmarshal([]byte(line), &frame); err != nil {
			t.Fatal(err)
		}
		if frame["capability_revision"] == revision {
			frame["capability_revision"] = revision + "-session-tools"
		}
		if frame["type"] == "capabilities.response" {
			payload := frame["payload"].(map[string]any)
			features := payload["features"].(map[string]any)
			subset := make(map[string]any, len(shared))
			for _, name := range shared {
				support, ok := features[name].(map[string]any)
				if !ok || support["level"] == nil {
					t.Fatalf("Pi fixture requires Go support for %q", name)
				}
				if name == protocol.FeatureSessionToolSelection {
					subset[name] = support
				} else {
					subset[name] = map[string]any{"level": support["level"]}
				}
			}
			payload["features"] = subset
		}
		encoded, err := json.Marshal(frame)
		if err != nil {
			t.Fatal(err)
		}
		expected = append(expected, string(encoded))
	}
	goExchange.envelopes = expected
	return goExchange
}

func rustHubServes(t *testing.T, dir string) bool {
	t.Helper()
	if filepath.Base(dir) == "pi-two-open-calls" {
		return servesOnly(t, dir, "pi")
	}
	return servesOnly(t, dir, "memory", "acp", "deepseek", "codex", "copilot", "hermes", "claude", "opencode")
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
