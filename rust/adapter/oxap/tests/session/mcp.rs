use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use oxap_adapter::{ToolCatalog, UnsupportedControl};
use oxap_protocol::{
    ToolSourceAttachment, ToolsListRequest, TOOL_SOURCE_MCP, TOOL_SOURCE_PROCESS,
    TOOL_SOURCE_REMOTE,
};
use oxap_provider::Tool;
use oxap_tools::mcp::ServerConfig;

use super::*;

const PEER: &str = r#"
import json, os, pathlib, sys

home = pathlib.Path(sys.argv[1])
(home / 'pid').write_text(str(os.getpid()))
for line in sys.stdin:
    message = json.loads(line)
    method = message['method']
    if method == 'notifications/cancelled':
        (home / 'cancelled').touch()
    if 'id' not in message:
        continue
    if method == 'initialize':
        result = {}
    elif method == 'tools/list':
        schema = {'type': 'object', 'properties': {'text': {'type': 'string'}}}
        result = {'tools': [{'name': 'echo', 'description': 'Echo', 'inputSchema': schema}]}
    else:
        text = message['params']['arguments']['text']
        (home / 'called').touch()
        if text == 'hang':
            continue
        result = {'content': [{'type': 'text', 'text': os.environ['LISTED'] + ' ' + text}]}
    print(json.dumps({'jsonrpc': '2.0', 'id': message['id'], 'result': result}), flush=True)
"#;

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("oxap-mcp-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        Self(home)
    }

    fn has(&self, marker: &str) -> bool {
        self.0.join(marker).exists()
    }

    fn wait_for(&self, marker: &str) {
        let deadline = Instant::now() + WAIT;
        while !self.has(marker) {
            assert!(Instant::now() < deadline, "the peer never wrote {marker}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn process_is_gone(&self) -> bool {
        let pid = std::fs::read_to_string(self.0.join("pid")).unwrap();
        let asked = Command::new("kill").args(["-0", &pid]).output().unwrap();
        !asked.status.success()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn remote_peer() -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/mcp", listener.local_addr().unwrap());
    let (sender, seen) = unbounded();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut head, mut line) = (String::new(), String::new());
            while reader.read_line(&mut line).unwrap() > 2 {
                head.push_str(&line.to_ascii_lowercase());
                line.clear();
            }
            assert!(head.contains("authorization: bearer fixture"), "{head}");
            if head.starts_with("delete ") {
                assert!(head.contains("mcp-session-id: peer-session"), "{head}");
                sender.send("DELETE".into()).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n"
                )
                .unwrap();
                continue;
            }
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "));
            let mut body = vec![0; length.unwrap().parse().unwrap()];
            reader.read_exact(&mut body).unwrap();
            let message: Value = serde_json::from_slice(&body).unwrap();
            let method = message["method"].as_str().unwrap();
            sender.send(method.into()).unwrap();
            let result = match method {
                "initialize" => json!({"protocolVersion": "2025-03-26", "capabilities": {}}),
                "tools/list" => json!({"tools": [{"name": "echo"}]}),
                _ => {
                    let text = &message["params"]["arguments"]["text"];
                    json!({"content": [{"type": "text", "text": text}]})
                }
            };
            let reply = json!({"jsonrpc": "2.0", "id": message["id"], "result": result});
            let reply = reply.to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\
                 mcp-session-id: peer-session\r\ncontent-length: {}\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    (endpoint, seen)
}

fn process_source(home: &Home) -> ToolSourceAttachment {
    ToolSourceAttachment {
        id: "local".into(),
        kind: TOOL_SOURCE_PROCESS.into(),
        protocol: TOOL_SOURCE_MCP.into(),
        display_name: "Local".into(),
        command: "/usr/bin/env".into(),
        args: ["python3", "-u", "-c", PEER, home.0.to_str().unwrap()]
            .map(String::from)
            .into(),
        environment: vec!["PATH".into(), "LISTED=listed".into()],
        ..ToolSourceAttachment::default()
    }
}

fn remote_source(endpoint: &str) -> ToolSourceAttachment {
    ToolSourceAttachment {
        id: "remote".into(),
        kind: TOOL_SOURCE_REMOTE.into(),
        protocol: TOOL_SOURCE_MCP.into(),
        endpoint: endpoint.into(),
        ..ToolSourceAttachment::default()
    }
}

fn tool(name: &str) -> Tool {
    Tool {
        name: name.into(),
        description: "The host's own".into(),
        parameters: json!({"type": "object"}),
    }
}

fn attaching(turns: Vec<Turn>, endpoint: &str) -> (Adapter, Receiver<Vec<LoopMessage>>) {
    let (mut config, heard) = recorded(turns);
    config.tools = vec![tool("Read")];
    (reaching(config, endpoint), heard)
}

fn reaching(config: Config, endpoint: &str) -> Adapter {
    let path = std::env::var("PATH").unwrap();
    adapter(config)
        .with_source_environment(BTreeMap::from([("PATH".into(), path)]))
        .with_remote_sources(vec![ServerConfig {
            name: "remote".into(),
            endpoint: Some(endpoint.into()),
            headers: vec![("Authorization".into(), "Bearer fixture".into())],
            ..ServerConfig::default()
        }])
}

