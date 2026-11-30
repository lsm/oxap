package main

import (
	"context"
	"flag"
	"fmt"
	"io"
	"log"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"github.com/lsm/oxap/go/binding"
	"github.com/lsm/oxap/go/serve"
	"github.com/lsm/oxap/go/serve/serveendpoint"
)

func runServeRole(ctx context.Context, args []string, stdin io.Reader, stdout, stderr io.Writer) error {
	if len(args) == 0 || strings.HasPrefix(args[0], "-") {
		return runHub(ctx, args, stdin, stdout, stderr)
	}
	switch args[0] {
	case "agent":
		return runEndpoint(ctx, "serve agent", "backend", args[1:], stdin, stdout, stderr)
	case "provider", "agent,provider", "provider,agent":
		return fmt.Errorf("unavailable: goap does not carry serve %s", args[0])
	default:
		fmt.Fprintln(stderr, "usage: goap serve [--addr A | --stdio] [--config F] serves many sessions; goap serve agent [--backend B] [--config F] [--stdio] serves one")
		return fmt.Errorf("unknown serve role %q", args[0])
	}
}

func runEndpoint(ctx context.Context, verb, backendFlag string, args []string, stdin io.Reader, stdout, stderr io.Writer) error {
	fs := flag.NewFlagSet(verb, flag.ContinueOnError)
	fs.SetOutput(stderr)
	configPath := fs.String("config", "", "adapter registry JSON path (default: built-in memory adapter)")
	adapterName := fs.String(backendFlag, "memory", "the single adapter this endpoint exposes")
	fs.Bool("stdio", true, "carry raw envelopes on stdin/stdout, the only transport this verb has")
	historyPath := fs.String("session-history", "", "append-only JSONL file of the sessions this endpoint opens and closes; given, the endpoint advertises session.list and answers it from the file")
	if err := fs.Parse(args); err != nil {
		return err
	}
	if fs.NArg() != 0 {
		return fmt.Errorf("%s accepts no positional arguments", verb)
	}
	if stdin == nil {
		return fmt.Errorf("%s needs stdin", verb)
	}

	var registry *serve.Registry
	var err error
	if *configPath == "" {
		registry, err = serve.DefaultRegistry()
	} else {
		registry, err = serve.LoadRegistry(*configPath, os.LookupEnv)
	}
	if err != nil {
		return err
	}

	caught := make(chan os.Signal, 4)
	signal.Notify(caught, os.Interrupt, syscall.SIGTERM)
	defer signal.Stop(caught)
	signals, stop := context.WithCancel(ctx)
	defer stop()

	options := serve.Options{Logger: log.New(stderr, "goap: ", 0)}
	if *historyPath != "" {
		held, err := lockSessionHistory(*historyPath)
		if err != nil {
			return err
		}
		defer held.Close()
		store, err := binding.File(*historyPath)
		if err != nil {
			return err
		}
		options.Bindings = store
		if options.Runs, err = binding.RunsFile(*historyPath + ".runs"); err != nil {
			return err
		}
	}
	hub := serve.New(registry, options)
	endpoint, err := serveendpoint.New(hub, serveendpoint.Options{
		Adapter: *adapterName,
		Logger:  log.New(stderr, "goap: ", 0),
	})
	if err != nil {
		return err
	}
	fmt.Fprintf(stderr, "goap: endpoint over adapter %q (exit closes the session)\n", *adapterName)

	lines := &signalLines{}
	go relaySignals(signals, stop, caught, endpoint, stderr, lines)
	runErr := endpoint.Run(signals, stdin, stdout)
	lines.flush(time.Second)

	sweep, cancelSweep := context.WithTimeout(context.Background(), serve.DefaultShutdownTimeout)
	defer cancelSweep()
	hub.CloseSessions(sweep)

	if runErr != nil {
		return runErr
	}
	fmt.Fprintln(stderr, "goap: stopped")
	return nil
}
