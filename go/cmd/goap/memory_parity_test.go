package main

import (
	"bufio"
	"encoding/json"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"slices"
	"sort"
	"strings"
	"testing"
	"time"
)

var memoryParityScenarios = map[string][]string{
	"open elections and refusals": {
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i1", "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"], "participant": {"id": "user"}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "capabilities.request", "id": "c1", "payload": {}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o1", "payload": {"session_id": "demo", "tool_sources": [{"id": "att1", "kind": "process", "display_name": "Attached", "protocol": "mcp", "endpoint": "stdio:x", "command": "/bin/x", "environment": ["A=1"]}], "tools": [{"name": "lookup", "description": "Look it up.", "input_schema": {"type": "object"}, "execution_owner": "user", "source": "att1"}]}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o2", "payload": {"session_id": "bad", "tools": [{"name": "Bad-Name", "execution_owner": "user"}]}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o3", "payload": {"session_id": "bad2", "tool_sources": [{"id": "reference-mcp", "kind": "process"}]}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "models.request", "id": "m1", "payload": {"session_id": "demo"}, "session_id": "demo", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "action.tools.list.request", "id": "t1", "payload": {"session_id": "demo"}, "session_id": "demo", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st0", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s1", "payload": {"session_id": "demo", "delivery": "auto", "messages": [{"role": "user", "content": [{"type": "text", "text": "run"}]}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
	},
	"a reopen of a session this process never closed": {
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i1", "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"], "participant": {"id": "user"}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o1", "payload": {"session_id": "ghost", "reopen": true}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o2", "payload": {"session_id": "fresh"}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o3", "payload": {"session_id": "fresh", "reopen": true}}`,
	},
	"compaction runs": {
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i1", "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"], "participant": {"id": "user"}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.compact.request", "id": "k1", "payload": {"session_id": "demo", "focus": "the parser"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.compact.request", "id": "k2", "payload": {"session_id": "demo", "continue": true}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.compact.request", "id": "k3", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.compact.request", "id": "k4", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.compact.request", "id": "k5", "payload": {"session_id": "demo", "delivery": "steer"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
	},
	"threshold compaction": {
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i1", "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"], "participant": {"id": "user"}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o1", "payload": {"session_id": "never", "compaction_policy": {"kind": "off"}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o2", "payload": {"session_id": "share", "compaction_policy": {"kind": "share", "share_percent": 50}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o3", "payload": {"session_id": "demo", "compaction_policy": {"kind": "tokens", "tokens": 1}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s0", "payload": {"session_id": "never", "delivery": "auto", "messages": [{"role": "user", "content": "run"}]}, "session_id": "never"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s1", "payload": {"session_id": "demo", "delivery": "auto", "messages": [{"role": "user", "content": [{"type": "text", "text": "run"}]}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
	},
	"steer refusals": {
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i1", "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"], "participant": {"id": "user"}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s1", "payload": {"session_id": "demo", "delivery": "auto", "messages": [{"role": "user", "content": "run"}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s2", "payload": {"session_id": "demo", "delivery": "steer", "target_run_id": "run-404", "messages": [{"role": "user", "content": "adjust"}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s3", "payload": {"session_id": "demo", "delivery": "steer", "target_run_id": "run-1", "model_id": "reference-model-b", "messages": [{"role": "user", "content": "adjust"}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "q1", "payload": {"session_id": "demo", "delivery": "queue", "messages": [{"role": "user", "content": "later"}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s4", "payload": {"session_id": "demo", "delivery": "steer", "target_run_id": "run-12", "messages": [{"role": "user", "content": "adjust"}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s5", "payload": {"session_id": "elsewhere", "delivery": "steer", "messages": [{"role": "user", "content": "adjust"}]}, "session_id": "elsewhere"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
	},
	"provided tool, queue, gates and cancel": {
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i1", "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"], "participant": {"id": "user"}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o1", "payload": {"session_id": "demo", "tool_sources": [{"id": "att1", "kind": "local", "display_name": "Attached"}], "tools": [{"name": "lookup", "description": "Look it up.", "input_schema": {"type": "object"}, "execution_owner": "user", "source": "att1", "annotations": {"z": 1, "a": {"k": 2.50}}, "features": {"z": {"level": "native"}, "a": {"level": "degraded", "limits": {"b": 1, "a": 2}}}}]}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o2", "payload": {"session_id": "bad", "tools": [{"name": "Bad-Name", "execution_owner": "user"}]}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o3", "payload": {"session_id": "bad2", "tool_sources": [{"id": "reference-mcp", "kind": "local"}]}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o4", "payload": {"session_id": "bad3", "tools": [{"name": "x", "execution_owner": "someone"}]}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "models.request", "id": "m1", "payload": {"session_id": "demo"}, "session_id": "demo", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "action.tools.list.request", "id": "t1", "payload": {"session_id": "demo"}, "session_id": "demo", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "action.tools.list.request", "id": "t2", "payload": {}, "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st0", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o5", "payload": {"session_id": "demo", "tool_sources": [{"id": "att9", "kind": "local", "command": "/bin/sh"}]}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "tc1", "payload": {"session_id": "demo", "delivery": "auto", "tool_choice": null, "messages": [{"role": "user", "content": "run"}]}, "session_id": "demo", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "tc2", "payload": {"session_id": "demo", "delivery": "auto", "tool_choice": {"allowed": [], "disallowed": []}, "messages": [{"role": "user", "content": "run"}]}, "session_id": "demo", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "tc3", "payload": {"session_id": "demo", "delivery": "auto", "tool_choice": {"allowed": null}, "messages": [{"role": "user", "content": "run"}]}, "session_id": "demo", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "tc4", "payload": {"session_id": "demo", "delivery": "auto", "tool_choice": {}, "messages": [{"role": "user", "content": "run"}]}, "session_id": "demo", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "tc5", "payload": {"session_id": "demo", "delivery": "auto", "tool_choice": {"other": []}, "messages": [{"role": "user", "content": "run"}]}, "session_id": "demo", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "tc7", "payload": {"session_id": "demo", "delivery": "auto", "tool_choice": 5, "messages": [{"role": "user", "content": "run"}]}, "session_id": "demo", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s1", "payload": {"session_id": "demo", "delivery": "auto", "messages": [{"role": "user", "content": [{"type": "text", "text": "run"}]}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s2", "payload": {"session_id": "demo", "delivery": "auto", "messages": [{"role": "user", "content": [{"type": "text", "text": "again"}]}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "action.call.resolve.request", "id": "rc0", "payload": {"session_id": "demo", "run_id": "run-1", "tool_call_id": "tool-call-4", "requested_by": "reference.memory", "responded_by": "intruder", "interaction_id": "call-5", "started": {}}, "session_id": "demo", "run_id": "run-1", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "action.call.resolve.request", "id": "rc1", "payload": {"session_id": "demo", "run_id": "run-1", "tool_call_id": "tool-call-4", "requested_by": "reference.memory", "responded_by": "user", "interaction_id": "call-5", "started": {}}, "session_id": "demo", "run_id": "run-1", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "action.call.resolve.request", "id": "rc2", "payload": {"session_id": "demo", "run_id": "run-1", "tool_call_id": "tool-call-4", "requested_by": "reference.memory", "responded_by": "user", "interaction_id": "call-5", "started": {}}, "session_id": "demo", "run_id": "run-1", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st2", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "action.call.resolve.request", "id": "rc3", "payload": {"session_id": "demo", "run_id": "run-1", "tool_call_id": "tool-call-4", "requested_by": "reference.memory", "responded_by": "user", "interaction_id": "call-5", "result": "found"}, "session_id": "demo", "run_id": "run-1", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "action.call.resolve.request", "id": "rc4", "payload": {"session_id": "demo", "run_id": "run-1", "tool_call_id": "tool-call-4", "requested_by": "reference.memory", "responded_by": "user", "interaction_id": "call-5", "result": {"hits": 2}}, "session_id": "demo", "run_id": "run-1", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "user.input.resolve.request", "id": "ui1", "payload": {"interaction_id": "input-3", "session_id": "demo", "run_id": "run-1", "requested_by": "reference.memory", "responded_by": "user", "answers": [{"question_id": "choice", "selected_option_ids": ["yes"]}]}, "session_id": "demo", "run_id": "run-1"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st3", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "run.cancel.request", "id": "c9", "payload": {"session_id": "demo", "run_id": "run-6"}, "session_id": "demo", "run_id": "run-6"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "action.call.resolve.request", "id": "rc9", "payload": {"session_id": "demo", "run_id": "run-6", "tool_call_id": "tool-call-9", "requested_by": "reference.memory", "responded_by": "user", "interaction_id": "call-10", "started": {}}, "session_id": "demo", "run_id": "run-6", "capability_revision": "reference-memory-v18"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o6", "payload": {"session_id": "demo", "tools": [{"name": "t1", "input_schema": {"type": "object"}, "execution_owner": "user"}, {"name": "t2", "input_schema": {"type": "object"}, "execution_owner": "user"}, {"name": "t3", "input_schema": {"type": "object"}, "execution_owner": "user"}, {"name": "t4", "input_schema": {"type": "object"}, "execution_owner": "user"}, {"name": "t5", "input_schema": {"type": "object"}, "execution_owner": "user"}, {"name": "t6", "input_schema": {"type": "object"}, "execution_owner": "user"}, {"name": "t7", "input_schema": {"type": "object"}, "execution_owner": "user"}, {"name": "t8", "input_schema": {"type": "object"}, "execution_owner": "user"}, {"name": "t9", "input_schema": {"type": "object"}, "execution_owner": "user"}]}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st4", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
	},
	"live settings update and its refusals": {
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i1", "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"], "participant": {"id": "user"}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o1", "payload": {"session_id": "demo", "compaction_policy": {"kind": "off"}}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.settings.update.request", "id": "u1", "payload": {"session_id": "demo", "compaction_policy": {"kind": "share", "share_percent": 50}}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.settings.update.request", "id": "u2", "payload": {"session_id": "demo", "reasoning_level": "high", "compaction_policy": {"kind": "off"}}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.settings.update.request", "id": "u3", "payload": {"session_id": "demo", "compaction_policy": {"kind": "tokens", "tokens": 0}}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
	},
	"overflow compaction under an off policy": {
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i1", "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"], "participant": {"id": "user"}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o1", "payload": {"session_id": "demo", "compaction_policy": {"kind": "off"}}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s1", "payload": {"session_id": "demo", "delivery": "auto", "messages": [{"role": "user", "content": "abcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcd"}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
	},
	"steer admission, settlement and drop": {
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i1", "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"], "participant": {"id": "user"}}}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.open.request", "id": "o1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s1", "payload": {"session_id": "demo", "delivery": "auto", "messages": [{"role": "user", "content": "run"}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s2", "payload": {"session_id": "demo", "delivery": "steer", "target_run_id": "run-1", "messages": [{"role": "user", "content": "adjust"}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st1", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "action.permission.resolve.request", "id": "r1", "payload": {"interaction_id": "permission-2", "requested_by": "reference.memory", "responded_by": "user", "session_id": "demo", "run_id": "run-1", "choice_id": "approve", "granted": true}, "session_id": "demo", "run_id": "run-1"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.message.submit.request", "id": "s3", "payload": {"session_id": "demo", "delivery": "steer", "messages": [{"role": "user", "content": "more"}]}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st2", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "user.input.resolve.request", "id": "r2", "payload": {"interaction_id": "input-3", "requested_by": "reference.memory", "responded_by": "user", "session_id": "demo", "run_id": "run-1", "answers": [{"question_id": "choice", "selected_option_ids": ["yes"]}]}, "session_id": "demo", "run_id": "run-1"}`,
		`{"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core", "type": "session.state.request", "id": "st3", "payload": {"session_id": "demo"}, "session_id": "demo"}`,
	},
}

func TestMemoryBackendMatchesOapx(t *testing.T) {
	oapx := os.Getenv("OAP_OAPX_BIN")
	if oapx == "" {
		t.Skip("set OAP_OAPX_BIN to an oapx binary to compare its memory backend with goap's")
	}
	if !filepath.IsAbs(oapx) {
		t.Fatalf("OAP_OAPX_BIN must be absolute, got %q", oapx)
	}
	goap := oapBinary(t)
	for name, lines := range memoryParityScenarios {
		t.Run(name, func(t *testing.T) {
			want := normalizedExchange(t, exec.Command(goap, "serve", "agent"), memoryRequestsAt(lines, goMemoryRevision))
			got := normalizedExchange(t, exec.Command(oapx, oxapServeConfig(t, memoryRegistry, map[string]any{"stdio": "raw", "adapter": "memory"})...), lines)
			want, got = stagedMemoryParity(t, want, got, zigRawMemoryRevision)
			sort.Strings(want)
			sort.Strings(got)
			if strings.Join(want, "\n") != strings.Join(got, "\n") {
				t.Fatalf("oapx diverges from goap\n--- goap\n%s\n--- oapx\n%s", strings.Join(want, "\n"), strings.Join(got, "\n"))
			}
		})
	}
}

const (
	zigMemoryRevision    = "reference-memory-v20"
	zigRawMemoryRevision = "reference-memory-v18"
	rustMemoryRevision   = goMemoryRevision
	goMemoryRevision     = "reference-memory-v19"
)

func memoryRequestsAt(lines []string, revision string) []string {
	requests := slices.Clone(lines)
	for i, line := range requests {
		requests[i] = strings.ReplaceAll(line, `"capability_revision": "`+zigRawMemoryRevision+`"`, `"capability_revision": "`+revision+`"`)
	}
	return requests
}

func stagedMemoryParity(t *testing.T, goFrames, peerFrames []string, peerRevision string) ([]string, []string) {
	t.Helper()
	align := func(lines []string, revision string) []string {
		aligned := make([]string, 0, len(lines))
		for _, line := range lines {
			var frame map[string]any
			if err := json.Unmarshal([]byte(line), &frame); err != nil {
				t.Fatal(err)
			}
			if frame["type"] == "capabilities.response" {
				payload, _ := frame["payload"].(map[string]any)
				assertMemoryDescriptor(t, frame, payload, revision, peerRevision == zigRawMemoryRevision, false)
			} else if _, hasRevision := frame["capability_revision"]; hasRevision {
				assertMemoryRevision(t, frame, revision, peerRevision == zigRawMemoryRevision)
			}
			encoded, err := json.Marshal(frame)
			if err != nil {
				t.Fatal(err)
			}
			aligned = append(aligned, string(encoded))
		}
		return aligned
	}
	return align(goFrames, goMemoryRevision), align(peerFrames, peerRevision)
}

func assertMemoryRevision(t *testing.T, frame map[string]any, revision string, compareZig bool) {
	t.Helper()
	if actual := frame["capability_revision"]; actual != revision {
		t.Fatalf("expected memory revision %s, got %v", revision, actual)
	}
	if compareZig {
		frame["capability_revision"] = zigMemoryRevision
	}
}

func assertMemoryDescriptor(t *testing.T, frame, descriptor map[string]any, revision string, compareZig, hub bool) {
	t.Helper()
	assertMemoryRevision(t, frame, revision, compareZig)
	features, ok := descriptor["features"].(map[string]any)
	if !ok {
		t.Fatalf("memory descriptor has no features: %v", descriptor)
	}
	skillFeatures := map[string]map[string]any{
		"skills.list":         {"level": "emulated", "reason": "the reference adapter lists two scripted skills"},
		"run.skill_selection": {"level": "emulated", "scope": "run", "reason": "the policy disables scripted skills until the run settles"},
	}
	for key, want := range skillFeatures {
		value, found := features[key]
		if hub && revision == zigMemoryRevision {
			if !found || !reflect.DeepEqual(value, want) {
				t.Fatalf("expected Zig hub %s at %s to be %v, got %v", key, revision, want, value)
			}
			delete(features, key)
		} else if found {
			t.Fatalf("unexpected staged %s in memory wire descriptor at %s: %v", key, revision, value)
		}
	}
	selection, _ := features["run.tool_selection"].(map[string]any)
	constraints, _ := selection["constraints"].(map[string]any)
	unexcludable, found := constraints["unexcludable"]
	switch {
	case revision == goMemoryRevision:
		if !found || !reflect.DeepEqual(unexcludable, []any{"scripted_tool"}) {
			t.Fatalf("expected memory at %s to disclose scripted_tool as unexcludable, got %v", revision, unexcludable)
		}
		if compareZig {
			delete(constraints, "unexcludable")
			if len(constraints) == 0 {
				delete(selection, "constraints")
			}
		}
	case found:
		t.Fatalf("peer memory now discloses unexcludable tools; remove the staged allowance: %v", unexcludable)
	}
}

func alignMemoryHub(t *testing.T, node any, revision string, compareZig bool) {
	t.Helper()
	switch value := node.(type) {
	case map[string]any:
		capabilities, _ := value["capabilities"].(map[string]any)
		payload, _ := value["payload"].(map[string]any)
		endpoint, _ := payload["endpoint"].(map[string]any)
		switch {
		case value["name"] == "memory" && capabilities != nil:
			assertMemoryDescriptor(t, value, capabilities, revision, compareZig, true)
		case value["type"] == "capabilities.response" && endpoint["adapter"] == "process-memory-script":
			assertMemoryDescriptor(t, value, payload, revision, compareZig, true)
		case value["capability_revision"] == goMemoryRevision || value["capability_revision"] == zigMemoryRevision:
			assertMemoryRevision(t, value, revision, compareZig)
		}
		for _, child := range value {
			alignMemoryHub(t, child, revision, compareZig)
		}
	case []any:
		for _, child := range value {
			alignMemoryHub(t, child, revision, compareZig)
		}
	}
}

func normalizedExchange(t *testing.T, cmd *exec.Cmd, lines []string) []string {
	t.Helper()
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	work := t.TempDir()
	cmd.Dir = work
	cmd.Env = []string{"PATH=" + os.Getenv("PATH"), "HOME=" + work, "TMPDIR=" + work, "NODE_ENV=test", "OXAP_KEYCHAIN_SERVICE=" + work}
	cmd.Stderr = io.Discard
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	received := make(chan string, 256)
	go func() {
		scanner := bufio.NewScanner(stdout)
		scanner.Buffer(make([]byte, 1<<20), 1<<20)
		for scanner.Scan() {
			received <- scanner.Text()
		}
		close(received)
	}()
	for _, line := range lines {
		if _, err := io.WriteString(stdin, line+"\n"); err != nil {
			t.Fatal(err)
		}
	}
	var out []string
	quiet := time.NewTimer(time.Second)
	for waiting := true; waiting; {
		select {
		case line, ok := <-received:
			if !ok {
				waiting = false
				break
			}
			out = append(out, normalizedLine(t, line))
			quiet.Reset(500 * time.Millisecond)
		case <-quiet.C:
			waiting = false
		}
	}
	stdin.Close()
	_ = cmd.Wait()
	sort.Strings(out)
	return out
}
