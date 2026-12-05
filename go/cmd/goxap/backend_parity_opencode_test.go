package main

import (
	"encoding/json"
	"regexp"
	"strings"
	"testing"

	"github.com/lsm/oxap/harnesses"
)

var fixtureOpenCodePromptID = regexp.MustCompile(`^(msg_oap@ENTROPY@[0-9]{16}|msg_opencode-message-[0-9]+)$`)

func openCodeFixtureExchange(t *testing.T, exchange backendExchange, goReference bool) backendExchange {
	t.Helper()
	var runID, promptID, replyID string
	frames := make([]map[string]any, 0, len(exchange.envelopes))
	for _, line := range exchange.envelopes {
		var frame map[string]any
		if err := json.Unmarshal([]byte(line), &frame); err != nil {
			t.Fatal(err)
		}
		payload, _ := frame["payload"].(map[string]any)
		switch frame["type"] {
		case "session.message.submit.response":
			runID, _ = payload["run_id"].(string)
			if ids, _ := payload["message_ids"].([]any); len(ids) == 1 {
				promptID, _ = ids[0].(string)
			}
		case "content.delta":
			if replyID == "" {
				replyID, _ = payload["message_id"].(string)
			}
		}
		frames = append(frames, frame)
	}
	if runID == "" || replyID == "" || !fixtureOpenCodePromptID.MatchString(promptID) {
		t.Fatalf("OpenCode fixture requires a run, a native prompt ID and assistant content: %q, %q, %q", runID, promptID, replyID)
	}

	revision := harnesses.Current("opencode").CapabilityRevision
	lines := make([]string, 0, len(frames))
	for _, frame := range frames {
		payload, _ := frame["payload"].(map[string]any)
		if frame["run_id"] == runID {
			frame["run_id"] = "@run@"
		}
		if payload["run_id"] == runID {
			payload["run_id"] = "@run@"
		}
		switch frame["type"] {
		case "session.message.submit.response":
			payload["message_ids"] = []string{"@prompt@"}
		case "content.delta":
			if payload["message_id"] == replyID {
				payload["message_id"] = "@reply@"
			}
		}
		if goReference {
			openCodeRustExpectations(t, frame, payload, revision)
		}
		encoded, err := json.Marshal(frame)
		if err != nil {
			t.Fatal(err)
		}
		lines = append(lines, string(encoded))
	}
	nativePrompt := "/prompt "
	var childLines []string
	for line := range strings.SplitSeq(exchange.child, "\n") {
		if before, body, ok := strings.Cut(line, nativePrompt); ok && strings.HasPrefix(before, "POST ") {
			var prompt map[string]any
			if err := json.Unmarshal([]byte(body), &prompt); err != nil {
				t.Fatal(err)
			}
			if prompt["id"] == promptID {
				prompt["id"] = "@prompt@"
			}
			encoded, err := json.Marshal(prompt)
			if err != nil {
				t.Fatal(err)
			}
			line = before + nativePrompt + string(encoded)
		}
		childLines = append(childLines, line)
	}
	return backendExchange{envelopes: lines, child: strings.Join(childLines, "\n")}
}

func openCodeRustExpectations(t *testing.T, frame, payload map[string]any, revision string) {
	t.Helper()
	if frame["capability_revision"] == revision {
		frame["capability_revision"] = revision + "-tools"
	}
	switch frame["type"] {
	case "capabilities.response":
		shared := []string{
			"action.tools", "capabilities", "protocol.initialize", "run.status", "run.streaming",
			"session.message.delivery.queue", "session.message.submit", "session.open", "session.state",
		}
		features, _ := payload["features"].(map[string]any)
		subset := make(map[string]any, len(shared))
		for _, name := range shared {
			support, _ := features[name].(map[string]any)
			if support["level"] == nil {
				t.Fatalf("OpenCode fixture requires Go support for %q", name)
			}
			subset[name] = map[string]any{"level": support["level"]}
		}
		payload["features"] = subset
		delete(payload, "limits")
	case "session.state.response":
		delete(payload, "as_of")
		delete(payload, "transcript_cursor")
	}
}
