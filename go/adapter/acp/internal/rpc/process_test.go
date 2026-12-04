package rpc

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"os/signal"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

const surviveBackstop = 5 * time.Minute

const gracefulExitAllowance = 5 * time.Second

func TestACPHelperProcess(t *testing.T) {

	if os.Getenv("OXAP_ACP_RPC_HOLDER") == "1" {
		time.Sleep(5 * time.Second)
		os.Exit(0)
	}

	mode := os.Getenv("OXAP_ACP_RPC_HELPER")
	if strings.Contains(strings.Join(os.Args, "\x00"), "--acp-emptyenv") {
		if os.Getenv("ACP_ENV_PROBE") != "" {
			os.Exit(13)
		}
		mode = "emptyenv"
	}
	if mode == "" {
		return
	}
	reader, writer := NewDecoder(os.Stdin, DefaultFrameLimit), NewEncoder(os.Stdout)
	message, err := reader.Decode()
	if err != nil || message.Kind != MessageRequest || message.Method != "initialize" || message.ID != IntegerID(1) {
		os.Exit(11)
	}
	var initialize InitializeRequest
	if json.Unmarshal(message.Params, &initialize) != nil || initialize.ProtocolVersion != 1 || initialize.ClientCapabilities == nil || initialize.ClientInfo == nil || initialize.ClientInfo.Name != "open-agent-protocol" {
		os.Exit(12)
	}
	if mode == "stderr-error" {
		_, _ = fmt.Fprintln(os.Stderr, "Authorization: secret-value")
		_ = writer.Encode(ErrorResponse(message.ID, ErrorObject{Code: -32000, Message: "authentication required"}))
		return
	}
	responseID := message.ID
	if mode == "wrong-id" {
		responseID = IntegerID(99)
	}
	version := 1
	if mode == "wrong-version" || mode == "wrong-version-hold" {
		version = 2
	}
	if mode == "wrong-version-hold" {

		descendant := exec.Command(os.Args[0], "-test.run=TestACPHelperProcess", "--")
		descendant.Env = append(os.Environ(), "OXAP_ACP_RPC_HOLDER=1")
		descendant.Stdout = os.Stdout
		descendant.Stderr = os.Stderr
		if err := descendant.Start(); err != nil {
			os.Exit(20)
		}
	}
	result, _ := json.Marshal(InitializeResponse{
		ProtocolVersion: version, AgentCapabilities: AgentCapabilities{},
		AgentInfo: &Implementation{Name: "test-agent", Version: "1.0"},
	})
	_ = writer.Encode(Response(responseID, result))
	for {
		message, err = reader.Decode()
		if err != nil {
			switch mode {
			case "stay-alive":
				surviveStdinClosed()
			case "leaves-cleanly-on-eof":
				return
			case "exits-nonzero-on-eof":
				os.Exit(3)
			}
			return
		}
		if message.Kind == MessageRequest {
			if mode == "large-response" {

				blob := strings.Repeat("x", 1<<20)
				_ = writer.Encode(Response(message.ID, json.RawMessage(`{"ok":true,"blob":"`+blob+`"}`)))
				return
			}
			_ = writer.Encode(Response(message.ID, json.RawMessage(`{"ok":true}`)))
			if mode != "stay-alive" {
				return
			}
		}
	}
}

func surviveStdinClosed() {
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, os.Interrupt, syscall.SIGTERM)
	defer signal.Stop(signals)
	select {
	case <-signals:
	case <-time.After(surviveBackstop):
	}
}

func helperConfig(mode string) ProcessConfig {
	return ProcessConfig{
		Path: os.Args[0], Args: []string{"-test.run=TestACPHelperProcess", "--"},
		Env:                append(os.Environ(), "OXAP_ACP_RPC_HELPER="+mode),
		ClientInfo:         &Implementation{Name: "open-agent-protocol", Version: "0.1"},
		ClientCapabilities: ClientCapabilities{}, ShutdownTimeout: time.Second,
	}
}

func envlessHelperConfig() ProcessConfig {
	return ProcessConfig{
		Path: os.Args[0], Args: []string{"-test.run=TestACPHelperProcess", "--", "--acp-emptyenv"},
		Env:                []string{},
		ClientInfo:         &Implementation{Name: "open-agent-protocol", Version: "0.1"},
		ClientCapabilities: ClientCapabilities{}, ShutdownTimeout: 5 * time.Second,
	}
}

func TestProcessEmptyEnvAllowlistStaysEmpty(t *testing.T) {
	t.Setenv("ACP_ENV_PROBE", "ambient-value")
	process, err := Start(context.Background(), envlessHelperConfig())
	if err != nil {
		t.Fatalf("empty environment did not stay empty: %v", err)
	}
	if err := process.Close(context.Background()); err != nil {
		t.Fatal(err)
	}
}

