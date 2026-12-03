#[cfg(unix)]
mod probe {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use crossbeam_channel::{bounded, Receiver};
    use oxap_agent::{Cancel, Config, McpSession, Streamer, TurnRequest};
    use oxap_protocol::{
        ToolSourceAttachment, TOOL_SOURCE_MCP, TOOL_SOURCE_PROCESS, TOOL_SOURCE_REMOTE,
    };
    use oxap_provider::{AssistantMessage, Event, Message, Model, StopReason, Tool, UserContent};
    use oxap_tools::mcp::ServerConfig;
    use serde_json::{json, Value};

    #[derive(Default)]
    struct ModelProbe(Mutex<Vec<Tool>>);

    impl Streamer for ModelProbe {
        fn stream(&self, request: TurnRequest, _: Receiver<()>) -> Receiver<Event> {
            *self.0.lock().unwrap() = request.tools;
            let (send, receive) = bounded(1);
            send.send(Event::Done {
                message: AssistantMessage {
                    content: Vec::new(),
                    api: "openai-completions".into(),
                    provider: "local".into(),
                    model: "probe".into(),
                    usage: Default::default(),
                    stop_reason: StopReason::Stop,
                    timestamp: 0,
                },
            })
            .unwrap();
            receive
        }
    }

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        let args: Vec<_> = std::env::args().skip(1).collect();
        let [endpoint, python, script] = args.as_slice() else {
            return Err("expected endpoint, Python and fixture script".into());
        };
        let local = ToolSourceAttachment {
            id: "local".into(),
            kind: TOOL_SOURCE_PROCESS.into(),
            protocol: TOOL_SOURCE_MCP.into(),
            command: python.clone(),
            args: vec!["-u".into(), "-c".into(), script.clone()],
            ..Default::default()
        };
        let remote = ToolSourceAttachment {
            id: "remote".into(),
            kind: TOOL_SOURCE_REMOTE.into(),
            protocol: TOOL_SOURCE_MCP.into(),
            endpoint: endpoint.clone(),
            ..Default::default()
        };
        let configured = [ServerConfig {
            name: "remote".into(),
            endpoint: Some(endpoint.clone()),
            headers: vec![("X-MCP-Verify".into(), "agent-session".into())],
            ..Default::default()
        }];
        let expected = [local.descriptor(), remote.descriptor()];
        let session = McpSession::open(
            &[local, remote],
            &Default::default(),
            &configured,
            "agent".into(),
        )?;
        assert_eq!(session.sources(), expected);
        let listed: Vec<_> = session
            .tools()
            .iter()
            .map(|tool| (tool.name.as_str(), tool.source.as_str()))
            .collect();
        assert_eq!(
            listed,
            [("mcp_local_probe", "local"), ("mcp_remote_echo", "remote")]
        );
        assert!(session
            .tools()
            .iter()
            .all(|tool| tool.execution_owner.as_str() == "agent"));

        let streamer = Arc::new(ModelProbe::default());
        let builtin = Tool {
            name: "native".into(),
            description: "Native".into(),
            parameters: json!({"type": "object"}),
        };
        let config = config(streamer.clone(), builtin.clone());
        let prompts = || {
            vec![Message::User(UserContent::Text(
                "Which tools are available?".into(),
            ))]
        };
        let mut collision = config.clone();
        collision.tools[0].name = "mcp_remote_echo".into();
        assert!(session
            .start_run(Cancel::new(), collision, prompts())
            .err()
            .unwrap()
            .to_string()
            .contains("mcp_remote_echo"));
        assert!(streamer.0.lock().unwrap().is_empty());
        let run = session.start_run(Cancel::new(), config.clone(), prompts())?;
        assert!(run.wait().is_some(), "{:?}", run.err());
        {
            let asked = streamer.0.lock().unwrap();
            assert_eq!(asked.len(), 3);
            assert_eq!(asked[0], builtin);
            for (actual, listed) in asked[1..].iter().zip(session.tools()) {
                assert_eq!(actual.name, listed.name);
                assert_eq!(actual.description, listed.description);
                assert_eq!(
                    actual.parameters,
                    serde_json::from_str::<Value>(listed.input_schema.as_ref().unwrap().get())?
                );
            }
        }
        let empty = McpSession::open(&[], &Default::default(), &configured, "agent".into())?;
        assert!(empty.sources().is_empty() && empty.tools().is_empty());
        let run = empty.start_run(Cancel::new(), config, prompts())?;
        assert!(run.wait().is_some(), "{:?}", run.err());
        assert_eq!(*streamer.0.lock().unwrap(), [builtin]);
        println!("sources=local,remote model_tools=native,mcp_local_probe,mcp_remote_echo isolated=native collision=refused");
        Ok(())
    }

    fn config(streamer: Arc<ModelProbe>, builtin: Tool) -> Config {
        Config {
            model: Model::default(),
            streamer,
            options: Default::default(),
            tools: vec![builtin],
            compact_tool_output: false,
            max_iterations: 1,
            retry_delay: Duration::ZERO,
            max_retry_delay: Duration::ZERO,
            first_byte_timeout: Duration::ZERO,
            idle_timeout: Duration::ZERO,
            compactor: None,
            gate: None,
            steering_messages: None,
            follow_up_messages: None,
            prompts_are_steering: false,
            notice: None,
            transform_context: None,
            convert_to_llm: None,
            next_model: None,
            tool_output_middleware: None,
            rewrite_tool_args: None,
            raise_max_tokens_on_cut_off: false,
            api_key: None,
            get_api_key: None,
            session_id: None,
            thinking_budgets: None,
        }
    }
}

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    probe::run()
}

#[cfg(not(unix))]
fn main() {}
