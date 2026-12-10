use serde_json::Value;

pub(crate) fn parse(_input: &[u8]) -> Result<Value, String> {
    Err("unavailable: the Rust server reads JSON only".into())
}
