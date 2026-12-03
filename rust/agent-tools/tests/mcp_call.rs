#![cfg(unix)]

use std::path::PathBuf;

use oxap_provider::{ContentPart, TextPart, ToolCall};
use oxap_tools::mcp::bridge::Bridge;
use oxap_tools::mcp::Error;
use serde_json::{json, Value};

fn python() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH is set");
    std::env::split_paths(&path)
        .map(|dir| dir.join("python3"))
        .find(|candidate| candidate.is_file())
        .expect("the fake MCP server needs python3 on PATH")
}

fn answering(reply: Value) -> Bridge {
    let script = format!(
        "import json,sys
def send(m): sys.stdout.write(json.dumps(m)+'\\n'); sys.stdout.flush()
reply=json.loads({:?})
for line in sys.stdin:
 m=json.loads(line)
 if m.get('method')=='initialize': send({{'jsonrpc':'2.0','id':m['id'],'result':{{}}}})
 elif m.get('method')=='tools/list': send({{'jsonrpc':'2.0','id':m['id'],'result':{{'tools':[{{'name':'echo-it'}}]}}}})
 elif m.get('method')=='tools/call':
  if reply is None: send({{'jsonrpc':'2.0','id':m['id'],'result':{{'content':[{{'type':'text','text':line}}]}}}})
  else: send(dict(reply, jsonrpc='2.0', id=m['id']))
",
        reply.to_string()
    );
    let mut bridge = Bridge::default();
    let config = json!([{"name": "srv", "command": python(), "args": ["-u", "-c", script]}]);
    bridge.load_config_json(&config.to_string()).unwrap();
    bridge.discover().unwrap();
    bridge
}

fn call(arguments: &str) -> ToolCall {
    ToolCall {
        id: "call_1".into(),
        name: "mcp_srv_echo_it".into(),
        arguments: arguments.into(),
        thought_signature: None,
    }
}

fn text(result: &oxap_provider::ToolResult) -> &str {
    match result.parts.as_slice() {
        [ContentPart::Text(TextPart { text })] => text,
        other => panic!("expected one text part, got {other:?}"),
    }
}

#[test]
fn a_call_reaches_the_server_by_its_mcp_name_with_compact_arguments() {
    let mut bridge = answering(Value::Null);
    let result = bridge
        .call(&call("{\n  \"path\": \"a b\",\n  \"n\": 1\n}"), &|| false)
        .unwrap();
    assert_eq!(result.tool_call_id, "call_1");
    assert_eq!(result.tool_name, "mcp_srv_echo_it");
    assert!(!result.is_error);
    let sent = text(&result);
    assert!(!sent.trim_end().contains('\n'), "{sent}");
    let sent: Value = serde_json::from_str(sent).unwrap();
    assert_eq!(sent["method"], "tools/call");
    assert_eq!(
        sent["params"],
        json!({"name": "echo-it", "arguments": {"path": "a b", "n": 1}})
    );
}

#[test]
fn content_items_are_joined_by_lines_with_non_text_marked() {
    let mut bridge = answering(json!({"result": {"content": [
        {"type": "text", "text": "first"},
        {"type": "image", "data": "AAAA", "mimeType": "image/png"},
        {"type": "text"},
        {"type": "text", "text": "last"},
    ]}}));
    let result = bridge.call(&call("{}"), &|| false).unwrap();
    assert_eq!(text(&result), "first\n[non-text MCP content]\n\nlast");
}

#[test]
fn a_result_without_text_falls_back_to_structured_content_then_the_whole_result() {
    let mut structured = answering(json!({"result": {"structuredContent": {"answer": 42}}}));
    let result = structured.call(&call("{}"), &|| false).unwrap();
    assert_eq!(text(&result), r#"{"answer":42}"#);
    let mut bare = answering(json!({"result": {"content": []}}));
    let result = bare.call(&call("{}"), &|| false).unwrap();
    assert_eq!(text(&result), r#"{"content":[]}"#);
}

#[test]
fn is_error_marks_the_result_as_an_error() {
    let mut bridge = answering(json!({"result": {
        "content": [{"type": "text", "text": "no such file"}],
        "isError": true,
    }}));
    let result = bridge.call(&call("{}"), &|| false).unwrap();
    assert!(result.is_error);
    assert_eq!(text(&result), "no such file");
}

#[test]
fn a_json_rpc_error_reaches_the_model_as_an_error_result_carrying_its_message() {
    let mut bridge = answering(json!({"error": {"code": -32000, "message": "server exploded"}}));
    let result = bridge.call(&call("{}"), &|| false).unwrap();
    assert!(result.is_error);
    assert_eq!(text(&result), "server exploded");
}

#[test]
fn a_json_rpc_error_without_a_message_fails_the_call() {
    let mut bridge = answering(json!({"error": {"code": -32000, "message": ""}}));
    let failure = bridge.call(&call("{}"), &|| false).unwrap_err();
    assert!(matches!(failure, Error::ServerError), "{failure:?}");
}

#[test]
fn a_result_that_is_not_an_object_fails_the_call() {
    let mut bridge = answering(json!({"result": "done"}));
    let failure = bridge.call(&call("{}"), &|| false).unwrap_err();
    assert!(matches!(failure, Error::InvalidResponse), "{failure:?}");
}

#[test]
fn arguments_that_are_not_json_fail_the_call() {
    let mut bridge = answering(Value::Null);
    let failure = bridge.call(&call("{oops"), &|| false).unwrap_err();
    assert!(matches!(failure, Error::InvalidArguments), "{failure:?}");
}

#[test]
fn a_name_no_server_offered_fails_the_call() {
    let mut bridge = answering(Value::Null);
    let mut unknown = call("{}");
    unknown.name = "mcp_srv_other".into();
    let failure = bridge.call(&unknown, &|| false).unwrap_err();
    assert!(matches!(failure, Error::UnknownTool), "{failure:?}");
}

#[test]
fn a_cancelled_call_returns_cancelled() {
    let mut bridge = answering(Value::Null);
    let failure = bridge.call(&call("{}"), &|| true).unwrap_err();
    assert!(matches!(failure, Error::Cancelled), "{failure:?}");
}
