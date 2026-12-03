#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use oxap_tools::artifact::{ArtifactInput, ArtifactStore, EvictionPolicy, ListFilter};

    let args: Vec<_> = std::env::args().skip(1).collect();
    let [root, limit, command @ ..] = args.as_slice() else {
        return Err("expected root, limit, and optional command".into());
    };
    let limit = if limit == "-" {
        None
    } else {
        Some(limit.parse()?)
    };
    let store = match root.as_str() {
        "home" => ArtifactStore::open_default(limit)?,
        "." => ArtifactStore::open_in_place(limit)?,
        path => ArtifactStore::open_with_limit(path, limit)?,
    };
    match command {
        [] => {}
        [op, content] if op == "write" => {
            store.write(ArtifactInput::new(content.as_bytes()))?;
        }
        [op, age, now] if op == "expire" => {
            store.evict(EvictionPolicy {
                older_than_ms: Some(age.parse()?),
                now_ms: Some(now.parse()?),
                ..EvictionPolicy::default()
            })?;
        }
        _ => return Err("expected write <content> or expire <age> <now>".into()),
    }
    let rows = store.list(ListFilter::default())?;
    println!("{}", serde_json::to_string(&rows)?);
    Ok(())
}

#[cfg(not(unix))]
fn main() {}
