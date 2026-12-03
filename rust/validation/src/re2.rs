pub use crate::state::name_pattern::Pattern;

pub enum Compiled {
    Regex(Pattern),
    Invalid,
    Unsupported,
}

pub fn compile(pattern: &str) -> Compiled {
    match crate::state::name_pattern::compile(pattern) {
        Ok(Some(pattern)) => Compiled::Regex(pattern),
        Ok(None) => Compiled::Unsupported,
        Err(()) => Compiled::Invalid,
    }
}
