package claude

import (
	"encoding/json"
	"errors"
	"strings"
	"testing"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/claude/internal/native"
	"github.com/lsm/oxap/go/protocol"
)

func turnOf(t *testing.T, parts string) (string, error) {
	t.Helper()
	var request protocol.MessageSubmitRequest
	if err := json.Unmarshal([]byte(`{"session_id":"s1","delivery":"auto","messages":[{"role":"user","content":`+parts+`}]}`), &request); err != nil {
		t.Fatal(err)
	}
	content, err := submitContent(request)
	if err != nil {
		return "", err
	}
	frame, err := native.NewUserTurn("turn-1", content, true)
	if err != nil {
		t.Fatal(err)
	}
	return string(frame), nil
}

func TestASubmissionWithAPictureBecomesContentBlocksInOrderAndOneWithoutStaysAString(t *testing.T) {
	for parts, want := range map[string]string{
		`[{"type":"text","text":"a"},{"type":"text","text":"b"}]`:                                                                             `"content":"a\nb"`,
		`[{"type":"text","text":"what is this"},{"type":"image","image":{"data":"aGk=","media_type":"image/png"}},{"type":"text","text":""}]`: `"content":[{"text":"what is this","type":"text"},{"source":{"data":"aGk=","media_type":"image/png","type":"base64"},"type":"image"},{"text":"","type":"text"}]`,
	} {
		frame, err := turnOf(t, parts)
		if err != nil || !strings.Contains(frame, want) {
			t.Fatalf("%s: %v, %s", parts, err, frame)
		}
	}
	if advertisedFeatures()[protocol.FeatureContentImage].Level != protocol.SupportNative {
		t.Fatal("content.image is not advertised")
	}
}

func TestASubmissionRefusesAPictureThatIsLinkedOfAnotherTypeNotBase64OrOverTheLimits(t *testing.T) {
	picture := func(data, mediaType string) string {
		return `{"type":"image","image":{"data":"` + data + `","media_type":"` + mediaType + `"}}`
	}
	large := strings.Repeat("A", 4<<20)
	for _, testCase := range []struct{ parts, says string }{
		{`[{"type":"image","image":{"url":"https://example.invalid/a.png","media_type":"image/png"}}]`, "inline base64"},
		{`[` + picture("aGk=", "image/tiff") + `]`, "media_type"},
		{`[` + picture("a*k=", "image/png") + `]`, "valid standard base64"},
		{`[` + picture(large+large, "image/png") + `]`, "5 MiB"},
		{`[` + picture(large, "image/png") + `,` + picture(large, "image/png") + `]`, "6 MiB"},
	} {
		_, err := turnOf(t, testCase.parts)
		if !errors.Is(err, base.ErrInvalidSubmission) || !strings.Contains(err.Error(), testCase.says) {
			t.Fatalf("want %s: %v", testCase.says, err)
		}
	}
}

func TestAProvidedToolsContentPartsReachTheModelAsBlocksAndAPictureTheCLICannotTakeAsANote(t *testing.T) {
	for result, want := range map[string]string{
		`[{"type":"text","text":"a chart"},{"type":"image","image":{"data":"aGk=","media_type":"image/png"}}]`: `[{"text":"a chart","type":"text"},{"data":"aGk=","mimeType":"image/png","type":"image"}]`,
		`[{"type":"image","image":{"url":"https://example.invalid/a.png"}}]`:                                   `[{"text":"[image left out: image input requires inline base64 data]","type":"text"}]`,
		`[{"type":"image","image":{"data":"aGk=","media_type":"image/png","alt":1}}]`:                          `[{"text":"[{\"type\":\"image\",\"image\":{\"data\":\"aGk=\",\"media_type\":\"image/png\",\"alt\":1}}]","type":"text"}]`,
		`[{"type":"image","image":{"data":"aGk=","media_type":"image/png","url":""}}]`:                         `[{"text":"[{\"type\":\"image\",\"image\":{\"data\":\"aGk=\",\"media_type\":\"image/png\",\"url\":\"\"}}]","type":"text"}]`,
		`[{"type":"image","image":{"Data":"aGk=","media_type":"image/png"}}]`:                                  `[{"text":"[{\"type\":\"image\",\"image\":{\"Data\":\"aGk=\",\"media_type\":\"image/png\"}}]","type":"text"}]`,
		`[1,2]`: `[{"text":"[1,2]","type":"text"}]`,
		`"hi"`:  `[{"text":"hi","type":"text"}]`,
	} {
		got := string(toolResult(protocol.ActionCallResolveRequest{Result: json.RawMessage(result)}))
		if got != `{"content":`+want+`,"isError":false}` {
			t.Fatalf("%s: %s", result, got)
		}
	}
}
