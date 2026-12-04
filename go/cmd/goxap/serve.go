package main

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"os"
	"os/signal"
	"strings"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/lsm/oxap/go/binding"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
	"github.com/lsm/oxap/go/serve/servehttp"
	"github.com/lsm/oxap/go/serve/servestdio"
)

func runHub(ctx context.Context, args []string, stdin io.Reader, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet("serve", flag.ContinueOnError)
	fs.SetOutput(stderr)
	configPath := fs.String("config", "", "adapter registry JSON path (default: built-in memory adapter)")
	addr := fs.String("addr", servehttp.DefaultAddr, "listen address")
	overStdio := fs.Bool("stdio", false, "serve newline-delimited JSON on stdin/stdout instead of listening on a port")
	bindingsPath := fs.String("session-history", "", "append-only JSONL file recording every session this hub opens, reopens and closes, so a host can reopen what it opened")
	if err := fs.Parse(args); err != nil {
		return err
	}
	if fs.NArg() != 0 {
		return errors.New("hub accepts no positional arguments")
	}

	addrSet := false
	fs.Visit(func(f *flag.Flag) {
		if f.Name == "addr" {
			addrSet = true
		}
	})
	if *overStdio && addrSet {
		return errors.New("hub --stdio takes no listen address; --addr and --stdio are mutually exclusive")
	}

	registry, err := loadRegistry(*configPath, *bindingsPath, false)
	if err != nil {
		return err
	}

	caught := make(chan os.Signal, 4)
	signal.Notify(caught, os.Interrupt, syscall.SIGTERM)
	defer signal.Stop(caught)
	signals, stop := context.WithCancel(ctx)
	defer stop()

	options := serve.Options{
		Logger: log.New(stderr, "goxap: ", 0),
		Home:   homeDirectory(),
	}
	if *bindingsPath != "" {
		held, err := lockSessionHistory(*bindingsPath)
		if err != nil {
			return err
		}
		defer held.Close()
		store, err := binding.File(*bindingsPath)
		if err != nil {
			return err
		}
		options.Bindings = store
		if options.Runs, err = binding.RunsFile(*bindingsPath + ".runs"); err != nil {
			return err
		}
	}
	hub := serve.New(registry, options)
	if *overStdio {
		return serveStdio(signals, stop, caught, hub, registry, stdin, stdout, stderr)
	}
	daemon, err := servehttp.New(hub, servehttp.Options{
		HostAllowlist: loopbackHosts(*addr),
	})
	if err != nil {
		return err
	}
	lines := &signalLines{}
	go relaySignals(signals, stop, caught, daemon, stderr, lines)
	httpServer := &http.Server{
		Handler:           daemon.Handler(),
		BaseContext:       func(net.Listener) context.Context { return signals },
		ReadHeaderTimeout: 30 * time.Second,
		IdleTimeout:       2 * time.Minute,
	}
	listener, listenErr := net.Listen("tcp", *addr)
	if listenErr != nil {
		return listenErr
	}
	fmt.Fprintf(stdout, "listening on http://%s\n", listener.Addr())
	fmt.Fprintf(stderr, "goxap: serving adapters: %s (restart kills all sessions)\n", strings.Join(registry.Names(), ", "))

	serveDone := make(chan error, 1)
	go func() { serveDone <- httpServer.Serve(listener) }()

	select {
	case err := <-serveDone:

		daemon.Close()
		settle, cancelSettle := context.WithTimeout(context.Background(), serve.DefaultShutdownTimeout)
		defer cancelSettle()
		hub.CloseSessions(settle)
		return err
	case <-signals.Done():
	case <-daemon.Done():
	}

	lines.flush(time.Second)
	fmt.Fprintln(stderr, "goxap: shutting down")
	hub.EndSubscriptions()
	httpShutdown, cancelHTTP := context.WithTimeout(context.Background(), serve.DefaultShutdownTimeout)
	defer cancelHTTP()
	if err := httpServer.Shutdown(httpShutdown); err != nil {
		fmt.Fprintf(stderr, "goxap: http shutdown: %v\n", err)
	}

	daemon.Close()
	sessionShutdown, cancelSessions := context.WithTimeout(context.Background(), serve.DefaultShutdownTimeout)
	defer cancelSessions()
	hub.CloseSessions(sessionShutdown)
	fmt.Fprintln(stderr, "goxap: stopped")
	return nil
}

