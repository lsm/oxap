use oxap_provider::{retry_after_millis, Attempts};

const EVEN: f64 = 0.5;

#[test]
fn transport_errors_back_off_one_two_and_four_seconds_then_give_up() {
    let mut attempts = Attempts::new(None, None);
    let delays: Vec<_> = (0..4).map(|_| attempts.after_transport_error()).collect();
    assert_eq!(delays, [Some(1000), Some(2000), Some(4000), None]);
}

#[test]
fn the_backoff_is_capped_at_the_maximum_delay() {
    let mut attempts = Attempts::new(Some(1500), None);
    assert_eq!(attempts.after_transport_error(), Some(1000));
    assert_eq!(attempts.after_transport_error(), Some(1500));
}

#[test]
fn transport_errors_and_5xx_share_one_budget_and_a_400_is_not_retried() {
    let mut attempts = Attempts::new(None, None);
    assert_eq!(attempts.after_status(400, None, EVEN), None);
    assert_eq!(attempts.after_transport_error(), Some(1000));
    assert_eq!(attempts.after_status(503, None, EVEN), Some(2000));
    assert_eq!(attempts.after_status(502, None, EVEN), Some(4000));
    assert_eq!(attempts.after_status(500, None, EVEN), None);
    for status in [401, 403, 404, 408, 501] {
        assert_eq!(
            Attempts::new(None, None).after_status(status, None, EVEN),
            None
        );
    }
    assert_eq!(
        Attempts::new(None, None).after_status(504, None, EVEN),
        Some(1000)
    );
}

#[test]
fn a_429_has_its_own_eight_try_budget_doubling_to_the_cap() {
    let mut attempts = Attempts::new(None, None);
    let delays: Vec<_> = (0..9)
        .map(|_| attempts.after_status(429, None, EVEN))
        .collect();
    assert_eq!(
        delays,
        [
            Some(1000),
            Some(2000),
            Some(4000),
            Some(8000),
            Some(16000),
            Some(32000),
            Some(60000),
            Some(60000),
            None
        ]
    );
    assert_eq!(attempts.after_transport_error(), Some(1000));
}

#[test]
fn a_429_and_a_5xx_never_spend_each_others_budget() {
    let mut attempts = Attempts::new(None, Some(2));
    assert_eq!(attempts.after_status(503, None, EVEN), Some(1000));
    assert_eq!(attempts.after_status(429, None, EVEN), Some(1000));
    assert_eq!(attempts.after_status(429, None, EVEN), Some(2000));
    assert_eq!(attempts.after_status(429, None, EVEN), None);
    assert_eq!(attempts.after_status(503, None, EVEN), Some(2000));
}

#[test]
fn a_long_429_budget_keeps_waiting_the_cap_and_never_drops_to_zero() {
    let mut attempts = Attempts::new(None, Some(100));
    let delays: Vec<_> = (0..100)
        .map(|_| attempts.after_status(429, None, EVEN))
        .collect();
    assert!(
        delays[6..].iter().all(|&delay| delay == Some(60000)),
        "{delays:?}"
    );
    assert_eq!(attempts.after_status(429, None, EVEN), None);
}

#[test]
fn a_429_wait_is_jittered_within_twenty_percent_and_never_past_the_cap() {
    let mut low = Attempts::new(Some(10000), None);
    let mut high = Attempts::new(Some(10000), None);
    for used in 0..8u32 {
        let base = (1000u64 << used).min(10000);
        assert_eq!(low.after_status(429, None, 0.0), Some(base * 8 / 10));
        assert_eq!(
            high.after_status(429, None, 1.0),
            Some((base * 12 / 10).min(10000))
        );
    }
    assert_eq!(
        Attempts::new(None, None).after_status(503, None, 1.0),
        Some(1000)
    );
}

#[test]
fn a_server_delay_within_the_maximum_wins_and_one_beyond_it_is_ignored() {
    let mut attempts = Attempts::new(Some(10000), None);
    assert_eq!(attempts.after_status(503, Some(7000), EVEN), Some(7000));
    assert_eq!(attempts.after_status(503, Some(30000), EVEN), Some(2000));
    assert_eq!(attempts.after_status(503, None, EVEN), Some(4000));
    assert_eq!(attempts.after_status(429, Some(9000), 0.0), Some(9000));
}

#[test]
fn retry_after_reads_whole_seconds() {
    assert_eq!(retry_after_millis("7", 0), Some(7000));
    assert_eq!(retry_after_millis(" 12\r\n", 0), Some(12000));
    assert_eq!(retry_after_millis("0", 0), Some(0));
    for value in [
        "soon",
        "",
        "-1",
        "1.5",
        "18446744073709551616",
        "18446744073709552",
    ] {
        assert_eq!(retry_after_millis(value, 0), None, "{value}");
    }
}

#[test]
fn retry_after_reads_an_http_date_as_the_time_left_until_it() {
    let now = 1_445_412_470_000;
    assert_eq!(
        retry_after_millis("Wed, 21 Oct 2015 07:28:00 GMT", now),
        Some(10_000)
    );
    assert_eq!(
        retry_after_millis("Thu, 01 Jan 1970 00:00:10 GMT", 4_000),
        Some(6_000)
    );
    assert_eq!(
        retry_after_millis("Thu, 29 Feb 2024 12:00:00 GMT", 1_709_208_000_000 - 1),
        Some(1)
    );
    assert_eq!(
        retry_after_millis("Wed, 21 Oct 2015 07:28:00 GMT", now + 10_000),
        None
    );
    for value in [
        "Wed, 21 Foo 2015 07:28:00 GMT",
        "Wed, 21 Oct 2015 07:28 GMT",
        "Wed, 21 Oct 2015 07:28:00 PST",
        "21 Oct 2015 07:28:00 GMT",
        "Wed, 21 Oct 99999 07:28:00 GMT",
    ] {
        assert_eq!(retry_after_millis(value, 0), None, "{value}");
    }
}
