package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

const memoryRegistry = `{"adapters": {"memory": {"type": "memory"}}}`

func oxapServeConfig(t *testing.T, registry string, members map[string]any) []string {
	t.Helper()
	agent := map[string]any{}
	if err := json.Unmarshal([]byte(registry), &agent); err != nil {
		t.Fatal(err)
	}
	for key, value := range members {
		agent[key] = value
	}
	data, err := json.Marshal(map[string]any{"agent": agent})
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "server.json")
	if err := os.WriteFile(path, data, 0o600); err != nil {
		t.Fatal(err)
	}
	return []string{"serve", "--config", path}
}

func oxapHubArgs(t *testing.T, registry string) []string {
	return oxapServeConfig(t, registry, map[string]any{"stdio": "multi_session", "session_history": ""})
}

func hubFlags(extra ...string) []string {
	return append([]string{"serve", "--stdio", "--session-history="}, extra...)
}