type signalTaker interface {
	Signal(ctx context.Context, count int) (protocol.EndpointShutdownResponse, bool)
}

type signalLines struct{ pending atomic.Int32 }

func (l *signalLines) flush(window time.Duration) {
	deadline := time.Now().Add(window)
	for l.pending.Load() > 0 && time.Now().Before(deadline) {
		time.Sleep(5 * time.Millisecond)
	}
}

func relaySignals(ctx context.Context, stop context.CancelFunc, caught <-chan os.Signal, taker signalTaker, stderr io.Writer, lines *signalLines) {
	count := 0
	for {
		select {
		case <-ctx.Done():
			return
		case <-caught:
		}
		count++
		if count > 2 {
			stop()
			return
		}
		lines.pending.Add(1)
		go func(count int) {
			defer lines.pending.Add(-1)
			applySignal(ctx, taker, count, stderr)
		}(count)
	}
}

func applySignal(ctx context.Context, taker signalTaker, count int, stderr io.Writer) {
	answer, ok := taker.Signal(ctx, count)
	if !ok {
		return
	}
	fmt.Fprintln(stderr, signalLine(count, answer))
}

func signalLine(count int, answer protocol.EndpointShutdownResponse) string {
	active := make([]string, 0, len(answer.ActiveRuns))
	for _, run := range answer.ActiveRuns {
		active = append(active, string(run.SessionID)+"/"+string(run.RunID))
	}
	listed := "none"
	if len(active) > 0 {
		listed = strings.Join(active, ", ")
	}
	if count == 1 {
		return fmt.Sprintf("goxap: shutting down gracefully; still active: %s; %d queued run(s) held for the next start; %d lost; signal again to force", listed, len(answer.Held), len(answer.Lost))
	}
	return "goxap: forced shutdown; cut off: " + listed
}

func serveStdio(ctx context.Context, stop context.CancelFunc, caught <-chan os.Signal, hub *serve.Hub, registry *serve.Registry, stdin io.Reader, stdout, stderr io.Writer) error {
	frontend, err := servestdio.New(hub, servestdio.Options{
		Logger: log.New(stderr, "goxap: ", 0),
	})
	if err != nil {
		return err
	}
	lines := &signalLines{}
	go relaySignals(ctx, stop, caught, frontend, stderr, lines)
	if stdin == nil {
		return errors.New("hub --stdio needs stdin")
	}
	fmt.Fprintf(stderr, "goxap: serving adapters over stdio: %s (exit kills all sessions)\n", strings.Join(registry.Names(), ", "))
	runErr := frontend.Run(ctx, stdin, stdout)
	lines.flush(time.Second)

	sessionShutdown, cancelSessions := context.WithTimeout(context.Background(), serve.DefaultShutdownTimeout)
	defer cancelSessions()
	hub.CloseSessions(sessionShutdown)

	if runErr != nil {
		return runErr
	}
	fmt.Fprintln(stderr, "goxap: stopped")
	return nil
}

func loopbackHosts(addr string) []string {
	host, _, err := net.SplitHostPort(addr)
	if err != nil {
		host = addr
	}
	switch host {
	case "localhost", "127.0.0.1", "::1":
		return []string{"localhost", "127.0.0.1", "::1"}
	default:

		return nil
	}
}

func homeDirectory() string {
	home, err := os.UserHomeDir()
	if err != nil {
		return ""
	}
	return home
}

func loadRegistry(configPath, historyPath string, rawMemory bool) (*serve.Registry, error) {
	options := serve.RegistryOptions{RawMemory: rawMemory}
	if historyPath != "" {
		options.IDs = serve.TaggedIDs()
	}
	if configPath == "" {
		return serve.DefaultRegistryWith(options)
	}
	return serve.LoadRegistryWith(configPath, os.LookupEnv, options)
}
