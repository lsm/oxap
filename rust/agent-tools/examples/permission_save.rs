use std::io::{stdin, stdout, BufRead, Write};

use oxap_tools::permission::{Call, Decision, Engine, Operation};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let store = std::env::args().nth(1).ok_or("expected a store")?;
    let mut engine = Engine::open("/workspace", store)?;
    for command in stdin().lock().lines() {
        let call = Call {
            tool_name: "Shell".into(),
            args_json: "{}".into(),
            operation: Operation::Shell,
            path: None,
            command: Some(command?),
            workspace_root: None,
        };
        engine.persist_decision(&call, Decision::Deny)?;
        writeln!(stdout(), "saved")?;
    }
    Ok(())
}
