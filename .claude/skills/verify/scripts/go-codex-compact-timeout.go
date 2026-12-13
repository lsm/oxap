package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"time"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/codex/appserver"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

func main() {
	for _, phase := range []string{"deadline", "acknowledged", "received"} {
		if err := verify(phase); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
	}
}

func verify(phase string) error {
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	dir, err := os.MkdirTemp("", "compact-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(dir)
	marker := "/omit-start"
	if phase == "received" {
		marker = "/omit-ack"
	}
	if err := os.WriteFile(dir+marker, nil, 0600); err != nil {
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
	request := adapter.CompactRequest{Request: protocol.SessionCompactRequest{SessionID: state.SessionID}}
	var startup error
	want := context.DeadlineExceeded
	if phase != "deadline" {
		want = adapter.ErrSessionClosed
		result := make(chan error, 1)
		go func() {
			_, err := session.Compact(ctx, request)
			result <- err
		}()
		for {
			if _, err := os.Stat(dir + "/" + phase); err == nil {
				break
			}
			select {
			case <-ctx.Done():
				return ctx.Err()
			case <-time.After(10 * time.Millisecond):
			}
		}
		shutdown, finish := context.WithTimeout(ctx, 2*time.Second)
		defer finish()
		hub.CloseSessions(shutdown)
		if shutdown.Err() != nil {
			return fmt.Errorf("shutdown after %s exceeded its deadline", phase)
		}
		select {
		case startup = <-result:
		case <-time.After(time.Second):
			return errors.New("shutdown left compaction waiting for a turn")
		}
	} else {
		start, stop := context.WithTimeout(ctx, time.Second)
		defer stop()
		_, startup = session.Compact(start, request)
	}
	_, lookup := hub.Session(state.SessionID)
	_, subscription := events.NextWithin(time.Second)
	fmt.Printf("%s startup=%v lookup=%v subscription=%v\n", phase, startup, lookup, subscription)
	if !errors.Is(startup, want) || !errors.Is(lookup, serve.ErrUnknownSession) || !errors.Is(subscription, io.EOF) {
		return errors.New("unexpected startup error, session lookup or subscription result")
	}
	return nil
}
