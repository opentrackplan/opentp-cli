use opentp::{checks::pattern, transforms};
use serde_json::json;

#[test]
fn ecmascript_patterns() {
    assert!(pattern::matches(r"(?<=item-)\p{L}+$", "u", "item-ä").unwrap());
    assert!(pattern::matches(r"^(.)\1$", "u", "🐋🐋").unwrap());
    assert!(pattern::check("[", "u").is_err());
    assert_eq!(pattern::remove("[^a-z]", "a1b2c").unwrap(), "abc");
    for _ in 0..3 {
        assert!(pattern::matches("test", "g", "test").unwrap())
    }
}

#[test]
fn unicode_and_non_unicode_patterns() {
    for (p, flags, s, wanted) in [
        ("^.$", "u", "😀", true),
        ("^.$", "", "😀", false),
        (r"^..$", "", "😀", true),
        (r"^\u{1F600}$", "u", "😀", true),
        (r"^(?<first>\w+)-\k<first>$", "u", "aa-aa", true),
        (r"[\p{Letter}&&\p{ASCII}]", "v", "Z", true),
        (r"[\p{Letter}&&\p{ASCII}]", "v", "Я", false),
        (r"^\b\w+\b$", "u", "München", false),
        (r"^\d+$", "u", "١", false),
        (r"^a.b$", "is", "a\nB", true),
        (r"^b$", "mi", "a\nB\nc", true),
        ("a", "y", "ba", false),
        ("a", "dg", "ba", true),
        (r"^(?!test).*", "u", "testing", false),
        ("^x$", "u", "x\n", false),
    ] {
        assert_eq!(
            pattern::matches(p, flags, s),
            Ok(wanted),
            "/{p}/{flags} for {s:?}"
        );
    }
    for flags in ["iuu", "x", "uv", "I", " v"] {
        assert!(pattern::check("a", flags).is_err(), "{flags}");
    }
    for invalid in ["(", "[", "*", "a{4,2}", "[z-a]", r"\a", r"\", r"\p{Maybe}"] {
        assert!(pattern::check(invalid, "u").is_err(), "{invalid}");
    }
}

#[test]
fn character_ranges_in_keys() {
    let v = json!({"chars":r"a-zA-Z0-9_\-А-Яа-я"});
    assert_eq!(
        transforms::apply("keep", &v, " Foo_1-Тест 😀 ++").unwrap(),
        "Foo_1-Тест"
    );
    assert_eq!(
        transforms::apply("trim", &json!({"chars":r"\s_\-"}), "_- A - B _-").unwrap(),
        "A - B"
    );
    assert_eq!(
        transforms::apply("keep", &json!({"chars":"0-9"}), "a12🦀34").unwrap(),
        "1234"
    );
    assert!(transforms::apply("keep", &json!({"chars":"z-a"}), "test").is_err());
}
