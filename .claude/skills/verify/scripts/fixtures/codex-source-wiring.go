package main

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"time"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/codex/appserver"
	"github.com/lsm/oxap/go/protocol"
)

func must(err error) {
	if err != nil {
		panic(err)
	}
}

func main() {
	ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
	defer cancel()
	workingDirectory, err := os.Getwd()
	must(err)
	instance, err := appserver.New(appserver.Config{
		Executable:       os.Args[1],
		Environment:      []string{"HOME=" + os.Getenv("HOME"), "CODEX_HOME=" + os.Getenv("CODEX_HOME"), "PATH=/usr/bin:/bin", "NODE_ENV=test"},
		WorkingDirectory: workingDirectory, Model: "fixture", ApprovalPolicy: "never", Sandbox: "read-only",
	})
	must(err)
	thread := ""
	for _, phase := range []string{"original", "rotated"} {
		source := appserver.MCPSource{ID: "tools", URL: os.Args[2] + "/" + phase,
			HTTPHeaders: map[string]string{"Authorization": os.Getenv("MCP_FIXTURE_" + phase)}}
		request := adapter.OpenRequest{
			SessionID: "fixture", Participant: protocol.Participant{ID: "user"}, ReasoningLevel: protocol.ReasoningHigh,
			Reopen: thread != "", NativeSessionID: thread,
		}
		session, err := instance.OpenWithSources(ctx, request, []appserver.MCPSource{source})
		must(err)
		nativeThread := session.(adapter.NativeSession).NativeSessionID()
		if thread != "" && thread != nativeThread {
			panic("native thread changed")
		}
		thread = nativeThread
		state, err := session.State(ctx)
		must(err)
		must(json.NewEncoder(os.Stdout).Encode(state))
		_, stream, err := session.Submit(ctx, adapter.SubmitRequest{Request: protocol.MessageSubmitRequest{
			SessionID: "fixture", Delivery: protocol.DeliveryAuto,
			Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("Verify " + phase)}},
		}})
		must(err)
		completed := false
		for result := range stream {
			must(result.Error)
			if result.Envelope.Type == protocol.TypeRunCompleted {
				completed = true
				break
			}
			if result.Envelope.Type == protocol.TypeRunFailed || result.Envelope.Type == protocol.TypeRunCancelled {
				break
			}
		}
		if !completed {
			panic("run did not complete")
		}
		must(session.Close(ctx))
	}
	fmt.Println("completed turns=2; native threads=1")
}
