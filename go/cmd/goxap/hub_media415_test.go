package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"testing"
	"time"
)

var mediaSyntheticID = regexp.MustCompile(`^oxap-(error|request)-(\d+)$`)

func TestHubAddrRefusesABodyWhoseMediaTypeIsNotJSONAndNothingElseIsWrong(t *testing.T) {
	address, stop, cancel := startHubAddr(t)
	defer cancel()
	defer stop()

	cases := []struct {
		name   string
		route  string
		ctype  string
		body   string
		refuse bool
	}{
		{name: "text/plain with a body", route: "POST /adapters/a/sessions", ctype: "text/plain", body: "xx", refuse: true},
		{name: "application/json with a body", route: "POST /adapters/a/sessions", ctype: "application/json", body: "{}", refuse: false},
		{name: "application/json with a charset parameter", route: "POST /adapters/a/sessions", ctype: "application/json; charset=utf-8", body: "{}", refuse: false},
		{name: "text/plain with an empty body on a route that reads one", route: "POST /adapters/a/sessions", ctype: "text/plain", body: "", refuse: true},
		{name: "text/plain on a route that reads no body", route: "GET /adapters", ctype: "text/plain", body: "", refuse: false},
		{name: "application/json with a parameter that has no equals", route: "POST /adapters/a/sessions", ctype: "application/json; charset", body: "{}", refuse: true},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			conn, err := net.DialTimeout("tcp", address, 10*time.Second)
			if err != nil {
				t.Fatalf("dial the hub: %v", err)
			}
			defer conn.Close()
			_ = conn.SetDeadline(time.Now().Add(60 * time.Second))

			head := c.route + " HTTP/1.1\r\nHost: 127.0.0.1:1\r\nContent-Type: " + c.ctype +
				"\r\nContent-Length: " + strconv.Itoa(len(c.body)) + "\r\n\r\n" + c.body
			if _, err := io.WriteString(conn, head); err != nil {
				t.Fatalf("write the head: %v", err)
			}
			answer, readErr := http.ReadResponse(bufio.NewReader(conn), nil)
			if readErr != nil {
				t.Fatalf("read the answer: %v", readErr)
			}
			body, readErr := io.ReadAll(answer.Body)
			_ = answer.Body.Close()
			if readErr != nil {
				t.Fatalf("read the whole answer: %v", readErr)
			}
			if !c.refuse {
				if answer.StatusCode == http.StatusUnsupportedMediaType {
					t.Fatalf("%s was refused 415, but the draft admits application/json and gates only a route that reads a body: %s", c.name, body)
				}
				t.Logf("%s: not media-refused, answered %d, %d-byte body", c.name, answer.StatusCode, len(body))
				return
			}
			if answer.StatusCode != http.StatusUnsupportedMediaType {
				t.Fatalf("%s answered %d, want 415; the answer was %s", c.name, answer.StatusCode, body)
			}
			if answer.ContentLength <= 0 || int64(len(body)) != answer.ContentLength {
				t.Fatalf("the answer was %d bytes and Content-Length said %d", len(body), answer.ContentLength)
			}
			var envelope struct {
				Type     string `json:"type"`
				Protocol string `json:"protocol"`
				Version  string `json:"version"`
				Profile  string `json:"profile"`
				ID       string `json:"id"`
				InReply  string `json:"in_reply_to"`
				Payload  struct {
					Error struct {
						Code string `json:"code"`
					} `json:"error"`
				} `json:"payload"`
			}
			if err := json.Unmarshal(body, &envelope); err != nil {
				t.Fatalf("the answer is not parseable JSON (%v): %s", err, body)
			}
			if envelope.Type != "error.response" || envelope.Payload.Error.Code != "unsupported_media_type" {
				t.Fatalf("%s was refused %s / %s, want 415 error.response / unsupported_media_type", c.name, envelope.Type, envelope.Payload.Error.Code)
			}
			if envelope.Protocol != "oxap" || envelope.Version != "0.2" || envelope.Profile != "oxap.agent-control-core" {
				t.Fatalf("the answer was %s %s %s, want oxap 0.2 oxap.agent-control-core", envelope.Protocol, envelope.Version, envelope.Profile)
			}
			got := mediaSyntheticID.FindStringSubmatch(envelope.ID)
			want := mediaSyntheticID.FindStringSubmatch(envelope.InReply)
			if got == nil || want == nil || got[1] != "error" || want[1] != "request" || got[2] != want[2] {
				t.Fatalf("the answer was correlated as %q replying to %q, want oxap-error-N replying to oxap-request-N for the same N", envelope.ID, envelope.InReply)
			}
			if !strings.Contains(string(body), "text/plain") {
				t.Logf("the answer does not echo the media type, which is expected: %s", body)
			}
			t.Logf("%s: refused 415 unsupported_media_type, correlated as %s replying to %s, %d-byte envelope", c.name, envelope.ID, envelope.InReply, len(body))
		})
	}
}

