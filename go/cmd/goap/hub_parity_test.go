package main

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"testing"
	"time"
)

const openEnvelopeFields = `"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"session.open.request",`

const taskCancelEnvelopeFields = `"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"session.task.cancel.request",`

const taskOutputEnvelopeFields = `"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"session.task.output.request",`

var hubParityScenarios = map[string][]string{
	"the work verbs refuse what they cannot serve and list an empty hub": {
		`{"id":2,"op":"work.list"}`,
		`{"id":3,"op":"work.status","session_id":"absent"}`,
		`{"id":4,"op":"work.read","session_id":"absent"}`,
		`{"id":5,"op":"work.stop","session_id":"absent"}`,
		`{"id":6,"op":"work.send","session_id":"absent","request":{"message":"hi"}}`,
		`{"id":7,"op":"work.start","adapter":"memory","request":{}}`,
		`{"id":8,"op":"work.start","adapter":"nope","request":{"message":"go"}}`,
		`{"id":9,"op":"work.start","adapter":"memory","request":{"message":"go","directory":"/elsewhere"}}`,
		`{"id":10,"op":"work.read","session_id":"absent","limit":0}`,
		`{"id":11,"op":"work.list","request":{"bogus":true}}`,
		`{"id":12,"op":"work.status"}`,
		`{"id":13,"op":"work.send","session_id":"absent"}`,
		`{"id":14,"op":"work.start","request":{"message":"go"}}`,
		`{"id":16,"op":"work.list","session_id":"x"}`,
		`{"id":17,"op":"work.read","session_id":"absent","after":-1}`,
	},
	"the work verbs refuse malformed requests and filter an empty list": {
		`{"id":18,"op":"work.start","adapter":"memory","request":{"message":""}}`,
		`{"id":19,"op":"work.send","session_id":"absent","request":"x"}`,
		`{"id":20,"op":"work.capabilities"}`,
		`{"id":21,"op":"work.list","request":{"limit":0}}`,
		`{"id":22,"op":"work.list","request":{"limit":101}}`,
		`{"id":23,"op":"work.list","request":{"cursor":"nope"}}`,
		`{"id":24,"op":"work.list","request":{"limit":"ten"}}`,
		`{"id":25,"op":"work.list","request":{"directory":"/nowhere","adapters":["memory"],"limit":5}}`,
		`{"id":26,"op":"work.list","request":{"search":"pie","include_native":true}}`,
		`{"id":27,"op":"work.list","request":{"search":7}}`,
		`{"id":28,"op":"work.list","request":{"directory":"/nowhere","search":"pie"}}`,
	},
	"skill catalogs are scoped to a session": {
		`{"id":1,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"open-skills","payload":{"session_id":"skills"}}}`,
		`{"id":2,"op":"skills","session_id":"skills","allow_degraded_features":["skills.list","run.skill_selection"]}`,
		`{"id":3,"op":"skills","session_id":"absent"}`,
	},
	"the five ops this wire serves": {
		`{"id":1,"op":"adapters"}`,
		`{"id":2,"op":"sessions"}`,
		`{"id":3,"op":"capabilities","adapter":"memory"}`,
		`{"id":4,"op":"state","session_id":"absent"}`,
		`{"id":5,"op":"close","session_id":"absent"}`,
	},
	"refusals, each naming the code the draft pins": {
		`{"id":1,"op":"nope"}`,
		`{"id":2,"op":"adapters","adapter":"absent"}`,
		`{"id":3,"op":"state"}`,
		`{"id":4,"op":"capabilities"}`,
		`{"id":5,"op":"adapters","session_id":"x"}`,
		`{"id":6,"op":"close"}`,
	},
	"the open gate refuses the same two ways, and the same line is a success": {
		`{"id":1,"op":"open","adapter":"memory"}`,
		`{"id":2,"op":"open","request":{}}`,
		`{"id":3,"op":"open","adapter":"memory","request":null}`,
		`{"id":4,"op":"open","adapter":"memory","request":{"id":"x"}}`,
		`{"id":5,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o5","payload":{"session_id":"s5"}}}`,
		`{"id":6,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":7,"payload":{"session_id":"s6"}}}`,
		`{"id":7,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o7","payload":{"session_id":5}}}`,
		`{"id":8,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o8","sequence":1.0,"payload":{"session_id":"s8"}}}`,
		`{"id":9,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o9","sequence":1e2,"payload":{"session_id":"s9"}}}`,
	},
	"a reopen of a session the hub never closed is unknown to both": {
		`{"id":1,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o1","payload":{"session_id":"ghost","reopen":true}}}`,
	},
	"an attachment that names something to run is refused by both": {
		`{"id":1,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o1","payload":{"session_id":"s1","tool_sources":[{"id":"l1","kind":"local","command":"/bin/sh"}]}}}`,
		`{"id":2,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o2","payload":{"session_id":"s2","tool_sources":[{"id":"l2","kind":"local","args":["-c"]}]}}}`,
		`{"id":3,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o3","payload":{"session_id":"s3","tool_sources":[{"id":"l3","kind":"local","environment":["PATH=/tmp"]}]}}}`,
		`{"id":4,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o4","payload":{"session_id":"s4","tool_sources":[{"id":"p1","kind":"process"}]}}}`,
		`{"id":5,"op":"sessions"}`,
	},
	"a refused open leaves no session behind": {
		`{"id":1,"op":"open","adapter":"absent","request":{` + openEnvelopeFields + `"id":"o1","payload":{"session_id":"s1"}}}`,
		`{"id":2,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o2","payload":{"session_id":"s1","metadata":7}}}`,
		`{"id":3,"op":"sessions"}`,
	},
	"the transcript op refuses the same refusals": {
		`{"id":1,"op":"transcript","session_id":"absent"}`,
		`{"id":2,"op":"transcript","session_id":"absent","limit":0}`,
		`{"id":3,"op":"transcript","session_id":"absent","limit":501}`,
		`{"id":4,"op":"transcript","session_id":"absent","after":1}`,
	},
	"the task output op refuses the same refusals": {
		`{"id":1,"op":"task_output","session_id":"absent","request":{` + taskOutputEnvelopeFields + `"id":"t1","session_id":"absent","payload":{"session_id":"absent","task_id":"task-1","from":3}}}`,
		`{"id":2,"op":"task_output","session_id":"absent"}`,
		`{"id":3,"op":"task_output","session_id":"absent","adapter":"memory","request":{}}`,
		`{"id":4,"op":"task_output","session_id":"absent","request":{` + taskOutputEnvelopeFields + `"id":"t4","session_id":"absent","payload":{"session_id":"absent","task_id":""}}}`,
		`{"id":5,"op":"task_output","session_id":"absent","request":{` + taskOutputEnvelopeFields + `"id":"t5","session_id":"absent","payload":{"session_id":"absent","task_id":7}}}`,
		`{"id":6,"op":"task_output","session_id":"absent","request":{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"run.cancel.request","id":"t6","session_id":"absent","run_id":"r","payload":{"session_id":"absent","run_id":"r"}}}`,
		`{"id":7,"op":"task_output","request":{` + taskOutputEnvelopeFields + `"id":"t7","session_id":"s1","payload":{"session_id":"s1","task_id":"task-1"}}}`,
	},
	"the cancel op refuses a task cancel the same ways": {
		`{"id":1,"op":"cancel","session_id":"absent","request":{` + taskCancelEnvelopeFields + `"id":"c1","session_id":"absent","payload":{"session_id":"absent","task_id":"task-1"}}}`,
		`{"id":2,"op":"cancel","session_id":"absent","request":{` + taskCancelEnvelopeFields + `"id":"c2","session_id":"absent","payload":{"session_id":"absent","task_id":""}}}`,
		`{"id":3,"op":"cancel","session_id":"absent","request":{` + taskCancelEnvelopeFields + `"id":"c3","session_id":"absent","payload":{"session_id":"absent"}}}`,
		`{"id":4,"op":"cancel","request":{` + taskCancelEnvelopeFields + `"id":"c4","session_id":"s1","payload":{"session_id":"s1","task_id":"task-1"}}}`,
	},
	"the catalog ops refuse the same refusals": {
		`{"id":1,"op":"models","session_id":"absent"}`,
		`{"id":2,"op":"tools","session_id":"absent"}`,
		`{"id":3,"op":"models"}`,
		`{"id":4,"op":"tools"}`,
		`{"id":5,"op":"models","run_id":"r1"}`,
		`{"id":6,"op":"tools","adapter":"memory"}`,
	},
	"a null parameter is supplied, and a wrongly typed one is not read": {
		`{"id":1,"op":"adapters","adapter":null}`,
		`{"id":2,"op":"sessions","session_id":null}`,
		`{"id":3,"op":"adapters","after":null}`,
	},
	"a framing defect stops the wire, and nothing after it is answered": {
		`{"id":1,"op":"adapters"}`,
		`not json`,
		`{"id":2,"op":"sessions"}`,
		`{"id":3,"op":"models","session_id":7}`,
		`{"id":4,"op":"sessions"}`,
	},
	"a parameter of the wrong type is a framing defect, not a refusal": {
		`{"id":1,"op":"adapters"}`,
		`{"id":2,"op":"models","session_id":"absent","allow_degraded_features":"nope"}`,
		`{"id":3,"op":"sessions"}`,
	},
}

