package main

import (
	"encoding/json"
	"fmt"
	"strings"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
)

func user(offset uint64, text string) adapter.TranscriptItem {
	return adapter.TranscriptItem{Offset: offset, AtMS: 1000, Message: &protocol.Message{Role: protocol.RoleUser, Content: protocol.TextContent(text)}}
}

func main() {
	huge := []byte(strings.Repeat("y", protocol.TranscriptPageBytes+2))
	copy(huge[protocol.TranscriptPageBytes/2-1:], "é")
	items := []adapter.TranscriptItem{user(0, "one"), user(40, "two"), {Offset: 80, Compaction: "kept"}, user(80, "same line"), user(120, string(huge))}
	cursor := ""
	for range 4 {
		page, err := adapter.TranscriptPage(adapter.TranscriptRequest{NativeID: "s1", Limit: 2, Cursor: cursor}, items)
		if err != nil {
			panic(err)
		}
		encoded, _ := json.Marshal(page)
		fmt.Println(string(encoded))
		cursor = page.NextCursor
	}
	gap, _ := adapter.TranscriptPage(adapter.TranscriptRequest{NativeID: "s1", Limit: 2, Cursor: cursor}, items[4:])
	encoded, _ := json.Marshal(gap)
	fmt.Println(string(encoded))
}
