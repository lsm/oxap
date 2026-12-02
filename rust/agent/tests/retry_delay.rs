use oxap_agent::retry_delay;
use std::time::Duration;

fn asked(text: &str) -> Option<u64> {
    retry_delay(text).map(|delay| delay.as_millis() as u64)
}

#[test]
fn a_reset_after_duration_is_asked_for_with_a_second_of_margin() {
    assert_eq!(asked("Your quota will reset after 39s"), Some(40_000));
    assert_eq!(asked("reset after 18h31m10s please wait"), Some(66_671_000));
    assert_eq!(asked("Quota will RESET AFTER 10m15s."), Some(616_000));
    assert_eq!(asked("reset after 6s, then try"), Some(7_000));
}

#[test]
fn a_please_retry_in_delay_is_read_in_seconds_or_milliseconds() {
    assert_eq!(asked("Please retry in 30s"), Some(31_000));
    assert_eq!(asked("Please retry in 500ms"), Some(1_500));
    assert_eq!(asked("Please retry in 34.074824224s"), Some(35_074));
}

#[test]
fn a_retry_delay_field_is_read_from_a_json_body() {
    assert_eq!(
        asked(r#"{"error": {"retryDelay": "34.074824224s"}}"#),
        Some(35_074)
    );
}

#[test]
fn text_naming_no_delay_asks_for_none() {
    assert_eq!(asked("Generic error message"), None);
    assert_eq!(asked(""), None);
    assert_eq!(asked("reset after 5x"), None);
    assert_eq!(asked("reset after soon"), None);
    assert_eq!(asked("Please retry in 0s"), None);
    assert_eq!(retry_delay("Please retry in later"), None::<Duration>);
}

#[test]
fn a_delay_too_long_to_count_is_asked_for_as_the_longest_wait() {
    assert_eq!(asked("Please retry in 20000000000000000s"), Some(u64::MAX));
    assert_eq!(
        asked("reset after 9999999999999999h9999999999999999h"),
        Some(u64::MAX)
    );
}
