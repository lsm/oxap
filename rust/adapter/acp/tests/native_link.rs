use std::path::PathBuf;

use oxap_adapter::Adapter as AdapterContract;
use oxap_adapter_acp::{process::ProcessConfig, Adapter, Config};
use serde_json::Value;

#[test]
fn native_link_matches_shared_corpus() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/adapters/acp-native-links/links.json");
    let corpus: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let cases = corpus["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    let adapter = Adapter::new(Config {
        process: ProcessConfig {
            path: "/synthetic/acp-not-executed".into(),
            dir: std::env::temp_dir().to_string_lossy().into(),
            ..ProcessConfig::default()
        },
        ..Config::default()
    })
    .unwrap();
    let linker = adapter
        .native_linker()
        .expect("acp adapter links native sessions");
    for case in cases {
        assert_eq!(
            linker.native_link(case["native_id"].as_str().unwrap()),
            case["link"].as_str().unwrap(),
            "{}",
            case["id"]
        );
    }
}
