use std::fs::{self, File};
use std::time::{Duration, SystemTime};

use oxap_provider::{home_listing_cache, ListingCache, LISTING_MAX_AGE, MAX_LISTING_BYTES};

const LISTING: &[u8] = br#"{"object":"list","data":[{"id":"deepseek-v4-flash"}]}"#;

fn cache_in(dir: &tempfile::TempDir) -> ListingCache {
    ListingCache {
        dir: Some(dir.path().join("model_catalog")),
    }
}

fn age(cache: &ListingCache, name: &str, by: Duration) {
    let path = cache.dir.as_ref().unwrap().join(name);
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - by)
        .unwrap();
}

fn ids(cache: &ListingCache, name: &str, max_age: Option<Duration>) -> Option<Vec<String>> {
    cache
        .load(name, max_age)
        .map(|models| models.into_iter().map(|model| model.id).collect())
}

#[test]
fn a_saved_listing_loads_until_it_is_older_than_a_day_and_then_only_without_a_limit() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(&dir);
    cache.save("catalog-deepseek.json", LISTING);
    let want = Some(vec!["deepseek-v4-flash".to_owned()]);
    assert_eq!(
        ids(&cache, "catalog-deepseek.json", Some(LISTING_MAX_AGE)),
        want
    );
    age(
        &cache,
        "catalog-deepseek.json",
        Duration::from_secs(25 * 60 * 60),
    );
    assert!(!cache.fresh("catalog-deepseek.json", LISTING_MAX_AGE));
    assert_eq!(
        ids(&cache, "catalog-deepseek.json", Some(LISTING_MAX_AGE)),
        None
    );
    assert_eq!(ids(&cache, "catalog-deepseek.json", None), want);
}

#[test]
fn a_cached_body_that_is_not_a_usable_listing_is_not_served() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(&dir);
    cache.save("empty.json", br#"{"data":[]}"#);
    cache.save("broken.json", b"not json");
    let mut oversized = br#"{"data":[{"id":"big"}],"pad":""#.to_vec();
    oversized.resize(MAX_LISTING_BYTES, b' ');
    oversized.extend_from_slice(br#""}"#);
    cache.save("oversized.json", &oversized);
    for name in ["empty.json", "broken.json", "oversized.json", "absent.json"] {
        assert_eq!(ids(&cache, name, None), None, "{name}");
    }
}

#[test]
fn a_refusal_marker_tells_a_key_refusal_from_a_plain_one_and_is_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(&dir);
    assert!(!cache.refusal_remembered("catalog-kimi.refused"));
    cache.remember_refusal("catalog-kimi.refused", true);
    assert!(cache.refusal_remembered("catalog-kimi.refused"));
    assert!(cache.remembered_key_refusal("catalog-kimi.refused"));
    cache.remember_refusal("catalog-kimi.refused", false);
    assert!(cache.refusal_remembered("catalog-kimi.refused"));
    assert!(!cache.remembered_key_refusal("catalog-kimi.refused"));
    cache.forget("catalog-kimi.refused");
    assert!(!cache.refusal_remembered("catalog-kimi.refused"));
}

#[test]
fn a_cache_without_a_directory_writes_nothing_and_serves_nothing() {
    let cache = ListingCache::default();
    cache.save("catalog-deepseek.json", LISTING);
    cache.remember_refusal("catalog-deepseek.refused", true);
    assert_eq!(ids(&cache, "catalog-deepseek.json", None), None);
    assert!(!cache.fresh("catalog-deepseek.json", LISTING_MAX_AGE));
    assert!(!cache.refusal_remembered("catalog-deepseek.refused"));
}

#[cfg(unix)]
#[test]
fn the_cache_directory_and_its_files_are_private_to_the_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(&dir);
    cache.save("catalog-deepseek.json", LISTING);
    cache.remember_refusal("catalog-deepseek.refused", true);
    let root = cache.dir.clone().unwrap();
    let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&root), 0o700);
    assert_eq!(mode(&root.join("catalog-deepseek.json")), 0o600);
    assert_eq!(mode(&root.join("catalog-deepseek.refused")), 0o600);
    let names: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

#[test]
fn the_home_listing_cache_lives_under_oxap() {
    let home = std::path::Path::new("/home/someone");
    assert_eq!(
        home_listing_cache(home).dir,
        Some(home.join(".oxap").join("model_catalog"))
    );
}