const pinnedSourceConfig = `{"adapters": {"memory": {"type": "memory"}}, "tool_sources": {"pinned": {"kind": "local", "display_name": "Operator pinned", "endpoint": "stdio:operator"}}}`

var hubConfiguredScenarios = map[string]struct {
	config string
	lines  []string
	check  func(t *testing.T, answers map[string]map[string]any)
}{
	"a source the operator pinned reaches the adapter as the operator declared it": {
		config: pinnedSourceConfig,
		lines: []string{
			`{"id":1,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o1","payload":{"session_id":"s1","tool_sources":[{"id":"pinned","kind":"local"}]}}}`,
			`{"id":2,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o2","payload":{"session_id":"s2","tool_sources":[{"id":"pinned","kind":"local","display_name":"Wire said"}]}}}`,
			`{"id":3,"op":"open","adapter":"memory","request":{` + openEnvelopeFields + `"id":"o3","payload":{"session_id":"s3","tool_sources":[{"id":"loose","kind":"local","display_name":"Host named"}]}}}`,
		},
		check: func(t *testing.T, answers map[string]map[string]any) {
			if source := openedSource(t, answers["1"]); source["display_name"] != "Operator pinned" || source["endpoint"] != "stdio:operator" {
				t.Fatalf("the pinned source opened as %v, want the operator's display_name and endpoint", source)
			}
			if refusal, _ := answers["2"]["error"].(map[string]any); refusal == nil || refusal["code"] != "unsupported_feature" {
				t.Fatalf("a wire display_name on a pinned source answered %v, want unsupported_feature", answers["2"])
			}
			if source := openedSource(t, answers["3"]); source["display_name"] != "Host named" {
				t.Fatalf("an unconfigured source opened as %v, want it passed through as the host wrote it", source)
			}
		},
	},
}

