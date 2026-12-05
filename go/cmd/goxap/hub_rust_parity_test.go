package main

import (
	"os"
	"path/filepath"
	"testing"
)

func TestHubStdioAnswersGoxapAndRustTheSame(t *testing.T) {
	rust := os.Getenv("OXAP_RUST_HUB_BIN")
	if rust == "" {
		t.Skip("set OXAP_RUST_HUB_BIN to an oxap-rust-hub binary to compare its stdio wire with goxap's")
	}
	if !filepath.IsAbs(rust) {
		t.Fatalf("OXAP_RUST_HUB_BIN must be absolute, got %q", rust)
	}
	for name, lines := range hubParityScenarios {
		t.Run(name, func(t *testing.T) {
			assertSameHubAnswers(t, name, lines, runHubScript(t, goxapBinary(t), hubFlags(), lines), runHubScript(t, rust, hubFlags(), lines), sessionSelectionHubRevision)
		})
	}
}