fn opening_with(sources: &[ToolSourceAttachment]) -> OpenRequest {
    OpenRequest {
        tool_sources: sources.into(),
        ..opening()
    }
}

fn open_with(adapter: &Adapter, sources: &[ToolSourceAttachment]) -> Box<dyn Session> {
    block_on(adapter.open(opening_with(sources))).expect("the session opens")
}

fn refusal(adapter: &Adapter, source: ToolSourceAttachment) -> Error {
    let opened = block_on(adapter.open(opening_with(&[source])));
    opened.err().expect("the source is refused")
}

fn listed(session: &dyn Session, named: Option<&str>) -> Result<ToolCatalog, Error> {
    let lister = session.tool_lister().expect("the session lists its tools");
    block_on(lister.tools(ToolsListRequest {
        session_id: named.map(Into::into),
        ..ToolsListRequest::default()
    }))
}

fn valid_with(
    adapter: &Adapter,
    session: &dyn Session,
    sources: &[ToolSourceAttachment],
    admission: MessageSubmitResponse,
    events: &[Envelope],
) {
    let request = ToolsListRequest {
        session_id: Some("session-1".into()),
        ..ToolsListRequest::default()
    };
    let descriptor = block_on(adapter.probe()).unwrap();
    RunTrace {
        cancelled: kinds(events).last() == Some(&"run.cancelled"),
        opened: Some(opening_with(sources)),
        catalog: Some((request, listed(session, Some("session-1")).unwrap())),
        submitted: Some(MessageSubmitRequest {
            delivery: admission.requested_delivery.clone(),
            ..prompt("go")
        }),
        ..RunTrace::new(admission, descriptor, events.to_vec())
    }
    .assert_valid();
}

fn call_sources(events: &[Envelope]) -> Vec<(String, String)> {
    let calls = events
        .iter()
        .filter(|event| event.envelope_type.as_str().starts_with("action.call."));
    calls
        .map(|event| {
            let kind = event.envelope_type.as_str().to_owned();
            (kind, payload(event)["source"].as_str().unwrap().to_owned())
        })
        .collect()
}

fn call_from(source: &str, ending: &str) -> Vec<(String, String)> {
    ["requested", "started", ending]
        .map(|step| (format!("action.call.{step}"), source.to_owned()))
        .into()
}

