package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestHubStdioACPWorkStatusLink(t *testing.T) {
	for _, backend := range []string{"go", "zig"} {
		t.Run(backend, func(t *testing.T) {
			binary := os.Getenv("OXAP_ZIG_BIN")
			if backend == "go" {
				binary = goxapBinary(t)
			} else if binary == "" {
				t.Skip("set OXAP_ZIG_BIN to a Zig oxap binary")
			}
			work := t.TempDir()
			fixture := filepath.Join("testdata", "acp-link")
			script, err := os.ReadFile(filepath.Join(fixture, "child.sh"))
			if err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(work, "child.sh"), script, 0o755); err != nil {
				t.Fatal(err)
			}
			registry, err := os.ReadFile(filepath.Join(fixture, "registry.json"))
			if err != nil {
				t.Fatal(err)
			}
			config := filepath.Join(work, "registry.json")
			resolved := strings.ReplaceAll(string(registry), "@DIR@", work)
			if err := os.WriteFile(config, []byte(resolved), 0o600); err != nil {
				t.Fatal(err)
			}
			args := hubFlags("--config", config)
			if backend == "zig" {
				args = oxapHubArgs(t, resolved)
			}
			c := spawnBinary(t, binary, args)
			c.send(`{"id":1,"op":"open","adapter":"acp","request":{` + openEnvelopeFields + `"id":"o1","payload":{"session_id":"s1"}}}`)
			c.response(1)
			for id := int64(2); id <= 3; id++ {
				c.send(`{"id":%d,"op":"work.status","session_id":"s1"}`, id)
				result := c.response(id).Result
				var status struct {
					Link string `json:"link"`
				}
				if err := json.Unmarshal(result, &status); err != nil {
					t.Fatal(err)
				}
				if want := "acp://sessions/a%2Fb%20c%25d%20%C3%A9"; status.Link != want {
					t.Errorf("work.status link = %q, want %q (result %s)", status.Link, want, result)
				}
			}
		})
	}
}