func TestHandshakeAbortBoundsWhenDescendantHoldsPipes(t *testing.T) {
	done := make(chan error, 1)
	go func() {
		_, err := Start(context.Background(), helperConfig("wrong-version-hold"))
		done <- err
	}()
	select {
	case err := <-done:
		if !errors.Is(err, ErrHandshake) {
			t.Fatalf("got %v, want ErrHandshake", err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("Start hung in abort while a descendant held the pipes open")
	}
}

func TestStartPerformsACPInitializeHandshakeAndCalls(t *testing.T) {
	process, err := Start(context.Background(), helperConfig("success"))
	if err != nil {
		t.Fatal(err)
	}
	if process.Initialize.ProtocolVersion != 1 || process.Initialize.AgentInfo == nil || process.Initialize.AgentInfo.Name != "test-agent" {
		t.Fatalf("initialize: %+v", process.Initialize)
	}
	var result struct {
		OK bool `json:"ok"`
	}
	if err := process.Client.Call(context.Background(), "session/new", map[string]any{"cwd": "/tmp", "mcpServers": []any{}}, &result); err != nil {
		t.Fatal(err)
	}
	if !result.OK {
		t.Fatal("response not decoded")
	}
	_ = process.Close(context.Background())
}

func TestStartRejectsUnsupportedRequestedOrSelectedVersion(t *testing.T) {
	config := helperConfig("success")
	config.ProtocolVersion = 2
	if _, err := Start(context.Background(), config); !errors.Is(err, ErrHandshake) {
		t.Fatalf("requested: %v", err)
	}
	if _, err := Start(context.Background(), helperConfig("wrong-version")); !errors.Is(err, ErrHandshake) {
		t.Fatalf("selected: %v", err)
	}
}

func TestStartRejectsWrongHandshakeID(t *testing.T) {
	if _, err := Start(context.Background(), helperConfig("wrong-id")); !errors.Is(err, ErrHandshake) {
		t.Fatalf("got %v", err)
	}
}

func TestStartReportsRedactedBoundedStderr(t *testing.T) {
	config := helperConfig("stderr-error")
	config.StderrLimit = 64
	_, err := Start(context.Background(), config)
	if !errors.Is(err, ErrHandshake) {
		t.Fatalf("got %v", err)
	}
	if strings.Contains(err.Error(), "secret-value") || !strings.Contains(err.Error(), "[REDACTED]") {
		t.Fatalf("not redacted: %v", err)
	}
}

func TestCallSurvivesChildExitImmediatelyAfterResponse(t *testing.T) {
	for iteration := range 10 {
		process, err := Start(context.Background(), helperConfig("large-response"))
		if err != nil {
			t.Fatalf("iteration %d: start: %v", iteration, err)
		}
		var result struct {
			OK   bool   `json:"ok"`
			Blob string `json:"blob"`
		}
		if err := process.Client.Call(context.Background(), "session/prompt", map[string]any{}, &result); err != nil {
			t.Fatalf("iteration %d: call failed despite a written response: %v", iteration, err)
		}
		if !result.OK || len(result.Blob) != 1<<20 {
			t.Fatalf("iteration %d: response was not fully decoded", iteration)
		}
		_ = process.Close(context.Background())
	}
}

func TestProcessConcurrentCloseReturnsSameResult(t *testing.T) {
	config := helperConfig("stay-alive")
	config.ShutdownTimeout = time.Millisecond
	process, err := Start(context.Background(), config)
	if err != nil {
		t.Fatal(err)
	}
	var wait sync.WaitGroup
	results := make(chan error, 2)
	for range 2 {
		wait.Add(1)
		go func() { defer wait.Done(); results <- process.Close(context.Background()) }()
	}
	wait.Wait()
	close(results)
	var first string
	for err := range results {
		if err == nil {
			t.Fatal("nil close result")
		}
		if first == "" {
			first = err.Error()
		} else if err.Error() != first {
			t.Fatalf("different results %q %q", first, err)
		}
	}
	if err := process.Close(context.Background()); err == nil || err.Error() != first {
		t.Fatalf("repeat=%v want=%q", err, first)
	}
	if !strings.Contains(first, "shutdown timed out") {
		t.Fatalf("close reported %q, so the helper answered stdin EOF instead of staying alive until the shutdown timeout forced a kill", first)
	}
}

func TestCloseRejectsAHelperThatLeavesOnStdinEOF(t *testing.T) {
	for _, testCase := range []struct {
		mode string
		why  string
	}{
		{"leaves-cleanly-on-eof", "a helper that returned on stdin EOF"},
		{"exits-nonzero-on-eof", "a helper that exited non-zero on stdin EOF"},
	} {
		t.Run(testCase.mode, func(t *testing.T) {
			config := helperConfig(testCase.mode)
			config.ShutdownTimeout = gracefulExitAllowance
			process, err := Start(context.Background(), config)
			if err != nil {
				t.Fatal(err)
			}
			defer process.Close(context.Background())
			err = process.Close(context.Background())
			if err != nil && strings.Contains(err.Error(), "shutdown timed out") {
				t.Fatalf("close reported a forced kill for %s, so this test cannot tell a survivor from %s", testCase.why, testCase.why)
			}
		})
	}
}

func TestLimitedBufferBoundsAndRedacts(t *testing.T) {
	buffer := &limitedBuffer{limit: 16}
	input := strings.Repeat("x", 32)
	written, err := buffer.Write([]byte(input))
	if err != nil || written != len(input) || !strings.Contains(buffer.String(), "truncated") {
		t.Fatalf("write=%d err=%v value=%q", written, err, buffer.String())
	}
	for input, want := range map[string]string{
		"x-api-key=secret": "x-api-key=[REDACTED]", "Authorization: Bearer": "Authorization: [REDACTED]", "Authorization: Bearer secret-value": "Authorization: [REDACTED]", "auth_token = abc": "auth_token = [REDACTED]",
		"password=secret-value": "password=[REDACTED]", "secret: value": "secret: [REDACTED]", "token=value": "token=[REDACTED]",

		`{"api_key":"secret-value"}`:           `{"api_key":"[REDACTED]"}`,
		`{"Authorization":"Bearer secret"}`:    `{"Authorization":"[REDACTED]"}`,
		`{"error":{"auth_token":"abc","x":1}}`: `{"error":{"auth_token":"[REDACTED]","x":1}}`,
	} {
		if got := redact(input); got != want {
			t.Errorf("redact %q = %q want %q", input, got, want)
		}
	}
}
