package appserver

import (
	"context"
	"encoding/json"
	"testing"
	"time"

	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/native"
)

type deadlineClient struct {
	Client
	call func(context.Context, string, any) error
}

func (client deadlineClient) Call(ctx context.Context, method string, _, result any) error {
	return client.call(ctx, method, result)
}

func TestReattachGivesResumeItsOwnDeadline(t *testing.T) {
	var loadedDeadline time.Time
	client := deadlineClient{call: func(ctx context.Context, method string, result any) error {
		deadline, bounded := ctx.Deadline()
		if !bounded {
			t.Fatalf("%s had no deadline", method)
		}
		switch method {
		case "thread/unsubscribe":
			return json.Unmarshal([]byte(`{"status":"notLoaded"}`), result)
		case "thread/loaded/list":
			loadedDeadline = deadline
			return json.Unmarshal([]byte(`{"data":[]}`), result)
		case native.MethodThreadResume:
			if loadedDeadline.IsZero() || !deadline.After(loadedDeadline) {
				t.Fatal("resume did not get a fresh deadline after the unload check")
			}
			return json.Unmarshal([]byte(`{"thread":{"id":"bound"}}`), result)
		default:
			t.Fatalf("unexpected native call %s", method)
			return nil
		}
	}}
	session := &session{client: client, threadID: "bound"}
	if err := session.reattach(context.Background(), native.ThreadResumeParams{ThreadID: "bound"}); err != nil {
		t.Fatal(err)
	}
}
