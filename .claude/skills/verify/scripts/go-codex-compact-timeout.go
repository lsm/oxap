package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"time"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/codex/appserver"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

func main() {
	if err := verify(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func verify() error {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	dir, err := os.MkdirTemp("", "compact-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(dir)
	if err := os.WriteFile(dir+"/omit-start", nil, 0600); err != nil {
		return err
	}
	codex, err := appserver.New(appserver.Config{
		Executable: os.Args[1], Args: []string{os.Args[2], "--native"},
		WorkingDirectory: dir, Environment: []string{"HOME=" + dir}, Model: "fixture",
	})
	if err != nil {
		return err
	}
	registry := serve.NewRegistry()
	if err := registry.Register("codex", codex); err != nil {
		return err
	}
	hub := serve.New(registry, serve.Options{})
	defer hub.CloseSessions(ctx)
	session, state, events, err := hub.OpenWithSessionEvents(ctx, ctx, "codex", adapter.OpenRequest{SessionID: "s1"})
	if err != nil {
		return err
	}
	defer events.Close()
	start, stop := context.WithTimeout(ctx, time.Second)
	defer stop()
	_, startup := session.Compact(start, adapter.CompactRequest{Request: protocol.SessionCompactRequest{SessionID: state.SessionID}})
	_, lookup := hub.Session(state.SessionID)
	_, subscription := events.NextWithin(time.Second)
	fmt.Printf("startup=%v lookup=%v subscription=%v\n", startup, lookup, subscription)
	if !errors.Is(startup, context.DeadlineExceeded) || !errors.Is(lookup, serve.ErrUnknownSession) || !errors.Is(subscription, adapter.ErrSessionClosed) {
		return errors.New("expected a deadline, a released session ID and a closed subscription")
	}
	return nil
}
