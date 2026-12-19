package claude

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/claude/internal/native"
	"github.com/lsm/oxap/go/protocol"
)

const (
	maxEncodedImage  = 5 << 20
	maxEncodedImages = 6 << 20
)

type imageRefusal string

func (r imageRefusal) Error() string {
	return fmt.Sprintf("%v: %s", base.ErrInvalidSubmission, string(r))
}

func (r imageRefusal) Unwrap() error { return base.ErrInvalidSubmission }

func inlineImage(image *protocol.ImageContent, total *int) (*native.ImageSource, error) {
	refuse := func(detail string) (*native.ImageSource, error) {
		return nil, imageRefusal(detail)
	}
	if image == nil {
		return refuse("image input requires inline base64 data")
	}
	if image.URL != "" || image.Data == "" {
		return refuse("image input requires inline base64 data")
	}
	switch image.MediaType {
	case "image/png", "image/jpeg", "image/gif", "image/webp":
	default:
		return refuse("inline images require PNG, JPEG, GIF or WebP media_type")
	}
	switch data := image.Data; {
	case len(data) > maxEncodedImage:
		return refuse("an inline image exceeds 5 MiB of base64")
	case len(data) > maxEncodedImages-*total:
		return refuse("inline images exceed 6 MiB of base64 per submission")
	case strings.ContainsAny(data, "\r\n"):
		return refuse("image input requires valid standard base64")
	}
	if _, err := base64.StdEncoding.Strict().DecodeString(image.Data); err != nil {
		return refuse("image input requires valid standard base64")
	}
	*total += len(image.Data)
	return &native.ImageSource{Type: "base64", MediaType: image.MediaType, Data: image.Data}, nil
}

type mcpBlock struct {
	Data     string  `json:"data,omitempty"`
	MimeType string  `json:"mimeType,omitempty"`
	Text     *string `json:"text,omitempty"`
	Type     string  `json:"type"`
}

func textResult(text string) []mcpBlock { return []mcpBlock{{Type: "text", Text: &text}} }

func contentResult(result json.RawMessage) ([]mcpBlock, bool) {
	var parts []map[string]json.RawMessage
	if json.Unmarshal(result, &parts) != nil || len(parts) == 0 {
		return nil, false
	}
	blocks := make([]mcpBlock, 0, len(parts))
	encoded := 0
	for _, part := range parts {
		var kind string
		if len(part) != 2 || json.Unmarshal(part["type"], &kind) != nil {
			return nil, false
		}
		switch kind {
		case "text":
			var text *string
			if json.Unmarshal(part["text"], &text) != nil || text == nil {
				return nil, false
			}
			blocks = append(blocks, textResult(*text)...)
		case "image":
			image, ok := resultImage(part["image"])
			if !ok {
				return nil, false
			}
			blocks = append(blocks, imageResult(image, &encoded))
		default:
			return nil, false
		}
	}
	return blocks, true
}

func resultImage(raw json.RawMessage) (*protocol.ImageContent, bool) {
	var source map[string]json.RawMessage
	if json.Unmarshal(raw, &source) != nil {
		return nil, false
	}
	filled := func(key string, into *string) bool {
		return json.Unmarshal(source[key], into) == nil && *into != ""
	}
	var image protocol.ImageContent
	switch len(source) {
	case 1:
		return &image, filled("url", &image.URL)
	case 2:
		return &image, filled("data", &image.Data) && filled("media_type", &image.MediaType)
	}
	return nil, false
}

func imageResult(image *protocol.ImageContent, encoded *int) mcpBlock {
	source, err := inlineImage(image, encoded)
	var refused imageRefusal
	if errors.As(err, &refused) {
		return textResult("[image left out: " + string(refused) + "]")[0]
	}
	return mcpBlock{Type: "image", Data: source.Data, MimeType: source.MediaType}
}
