#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use oxap_tools::mcp::{Error, ServerConfig, Session};
use serde_json::{json, Value};

const WAIT: Duration = Duration::from_secs(5);

const PRELUDE: &str = "import json,os,sys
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

fn server(body: &str, args: &[&str], env: &[(&str, &str)]) -> Session {
    let mut argv = vec![
        "-u".to_string(),
        "-c".to_string(),
        format!("{PRELUDE}{body}"),
    ];
    argv.extend(args.iter().map(|arg| arg.to_string()));
    Session::new(ServerConfig {
        name: "fake".into(),
        command: python().display().to_string(),
        args: argv,
        env: env
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
        ..ServerConfig::default()
    })
}

fn never() -> bool {
    false
}

fn eventually(path: &Path) -> String {
    let by = Instant::now() + WAIT;
    while Instant::now() < by {
        if let Ok(text) = std::fs::read_to_string(path) {
            if !text.is_empty() {
                return text;
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("{} never appeared", path.display());
}

#[test]
fn a_request_answers_the_servers_ping_and_returns_only_its_own_response() {
    let mut session = server(
        "for line in sys.stdin:
 m=json.loads(line)
 if m.get('method')=='tools/list':
  send({'jsonrpc':'2.0','id':7,'result':{'other':True}})
  send({'jsonrpc':'2.0','id':99,'method':'ping','params':{}})
  pending=m
 elif m.get('id')==99:
  answer(pending, {'pong':m.get('result')})
",
        &[],
        &[],
    );
    let response = session
        .request("tools/list", &json!({}), Some(WAIT), &never)
        .unwrap();
    assert_eq!(response["id"], 1);
    assert_eq!(response["result"], json!({"pong": {}}));
}

#[test]
fn an_inbound_request_the_client_does_not_serve_gets_method_not_found() {
    let mut session = server(
        "for line in sys.stdin:
 m=json.loads(line)
 if m.get('method')=='tools/list':
  pending=m
  send({'jsonrpc':'2.0','id':101,'method':'roots/list','params':{}})
 elif m.get('id')==101:
  answer(pending, {'refused':m.get('error')})
",
        &[],
        &[],
    );
    let response = session
        .request("tools/list", &json!({}), Some(WAIT), &never)
        .unwrap();
    assert_eq!(
        response["result"]["refused"],
        json!({"code": -32601, "message": "Method not found"})
    );
}

#[test]
fn a_ping_written_with_the_response_is_answered_before_the_request_returns() {
    let mut session = server(
        "pinged=False
for line in sys.stdin:
 m=json.loads(line)
 if m.get('id')==99: pinged=True
 elif m.get('method')=='first':
  sys.stdout.write(json.dumps({'jsonrpc':'2.0','id':m['id'],'result':{}})+'\\n'+json.dumps({'jsonrpc':'2.0','id':99,'method':'ping'})+'\\n'); sys.stdout.flush()
 elif m.get('method')=='second': answer(m, {'pinged':pinged})
",
        &[],
        &[],
    );
    session
        .request("first", &json!({}), Some(WAIT), &never)
        .unwrap();
    let second = session
        .request("second", &json!({}), Some(WAIT), &never)
        .unwrap();
    assert_eq!(second["id"], 2);
    assert_eq!(second["result"], json!({"pinged": true}));
}

#[test]
fn a_frame_split_across_two_writes_is_kept_for_the_next_request() {
    let mut session = server(
        "for line in sys.stdin:
 m=json.loads(line)
 if m.get('method')=='first':
  sys.stdout.write(json.dumps({'jsonrpc':'2.0','id':m['id'],'result':{}})+'\\n'+'{\"jsonrpc\":\"2.0\",\"id\":200,\"method\":\"pi'); sys.stdout.flush()
 elif m.get('method')=='second':
  pending=m; sys.stdout.write('ng\"}\\n'); sys.stdout.flush()
 elif m.get('id')==200: answer(pending, {'pinged':True})
",
        &[],
        &[],
    );
    session
        .request("first", &json!({}), Some(WAIT), &never)
        .unwrap();
    let second = session
        .request("second", &json!({}), Some(WAIT), &never)
        .unwrap();
    assert_eq!(second["result"], json!({"pinged": true}));
}

#[test]
fn a_server_that_never_answers_times_out() {
    let mut session = server("import time; time.sleep(5)", &[], &[]);
    let started = Instant::now();
    let failure = session
        .request(
            "initialize",
            &json!({}),
            Some(Duration::from_millis(300)),
            &never,
        )
        .unwrap_err();
    assert!(matches!(failure, Error::Timeout), "{failure:?}");
    assert!(started.elapsed() < WAIT);
}

#[test]
fn a_server_that_exits_before_answering_is_reported_closed() {
    let mut session = server("sys.stdin.readline()", &[], &[]);
    let failure = session
        .request("initialize", &json!({}), Some(WAIT), &never)
        .unwrap_err();
    assert!(matches!(failure, Error::Closed), "{failure:?}");
}

#[test]
fn a_line_that_is_not_json_is_an_invalid_response() {
    let mut session = server(
        "sys.stdin.readline(); print('nope', flush=True); sys.stdin.readline()",
        &[],
        &[],
    );
    let failure = session
        .request("initialize", &json!({}), Some(WAIT), &never)
        .unwrap_err();
    assert!(matches!(failure, Error::InvalidResponse), "{failure:?}");
}

#[test]
fn a_request_already_cancelled_launches_no_server() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("started");
    let mut session = server(
        "open(sys.argv[1],'w').write('started')",
        &[marker.to_str().unwrap()],
        &[],
    );
    let failure = session
        .request("tools/call", &json!({}), Some(WAIT), &|| true)
        .unwrap_err();
    assert!(matches!(failure, Error::Cancelled), "{failure:?}");
    thread::sleep(Duration::from_millis(300));
    assert!(!marker.exists());
}

#[test]
fn cancelling_a_request_in_flight_tells_the_server_which_request_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("cancelled");
    let received = dir.path().join("cancelled.received");
    let mut session = server(
        "for line in sys.stdin:
 m=json.loads(line)
 if m.get('method')=='tools/call': open(sys.argv[1]+'.received','w').write('1')
 if m.get('method')=='notifications/cancelled': open(sys.argv[1],'w').write(json.dumps(m['params']))
",
        &[marker.to_str().unwrap()],
        &[],
    );
    let cancelled = Arc::new(AtomicBool::new(false));
    let canceller = {
        let cancelled = cancelled.clone();
        thread::spawn(move || {
            eventually(&received);
            cancelled.store(true, Ordering::SeqCst);
        })
    };
    let failure = session
        .request("tools/call", &json!({}), Some(WAIT), &|| {
            cancelled.load(Ordering::SeqCst)
        })
        .unwrap_err();
    canceller.join().unwrap();
    assert!(matches!(failure, Error::Cancelled), "{failure:?}");
    let told: Value = serde_json::from_str(&eventually(&marker)).unwrap();
    assert_eq!(told, json!({"requestId": 1, "reason": "cancelled"}));
}

#[test]
fn the_server_sees_only_its_listed_environment() {
    assert!(std::env::var_os("HOME").is_some());
    let mut session = server(
        "for line in sys.stdin:
 m=json.loads(line)
 answer(m, {'mcp':os.environ.get('OXAP_MCP_TEST'),'home':'HOME' in os.environ})
",
        &[],
        &[("OXAP_MCP_TEST", "listed")],
    );
    let response = session
        .request("probe", &json!({}), Some(WAIT), &never)
        .unwrap();
    assert_eq!(response["result"], json!({"mcp": "listed", "home": false}));
}

#[test]
fn a_notification_reaches_the_server_without_an_id() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("notified");
    let mut session = server(
        "for line in sys.stdin: open(sys.argv[1],'w').write(line)",
        &[marker.to_str().unwrap()],
        &[],
    );
    session
        .notify("notifications/initialized", &json!({}))
        .unwrap();
    let told: Value = serde_json::from_str(&eventually(&marker)).unwrap();
    assert_eq!(
        told,
        json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})
    );
}
