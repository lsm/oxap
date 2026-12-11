use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use oxap_provider::AssistantBlock;

use super::shell::{alive, tool_texts, tooled, workspace};
use super::*;

fn background(root: &Path, command: &str) -> Turn {
    shell_call("call-1", root, command, true)
}

fn shell_call(id: &str, root: &Path, command: &str, background: bool) -> Turn {
    let arguments =
        json!({"workspace_root": root, "command": command, "run_in_background": background});
    let call = ToolCall {
        id: id.into(),
        name: "Shell".into(),
        arguments: arguments.to_string(),
        thought_signature: None,
    };
    let message = message(StopReason::ToolUse, vec![AssistantBlock::ToolCall(call)]);
    Turn::Reply(vec![Event::Done { message }])
}

fn started_job(name: &str) -> (PathBuf, Box<dyn Session>, String, String) {
    let root = workspace(name);
    let command = "sleep 30 & echo $! > started; mv started child; wait";
    let turns = vec![background(&root, command), answers("ok")];
    let (config, heard) = recorded(turns);
    let adapter = tooled(config, &root);
    let session = open(&adapter);
    let events = run(&adapter, session.as_ref(), "hi", "submit-1");
    assert_eq!(kinds(&events).last(), Some(&"run.completed"));
    let answer = tool_texts(&heard.try_iter().last().unwrap()).remove(0);
    let by = Instant::now() + WAIT;
    while !root.join("child").exists() && Instant::now() < by {
        thread::sleep(Duration::from_millis(10));
    }
    let child = fs::read_to_string(root.join("child")).expect(&answer);
    let child = child.trim().to_owned();
    assert!(alive(&child), "the job ended with its call");
    (root, session, child, answer)
}

fn ends(child: &str) -> bool {
    let by = Instant::now() + Duration::from_secs(5);
    while alive(child) && Instant::now() < by {
        thread::sleep(Duration::from_millis(10));
    }
    !alive(child)
}