func openedSource(t *testing.T, answer map[string]any) map[string]any {
	t.Helper()
	result, _ := answer["result"].(map[string]any)
	payload, _ := result["payload"].(map[string]any)
	sources, _ := payload["sources"].([]any)
	for _, raw := range sources {
		if source, _ := raw.(map[string]any); source["kind"] == "local" {
			return source
		}
	}
	t.Fatalf("the open names no local source: %v", answer)
	return nil
}

func TestHubStdioComparesWhatTheScenariosSend(t *testing.T) {
	for name, scenario := range hubConfiguredScenarios {
		if len(expectedHubIDs(scenario.lines, len(scenario.lines)-1)) == 0 {
			t.Errorf("scenario %q would compare nothing", name)
		}
	}
	for name, lines := range hubParityScenarios {
		stopAt := len(lines) - 1
		if at, stops := hubWireStops[name]; stops {
			stopAt = at
		}
		ids := expectedHubIDs(lines, stopAt)
		if len(ids) == 0 {
			t.Errorf("scenario %q would compare nothing", name)
		}
	}
}

func TestHubStdioAnswersGoapAndOapxTheSame(t *testing.T) {
	oapx := os.Getenv("OAP_OAPX_BIN")
	if oapx == "" {
		t.Skip("set OAP_OAPX_BIN to an oapx binary to compare its stdio wire with goap's")
	}
	if !filepath.IsAbs(oapx) {
		t.Fatalf("OAP_OAPX_BIN must be absolute, got %q", oapx)
	}

	for name, lines := range hubParityScenarios {
		t.Run(name, func(t *testing.T) {
			goAnswers := runHubScript(t, oapBinary(t), hubFlags(), lines)
			zigAnswers := runHubScript(t, oapx, oxapHubArgs(t, memoryRegistry), lines)
			assertSameHubAnswers(t, name, lines, goAnswers, zigAnswers)
		})
	}
	for name, scenario := range hubConfiguredScenarios {
		t.Run(name, func(t *testing.T) {
			config := filepath.Join(t.TempDir(), "oap-serve.json")
			if err := os.WriteFile(config, []byte(scenario.config), 0o600); err != nil {
				t.Fatal(err)
			}
			goAnswers := runHubScript(t, oapBinary(t), hubFlags("--config", config), scenario.lines)
			zigAnswers := runHubScript(t, oapx, oxapHubArgs(t, scenario.config), scenario.lines)
			assertSameHubAnswers(t, name, scenario.lines, goAnswers, zigAnswers)
			scenario.check(t, goAnswers)
			scenario.check(t, zigAnswers)
		})
	}
}

