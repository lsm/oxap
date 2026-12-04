package rpc

import (
	"bufio"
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

func TestHelperProcess(t *testing.T) {

	if os.Getenv("OXAP_CODEX_RPC_HOLDER") == "1" {
		time.Sleep(5 * time.Second)
		os.Exit(0)
	}

	mode := os.Getenv("OXAP_CODEX_RPC_HELPER")
	if strings.Contains(strings.Join(os.Args, "\x00"), "--codex-emptyenv") {
		if os.Getenv("CODEX_ENV_PROBE") != "" {
			os.Exit(14)
		}
		mode = "emptyenv"
	}
	if mode == "" {
		return
	}
	args := os.Args
	if len(args) < 3 || strings.Join(args[len(args)-3:], "\x00") != "app-server\x00--listen\x00stdio://" {
		os.Exit(10)
	}
	reader := NewDecoder(os.Stdin, DefaultFrameLimit)
	message, err := reader.Decode()
	if err != nil || message.Kind != MessageRequest || message.Method != "initialize" || message.ID != IntegerID(0) {
		os.Exit(11)
	}
	var initialize struct {
		ClientInfo ClientInfo `json:"clientInfo"`
	}
	if json.Unmarshal(message.Params, &initialize) != nil || initialize.ClientInfo.Name != "open-agent-protocol" || initialize.ClientInfo.Version != "0.1" {
		os.Exit(13)
	}
	if mode == "stderr-error" {
		_, _ = fmt.Fprintln(os.Stderr, "Authorization: secret-value")
		_ = NewEncoder(os.Stdout).Encode(ErrorResponse(message.ID, ErrorObject{Code: -32000, Message: "no"}))
		return
	}
	if mode == "wrong-id" {
		message.ID = IntegerID(99)
	}
	result := json.RawMessage(`{"userAgent":"codex-test","codexHome":"/tmp/codex","platformFamily":"unix","platformOs":"linux"}`)
	_ = NewEncoder(os.Stdout).Encode(Response(message.ID, result))
	initialized, err := reader.Decode()
	if err != nil || initialized.Kind != MessageNotification || initialized.Method != "initialized" || len(initialized.Params) != 0 {
		os.Exit(12)
	}
	if mode == "hold-stdout" {

		descendant := exec.Command(os.Args[0], "-test.run=TestHelperProcess", "--")
		descendant.Env = append(os.Environ(), "OXAP_CODEX_RPC_HOLDER=1")
		descendant.Stdout = os.Stdout
		descendant.Stderr = os.Stderr
		if err := descendant.Start(); err != nil {
			os.Exit(20)
		}
		os.Exit(0)
	}
	for {
		message, err = reader.Decode()
		if err != nil {
			if mode == "stay-alive" {
				surviveStdinClosed()
			}
			os.Exit(0)
		}
		if message.Kind == MessageRequest {
			if mode == "large-response" {

				blob := strings.Repeat("x", 1<<20)
				_ = NewEncoder(os.Stdout).Encode(Response(message.ID, json.RawMessage(`{"ok":true,"blob":"`+blob+`"}`)))
				os.Exit(0)
			}
			_ = NewEncoder(os.Stdout).Encode(Response(message.ID, json.RawMessage(`{"ok":true}`)))
			if mode == "stay-alive" {
				continue
			}
			os.Exit(0)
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
		Path:            os.Args[0],
		Args:            []string{"-test.run=TestHelperProcess", "--"},
		Env:             append(os.Environ(), "OXAP_CODEX_RPC_HELPER="+mode),
		ClientInfo:      ClientInfo{Name: "open-agent-protocol", Version: "0.1"},
		ShutdownTimeout: time.Second,
	}
}

func envlessHelperConfig() ProcessConfig {
	return ProcessConfig{
		Path:            os.Args[0],
		Args:            []string{"-test.run=TestHelperProcess", "--", "--codex-emptyenv"},
		Env:             []string{},
		ClientInfo:      ClientInfo{Name: "open-agent-protocol", Version: "0.1"},
		ShutdownTimeout: 5 * time.Second,
	}
}

func TestProcessEmptyEnvAllowlistStaysEmpty(t *testing.T) {
	t.Setenv("CODEX_ENV_PROBE", "ambient-value")
	process, err := Start(context.Background(), envlessHelperConfig())
	if err != nil {
		t.Fatalf("empty environment did not stay empty: %v", err)
	}
	if err := process.Close(context.Background()); err != nil {
		t.Fatal(err)
	}
}

func TestStartPerformsHandshakeAndCalls(t *testing.T) {
	process, err := Start(context.Background(), helperConfig("success"))
	if err != nil {
		t.Fatal(err)
	}
	if process.Initialize.UserAgent != "codex-test" || process.Initialize.PlatformOS != "linux" {
		t.Fatalf("initialize: %+v", process.Initialize)
	}
	var result struct {
		OK bool `json:"ok"`
	}
	if err := process.Client.Call(context.Background(), "thread/start", map[string]any{}, &result); err != nil {
		t.Fatal(err)
	}
	if !result.OK {
		t.Fatal("call result was not decoded")
	}
	if err := process.Close(context.Background()); err != nil && !strings.Contains(err.Error(), "process exited") && !strings.Contains(err.Error(), "shutdown timed out") {
		t.Fatal(err)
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
		if err := process.Client.Call(context.Background(), "thread/start", map[string]any{}, &result); err != nil {
			t.Fatalf("iteration %d: call failed despite a written response: %v", iteration, err)
		}
		if !result.OK || len(result.Blob) != 1<<20 {
			t.Fatalf("iteration %d: response was not fully decoded", iteration)
		}
		_ = process.Close(context.Background())
	}
}

func TestCloseBoundsForcedShutdownWhenDescendantHoldsPipes(t *testing.T) {
	config := helperConfig("hold-stdout")
	config.ShutdownTimeout = 300 * time.Millisecond
	process, err := Start(context.Background(), config)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- process.Close(context.Background()) }()
	select {
	case err := <-done:
		if err == nil {
			t.Fatal("expected the forced shutdown to report a timeout")
		}
	case <-time.After(5 * time.Second):
		t.Fatal("Close blocked while a descendant held the pipes open")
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
		go func() {
			defer wait.Done()
			results <- process.Close(context.Background())
		}()
	}
	wait.Wait()
	close(results)
	var first string
	for err := range results {
		if err == nil {
			t.Fatal("concurrent close returned nil")
		}
		if first == "" {
			first = err.Error()
		} else if err.Error() != first {
			t.Fatalf("close errors differ: %q and %q", first, err)
		}
	}
	if err := process.Close(context.Background()); err == nil || err.Error() != first {
		t.Fatalf("repeated close=%v want=%q", err, first)
	}
	if !strings.Contains(first, "shutdown timed out") {
		t.Fatalf("close reported %q, so the helper answered stdin EOF instead of staying alive until the shutdown timeout forced a kill", first)
	}
}

func TestCloseRejectsAHelperThatLeavesOnStdinEOF(t *testing.T) {
	config := helperConfig("exits-on-eof")
	config.ShutdownTimeout = gracefulExitAllowance
	process, err := Start(context.Background(), config)
	if err != nil {
		t.Fatal(err)
	}
	defer process.Close(context.Background())
	err = process.Close(context.Background())
	if err != nil && strings.Contains(err.Error(), "shutdown timed out") {
		t.Fatalf("close reported %q for a helper that left on stdin EOF, so the two are indistinguishable", err)
	}
}

func TestStartReportsRemoteHandshakeErrorWithRedactedStderr(t *testing.T) {
	_, err := Start(context.Background(), helperConfig("stderr-error"))
	if !errors.Is(err, ErrHandshake) {
		t.Fatalf("got %v", err)
	}
	if strings.Contains(err.Error(), "secret-value") || !strings.Contains(err.Error(), "[REDACTED]") {
		t.Fatalf("stderr was not redacted: %v", err)
	}
}

func TestStartRejectsWrongHandshakeID(t *testing.T) {
	_, err := Start(context.Background(), helperConfig("wrong-id"))
	if !errors.Is(err, ErrHandshake) {
		t.Fatalf("got %v", err)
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
		"x-api-key=secret":                   "x-api-key=[REDACTED]",
		"Authorization: Bearer secret-value": "Authorization: [REDACTED]",
		"password=secret-value":              "password=[REDACTED]",
		"secret: value":                      "secret: [REDACTED]",
		"token=value":                        "token=[REDACTED]",
	} {
		if got := redact(input); got != want {
			t.Fatalf("redact %q = %q want %q", input, got, want)
		}
	}
}

func TestInitializedNotificationHasNoParams(t *testing.T) {
	var output strings.Builder
	if err := NewEncoder(&output).Encode(Notification("initialized", nil)); err != nil {
		t.Fatal(err)
	}
	line, err := bufio.NewReader(strings.NewReader(output.String())).ReadString('\n')
	if err != nil {
		t.Fatal(err)
	}
	if line != "{\"method\":\"initialized\"}\n" {
		t.Fatalf("wire: %q", line)
	}
}
