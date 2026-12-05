package inferenceserve

import (
	"bufio"
	"bytes"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/lsm/oxap/go/validation"
)

func heldProvider(t *testing.T) (*httptest.Server, chan struct{}) {
	t.Helper()
	release := make(chan struct{})
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodGet {
			w.Header().Set("content-type", "application/json")
			io.WriteString(w, `{"object":"list","data":[{"id":"deepseek-v4-pro","object":"model","context_length":128000,"max_output_tokens":8192,"supports_reasoning":true,"supports_image_in":false}]}`)
			return
		}
		io.Copy(io.Discard, r.Body)
		w.Header().Set("content-type", "text/event-stream")
		io.WriteString(w, chunkFrame(`{"role":"assistant","content":"hel"}`, "", ""))
		w.(http.Flusher).Flush()
		select {
		case <-release:
		case <-r.Context().Done():
			return
		}
		io.WriteString(w, ": keepalive\n\n")
		w.(http.Flusher).Flush()
		<-r.Context().Done()
	}))
	t.Cleanup(server.Close)
	return server, release
}

type servedProvider struct {
	t     *testing.T
	stdin io.WriteCloser
	lines chan map[string]any
	trace []map[string]any
}

func startProvider(t *testing.T, binary, baseURL string, rustHub bool) *servedProvider {
	t.Helper()
	service := uniqueService(t)
	t.Cleanup(func() {
		if runtime.GOOS == "darwin" {
			exec.Command("security", "delete-generic-password", "-s", service).Run()
		}
	})
	cmd := providerCommand(t, binary, rustHub)
	cmd.Env = []string{
		"HOME=" + t.TempDir(), "PATH=" + os.Getenv("PATH"), "OXAP_KEYCHAIN_SERVICE=" + service,
		"DEEPSEEK_API_KEY=sk-oxap-parity", "DEEPSEEK_BASE_URL=" + baseURL,
	}
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		stdin.Close()
		done := make(chan struct{})
		go func() { cmd.Wait(); close(done) }()
		select {
		case <-done:
		case <-time.After(10 * time.Second):
			cmd.Process.Kill()
		}
	})
	served := &servedProvider{t: t, stdin: stdin, lines: make(chan map[string]any, 64)}
	go func() {
		scanner := bufio.NewScanner(stdout)
		scanner.Buffer(make([]byte, 1<<20), 1<<20)
		for scanner.Scan() {
			var envelope map[string]any
			if json.Unmarshal(scanner.Bytes(), &envelope) == nil {
				served.lines <- envelope
			}
		}
		close(served.lines)
	}()
	return served
}

func (s *servedProvider) send(envelope map[string]any) {
	s.t.Helper()
	encoded, _ := json.Marshal(envelope)
	if _, err := s.stdin.Write(append(encoded, '\n')); err != nil {
		s.t.Fatal(err)
	}
	s.trace = append(s.trace, envelope)
}

func (s *servedProvider) until(done func(map[string]any) bool) map[string]any {
	s.t.Helper()
	deadline := time.After(30 * time.Second)
	for {
		select {
		case envelope, open := <-s.lines:
			if !open {
				s.t.Fatalf("the provider closed its output after %v", s.trace)
			}
			s.trace = append(s.trace, envelope)
			if done(envelope) {
				return envelope
			}
		case <-deadline:
			s.t.Fatalf("nothing settled in 30s; saw %v", s.trace)
		}
	}
}

func scopedRequest(typ, id, inferenceID string) map[string]any {
	return map[string]any{
		"protocol": Protocol, "version": Version, "profile": Profile,
		"type": typ, "id": id, "inference_id": inferenceID, "payload": map[string]any{},
	}
}

func cancelAndSyncTrace(t *testing.T, binary string, rustHub bool) []map[string]any {
	t.Helper()
	server, release := heldProvider(t)
	served := startProvider(t, binary, server.URL, rustHub)
	var inferenceID string
	for inferenceID == "" {
		served.send(parityCreate("c0"))
		answer := served.until(func(envelope map[string]any) bool { return envelope["in_reply_to"] == "c0" })
		payload, _ := answer["payload"].(map[string]any)
		if accepted, _ := payload["accepted"].(bool); accepted {
			inferenceID, _ = answer["inference_id"].(string)
			break
		}
		if message, _ := payload["error"].(map[string]any)["message"].(string); !strings.Contains(message, "not loaded") {
			t.Fatalf("the create was refused: %v", answer)
		}
		served.trace = nil
		time.Sleep(200 * time.Millisecond)
	}
	of := func(typ string) func(map[string]any) bool {
		return func(envelope map[string]any) bool { return envelope["type"] == typ }
	}
	answers := func(id string) func(map[string]any) bool {
		return func(envelope map[string]any) bool { return envelope["in_reply_to"] == id }
	}
	served.until(of("inference.part.delta"))
	served.send(scopedRequest("inference.sync.request", "s1", inferenceID))
	served.until(answers("s1"))
	served.send(scopedRequest("inference.cancel.request", "x1", inferenceID))
	served.until(answers("x1"))
	close(release)
	served.until(func(envelope map[string]any) bool {
		return envelope["type"] == "inference.completed" || envelope["type"] == "inference.failed"
	})
	served.send(scopedRequest("inference.sync.request", "s2", inferenceID))
	served.until(answers("s2"))
	served.send(scopedRequest("inference.cancel.request", "x2", inferenceID))
	served.until(answers("x2"))
	served.send(scopedRequest("inference.sync.request", "s3", "unknown"))
	served.until(answers("s3"))
	return served.trace
}

func TestInferenceCancelAndSyncMatchBetweenOxapAndRustHub(t *testing.T) {
	oxap, hub := os.Getenv("OXAP_ZIG_BIN"), os.Getenv("OXAP_RUST_HUB_BIN")
	if oxap == "" || hub == "" {
		t.Skip("set OXAP_ZIG_BIN and OXAP_RUST_HUB_BIN to compare their cancel and sync traces")
	}
	if !filepath.IsAbs(oxap) || !filepath.IsAbs(hub) {
		t.Fatalf("OXAP_ZIG_BIN and OXAP_RUST_HUB_BIN must be absolute, got %q and %q", oxap, hub)
	}
	served := cancelAndSyncTrace(t, hub, true)
	want := normalizedTrace(cancelAndSyncTrace(t, oxap, false))
	if got := normalizedTrace(served); !reflect.DeepEqual(want, got) {
		t.Fatalf("the traces differ:\n%s", traceDifference(want, got))
	}
	snapshot := []any{map[string]any{"role": "assistant", "content": []any{map[string]any{"type": "text", "text": "hel"}}}}
	answers := map[string]any{}
	for _, envelope := range served {
		if reply, ok := envelope["in_reply_to"].(string); ok {
			answers[reply] = envelope["payload"]
		}
	}
	if got := answers["s1"]; !reflect.DeepEqual(got, map[string]any{"snapshot": snapshot}) {
		t.Fatalf("the live sync answered %v", got)
	}
	if got := answers["x1"]; !reflect.DeepEqual(got, map[string]any{"accepted": true}) {
		t.Fatalf("the live cancel answered %v", got)
	}
	validator, err := validation.NewProviderValidator()
	if err != nil {
		t.Fatal(err)
	}
	document, _ := json.Marshal(served)
	for _, diagnostic := range validator.Validate(bytes.NewReader(document), "cancel").Diagnostics {
		t.Errorf("%s %s at %s: %s", diagnostic.Phase, diagnostic.Code, diagnostic.Pointer, diagnostic.Message)
	}
}
