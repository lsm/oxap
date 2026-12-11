use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use oxap_provider::AssistantBlock;
use oxap_tools::artifact::{ArtifactStore, ListFilter};
use oxap_tools::tool::execute_cancellable;

use super::*;

pub(super) fn workspace(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("oxap-shell-{name}-{}", std::process::id()));
    let _fresh = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("sub")).unwrap();
    root.canonicalize().unwrap()
}

fn shell(id: &str, root: &std::path::Path, command: &str) -> Turn {
    let call = ToolCall {
        id: id.into(),
        name: "Shell".into(),
        arguments: json!({"workspace_root": root, "command": command}).to_string(),
        thought_signature: None,
    };
    let message = message(StopReason::ToolUse, vec![AssistantBlock::ToolCall(call)]);
    Turn::Reply(vec![Event::Done { message }])
}

pub(super) fn tooled(config: Config, root: &std::path::Path) -> Adapter {
    let store = Arc::new(ArtifactStore::open(root.join(".artifacts")).unwrap());
    let host = store.clone();
    Adapter::new(config, move |call, cancel| {
        execute_cancellable(call, Some(&host), &|| cancel.is_cancelled()).unwrap()
    })
    .with_artifact_store(store)
    .with_permission_mode(PermissionMode::Bypass)
    .with_workspace_root(root.to_str().unwrap())
}

pub(super) fn alive(pid: &str) -> bool {
    let probe = Command::new("kill").args(["-0", pid]).output().unwrap();
    probe.status.success()
}

pub(super) fn tool_texts(messages: &[LoopMessage]) -> Vec<String> {
    let results = messages.iter().filter_map(|message| match message {
        LoopMessage::ToolResult(result) => Some(&result.parts),
        _ => None,
    });
    let texts = results.flatten().filter_map(|part| match part {
        ContentPart::Text(part) => Some(part.text.clone()),
        _ => None,
    });
    texts.collect()
}

