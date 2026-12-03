#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use oxap_tools::artifact::{ArtifactStore, ListFilter};

    let mut args = std::env::args().skip(1);
    let root = args.next().ok_or("artifact root required")?;
    let store = ArtifactStore::open(root)?;
    match args.next().as_deref() {
        Some("read") => {
            let id = args.next().ok_or("artifact ID required")?;
            println!("{}", serde_json::to_string(&store.read(&id)?)?);
        }
        Some("list") => {
            let mime = args.next();
            let prefix = args.next();
            let rows = store.list(ListFilter {
                mime_type: mime.as_deref(),
                artifact_id_prefix: prefix.as_deref(),
            })?;
            println!("{}", serde_json::to_string(&rows)?);
        }
        _ => return Err("read or list required".into()),
    }
    Ok(())
}

#[cfg(not(unix))]
fn main() {}
