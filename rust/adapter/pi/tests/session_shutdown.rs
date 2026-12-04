#![cfg(target_os = "linux")]

use std::path::Path;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use oxap_adapter::{Adapter, OpenRequest};
use oxap_adapter_pi::adapter::{Adapter as PiAdapter, Config};
use oxap_protocol::Participant;

fn thread_count() -> usize {
    std::fs::read_dir("/proc/self/task").unwrap().count()
}

#[test]
fn closing_or_dropping_sessions_releases_their_workers() {
    let root = tempfile::tempdir().unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/session-open.sh");
    let adapter = PiAdapter::new(Config {
        executable: "/bin/sh".into(),
        args: vec![script.to_str().unwrap().into()],
        environment: Some(vec![format!(
            "PI_RPC_LOG={}",
            root.path().join("rpc.log").display()
        )]),
        working_directory: root.path().to_str().unwrap().into(),
        ..Config::default()
    })
    .unwrap();
    let before = thread_count();
    for close in [true, false, true] {
        let session = block_on(adapter.open(OpenRequest {
            participant: Participant {
                id: "user".into(),
                ..Participant::default()
            },
            ..OpenRequest::default()
        }))
        .unwrap();
        if close {
            block_on(session.close()).unwrap();
        }
        drop(session);
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while thread_count() > before {
        assert!(
            Instant::now() < deadline,
            "closed Pi sessions left workers behind: {before} before, {} after",
            thread_count(),
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