#[test]
fn cancelling_a_run_stops_its_running_shell_command_and_what_it_started() {
    let root = workspace("cancel");
    let command = "sleep 30 & echo $! > started; mv started child; wait";
    let turns = vec![shell("call-1", &root, command), answers("ok")];
    let adapter = tooled(config(turns), &root);
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    until(&mut stream, "action.call.started");
    let by = Instant::now() + WAIT;
    while !root.join("child").exists() && Instant::now() < by {
        thread::sleep(Duration::from_millis(10));
    }
    let child = fs::read_to_string(root.join("child")).unwrap();
    let child = child.trim();
    assert!(alive(child));
    cancel(session.as_ref(), admission.run_id.as_ref()).unwrap();
    let events = drain(&mut stream, WAIT);
    assert_eq!(kinds(&events).last(), Some(&"run.cancelled"));
    let by = Instant::now() + Duration::from_secs(5);
    while alive(child) && Instant::now() < by {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!alive(child), "the command's child outlived the cancel");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_cd_in_one_shell_call_is_where_the_next_call_starts() {
    let root = workspace("cd");
    let turns = vec![
        shell("call-1", &root, "cd sub"),
        shell("call-2", &root, "pwd"),
        answers("ok"),
    ];
    let (config, heard) = recorded(turns);
    let adapter = tooled(config, &root);
    let session = open(&adapter);
    let events = run(&adapter, session.as_ref(), "hi", "submit-1");
    assert_eq!(kinds(&events).last(), Some(&"run.completed"));
    let texts = tool_texts(&heard.try_iter().last().unwrap());
    let sub = root.join("sub");
    let moved = format!("\ncwd: {}", sub.display());
    assert!(texts[0].ends_with(&moved), "{}", texts[0]);
    let printed = format!("stdout:\n{}\n", sub.display());
    assert!(texts[1].starts_with(&printed), "{}", texts[1]);
    assert!(!texts[1].contains("\ncwd: "), "{}", texts[1]);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_cd_in_a_shell_call_whose_output_spills_still_moves_the_session() {
    let root = workspace("spill");
    let turns = vec![
        shell(
            "call-1",
            &root,
            "cd sub && head -c 30000 /dev/zero | tr '\\0' x",
        ),
        shell("call-2", &root, "pwd"),
        answers("ok"),
    ];
    let (config, heard) = recorded(turns);
    let adapter = tooled(config, &root);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "hi", "submit-1");
    let texts = tool_texts(&heard.try_iter().last().unwrap());
    let sub = root.join("sub");
    let moved = format!("\ncwd: {}", sub.display());
    assert!(texts[0].ends_with(&moved), "{}", texts[0]);
    let printed = format!("stdout:\n{}\n", sub.display());
    assert!(texts[1].starts_with(&printed), "{}", texts[1]);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_shell_call_whose_output_spills_lands_in_the_hosts_artifact_store() {
    let root = workspace("store");
    let command = "head -c 30000 /dev/zero | tr '\\0' x";
    let turns = vec![shell("call-1", &root, command), answers("ok")];
    let (config, heard) = recorded(turns);
    let adapter = tooled(config, &root);
    run(&adapter, open(&adapter).as_ref(), "hi", "submit-1");
    let texts = tool_texts(&heard.try_iter().last().unwrap());
    assert!(
        texts[0].contains("Recover it by artifact ID."),
        "{}",
        texts[0]
    );
    let store = ArtifactStore::open(root.join(".artifacts")).unwrap();
    let stored = store.list(ListFilter::default()).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(
        stored[0].byte_size,
        30000 + "stdout:\n\nstderr:\n".len() as u64
    );
    fs::remove_dir_all(&root).unwrap();
}

fn moved_then_printed(root: &std::path::Path, first: &str) -> Vec<String> {
    let turns = vec![
        shell("call-1", root, first),
        shell("call-2", root, "pwd"),
        answers("ok"),
    ];
    let (config, heard) = recorded(turns);
    let adapter = tooled(config, root);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "hi", "submit-1");
    tool_texts(&heard.try_iter().last().unwrap())
}

#[test]
fn a_cd_through_a_link_that_leaves_the_workspace_does_not_move_the_session() {
    let root = workspace("link");
    let outside = workspace("link-outside");
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    let texts = moved_then_printed(&root, "cd link");
    let stayed = format!("\ncwd: {}", root.display());
    assert!(texts[0].ends_with(&stayed), "{}", texts[0]);
    let printed = format!("stdout:\n{}\n", root.display());
    assert!(texts[1].starts_with(&printed), "{}", texts[1]);
    fs::remove_dir_all(&root).unwrap();
    fs::remove_dir_all(&outside).unwrap();
}

#[test]
fn a_cd_carries_over_when_the_workspace_root_is_written_with_dots() {
    let root = workspace("dots");
    let texts = moved_then_printed(&root.join("sub/.."), "cd sub");
    let printed = format!("stdout:\n{}\n", root.join("sub").display());
    assert!(texts[1].starts_with(&printed), "{}", texts[1]);
    fs::remove_dir_all(&root).unwrap();
}

fn linked(name: &str) -> (PathBuf, PathBuf) {
    let root = workspace(name);
    let link = root.with_extension("link");
    let _fresh = fs::remove_file(&link);
    std::os::unix::fs::symlink(&root, &link).unwrap();
    (root, link)
}

#[test]
fn a_root_reached_through_a_link_keeps_its_calls_inside_the_asking_policy() {
    let (root, link) = linked("asked");
    fs::write(root.join("a.txt"), "a").unwrap();
    let arguments = json!({"workspace_root": link, "path": "a.txt"});
    let turns = vec![calls_to("Read", &arguments.to_string()), answers("ok")];
    let adapter = tooled(config(turns), &link).with_permission_mode(PermissionMode::Ask);
    assert_eq!(call_of(&adapter, open(&adapter).as_ref()), ran());
    fs::remove_file(&link).unwrap();
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_cd_under_a_root_reached_through_a_link_is_reported_under_that_root() {
    let (root, link) = linked("linked");
    let texts = moved_then_printed(&link, "cd sub");
    let moved = format!("\ncwd: {}", link.join("sub").display());
    assert!(texts[0].ends_with(&moved), "{}", texts[0]);
    let printed = format!("stdout:\n{}\n", root.join("sub").display());
    assert!(texts[1].starts_with(&printed), "{}", texts[1]);
    fs::remove_file(&link).unwrap();
    fs::remove_dir_all(&root).unwrap();
}
