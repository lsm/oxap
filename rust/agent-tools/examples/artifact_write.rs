#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{self, Read};

    use oxap_tools::artifact::{ArtifactInput, ArtifactStore};

    let root = std::env::args_os().nth(1).ok_or("artifact root required")?;
    let mut content = Vec::new();
    io::stdin().read_to_end(&mut content)?;
    let store = ArtifactStore::open(root)?;
    let description = std::env::args().nth(2).unwrap_or_default();
    let mut input = ArtifactInput::new(&content);
    input.description = &description;
    let reference = store.write(input)?;
    println!("{}", serde_json::to_string(&reference)?);
    Ok(())
}

#[cfg(not(unix))]
fn main() {}
