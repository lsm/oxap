use std::path::Path;
use std::process::Command;

#[test]
fn the_provider_hub_recognizes_the_codex_cli_login() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.claude/skills/verify/scripts/rust-codex-cli-import.py");
    let result = Command::new("python3")
        .arg(script)
        .arg(env!("CARGO_BIN_EXE_oxap-rust-hub"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
