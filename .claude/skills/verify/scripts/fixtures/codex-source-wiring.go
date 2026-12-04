package main

import (
	"context"
	"encoding/json"
	"errors"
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
		WorkingDirectory: workingDirectory, Model: "fixture", ApprovalPolicy: "on-request", Sandbox: "read-only",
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
		lister := session.(adapter.ToolLister)
		catalogRequest := protocol.ToolsListRequest{SessionID: "fixture"}
		_, err = lister.Tools(ctx, catalogRequest)
		var degraded *adapter.DegradedControlError
		if !errors.As(err, &degraded) {
			panic("tool discovery accepted without degraded opt-in")
		}
		list := func() {
			catalogRequest.AllowDegradedFeatures = []string{protocol.FeatureToolsList}
			catalog, err := lister.Tools(ctx, catalogRequest)
			must(err)
			must(json.NewEncoder(os.Stdout).Encode(catalog.Tools))
		}
		if phase == "rotated" {
			list()
		}
		_, stream, err := session.Submit(ctx, adapter.SubmitRequest{Request: protocol.MessageSubmitRequest{
			SessionID: "fixture", Delivery: protocol.DeliveryAuto,
			Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("Verify " + phase)}},
		}})
		must(err)
		completed := false
		for result := range stream {
			must(result.Error)
			switch result.Envelope.Type {
			case protocol.TypeActionPermissionRequested:
				var asked protocol.PermissionRequestedPayload
				must(result.Envelope.DecodePayload(&asked))
				must(session.Resolve(ctx, adapter.InteractionResolution{
					RunID: asked.RunID, RespondedBy: asked.RespondedBy,
					Permission: &protocol.PermissionResolveRequest{
						InteractionID: asked.InteractionID, RequestedBy: asked.RequestedBy, RespondedBy: asked.RespondedBy,
						SessionID: asked.SessionID, RunID: asked.RunID, ChoiceID: "accept", Granted: true,
					},
				}))
			case protocol.TypeActionCallRequested, protocol.TypeActionCallStarted, protocol.TypeActionCallCompleted:
				must(json.NewEncoder(os.Stdout).Encode(result.Envelope))
			}
			if result.Envelope.Type == protocol.TypeRunCompleted {
				completed = true
				break
			}
			if result.Envelope.Type == protocol.TypeRunFailed || result.Envelope.Type == protocol.TypeRunCancelled {
				must(json.NewEncoder(os.Stdout).Encode(result.Envelope))
				break
			}
		}
		if !completed {
			panic("run did not complete")
		}
		if phase == "original" {
			list()
		}
		must(session.Close(ctx))
	}
	fmt.Println("completed turns=2; native threads=1")
}