#[test]
fn a_background_shell_call_outlives_its_run_and_closing_the_session_ends_it() {
    let (root, session, child, answer) = started_job("jobs-close");
    assert!(answer.starts_with("started background job "), "{answer}");
    block_on(session.close()).unwrap();
    assert!(ends(&child), "the job outlived the session's close");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn dropping_a_session_ends_its_background_jobs() {
    let (root, session, child, _) = started_job("jobs-drop");
    drop(session);
    assert!(ends(&child), "the job outlived the session");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_session_offering_shell_lists_shell_job_beside_it() {
    let root = workspace("jobs-list");
    let config = Config {
        tools: oxap_tools::tool::tools(),
        ..config(vec![])
    };
    let session = open(&tooled(config, &root));
    let listed = block_on(session.tool_lister().unwrap().tools(Default::default())).unwrap();
    let names: Vec<_> = listed
        .tools
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect();
    assert!(names.contains(&"ShellJob"), "{names:?}");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_host_reads_a_background_task_output_and_cancels_it_once() {
    let (root, session, child, answer) = started_job("jobs-host");
    let task = answer["started background job ".len()..].split(';').next();
    let task = task.unwrap().to_owned();
    let reader = session.task_output_reader().unwrap();
    let read = block_on(reader.task_output(task.clone(), None)).unwrap();
    assert_eq!(
        (read.output.as_str(), read.next, read.ended),
        ("", 0, false)
    );
    let canceller = session.task_canceller().unwrap();
    let first = block_on(canceller.cancel_task(task.clone())).unwrap();
    assert_eq!(first.outcome, "requested");
    assert!(ends(&child), "the cancelled job kept running");
    let again = block_on(canceller.cancel_task(task.clone())).unwrap();
    assert_eq!(again.outcome, "already_ended");
    assert!(block_on(reader.task_output(task, None)).unwrap().ended);
    let unknown = block_on(canceller.cancel_task("job-9-000000000000".into()));
    assert!(matches!(unknown, Err(Error::InvalidSubmission)));
    fs::remove_dir_all(&root).unwrap();
}

fn task_of(answer: &str) -> String {
    let task = answer["started background job ".len()..].split(';').next();
    task.unwrap().to_owned()
}

fn woken(session: &dyn Session, first: &RunId) -> Vec<Envelope> {
    let by = Instant::now() + WAIT;
    let run = loop {
        let state = block_on(session.state()).unwrap();
        let settled = state.as_of.unwrap_or_default().settled;
        let runs = settled.into_iter().map(|run| run.run_id);
        if let Some(run) = runs.chain(state.active_run_id).find(|run| run != first) {
            break run;
        }
        assert!(Instant::now() < by, "no run started");
        thread::sleep(Duration::from_millis(10));
    };
    let (_, mut stream) = replay(session, Some(&run), 0).unwrap();
    drain(&mut stream, WAIT)
}

#[test]
fn a_background_job_ending_on_an_idle_session_starts_a_run_that_names_it() {
    let root = workspace("jobs-woken");
    let command = "while [ ! -e go ]; do sleep 0.05; done; echo finished";
    let turns = vec![background(&root, command), answers("ok"), answers("noted")];
    let (config, heard) = recorded(turns);
    let adapter = tooled(config, &root);
    let session = open(&adapter);
    let first = run(&adapter, session.as_ref(), "hi", "submit-1");
    let first = first.last().unwrap().run_id.clone().unwrap();
    let task = task_of(&tool_texts(&heard.try_iter().last().unwrap()).remove(0));
    fs::write(root.join("go"), "").unwrap();
    let events = woken(session.as_ref(), &first);
    assert_eq!(kinds(&events).first(), Some(&"run.started"));
    assert_eq!(kinds(&events).last(), Some(&"run.completed"));
    let trigger = &payload(&events[0])["trigger"];
    assert_eq!(
        trigger,
        &json!({"kind": "background_task", "task_id": task})
    );
    let told = said(&heard.recv_timeout(WAIT).unwrap());
    let notice = told.last().unwrap();
    assert!(notice.starts_with("user: [SYSTEM NOTIFICATION"), "{told:?}");
    assert!(notice.contains(&format!("Background job {task} exited with code 0")));
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_background_job_ending_during_a_run_reaches_its_next_request_and_starts_no_run() {
    let root = workspace("jobs-folded");
    let turns = vec![
        background(&root, "echo early"),
        shell_call("call-2", &root, "sleep 1", false),
        answers("ok"),
    ];
    let (config, heard) = recorded(turns);
    let adapter = tooled(config, &root);
    let session = open(&adapter);
    let events = run(&adapter, session.as_ref(), "hi", "submit-1");
    assert_eq!(kinds(&events).last(), Some(&"run.completed"));
    let told = said(&heard.try_iter().last().unwrap());
    let notices = told
        .iter()
        .filter(|message| message.starts_with("user: [SYSTEM NOTIFICATION"));
    assert_eq!(notices.count(), 1, "{told:?}");
    thread::sleep(Duration::from_millis(200));
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.as_of.unwrap_or_default().settled.len(), 1);
    fs::remove_dir_all(&root).unwrap();
}

const SPAWNS: &str = "sleep 30 & echo $! > started; mv started child; wait";

fn spawned(root: &Path) -> String {
    let by = Instant::now() + WAIT;
    while !root.join("child").exists() && Instant::now() < by {
        thread::sleep(Duration::from_millis(10));
    }
    fs::read_to_string(root.join("child"))
        .unwrap()
        .trim()
        .to_owned()
}

#[test]
fn a_foreground_shell_call_past_its_budget_moves_into_a_job_and_the_run_goes_on() {
    let root = workspace("jobs-moved");
    let turns = vec![shell_call("call-1", &root, SPAWNS, false), answers("ok")];
    let (config, heard) = recorded(turns);
    let adapter = tooled(config, &root);
    let session = open(&adapter);
    let events = run(&adapter, session.as_ref(), "hi", "submit-1");
    assert_eq!(kinds(&events).last(), Some(&"run.completed"));
    let answer = tool_texts(&heard.try_iter().last().unwrap()).remove(0);
    let moved = "The command is still running in the background as job ";
    assert!(answer.starts_with(moved), "{answer}");
    let child = spawned(&root);
    assert!(alive(&child), "the moved command ended with its run");
    block_on(session.close()).unwrap();
    assert!(
        ends(&child),
        "the moved command outlived the session's close"
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn cancelling_a_run_ends_the_shell_command_it_moved_into_a_job() {
    let root = workspace("jobs-moved-cancel");
    let call = shell_call("call-1", &root, SPAWNS, false);
    let turns = vec![call, Turn::Hold(vec![says("working")])];
    let session = open(&tooled(config(turns), &root));
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    until(&mut stream, "content.delta");
    let child = spawned(&root);
    assert!(alive(&child), "the moved command ended before the cancel");
    cancel(session.as_ref(), admission.run_id.as_ref()).unwrap();
    assert_eq!(
        kinds(&drain(&mut stream, WAIT)).last(),
        Some(&"run.cancelled")
    );
    assert!(ends(&child), "the moved command outlived its run's cancel");
    fs::remove_dir_all(&root).unwrap();
}
