#![cfg(unix)]

use std::path::PathBuf;

use oxap_tools::mcp::bridge::Bridge;
use oxap_tools::mcp::Error;
use oxap_tools::permission::Operation;
use serde_json::{json, Value};

const PRELUDE: &str = "import json,sys
def send(m): sys.stdout.write(json.dumps(m)+'\\n'); sys.stdout.flush()
def answer(m, r): send({'jsonrpc':'2.0','id':m['id'],'result':r})
";

fn python() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH is set");
    std::env::split_paths(&path)
        .map(|dir| dir.join("python3"))
        .find(|candidate| candidate.is_file())
        .expect("the fake MCP server needs python3 on PATH")
}

fn bridge(name: &str, body: &str) -> Bridge {
    let mut bridge = Bridge::default();
    let config = json!([{
        "name": name,
        "command": python(),
        "args": ["-u", "-c", format!("{PRELUDE}{body}")],
    }]);
    bridge.load_config_json(&config.to_string()).unwrap();
    bridge
}

fn listing(tools: Value) -> String {
    format!(
        "for line in sys.stdin:
 m=json.loads(line)
 if m.get('method')=='initialize': answer(m, {{'protocolVersion':'2024-11-05','capabilities':{{}}}})
 elif m.get('method')=='tools/list': answer(m, {{'tools':json.loads({:?})}})
",
        tools.to_string()
    )
}

#[test]
fn a_config_lists_servers_as_an_array_or_under_mcp_servers() {
    let mut bridge = Bridge::default();
    bridge
        .load_config_json(r#"{"mcp_servers":[{"name":"mock","command":"python3","args":["server.py"],"env":{"A":"B"}}]}"#)
        .unwrap();
    bridge
        .load_config_json(r#"[{"name":"second","command":"node"}]"#)
        .unwrap();
    bridge.load_config_json(r#"{"other":true}"#).unwrap();
    let servers: Vec<_> = bridge.servers().collect();
    assert_eq!(servers.len(), 2);
    assert_eq!(servers[0].name, "mock");
    assert_eq!(servers[0].command, "python3");
    assert_eq!(servers[0].args, ["server.py"]);
    assert_eq!(servers[0].env, [("A".to_string(), "B".to_string())]);
    assert_eq!(servers[1].name, "second");
    assert!(servers[1].args.is_empty());
}

#[test]
fn a_server_reached_over_http_is_refused_until_the_http_transport_exists() {
    let mut bridge = Bridge::default();
    for config in [
        r#"[{"name":"remote","command":"python3","endpoint":"http://127.0.0.1:9/mcp"}]"#,
        r#"[{"name":"remote","endpoint":"http://127.0.0.1:9/mcp"}]"#,
        r#"[{"name":"local","command":"python3"},{"name":"remote","endpoint":"http://127.0.0.1:9/mcp"}]"#,
    ] {
        let failure = bridge.load_config_json(config).unwrap_err();
        assert!(
            matches!(failure, Error::InvalidConfig),
            "{config}: {failure:?}"
        );
    }
    assert_eq!(bridge.servers().count(), 0);
}

#[test]
fn a_malformed_config_is_refused_whole() {
    let mut bridge = Bridge::default();
    for config in [
        r#"[{"name":"first","command":"mock"},{"name":"bad","command":"mock","args":[1]}]"#,
        r#"[{"name":"mock","command":"mock","env":{"A":1}}]"#,
        r#"[{"name":"mock"}]"#,
        r#"[{"command":"mock"}]"#,
        r#"[1]"#,
        r#"{"mcp_servers":{}}"#,
        r#"7"#,
        r#"not json"#,
    ] {
        let failure = bridge.load_config_json(config).unwrap_err();
        assert!(
            matches!(failure, Error::InvalidConfig),
            "{config}: {failure:?}"
        );
    }
    assert_eq!(bridge.servers().count(), 0);
}

#[test]
fn discovery_initializes_each_server_and_follows_tools_list_cursors() {
    let mut bridge = bridge(
        "fs",
        "initialized=False
for line in sys.stdin:
 m=json.loads(line)
 if m.get('method')=='initialize': answer(m, {'protocolVersion':'2024-11-05','capabilities':{},'asked':m['params']})
 elif m.get('method')=='notifications/initialized': initialized=True
 elif m.get('method')=='tools/list' and not initialized: send({'jsonrpc':'2.0','id':m['id'],'error':{'code':-1,'message':'not initialized'}})
 elif m.get('method')=='tools/list' and m['params'].get('cursor') is None:
  answer(m, {'tools':[{'name':'read-file','description':'Read a file','inputSchema':{'type':'object','properties':{'path':{'type':'string'}}}}],'nextCursor':'page2'})
 elif m.get('method')=='tools/list' and m['params'].get('cursor')=='page2':
  answer(m, {'tools':[{'name':'stat'}]})
",
    );
    bridge.discover().unwrap();
    let tools = bridge.tools();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].server, 0);
    assert_eq!(tools[0].mcp_name, "read-file");
    assert_eq!(tools[0].label, "fs: read-file (mcp)");
    assert_eq!(tools[0].definition.name, "mcp_fs_read_file");
    assert_eq!(
        tools[0].definition.description,
        "MCP tool from fs: Read a file"
    );
    assert_eq!(tools[0].short_description, "Read a file (mcp)");
    assert_eq!(
        tools[0].definition.parameters,
        json!({"type": "object", "properties": {"path": {"type": "string"}}})
    );
    assert_eq!(tools[1].mcp_name, "stat");
    assert_eq!(tools[1].definition.name, "mcp_fs_stat");
    assert_eq!(
        tools[1].definition.description,
        "MCP tool from fs: MCP tool"
    );
    assert_eq!(tools[1].definition.parameters, json!({"type": "object"}));
    assert_eq!(bridge.source_for_tool("mcp_fs_stat"), Some("fs"));
    assert_eq!(bridge.source_for_tool("stat"), None);
}

#[test]
fn discovery_sends_the_client_info_zig_sends() {
    let mut bridge = bridge(
        "probe",
        "for line in sys.stdin:
 m=json.loads(line)
 if m.get('method')=='initialize': asked=m['params']; answer(m, {})
 elif m.get('method')=='tools/list': answer(m, {'tools':[{'name':'asked','description':json.dumps(asked)}]})
",
    );
    bridge.discover().unwrap();
    let description = &bridge.tools()[0].short_description;
    let asked: Value = serde_json::from_str(description.strip_suffix(" (mcp)").unwrap()).unwrap();
    assert_eq!(asked["protocolVersion"], "2024-11-05");
    assert_eq!(asked["capabilities"], json!({}));
    assert_eq!(asked["clientInfo"]["name"], "makai");
    assert!(asked["clientInfo"]["version"].is_string());
}

#[test]
fn an_mcp_tools_permission_tier_comes_only_from_its_declared_destructive_hint() {
    let mut bridge = bridge(
        "db",
        &listing(json!([
            {"name": "delete-row", "description": "Deletes and writes rows"},
            {"name": "lookup", "annotations": {"destructiveHint": true}},
            {"name": "legacy", "destructiveHint": true},
            {"name": "remove", "annotations": {"destructiveHint": false}},
        ])),
    );
    bridge.discover().unwrap();
    let operations: Vec<_> = bridge.tools().iter().map(|tool| tool.operation).collect();
    assert_eq!(
        operations,
        [
            Operation::External,
            Operation::Destructive,
            Operation::Destructive,
            Operation::External,
        ]
    );
}

#[test]
fn colliding_sanitized_names_get_numbered_suffixes() {
    let mut bridge = bridge(
        "mock",
        &listing(json!([
            {"name": "foo-bar"},
            {"name": "foo_bar"},
            {"name": "foo.bar"},
            {"name": "é"},
        ])),
    );
    bridge.discover().unwrap();
    let names: Vec<_> = bridge
        .tools()
        .iter()
        .map(|tool| tool.definition.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "mcp_mock_foo_bar",
            "mcp_mock_foo_bar_2",
            "mcp_mock_foo_bar_3",
            "mcp_mock___"
        ]
    );
}

