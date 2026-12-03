use oxap_validation::re2::{compile, Compiled, Pattern};

fn regex(pattern: &str) -> Pattern {
    match compile(pattern) {
        Compiled::Regex(regex) => regex,
        _ => panic!("{pattern} did not compile"),
    }
}

#[test]
fn a_compiled_pattern_matches_the_whole_text() {
    let digits = regex("[0-9]+");
    assert_eq!(digits.matches("2026"), Some(true));
    assert_eq!(digits.matches("v2026"), Some(false));
    assert_eq!(
        regex(".*(?:ready).*").matches("server ready on 8080"),
        Some(true)
    );
}

#[test]
fn malformed_and_oversized_patterns_are_invalid() {
    assert!(matches!(compile("("), Compiled::Invalid));
    assert!(matches!(compile("a{1001}"), Compiled::Invalid));
    assert!(matches!(compile(r"\p{NotAScript}"), Compiled::Invalid));
}

#[test]
fn a_pattern_naming_an_unassigned_character_is_unsupported() {
    assert!(matches!(compile("\u{0378}"), Compiled::Unsupported));
}

#[test]
fn text_holding_an_unassigned_character_has_no_answer() {
    assert_eq!(regex(".*").matches("a\u{0378}b"), None);
}

#[test]
fn a_pattern_names_a_unicode_script_only_when_it_uses_one_of_the_four_zig_reads() {
    assert!(regex(r"\p{Tai_Yo}").names_unicode_script());
    assert!(!regex("caf..").names_unicode_script());
}
