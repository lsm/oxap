use std::env;

use futures::StreamExt;
use oxap_adapter::{Error, InteractionResolution, OpenRequest, ToolLister};
use oxap_adapter_codex_appserver::{
    adapter::{Adapter, Config, McpSource},
    process::ProcessConfig,
};
use oxap_protocol::{
    EnvelopeType, MessageSubmitRequest, Participant, ReasoningLevel, ToolsListRequest,
    FEATURE_TOOLS_LIST,
};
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
        approval_policy: "on-request".into(),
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
        let mut ask = ToolsListRequest {
            session_id: Some("fixture".into()),
            ..ToolsListRequest::default()
        };
        assert!(matches!(
            futures::executor::block_on(session.tools(ask.clone())),
            Err(Error::DegradedControl(_))
        ));
        ask.allow_degraded_features.push(FEATURE_TOOLS_LIST.into());
        let list = || {
            let catalog = futures::executor::block_on(session.tools(ask.clone())).unwrap();
            println!("{}", serde_json::to_string(&catalog.tools).unwrap());
        };
        if phase == "rotated" {
            list();
        }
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
                if event.envelope_type == EnvelopeType::ACTION_PERMISSION_REQUESTED {
                    let mut asked: serde_json::Value =
                        serde_json::from_str(event.payload.as_ref().unwrap().get()).unwrap();
                    asked["choice_id"] = json!("accept");
                    asked["granted"] = json!(true);
                    let permission = serde_json::from_value(asked).unwrap();
                    session
                        .resolve(InteractionResolution {
                            run_id: event.run_id.clone().unwrap(),
                            responded_by: "user".into(),
                            permission: Some(permission),
                            ..InteractionResolution::default()
                        })
                        .unwrap();
                }
                if event.envelope_type.as_str().starts_with("action.call.") {
                    println!("{}", serde_json::to_string(&event).unwrap());
                }
                if event.envelope_type == EnvelopeType::RUN_COMPLETED {
                    break;
                }
                assert!(
                    event.envelope_type != EnvelopeType::RUN_CANCELLED
                        && event.envelope_type != EnvelopeType::RUN_FAILED,
                    "run did not complete: {}",
                    serde_json::to_string(&event).unwrap()
                );
            }
        });
        if phase == "original" {
            list();
        }
        session.close().unwrap();
    }
    println!("completed turns=2; native threads=1");
}
