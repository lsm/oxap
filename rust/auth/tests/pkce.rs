use oxap_auth::Pkce;

#[test]
fn pkce_from_the_rfc_7636_octets_matches_its_appendix_b_pair() {
    let octets = [
        116, 24, 223, 180, 151, 153, 224, 37, 79, 250, 96, 125, 216, 173, 187, 186, 22, 212, 37,
        77, 105, 214, 191, 240, 91, 88, 5, 88, 83, 132, 141, 121,
    ];
    let pkce = Pkce::from_octets(&octets);
    assert_eq!(pkce.verifier, "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
    assert_eq!(
        pkce.challenge,
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn pkce_from_counting_octets_matches_the_zig_test_seam() {
    let octets: [u8; 32] = std::array::from_fn(|index| index as u8);
    let pkce = Pkce::from_octets(&octets);
    assert_eq!(pkce.verifier, "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8");
    assert_eq!(
        pkce.challenge,
        "6oZqdX5MOLq_qBJ8vppAnT4fk6AP8UiP9zX8-Rev_9A"
    );
}

#[test]
fn generated_pkce_pairs_are_43_url_safe_characters_and_differ_each_time() {
    let first = Pkce::generate().unwrap();
    let second = Pkce::generate().unwrap();
    for value in [
        &first.verifier,
        &first.challenge,
        &second.verifier,
        &second.challenge,
    ] {
        assert_eq!(value.len(), 43);
        assert!(value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'));
    }
    assert_ne!(first.verifier, second.verifier);
    assert_ne!(first.challenge, second.challenge);
}