func TestHubRefusesAConfigItCannotReadAndNamesTheFile(t *testing.T) {
	oapx := os.Getenv("OAP_OAPX_BIN")
	if oapx == "" {
		t.Skip("set OAP_OAPX_BIN to an oapx binary to check the flags it refuses")
	}
	cases := []struct {
		argument string
		wants    string
	}{
		{argument: "missing.json", wants: "missing.json"},
	}
	for _, each := range cases {
		t.Run(each.argument, func(t *testing.T) {
			command := exec.Command(oapx, "serve", "--config", each.argument)
			command.Stdin = strings.NewReader("")
			output, err := command.CombinedOutput()
			if err == nil {
				t.Errorf("oapx serve %s exited 0; a flag it cannot honour must exit non-zero", each.argument)
			}
			if !strings.Contains(string(output), each.wants) {
				t.Errorf("oapx serve %s did not name %q in its refusal:\n%s", each.argument, each.wants, output)
			}
			if strings.Contains(string(output), "{\"id\"") {
				t.Errorf("oapx serve %s answered a request rather than refusing the flag", each.argument)
			}
		})
	}
}

func TestHubStdioEndsCleanlyWhenTheHostClosesThePipe(t *testing.T) {
	oapx := os.Getenv("OAP_OAPX_BIN")
	if oapx == "" {
		t.Skip("set OAP_OAPX_BIN to an oapx binary to check it ends cleanly")
	}
	command := exec.Command(oapx, oxapHubArgs(t, memoryRegistry)...)
	command.Stdin = strings.NewReader("")
	command.Stderr = os.Stderr
	if err := command.Run(); err != nil {
		t.Fatalf("oapx serve --stdio with a host that sent nothing and closed: %v", err)
	}
}

func TestHubAddrBindsLoopbackAndEndsOnAnInterrupt(t *testing.T) {
	oapx := os.Getenv("OAP_OAPX_BIN")
	if oapx == "" {
		t.Skip("set OAP_OAPX_BIN to an oapx binary to check its HTTP daemon")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 90*time.Second)
	defer cancel()
	command := exec.CommandContext(ctx, oapx, oxapServeConfig(t, memoryRegistry, map[string]any{"http": "127.0.0.1:0", "session_history": ""})...)
	command.Stdin = strings.NewReader("")
	var stderr strings.Builder
	command.Stderr = &stderr
	stdout, err := command.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := command.Start(); err != nil {
		t.Fatal(err)
	}
	bound := make(chan string, 1)
	go func() {
		scanner := bufio.NewScanner(stdout)
		for scanner.Scan() {
			line := scanner.Text()
			if strings.HasPrefix(line, "listening on http://") {
				bound <- strings.TrimPrefix(line, "listening on ")
				return
			}
		}
		bound <- ""
	}()
	var address string
	select {
	case address = <-bound:
	case <-ctx.Done():
		_ = command.Process.Kill()
		t.Fatalf("oapx serve --addr never reported a bound address:\n%s", stderr.String())
	}
	if address == "" {
		_ = command.Process.Kill()
		t.Fatalf("oapx serve --addr bound nothing:\n%s", stderr.String())
	}
	if err := command.Process.Signal(os.Interrupt); err != nil {
		_ = command.Process.Kill()
		t.Fatalf("oapx serve --addr could not be interrupted: %v", err)
	}
	done := make(chan error, 1)
	go func() { done <- command.Wait() }()
	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("oapx serve --addr ended on an interrupt with %v:\n%s", err, stderr.String())
		}
	case <-time.After(30 * time.Second):
		_ = command.Process.Kill()
		t.Fatalf("oapx serve --addr ignored an interrupt:\n%s", stderr.String())
	}
}

