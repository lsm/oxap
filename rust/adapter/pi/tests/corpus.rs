use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::{Component, Path, PathBuf};

use oxap_adapter_pi::adapter::pin;
use oxap_adapter_pi::native::{
    decode_strict, Command, COMMAND_FOLLOW_UP, COMMAND_FORK, COMMAND_GET_ENTRIES,
    COMMAND_GET_STATE, COMMAND_STEER, COMMAND_SWITCH_SESSION,
};
use oxap_adapter_pi::rpc::{
    decode_frame, encode, read_frame, Frame, Outbound, DEFAULT_FRAME_LIMIT,
};
use oxap_harness::{Catalog, Source};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::value::RawValue;

const LEDGER_FIXTURES: [&str; 28] = [
    "initialize-minimal",
    "message-admitted",
    "message-rejected",
    "completed-text",
    "streaming-deltas",
    "multi-turn-tools",
    "tool-completed",
    "tool-failed",
    "tool-progress",
    "tool-parallel-order",
    "steer-queued",
    "steer-injected",
    "follow-up-run",
    "cancel-settled",
    "error-retry",
    "compaction",
    "threshold-compaction",
    "threshold-compaction-failed",
    "extension-dialog",
    "reconcile-state",
    "entries-since",
    "switch-session",
    "process-exit",
    "malformed-command",
    "fork-tree",
    "no-implied-replay",
    "system-message",
    "bound-session-reopen",
];

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Sources {
    rpc_types_blob: String,
    rpc_mode_blob: String,
    agent_session_blob: String,
    session_manager_blob: String,
    agent_types_blob: String,
    rpc_entry_blob: String,
    cli_args_blob: String,
}

fn sources(blobs: [&str; 7]) -> Sources {
    let [rpc_types_blob, rpc_mode_blob, agent_session_blob, session_manager_blob, agent_types_blob, rpc_entry_blob, cli_args_blob] =
        blobs.map(str::to_owned);
    Sources {
        rpc_types_blob,
        rpc_mode_blob,
        agent_session_blob,
        session_manager_blob,
        agent_types_blob,
        rpc_entry_blob,
        cli_args_blob,
    }
}

fn pinned_sources() -> Sources {
    sources([
        "7fc71516aebb8b68ea019f1df4eef966eeaa17c7",
        "adcd6adefb85a665a80859d3ebfbaeadeb56f0aa",
        "6a89c5b4133628bf1b39483b7af35d7fb6c26833",
        "2420f8a72d80478888e0cb8bad2370be11f9cc3d",
        "24bdd7531caf7035653255acab9c04e0ef5f485f",
        "11059a8d47f6d4f22469802f8dca0a6af6c8db88",
        "bf38841d2f052acbcb252f7c612cad3be39755e3",
    ])
}

