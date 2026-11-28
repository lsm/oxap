package acp

import (
	"encoding/json"
	"os"
	"path/filepath"
	"runtime"
	"testing"

	base "github.com/lsm/oxap/go/adapter"
)

func TestNativeLinkCorpus(t *testing.T) {
	_, file, _, _ := runtime.Caller(0)
	raw, err := os.ReadFile(filepath.Join(filepath.Dir(file), "..", "..", "..", "fixtures", "adapters", "acp-native-links", "links.json"))
	if err != nil {
		t.Fatal(err)
	}
	var corpus struct {
		Cases []struct {
			ID       string `json:"id"`
			NativeID string `json:"native_id"`
			Link     string `json:"link"`
		} `json:"cases"`
	}
	if err := json.Unmarshal(raw, &corpus); err != nil {
		t.Fatal(err)
	}
	if len(corpus.Cases) == 0 {
		t.Fatal("no cases")
	}
	var linker base.NativeLinker = &Adapter{}
	for _, c := range corpus.Cases {
		if got := linker.NativeLink(c.NativeID); got != c.Link {
			t.Errorf("%s: NativeLink(%q) = %q, want %q", c.ID, c.NativeID, got, c.Link)
		}
	}
}
