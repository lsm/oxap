use oxap_inference_serve::{Granted, Grants};

#[test]
fn a_lookup_drops_the_key_of_every_grant_past_its_expiry_not_only_the_one_named() {
    let grants = Grants::default();
    let lapsed = grants.bind("deepseek", "sk-lapsed".into(), 1_000);
    let live = grants.bind("deepseek", "sk-live".into(), i64::MAX);
    assert_eq!(
        grants.lookup(&live, "deepseek", 1_000),
        Granted::Live("sk-live".into())
    );
    assert_eq!(grants.lookup(&lapsed, "deepseek", 999), Granted::Expired);
}

#[test]
fn a_lookup_for_another_provider_still_drops_lapsed_keys() {
    let grants = Grants::default();
    let lapsed = grants.bind("deepseek", "sk-lapsed".into(), 1_000);
    assert_eq!(
        grants.lookup("grant:acme:9", "acme", 1_000),
        Granted::Unknown
    );
    assert_eq!(grants.lookup(&lapsed, "deepseek", 999), Granted::Expired);
}