fn carried_sources() -> Sources {
    sources([
        "7fc71516aebb8b68ea019f1df4eef966eeaa17c7",
        "afd8267a1078e86dba06ab6e98aa4432c8217b16",
        "f76247d5647a6ab17923425ebb0cee5b4ca6495b",
        "20b6edaa913f691b1bbbdbd8c824788b1f9ddd22",
        "24bdd7531caf7035653255acab9c04e0ef5f485f",
        "11059a8d47f6d4f22469802f8dca0a6af6c8db88",
        "8de8441c43185db446cdb1290c1d4f0f9a1f5cb0",
    ])
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    adapter: String,
    tag: String,
    commit: String,
    commit_tree: String,
    sources: Sources,
    cases: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: String,
    path: String,
    ledger_fixtures: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    #[serde(default)]
    reopen: bool,
    version: u32,
    id: String,
    native: String,
    expected_oxap: String,
    mapping: String,
    omissions: String,
    provenance: Provenance,
    advertised_capabilities: BTreeMap<String, String>,
    identity_map: BTreeMap<String, String>,
    #[serde(default)]
    journal_capacity: usize,
    replay_after: Option<u64>,
    #[serde(default)]
    cancel: bool,
    #[serde(default)]
    resolve_extension: bool,
    #[serde(default)]
    prompt_failure: bool,
    #[serde(default)]
    noncanonical_mismatch: String,
    #[serde(default)]
    codec_only: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Provenance {
    repository: String,
    tag: String,
    commit: String,
    commit_tree: String,
    sources: Sources,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    direction: String,
    classification: String,
    fidelity: String,
    #[serde(default)]
    action: String,
    raw: Box<RawValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    index: usize,
    #[serde(rename = "type")]
    kind: String,
    direction: String,
    classification: String,
    fidelity: String,
    #[serde(default)]
    oxap: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Omission {
    index: usize,
    #[serde(rename = "type")]
    kind: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessExit {
    #[serde(rename = "type")]
    kind: String,
    error: String,
}

enum Decoded {
    Inbound(Frame),
    Outbound(Box<Command>),
    Invalid,
    Control,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(&pin().corpus)
}

fn load<T: DeserializeOwned>(path: &Path) -> T {
    let data = std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
    decode_strict(&data).unwrap_or_else(|error| panic!("{path:?}: {error}"))
}

fn safe(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

fn replayed_source() -> (&'static Source, &'static str) {
    let harness = Catalog::embedded().harness("pi").expect("catalog lists pi");
    let version = harness
        .versions
        .iter()
        .find(|version| version.label == pin().corpus_from)
        .expect("catalog lists the version the corpus was recorded at");
    let source = version
        .source("pi")
        .expect("recorded version names its source");
    let component = version.component("pi").expect("recorded version names pi");
    (source, &component.repository)
}

fn decode_step(index: usize, step: &Step) -> Decoded {
    let raw = step.raw.get();
    match step.direction.as_str() {
        "pi-to-host" => {
            let wire = format!("{raw}\n");
            let decoded = read_frame(&mut Cursor::new(wire.into_bytes()), DEFAULT_FRAME_LIMIT)
                .and_then(|line| decode_frame(&line));
            match (step.action == "decode-error", decoded) {
                (true, Err(_)) => Decoded::Invalid,
                (false, Ok(frame)) => Decoded::Inbound(frame),
                (_, outcome) => panic!("frame {index}: production decode gave {outcome:?}"),
            }
        }
        "host-to-pi" => {
            let command = decode_strict::<Command>(raw).map_err(|error| error.to_string());
            let command = command.and_then(|command| {
                command.validate().map_err(|error| error.to_string())?;
                Ok(command)
            });
            if step.action == "decode-error" {
                assert!(command.is_err(), "frame {index} unexpectedly valid");
                return Decoded::Invalid;
            }
            let command = command.unwrap_or_else(|error| panic!("frame {index}: {error}"));
            let wire = encode(&Outbound::Command(Box::new(command.clone())), 0)
                .unwrap_or_else(|error| panic!("frame {index}: {error}"));
            assert_eq!(
                String::from_utf8(wire).unwrap(),
                format!("{raw}\n"),
                "frame {index} is not canonical outbound JSON"
            );
            Decoded::Outbound(Box::new(command))
        }
        "harness-control" => {
            let control: ProcessExit = decode_strict(raw).unwrap();
            assert!(
                step.action == "process-exit"
                    && control.kind == "process_exit"
                    && !control.error.is_empty(),
                "frame {index} is an invalid process-exit control"
            );
            Decoded::Control
        }
        other => panic!("frame {index} has invalid direction {other:?}"),
    }
}

fn frame_type(decoded: &Decoded) -> String {
    match decoded {
        Decoded::Control => "process_exit".into(),
        Decoded::Invalid => "codec-error".into(),
        Decoded::Outbound(command) => command.kind.clone(),
        Decoded::Inbound(Frame::Event(event)) => event.kind.clone(),
        Decoded::Inbound(Frame::ExtensionRequest(_)) => "extension_ui_request".into(),
        Decoded::Inbound(Frame::Response(response)) => format!("response:{}", response.command),
    }
}

fn assert_classifications(
    steps: &[Step],
    decoded: &[Decoded],
    mappings: &[Mapping],
    omissions: &[Omission],
) {
    assert_eq!(
        steps.len(),
        mappings.len(),
        "mappings must cover every frame"
    );
    let mut omitted = BTreeMap::new();
    for omission in omissions {
        assert!(
            omission.index >= 1 && omission.index <= steps.len() && !omission.reason.is_empty()
        );
        assert!(
            omitted.insert(omission.index, omission).is_none(),
            "duplicate omission"
        );
    }
    for (offset, (step, mapping)) in steps.iter().zip(mappings).enumerate() {
        let index = offset + 1;
        let kind = frame_type(&decoded[offset]);
        assert!(
            mapping.index == index
                && mapping.kind == kind
                && mapping.direction == step.direction
                && mapping.classification == step.classification
                && mapping.fidelity == step.fidelity,
            "frame {index} mapping mismatch, type {kind}"
        );
        let omission = omitted.get(&index);
        let consistent = match step.classification.as_str() {
            "mapped" => omission.is_none() && !mapping.oxap.is_empty(),
            "required-unmapped" => {
                omission.is_none() && mapping.oxap.is_empty() && step.fidelity == "unsupported"
            }
            "observed-only" => omission.is_some_and(|o| o.kind == kind) && mapping.oxap.is_empty(),
            other => panic!("frame {index} has invalid classification {other:?}"),
        };
        assert!(consistent, "frame {index} classification is inconsistent");
        assert!(
            [
                "native",
                "normalized",
                "synthesized",
                "lossy",
                "unsupported"
            ]
            .contains(&step.fidelity.as_str()),
            "frame {index} has invalid fidelity"
        );
    }
}

fn assert_actions(case: &Case, steps: &[Step]) {
    let count = |action: &str| steps.iter().filter(|step| step.action == action).count();
    for step in steps {
        assert!(
            [
                "",
                "observe",
                "observe-extension",
                "outbound-only",
                "decode-error",
                "process-exit",
                "cancel",
                "resolve-extension",
                "prompt-failure",
                "state"
            ]
            .contains(&step.action.as_str()),
            "unknown action {:?}",
            step.action
        );
    }
    for (flag, action) in [
        (case.cancel, "cancel"),
        (case.resolve_extension, "resolve-extension"),
        (case.prompt_failure, "prompt-failure"),
    ] {
        assert_eq!(
            usize::from(flag),
            count(action),
            "{action} metadata and actions disagree"
        );
    }
}

fn assert_ledger_evidence(labels: &[String], steps: &[Step], decoded: &[Decoded]) {
    let sent = |kind: &str| {
        decoded
            .iter()
            .any(|d| matches!(d, Decoded::Outbound(c) if c.kind == kind))
    };
    let answered = |kind: &str| {
        sent(kind)
            && decoded.iter().any(|d| matches!(d, Decoded::Inbound(Frame::Response(r)) if r.command == kind && r.success))
    };
    let only = |action: &str| steps.len() == 1 && steps[0].action == action;
    let has = |action: &str| steps.iter().any(|step| step.action == action);
    for label in labels {
        let evidenced = match label.as_str() {
            "message-rejected" => only("prompt-failure"),
            "malformed-command" => only("decode-error"),
            "steer-queued" => decoded.iter().any(
                |d| matches!(d, Decoded::Inbound(Frame::Event(e)) if e.kind == "queue_update"),
            ),
            "steer-injected" => answered(COMMAND_STEER),
            "follow-up-run" => answered(COMMAND_FOLLOW_UP),
            "reconcile-state" => answered(COMMAND_GET_STATE),
            "entries-since" | "no-implied-replay" => answered(COMMAND_GET_ENTRIES),
            "switch-session" | "bound-session-reopen" => answered(COMMAND_SWITCH_SESSION),
            "fork-tree" => answered(COMMAND_FORK),
            "process-exit" => steps
                .iter()
                .any(|s| s.action == "process-exit" && s.direction == "harness-control"),
            "extension-dialog" => has("observe-extension") && has("resolve-extension"),
            _ => true,
        };
        assert!(
            evidenced,
            "ledger label {label:?} lacks executable evidence"
        );
    }
}

fn files(dir: &Path, root: &Path, found: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, root, found);
        } else {
            found.insert(
                path.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

#[test]
fn every_corpus_frame_decodes_and_every_outbound_command_re_encodes_byte_for_byte() {
    let root = root();
    let manifest: Manifest = load(&root.join("manifest.json"));
    let current = pin()
        .source("pi")
        .expect("current version names its source");
    assert!(
        manifest.version == 1
            && manifest.adapter == "pi-rpc-stdio"
            && manifest.tag == current.tag
            && manifest.commit == current.commit
            && manifest.commit_tree == current.tree
            && manifest.sources == pinned_sources(),
        "corpus provenance does not match the catalog pin"
    );
    let (recorded, repository) = replayed_source();
    let mut ids = BTreeSet::new();
    let mut paths = BTreeSet::new();
    let mut covered = BTreeSet::new();
    let mut listed = BTreeSet::from(["manifest.json".to_owned()]);
    for entry in &manifest.cases {
        assert!(
            !entry.id.is_empty()
                && safe(&entry.path)
                && !entry.ledger_fixtures.is_empty()
                && ids.insert(entry.id.clone())
                && paths.insert(entry.path.clone()),
            "invalid manifest entry {:?}",
            entry.id
        );
        for label in &entry.ledger_fixtures {
            assert!(
                LEDGER_FIXTURES.contains(&label.as_str()) && covered.insert(label.clone()),
                "invalid or duplicate ledger fixture {label:?}"
            );
        }
        let dir = root.join(&entry.path);
        let case: Case = load(&dir.join("case.json"));
        let p = &case.provenance;
        assert!(
            case.version == 1
                && case.id == entry.id
                && p.repository == repository
                && p.tag == recorded.tag
                && p.commit == recorded.commit
                && p.commit_tree == recorded.tree
                && p.sources == carried_sources()
                && !case.advertised_capabilities.is_empty()
                && !case.identity_map.is_empty(),
            "{}: invalid case metadata",
            entry.id
        );
        for name in [
            "case.json",
            &case.native,
            &case.expected_oxap,
            &case.mapping,
            &case.omissions,
        ] {
            assert!(
                safe(name) && !name.contains('/'),
                "invalid corpus filename {name:?}"
            );
            listed.insert(format!("{}/{name}", entry.path));
        }
        let native = std::fs::read_to_string(dir.join(&case.native)).unwrap();
        let steps: Vec<Step> = native
            .strip_suffix('\n')
            .unwrap_or(&native)
            .split('\n')
            .map(|line| decode_strict(line).unwrap_or_else(|error| panic!("{}: {error}", entry.id)))
            .collect();
        let decoded: Vec<Decoded> = steps
            .iter()
            .enumerate()
            .map(|(i, step)| decode_step(i + 1, step))
            .collect();
        let mappings: Vec<Mapping> = load(&dir.join(&case.mapping));
        let omissions: Vec<Omission> = load(&dir.join(&case.omissions));
        assert_classifications(&steps, &decoded, &mappings, &omissions);
        assert_actions(&case, &steps);
        assert_ledger_evidence(&entry.ledger_fixtures, &steps, &decoded);
        if case.codec_only || case.prompt_failure {
            let expected = std::fs::read_to_string(dir.join(&case.expected_oxap)).unwrap();
            assert_eq!(
                expected.trim(),
                "null",
                "{}: a case with no run expects no events",
                entry.id
            );
        }
        assert!(
            !case.codec_only || !case.noncanonical_mismatch.is_empty(),
            "{}: a codec-only case must state its mismatch",
            entry.id
        );
        let _ = (case.reopen, case.journal_capacity, case.replay_after);
    }
    let missing: Vec<_> = LEDGER_FIXTURES
        .iter()
        .filter(|label| !covered.contains(**label))
        .collect();
    assert!(
        missing.is_empty(),
        "ledger fixtures with no case: {missing:?}"
    );
    let mut found = BTreeSet::new();
    files(&root, &root, &mut found);
    let unlisted: Vec<_> = found.difference(&listed).collect();
    assert!(unlisted.is_empty(), "unlisted corpus files: {unlisted:?}");
}