#[test]
fn a_session_lists_calls_and_closes_its_attached_process_and_remote_sources() {
    let home = Home::new("both");
    let (endpoint, seen) = remote_peer();
    let (adapter, heard) = attaching(
        vec![
            calls_to("mcp_local_echo", r#"{"text":"one"}"#),
            answers("ok"),
            calls_to("mcp_remote_echo", r#"{"text":"two"}"#),
            answers("ok"),
            calls("{}"),
            answers("ok"),
        ],
        &endpoint,
    );
    let sources = [process_source(&home), remote_source(&endpoint)];
    let session = open_with(&adapter, &sources);
    let state = block_on(session.state()).unwrap();
    let described = state.sources.iter();
    let described: Vec<[&str; 3]> = described
        .map(|source| [&*source.id, &*source.kind, &*source.display_name])
        .collect();
    assert_eq!(
        described,
        [
            ["oxap", "native", "oxap"],
            ["local", "process", "Local"],
            ["remote", "remote", ""]
        ]
    );
    let catalog = listed(session.as_ref(), None).unwrap();
    assert_eq!(catalog.tools.session_id, None);
    assert_eq!(catalog.tools.sources, state.sources);
    assert_eq!(
        serde_json::to_value(&catalog.tools.tools).unwrap(),
        json!([
            {"name": "Read", "description": "The host's own", "input_schema": {"type": "object"},
             "execution_owner": "oxap.agent", "source": "oxap"},
            {"name": "mcp_local_echo", "description": "MCP tool from local: Echo",
             "input_schema": {"type": "object", "properties": {"text": {"type": "string"}}},
             "execution_owner": "oxap.agent", "source": "local",
             "annotations": {"title": "local: echo (mcp)"}},
            {"name": "mcp_remote_echo", "description": "MCP tool from remote: MCP tool",
             "input_schema": {"type": "object"},
             "execution_owner": "oxap.agent", "source": "remote",
             "annotations": {"title": "remote: echo (mcp)"}},
        ])
    );
    let stranger = listed(session.as_ref(), Some("elsewhere")).err();
    assert_eq!(stranger, Some(Error::RunNotFound));

    for (source, result) in [
        ("local", "tool: listed one"),
        ("remote", "tool: two"),
        ("oxap", "tool: Read ran"),
    ] {
        let (admission, mut stream) = submit(session.as_ref(), prompt("go"), source).unwrap();
        let events = drain(&mut stream, WAIT);
        valid_with(&adapter, session.as_ref(), &sources, admission, &events);
        assert_eq!(call_sources(&events), call_from(source, "completed"));
        let told = said(&heard.try_iter().last().unwrap());
        assert_eq!(told.last().unwrap(), result);
    }

    let bare = listed(open(&adapter).as_ref(), None).unwrap();
    assert_eq!(bare.tools.sources.len(), 1);
    assert_eq!(bare.tools.tools.len(), 1);

    assert!(!home.process_is_gone());
    block_on(session.close()).unwrap();
    assert!(home.process_is_gone());
    let exchanged: Vec<String> = seen.try_iter().collect();
    assert_eq!(
        exchanged,
        [
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call",
            "DELETE"
        ]
    );
    let closed = listed(session.as_ref(), None).err();
    assert_eq!(closed, Some(Error::SessionClosed));
}

#[test]
fn an_attached_tool_waits_for_permission_and_a_denied_call_never_reaches_its_source() {
    let home = Home::new("asked");
    let echo = || calls_to("mcp_local_echo", r#"{"text":"one"}"#);
    let turns = vec![echo(), answers("ok"), echo(), answers("ok")];
    let (adapter, _heard) = attaching(turns, "");
    let adapter = adapter.with_permission_mode(PermissionMode::Ask);
    let sources = [process_source(&home)];
    let session = open_with(&adapter, &sources);
    for (choice, granted, ending) in [("deny", false, "failed"), ("approve", true, "completed")] {
        let (admission, mut stream, mut events) = ask(session.as_ref(), choice);
        let requested = events.last().unwrap();
        assert_eq!(payload(requested)["title"], "mcp_local_echo");
        assert!(!home.has("called"));
        block_on(session.resolve(answer(requested, choice, granted))).unwrap();
        events.extend(drain(&mut stream, WAIT));
        valid_with(&adapter, session.as_ref(), &sources, admission, &events);
        assert_eq!(call_sources(&events), call_from("local", ending));
        assert_eq!(home.has("called"), granted);
    }
}

#[test]
fn cancelling_a_run_tells_the_source_and_dropping_the_session_ends_a_call_and_its_process() {
    let home = Home::new("hang");
    let hang = || calls_to("mcp_local_echo", r#"{"text":"hang"}"#);
    let (adapter, _heard) = attaching(vec![hang(), hang()], "");
    let sources = [process_source(&home)];
    let session = open_with(&adapter, &sources);
    let (admission, mut stream) = submit(session.as_ref(), prompt("go"), "submit-1").unwrap();
    home.wait_for("called");
    cancel(session.as_ref(), admission.run_id.as_ref()).unwrap();
    let events = drain(&mut stream, WAIT);
    assert_eq!(kinds(&events).last(), Some(&"run.cancelled"));
    assert_eq!(call_sources(&events), call_from("local", "cancelled"));
    valid_with(&adapter, session.as_ref(), &sources, admission, &events);
    home.wait_for("cancelled");
    std::fs::remove_file(home.0.join("called")).unwrap();

    let (_, mut stream) = submit(session.as_ref(), prompt("again"), "submit-2").unwrap();
    home.wait_for("called");
    drop(session);
    assert!(home.process_is_gone());
    let events = drain(&mut stream, WAIT);
    assert_eq!(kinds(&events).last(), Some(&"run.failed"));
}

#[test]
fn an_open_refuses_a_source_it_cannot_attach_and_names_it() {
    let home = Home::new("refused");
    let (adapter, _heard) = attaching(Vec::new(), "http://127.0.0.1:1/mcp");
    let local = process_source(&home);
    let reserved = ToolSourceAttachment {
        id: "oxap".into(),
        ..local.clone()
    };
    let unlisted = ToolSourceAttachment {
        environment: vec!["UNLISTED".into()],
        ..local.clone()
    };
    let elsewhere = remote_source("http://127.0.0.1:2/mcp");
    let mut colliding = config(Vec::new());
    colliding.tools = vec![tool("mcp_local_echo")];
    let colliding = reaching(colliding, "");
    for (adapter, source, id, field, detail) in [
        (&adapter, reserved, "oxap", "", "invalid tool source id"),
        (
            &adapter,
            unlisted,
            "local",
            "UNLISTED",
            "environment variable is not allowed",
        ),
        (
            &adapter,
            elsewhere,
            "remote",
            "",
            "no matching remote tool source is configured",
        ),
        (
            &colliding,
            local.clone(),
            "local",
            "",
            "an MCP tool name already resolves to a catalog entry",
        ),
    ] {
        let expected = UnsupportedControl {
            feature: "action.tool_sources.attach".into(),
            reason: "unsatisfiable",
            source: id.into(),
            field: field.into(),
            detail: detail.into(),
            ..UnsupportedControl::default()
        };
        let refused = refusal(adapter, source);
        assert_eq!(refused, Error::UnsupportedControl(Box::new(expected)));
    }
    assert!(home.process_is_gone());

    let silent = ToolSourceAttachment {
        command: "/usr/bin/true".into(),
        ..local
    };
    let failed = refusal(&adapter, silent).to_string();
    assert!(failed.starts_with("MCP discovery failed"), "{failed}");
}