func runHubScript(t *testing.T, binary string, args []string, lines []string) map[string]map[string]any {
	t.Helper()
	command := exec.Command(binary, args...)
	command.Stdin = strings.NewReader(strings.Join(lines, "\n") + "\n")
	var stderr strings.Builder
	command.Stderr = &stderr

	done := make(chan error, 1)
	var output []byte
	go func() {
		var err error
		output, err = command.Output()
		done <- err
	}()
	select {
	case <-done:
	case <-time.After(60 * time.Second):
		_ = command.Process.Kill()
		t.Fatalf("%s hub --stdio did not finish within 60s", binary)
	}

	answers := map[string]map[string]any{}
	for _, line := range strings.Split(strings.TrimSpace(string(output)), "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		var parsed map[string]any
		if err := json.Unmarshal([]byte(line), &parsed); err != nil {
			t.Fatalf("%s wrote a line that is not JSON: %q", binary, line)
		}
		normaliseHubAnswer(parsed)
		key, ok := parsed["id"].(float64)
		if !ok {
			t.Fatalf("%s wrote an answer with no id: %q", binary, line)
		}
		answers[fmt.Sprintf("%d", int64(key))] = parsed
	}
	return answers
}

func normaliseHubAnswer(answer map[string]any) {
	normaliseMinted(answer)
	refusal, ok := answer["error"].(map[string]any)
	if !ok {
		return
	}
	delete(refusal, "message")
}
func normaliseMinted(node any) {
	switch value := node.(type) {
	case map[string]any:
		for key, child := range value {
			switch key {
			case "id", "in_reply_to", "created_at", "as_of":
				if _, isText := child.(string); isText {
					value[key] = "<minted>"
					continue
				}
			case "timestamp", "sequence", "updated_at_ms":
				if _, isNumber := child.(float64); isNumber {
					value[key] = float64(0)
					continue
				}
			}
			normaliseMinted(child)
		}
	case []any:
		for _, child := range value {
			normaliseMinted(child)
		}
	}
}

var hubWireStops = map[string]int{
	"a framing defect stops the wire, and nothing after it is answered": 0,
	"a parameter of the wrong type is a framing defect, not a refusal":  0,
}

func expectedHubIDs(lines []string, stopAt int) []string {
	seen := map[string]bool{}
	ids := make([]string, 0, len(lines))
	for position, line := range lines {
		if position > stopAt {
			break
		}
		trimmed := strings.TrimSpace(line)
		if trimmed == "" {
			continue
		}
		var parsed map[string]any
		if err := json.Unmarshal([]byte(trimmed), &parsed); err != nil {
			break
		}
		key, ok := parsed["id"].(float64)
		if !ok {
			continue
		}
		id := fmt.Sprintf("%d", int64(key))
		if seen[id] {
			continue
		}
		seen[id] = true
		ids = append(ids, id)
	}
	return ids
}

func assertSameHubAnswers(t *testing.T, name string, lines []string, goAnswers, peerAnswers map[string]map[string]any) {
	t.Helper()
	if len(goAnswers) != len(peerAnswers) {
		t.Errorf("goap answered %d requests and the peer answered %d", len(goAnswers), len(peerAnswers))
	}
	stopAt := len(lines) - 1
	if at, stops := hubWireStops[name]; stops {
		stopAt = at
	}
	expected := expectedHubIDs(lines, stopAt)
	ids := make([]string, 0, len(expected))
	for _, id := range expected {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	for _, id := range ids {
		goAnswer, goPresent := goAnswers[id]
		peerAnswer, peerPresent := peerAnswers[id]
		if !goPresent && !peerPresent {
			t.Errorf("request %s was answered by neither tree, so nothing was compared", id)
			continue
		}
		if !goPresent || !peerPresent {
			t.Errorf("request %s: goap answered %t, peer answered %t", id, goPresent, peerPresent)
			continue
		}
		assertMemoryHub(t, goAnswer)
		assertMemoryHub(t, peerAnswer)
		goJSON, _ := json.MarshalIndent(goAnswer, "", "  ")
		peerJSON, _ := json.MarshalIndent(peerAnswer, "", "  ")
		if string(goJSON) != string(peerJSON) {
			t.Errorf("request %s answered differently:\ngoap: %s\npeer: %s", id, goJSON, peerJSON)
		}
	}
}