#[test]
fn an_initialize_error_fails_discovery() {
    let mut refused = bridge(
        "mock",
        "for line in sys.stdin: send({'jsonrpc':'2.0','id':json.loads(line)['id'],'error':{'code':-1,'message':'bad'}})",
    );
    assert!(matches!(
        refused.discover().unwrap_err(),
        Error::ServerError
    ));
}

#[test]
fn a_malformed_tools_list_fails_discovery() {
    for result in [
        json!({"tools": [1]}),
        json!({"tools": [{"description": "nameless"}]}),
        json!({"tools": {}}),
        json!({}),
        json!({"tools": [], "nextCursor": 2}),
    ] {
        let mut bridge = bridge(
            "mock",
            &format!(
                "for line in sys.stdin:
 m=json.loads(line)
 if m.get('method')=='initialize': answer(m, {{}})
 elif m.get('method')=='tools/list': answer(m, json.loads({:?}))
",
                result.to_string()
            ),
        );
        let failure = bridge.discover().unwrap_err();
        assert!(
            matches!(failure, Error::InvalidResponse),
            "{result}: {failure:?}"
        );
    }
}

#[test]
fn discovery_stops_a_server_whose_tools_list_never_ends() {
    let mut bridge = bridge(
        "endless",
        "for line in sys.stdin:
 m=json.loads(line)
 if m.get('method')=='initialize': answer(m, {})
 elif m.get('method')=='tools/list':
  page=int(m['params'].get('cursor','0'))
  answer(m, {'tools':[{'name':'t%d' % page}],'nextCursor':str(page+1)})
",
    );
    let failure = bridge.discover().unwrap_err();
    assert!(matches!(failure, Error::InvalidResponse), "{failure:?}");
    assert_eq!(bridge.tools().len(), 100);
}

#[test]
fn discovery_gives_up_on_a_server_that_never_answers() {
    let mut bridge = bridge("mock", "import time; time.sleep(10)");
    assert!(matches!(bridge.discover().unwrap_err(), Error::Timeout));
}