func TestHubAddrAnswersAComplete415WhenTheBodyOutrunsItsDrain(t *testing.T) {
	address, stop, cancel := startHubAddr(t)
	defer cancel()
	defer stop()

	for _, declared := range []int{1<<20 + 4096, 4 << 20, 16 << 20} {
		t.Run(strconv.Itoa(declared), func(t *testing.T) {
			conn, err := net.DialTimeout("tcp", address, 10*time.Second)
			if err != nil {
				t.Fatalf("dial the hub: %v", err)
			}
			defer conn.Close()
			_ = conn.SetDeadline(time.Now().Add(90 * time.Second))

			head := fmt.Sprintf("POST /adapters/a/sessions HTTP/1.1\r\nHost: 127.0.0.1:1\r\nContent-Type: text/plain\r\nContent-Length: %d\r\n\r\n", declared)
			if _, err := io.WriteString(conn, head); err != nil {
				t.Fatalf("write the head: %v", err)
			}
			_ = conn.SetWriteDeadline(time.Now().Add(30 * time.Second))
			written, err := writeBody(conn, declared)
			if written < minTransferred {
				t.Fatalf("wrote only %d of %d bytes, under the %d drain cap, so this case does not exercise it: %v", written, declared, minTransferred, err)
			}
			_ = conn.SetDeadline(time.Now().Add(30 * time.Second))

			answer, err := http.ReadResponse(bufio.NewReader(conn), nil)
			if err != nil {
				t.Fatalf("read the answer after writing %d of %d bytes: %v", written, declared, err)
			}
			body, err := io.ReadAll(answer.Body)
			_ = answer.Body.Close()
			if err != nil {
				t.Fatalf("read the whole refusal after writing %d of %d bytes: %v", written, declared, err)
			}
			if answer.StatusCode != http.StatusUnsupportedMediaType {
				t.Fatalf("a text/plain body of %d bytes answered %d, want 415: %s", declared, answer.StatusCode, body)
			}
			if answer.ContentLength <= 0 || int64(len(body)) != answer.ContentLength {
				t.Fatalf("the body was %d bytes and Content-Length said %d", len(body), answer.ContentLength)
			}
			var envelope struct {
				Type    string `json:"type"`
				Payload struct {
					Error struct {
						Code string `json:"code"`
					} `json:"error"`
				} `json:"payload"`
			}
			if err := json.Unmarshal(body, &envelope); err != nil {
				t.Fatalf("the refusal is not parseable JSON (%v): %s", err, body)
			}
			if envelope.Type != "error.response" || envelope.Payload.Error.Code != "unsupported_media_type" {
				t.Fatalf("the refusal was %s / %s, want error.response / unsupported_media_type", envelope.Type, envelope.Payload.Error.Code)
			}
			t.Logf("declared %d, wrote %d, answered 415 with a %d-byte body", declared, written, len(body))
		})
	}
}
