use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use oxap_adapter::memory::IdGenerator;

struct TaggedIds {
    tag: String,
    next: AtomicU64,
}

pub fn tagged_ids() -> Arc<dyn IdGenerator> {
    let mut tag = [0u8; 4];
    getrandom::fill(&mut tag).expect("the operating system provides secure entropy");
    Arc::new(TaggedIds {
        tag: tag.iter().map(|byte| format!("{byte:02x}")).collect(),
        next: AtomicU64::new(0),
    })
}

impl IdGenerator for TaggedIds {
    fn new_id(&self, kind: &str) -> String {
        let n = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        if kind == "opencode-message" {
            return format!("msg_oxap{}{n:016}", self.tag);
        }
        format!("{kind}-{}-{n}", self.tag)
    }
}
