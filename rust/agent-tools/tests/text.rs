use oxap_tools::text::{count_lines, is_binary, line_hash};

#[test]
fn line_hash_matches_the_zig_runtime_at_every_wyhash_length_class() {
    let cases: [(&str, &str); 12] = [
        ("", "0409638ee2bde459"),
        ("a", "28d2053309d28531"),
        ("abc", "02a4f1d7cb516c72"),
        ("abcd", "48dfe2b09ab52113"),
        ("one", "b237bd749962a443"),
        ("two", "775195f5b5c1888e"),
        ("0123456789abcdef", "c304e72c387cd229"),
        ("0123456789abcdefg", "b496f8f306600195"),
        (
            "the quick brown fox jumps over the lazy dog ...",
            "d5308a046aceb275",
        ),
        (
            "the quick brown fox jumps over the lazy dog ....",
            "640eb8850435e1e0",
        ),
        (
            "the quick brown fox jumps over the lazy dog .....",
            "c141af3f92113e28",
        ),
        (
            "the quick brown fox jumps over the lazy dog, then the quick brown fox jumps again over 100 lazy dogs!",
            "f8d81f30c5ac5ac3",
        ),
    ];
    for (line, want) in cases {
        assert_eq!(line_hash(line.as_bytes()), want, "{} bytes", line.len());
    }
    let base = b"abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-_abcdefghijklmnopqrstuvwxyz0123456789";
    let prefixes: [(usize, &str); 8] = [
        (8, "333d6907eca8bd83"),
        (12, "7ab8f540de52cb18"),
        (15, "e26eff3f7bf37db3"),
        (32, "040154bacbe81abc"),
        (33, "6d07bff9f1bb2b28"),
        (80, "5e47440252504486"),
        (96, "5ac1b14fa6c83493"),
        (97, "99582d4cd7d8a6e8"),
    ];
    for (len, want) in prefixes {
        assert_eq!(line_hash(&base[..len]), want, "{len} bytes");
    }
}

#[test]
fn a_nul_byte_marks_binary_only_within_the_first_4096_bytes() {
    assert!(!is_binary(b""));
    assert!(!is_binary(b"abc"));
    assert!(is_binary(b"a\0b"));
    let mut boundary = [b'a'; 4097];
    boundary[4095] = 0;
    assert!(is_binary(&boundary));
    boundary[4095] = b'a';
    boundary[4096] = 0;
    assert!(!is_binary(&boundary));
}

#[test]
fn count_lines_ignores_one_trailing_newline() {
    assert_eq!(count_lines(b""), 0);
    assert_eq!(count_lines(b"a"), 1);
    assert_eq!(count_lines(b"a\n"), 1);
    assert_eq!(count_lines(b"a\nb"), 2);
    assert_eq!(count_lines(b"a\n\n"), 2);
}
