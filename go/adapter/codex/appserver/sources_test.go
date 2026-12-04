package appserver

import (
	"context"
	"encoding/json"
	"strings"
	"testing"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
)

func TestThreadOpenSendsHostMCPSourcesInNativeConfig(t *testing.T) {
	for _, name := range []string{"start", "resume"} {
		t.Run(name, func(t *testing.T) {
			client := newFakeClient()
			implementation, err := New(Config{Factory: ClientFactoryFunc(func(context.Context) (Client, error) { return client, nil })})
			if err != nil {
				t.Fatal(err)
			}
			request := adapter.OpenRequest{
				Participant: protocol.Participant{ID: "user"}, ReasoningLevel: protocol.ReasoningLow,
				Reopen: name == "resume", NativeSessionID: client.threadID,
			}
			session, err := implementation.OpenWithSources(context.Background(), request, []MCPSource{
				{ID: "documents", URL: "https://mcp.example/docs", HTTPHeaders: map[string]string{"X-Canary": "private-value"}},
				{ID: "calendar", URL: "https://mcp.example/cal"},
			})
			if err != nil {
				t.Fatal(err)
			}
			defer session.Close(context.Background())
			config := client.threadStart.Config
			if request.Reopen {
				config = client.resume.Config
			}
			got, err := json.Marshal(config)
			if err != nil {
				t.Fatal(err)
			}
			want := `{"mcp_servers":{"calendar":{"url":"https://mcp.example/cal"},"documents":{"url":"https://mcp.example/docs","http_headers":{"X-Canary":"private-value"}}},"model_reasoning_effort":"low"}`
			if string(got) != want {
				t.Fatalf("native config = %s", got)
			}
			state, err := session.State(context.Background())
			if err != nil {
				t.Fatal(err)
			}
			published, err := json.Marshal(state)
			if err != nil {
				t.Fatal(err)
			}
			if len(state.Sources) != 2 || state.Sources[0].ID != "documents" || strings.Contains(string(published), "private-value") {
				t.Fatal("session state must publish only the two public source descriptors")
			}
		})
	}
}
