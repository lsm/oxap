use oxap_inference_serve::{Runner, CODE_CREDENTIAL_MISSING};
use oxap_provider::{UsageClock, UsageStatus};
use oxap_provider_catalog::{Catalog, EnvironmentValue, StoredCredential};

const RECORDED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../.claude/skills/verify/scripts/opencode-go-usage.json"
));
const PLAN: &str = "opencode-go";

fn read(runner: &Runner, id: &str) -> (UsageStatus, usize, Vec<String>) {
    let mut sent = Vec::new();
    let now = UsageClock {
        monotonic_millis: 0,
        unix_seconds: 1_797_681_600,
    };
    let reading = runner.usage(id, now, &mut |_, authorization| {
        sent.push(authorization.to_owned());
        Ok((200, RECORDED.as_bytes().to_vec()))
    });
    assert_eq!(reading.provider_id, id);
    (reading.usage_status, reading.meters.len(), sent)
}

fn runner(environment: &[(&str, &str)], held: Option<(&'static str, StoredCredential)>) -> Runner {
    let mut catalog = Catalog::embedded().clone();
    let row = catalog.providers.iter_mut().find(|row| row.id == PLAN);
    row.unwrap().auth.push("oauth".into());
    Runner {
        catalog,
        environment: environment
            .iter()
            .map(|(name, value)| EnvironmentValue::new(*name, *value))
            .collect(),
        stored: Some(Box::new(move |id| {
            held.as_ref()
                .filter(|(group, _)| *group == id)
                .map(|(_, credential)| credential.clone())
        })),
        ..Runner::default()
    }
}

fn api_key(key: &str) -> StoredCredential {
    StoredCredential {
        api_key: Some(key.into()),
        oauth_access: None,
    }
}

#[test]
fn usage_sends_the_environment_key_then_the_stored_key_of_the_row_or_its_group() {
    let ok = |key: &str| (UsageStatus::Ok, 3, vec![format!("Bearer {key}")]);
    let environment = [("OPENCODE_API_KEY", "from-environment")];
    let stored = |group| Some((group, api_key("from-store")));
    let both = runner(&environment, stored("opencode"));
    assert_eq!(read(&both, PLAN), ok("from-environment"));
    assert_eq!(read(&both, PLAN), (UsageStatus::Ok, 3, vec![]));
    assert_eq!(
        read(&runner(&[], stored("opencode")), PLAN),
        ok("from-store")
    );
    assert_eq!(read(&runner(&[], stored(PLAN)), PLAN), ok("from-store"));
}

#[test]
fn usage_without_an_api_key_or_a_readable_override_file_is_unavailable_and_sends_nothing() {
    let unavailable = (UsageStatus::Unavailable, 0, vec![]);
    let environment = [("OPENCODE_API_KEY", "key")];
    let login = StoredCredential {
        api_key: None,
        oauth_access: Some("access".into()),
    };
    assert_eq!(read(&runner(&[], None), PLAN), unavailable);
    assert_eq!(
        read(
            &runner(&[("OPENCODE_API_KEY", "")], Some(("opencode", api_key("")))),
            PLAN
        ),
        unavailable
    );
    assert_eq!(
        read(&runner(&[], Some(("opencode", login))), PLAN),
        unavailable
    );
    let mut unreadable = runner(&environment, None);
    assert_eq!(read(&unreadable, PLAN).0, UsageStatus::Ok);
    unreadable.overrides_unreadable = true;
    assert_eq!(read(&unreadable, PLAN), unavailable);
    let mut withheld = runner(&[], Some(("opencode", api_key("key"))));
    let row = withheld
        .catalog
        .providers
        .iter_mut()
        .find(|row| row.id == PLAN);
    row.unwrap().withholds_stored = true;
    assert_eq!(read(&withheld, PLAN), unavailable);
    for id in ["kimi", "no-such-provider"] {
        let unsupported = (UsageStatus::Unsupported, 0, vec![]);
        assert_eq!(
            read(&runner(&[("KIMI_API_KEY", "key")], None), id),
            unsupported
        );
    }
}

#[test]
fn usage_adds_the_rate_limits_of_the_credential_in_use() {
    let observed = |environment: &[(&str, &str)], held, id: &str| {
        let mut runner = runner(environment, held);
        runner.now = Some(std::sync::Arc::new(|| 1_797_681_600_000));
        let limits = [("x-ratelimit-remaining-requests", "59")];
        runner.rates.observe(id, "key", limits, 1_797_681_600_000);
        runner
    };
    let login = StoredCredential {
        api_key: None,
        oauth_access: Some("key".into()),
    };
    let plan = observed(&[("OPENCODE_API_KEY", "key")], None, PLAN);
    assert_eq!(read(&plan, PLAN).0, UsageStatus::Ok);
    assert_eq!(read(&plan, PLAN).1, 4);
    let signed_in = observed(&[], Some(("opencode", login)), PLAN);
    assert_eq!(read(&signed_in, PLAN), (UsageStatus::Ok, 1, vec![]));
    for (id, name, without) in [
        ("openai", "OPENAI_API_KEY", UsageStatus::Unavailable),
        ("anthropic", "ANTHROPIC_API_KEY", UsageStatus::Unavailable),
        ("kimi", "KIMI_API_KEY", UsageStatus::Unsupported),
    ] {
        let same = observed(&[(name, "key")], None, id);
        assert_eq!(read(&same, id), (UsageStatus::Ok, 1, vec![]), "{id}");
        let other = observed(&[(name, "another")], None, id);
        assert_eq!(read(&other, id), (without, 0, vec![]), "{id}");
    }
}

#[test]
fn a_grant_reads_only_its_own_rate_limits_while_it_lives() {
    let clock = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(1_000));
    let mut runner = runner(&[("OPENCODE_API_KEY", "configured")], None);
    let now = clock.clone();
    runner.now = Some(std::sync::Arc::new(move || {
        now.load(std::sync::atomic::Ordering::SeqCst)
    }));
    for (key, remaining) in [("configured", "1"), ("granted", "2")] {
        let limits = [("x-ratelimit-remaining-requests", remaining)];
        runner.rates.observe(PLAN, key, limits, 1_000);
    }
    let used = runner.grants.bind(PLAN, "granted".into(), 5_000);
    let fresh = runner.grants.bind(PLAN, "unused".into(), 5_000);
    let reading = runner.granted_usage(PLAN, &used).unwrap();
    assert_eq!(reading.usage_status, UsageStatus::Ok);
    assert_eq!(reading.meters.len(), 1);
    assert_eq!(reading.meters[0].remaining.as_deref(), Some("2"));
    let unread = runner.granted_usage(PLAN, &fresh).unwrap();
    assert_eq!(unread.usage_status, UsageStatus::Unavailable);
    assert!(unread.meters.is_empty());
    let refused = |id, reference: &str| runner.granted_usage(id, reference).unwrap_err().code;
    assert_eq!(refused("openai", &used), CODE_CREDENTIAL_MISSING);
    assert_eq!(refused(PLAN, "grant:none"), CODE_CREDENTIAL_MISSING);
    clock.store(5_000, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(refused(PLAN, &used), CODE_CREDENTIAL_MISSING);
}
