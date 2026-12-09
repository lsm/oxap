package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"slices"
	"strings"
	"sync/atomic"
	"time"

	"github.com/lsm/oxap/go/internal/inferenceserve"
	"github.com/lsm/oxap/go/internal/provider"
)

type scenario struct {
	name, wire, ref, path, body, failure string
	deltas                               []string
}

func frame(data string) string { return "data: " + data + "\n\n" }

func main() {
	const openAIText = `{"choices":[{"delta":{"content":"hello"}}]}`
	const openAIFirstCall = `{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_a","function":{"name":"read","arguments":"{}"}}]}}]}`
	const openAILateCall = `{"choices":[{"delta":{"tool_calls":[{"index":1,"id":"call_b","function":{"name":"read","arguments":"{"}},{"index":0,"function":{"arguments":"late"}},{"index":1,"function":{"arguments":"}"}}]}}]}`
	const lateArguments = "the provider streamed arguments for a tool call after its part ended"
	const anthropicStart = `{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}`
	const anthropicDelta = `{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hello"}}`
	const anthropicStop = `{"type":"content_block_stop","index":0}`
	const anthropicError = `{"type":"error","error":{"message":"overloaded"}}`
	scenarios := []scenario{
		{"openai-complete", "openai-completions", "openai-chat-completions", "/v1/chat/completions", frame(openAIText), "", []string{"hello"}},
		{"openai-late-arguments", "openai-completions", "openai-chat-completions", "/v1/chat/completions", frame(openAIFirstCall) + frame(openAILateCall) + frame(openAIText), lateArguments, []string{"{}", "{", "}"}},
		{"anthropic-complete", provider.AnthropicWire, provider.AnthropicWire, "/v1/messages", frame(anthropicStart) + frame(anthropicDelta) + frame(anthropicStop), "", []string{"hello"}},
		{"anthropic-tail-error", provider.AnthropicWire, provider.AnthropicWire, "/v1/messages", frame(anthropicStart) + frame(anthropicDelta) + frame(anthropicStop) + "data: " + anthropicError, "overloaded", []string{"hello"}},
	}
	for _, check := range scenarios {
		if err := run(check); err != nil {
			fmt.Fprintf(os.Stderr, "%s: %v\n", check.name, err)
			os.Exit(1)
		}
	}
	failureChecks := []struct {
		name    string
		missing bool
	}{
		{name: "openai-missing-base-url", missing: true},
		{name: "openai-transport-disconnect"},
	}
	for _, check := range failureChecks {
		if err := runRequestFailure(check.name, check.missing); err != nil {
			fmt.Fprintf(os.Stderr, "%s: %v\n", check.name, err)
			os.Exit(1)
		}
	}
	passed := len(scenarios) + len(failureChecks)
	fmt.Printf("passed=%d/%d\n", passed, passed)
}

func run(check scenario) error {
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost || r.URL.Path != check.path || r.Header.Get("Accept") != "text/event-stream" {
			http.Error(w, "unexpected provider request", http.StatusBadRequest)
			return
		}
		w.Header().Set("Content-Type", "text/event-stream")
		io.WriteString(w, check.body)
	}))
	defer peer.Close()
	trace := createTrace(check.name, check.wire, check.ref, peer.URL, peer.Client())
	var deltas []string
	terminals := 0
	for _, envelope := range trace {
		fmt.Printf("%s %s %s\n", check.name, envelope.Type, envelope.Payload)
		switch envelope.Type {
		case "inference.part.delta":
			var part struct{ Delta string }
			if err := json.Unmarshal(envelope.Payload, &part); err != nil {
				return err
			}
			deltas = append(deltas, part.Delta)
		case "inference.completed", "inference.failed":
			terminals++
		}
	}
	if terminals != 1 || !slices.Equal(deltas, check.deltas) {
		return fmt.Errorf("terminals=%d deltas=%q, want one terminal and %q", terminals, deltas, check.deltas)
	}
	last := trace[len(trace)-1]
	if check.failure == "" && last.Type == "inference.completed" && strings.Contains(string(last.Payload), `"text":"hello"`) {
		return nil
	}
	if check.failure != "" && last.Type == "inference.failed" {
		var payload struct{ Error struct{ Message string } }
		if err := json.Unmarshal(last.Payload, &payload); err != nil {
			return err
		}
		if payload.Error.Message == check.failure {
			return nil
		}
	}
	return fmt.Errorf("unexpected final envelope: %s %s", last.Type, last.Payload)
}

func runRequestFailure(name string, missingBase bool) error {
	const path = "/v1/chat/completions"
	var posts atomic.Int32
	peer := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost || r.URL.Path != path {
			http.Error(w, "unexpected provider request", http.StatusBadRequest)
			return
		}
		posts.Add(1)
		if _, err := io.Copy(io.Discard, r.Body); err != nil {
			http.Error(w, "could not read request", http.StatusBadRequest)
			return
		}
		conn, _, err := http.NewResponseController(w).Hijack()
		if err != nil {
			http.Error(w, "could not disconnect", http.StatusInternalServerError)
			return
		}
		conn.Close()
	}))
	defer peer.Close()

	baseURL, wantPosts := peer.URL, int32(1)
	wantMessage := fmt.Sprintf("loopback request failed: Post %q: EOF", baseURL+path)
	if missingBase {
		baseURL, wantPosts = "", 0
		wantMessage = `loopback request failed: Post "/v1/chat/completions": unsupported protocol scheme ""`
	}
	trace := createTrace(name, "openai-completions", "openai-chat-completions", baseURL, peer.Client())
	for _, envelope := range trace {
		fmt.Printf("%s %s %s\n", name, envelope.Type, envelope.Payload)
	}
	if len(trace) != 2 || trace[0].Type != "inference.create.response" || trace[1].Type != "inference.failed" {
		return fmt.Errorf("want an acceptance followed by one failure, got %v", trace)
	}
	var accepted struct {
		Accepted bool
	}
	if err := json.Unmarshal(trace[0].Payload, &accepted); err != nil {
		return err
	}
	failed := trace[1]
	if !accepted.Accepted || failed.InferenceID == "" || failed.InferenceID != trace[0].InferenceID || failed.Sequence != 1 {
		return fmt.Errorf("failure does not settle the accepted inference at sequence 1")
	}
	var payload struct {
		Error struct{ Code, Message string }
	}
	if err := json.Unmarshal(failed.Payload, &payload); err != nil {
		return err
	}
	if payload.Error.Code != "provider_unavailable" || payload.Error.Message != wantMessage || posts.Load() != wantPosts {
		return fmt.Errorf("failure = %+v, POSTs = %d, want provider_unavailable with %q and %d POSTs", payload.Error, posts.Load(), wantMessage, wantPosts)
	}
	return nil
}

func createTrace(name, wire, ref, baseURL string, client *http.Client) []inferenceserve.Envelope {
	model := provider.Model{ID: "model", Provider: "loopback", API: wire, BaseURL: baseURL, HasBaseURL: baseURL != "", AllowsAnonymous: true, MaxTokens: 100}
	runner := inferenceserve.Runner{Client: client, Models: []provider.ListedModel{{Model: model}}}
	request := inferenceserve.CreateRequest{
		ModelRef: "loopback/" + ref + "@model",
		Messages: []inferenceserve.RequestMessage{{Role: "user", Content: json.RawMessage(`"hello"`)}},
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	var trace []inferenceserve.Envelope
	runner.Create(ctx, name, request, func(envelope inferenceserve.Envelope) {
		trace = append(trace, envelope)
	})
	return trace
}
