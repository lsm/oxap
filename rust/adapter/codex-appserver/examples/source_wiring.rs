use std::env;

use futures::StreamExt;
use oxap_adapter::OpenRequest;
use oxap_adapter_codex_appserver::{
    adapter::{Adapter, Config, McpSource},
    process::ProcessConfig,
};
use oxap_protocol::{EnvelopeType, MessageSubmitRequest, Participant, ReasoningLevel};
use serde_json::json;

fn main() {
    let args: Vec<_> = env::args().collect();
    let adapter = Adapter::new(Config {
        process: ProcessConfig {
            path: args[1].clone(),
            dir: env::current_dir().unwrap().to_str().unwrap().into(),
            env: Some(
                env::vars()
                    .filter(|(name, _)| !name.starts_with("MCP_FIXTURE_"))
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect(),
            ),
            ..ProcessConfig::default()
        },
        model: "fixture".into(),
        approval_policy: "never".into(),
        sandbox: "read-only".into(),
        ..Config::default()
    })
    .unwrap();
    let mut thread = String::new();
    for phase in ["original", "rotated"] {
        let session = adapter
            .open_with_sources(
                OpenRequest {
                    session_id: "fixture".into(),
                    participant: Participant {
                        id: "user".into(),
                        ..Participant::default()
                    },
                    reopen: !thread.is_empty(),
                    native_session_id: thread.clone(),
                    reasoning_level: ReasoningLevel::HIGH,
                    ..OpenRequest::default()
                },
                &[McpSource {
                    id: "tools".into(),
                    url: format!("{}/{phase}", args[2]),
                    http_headers: [(
                        "Authorization".into(),
                        env::var(format!("MCP_FIXTURE_{phase}")).unwrap(),
                    )]
                    .into(),
                }],
            )
            .unwrap();
        let native_thread = session.native_session_id();
        assert!(thread.is_empty() || thread == native_thread);
        thread = native_thread;
        println!(
            "{}",
            serde_json::to_string(&session.state().unwrap()).unwrap()
        );
        let request: MessageSubmitRequest = serde_json::from_value(json!({
            "session_id": "fixture",
            "delivery": "auto",
            "messages": [{"role": "user", "content": format!("Verify {phase}")}],
        }))
        .unwrap();
        let (_, mut stream) = session.submit(request).unwrap();
        futures::executor::block_on(async {
            loop {
                let event = stream.next().await.expect("stream ended").unwrap();
                if event.envelope_type == EnvelopeType::RUN_COMPLETED {
                    break;
                }
                assert!(
                    event.envelope_type != EnvelopeType::RUN_CANCELLED
                        && event.envelope_type != EnvelopeType::RUN_FAILED,
                    "run did not complete"
                );
            }
        });
        session.close().unwrap();
    }
    println!("completed turns=2; native threads=1");
}
