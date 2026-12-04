//go:build unix

package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func TestHubRefusesASessionHistoryAGoxapHubHolds(t *testing.T) {
	oxap := os.Getenv("OXAP_ZIG_BIN")
	if oxap == "" {
		t.Skip("set OXAP_ZIG_BIN to an oxap binary to check it honours goxap's session history lock")
	}
	path := filepath.Join(t.TempDir(), "sessions.jsonl")
	held, err := lockSessionHistory(path)
	if err != nil {
		t.Fatal(err)
	}
	defer held.Close()
	command := exec.Command(oxap, oxapServeConfig(t, memoryRegistry, map[string]any{"stdio": "multi_session", "session_history": path})...)
	command.Stdin = strings.NewReader("")
	output, err := command.CombinedOutput()
	if err == nil {
		t.Fatalf("oxap hub started on a session history goxap holds:\n%s", output)
	}
	if !strings.Contains(string(output), "another oxap hub is using the session history") {
		t.Fatalf("oxap hub did not say the history is held:\n%s", output)
	}
}
