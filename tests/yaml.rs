use opentp::{
    model::js_order,
    parser::{edit::set_event_key, parse, source},
};
use serde_json::json;

#[test]
fn scalar_types_and_key_order() {
    let mut doc=parse("payload:\n  current: \"2\"\n  \"2\": { schema: { a: { value: 2 } } }\n  \"1\": { schema: { a: { value: 1 } } }\n  10: { schema: {} }\n  v0: { schema: {} }\n").unwrap();
    let keys = |v: &serde_json::Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(
        keys(&doc.value["payload"]),
        ["current", "2", "1", "10", "v0"]
    );
    js_order(&mut doc.value);
    assert_eq!(
        keys(&doc.value["payload"]),
        ["1", "2", "10", "current", "v0"]
    );
    assert_eq!(doc.value["payload"]["2"]["schema"]["a"]["value"], 2);
    assert_eq!(keys(&parse("b: 1\na: 2\n").unwrap().value), ["b", "a"]);
    let doc =
        parse("base: &v { \"2\": x, \"1\": y }\ncopy: *v\nlist: [*v, { \"3\": z, \"0\": w }]\n")
            .unwrap();
    assert_eq!(keys(&doc.value["copy"]), ["2", "1"]);
    assert_eq!(keys(&doc.value["list"][1]), ["3", "0"]);
    assert_eq!(parse("").unwrap().value, json!(null));
    assert_eq!(parse("- 1\n- two\n").unwrap().value, json!([1, "two"]));
    assert_eq!(
        parse("[0012, 0x11, false, True, yes, null, 2.5, '2', 2026-09, !!str 123]")
            .unwrap()
            .value,
        json!([12, 17, false, true, "yes", null, 2.5, "2", "2026-09", "123"])
    );
}
#[test]
fn parse_errors() {
    for (input, why) in [
        ("a: [1, 2\nb: c\n", "line"),
        ("a: 1\na: 2\n", "unique"),
        ("a: 1\n---\nb: 2\n", "multiple documents"),
    ] {
        let err = parse(input).unwrap_err();
        assert!(err.contains(why) && err.contains("column"), "{err}");
    }
}
#[test]
fn merge_keys() {
    let s = "a: &base { x: 1 }\nb: { <<: *base, y: 2 }\nc: { \"<<\": quoted, nested: [{ '<<': single }, { <<: { z: 3 } }] }\nd: *base\ne: { f: &m { <<: { w: 1 } } }\ng: *m\n";
    assert_eq!(
        parse(s).unwrap().merges,
        ["b.<<", "c.nested[1].<<", "e.f.<<"]
    );
    for input in ["a: { \"<<\": 1 }", "just text"] {
        assert!(parse(input).unwrap().merges.is_empty())
    }
}

#[test]
fn key_edits_preserve_unrelated_bytes() {
    for s in [
        "# header\nopentp: 2026-09   # header\n\nevent:\n    key: wrong     # the key\n\n    taxonomy: { action: 'Clicks' }\n    payload:\n        current: \"2\"\n        \"2\": { schema: {} }\n        \"1\": { schema: {} }\n",
        "event:\n  key: 'wrong'\n",
        "event:\n  key: !!str wrong\n",
        "event:\n  key: &k wrong\n",
        "opentp: 2026-09\r\nevent:\r\n  key: wrong\r\n  x-a: 1\r\n",
        "\u{feff}event:\n  key: wrong\n",
        "event: {key: wrong, taxonomy: {}}",
        "# 日本語\n\nevent:\n  key: wrong # note",
    ] {
        assert_eq!(source(s).unwrap().value["event"]["key"], "wrong");
        assert_eq!(
            set_event_key(s, "auth::login").unwrap(),
            s.replace("wrong", "auth::login")
        );
    }
    for (input, key, expected) in [
        ("event:\n  key: 'old'\n", "it's", "event:\n  key: 'it''s'\n"),
        (
            "event:\n  key: \"old\"\n",
            "say \"hi\"",
            "event:\n  key: \"say \\\"hi\\\"\"\n",
        ),
        (
            "event:\n  key: |\n    old\n  taxonomy: {}\n",
            "new",
            "event:\n  key: \"new\"\n  taxonomy: {}\n",
        ),
        (
            "event: { key: old, taxonomy: {} }\n",
            "a,b",
            "event: { key: \"a,b\", taxonomy: {} }\n",
        ),
    ] {
        assert_eq!(set_event_key(input, key).unwrap(), expected)
    }
    for key in ["123", "true", "a #b"] {
        assert_eq!(
            set_event_key("event:\n  key: old\n", key).unwrap(),
            format!("event:\n  key: \"{key}\"\n")
        )
    }
}
#[test]
fn key_edits_reject_ambiguous_documents() {
    for (input, reason) in [
        ("base: &e { key: old }\nevent: *e\n", "not a mapping"),
        ("x-acme: &k old\nevent:\n  key: *k\n", "not a scalar"),
        ("event:\n  taxonomy: {}\n", "not a scalar"),
        (
            "event:\n  key: &k old\n  x-acme-previous: *k\n",
            "carries the anchor &k",
        ),
        ("event:\n  key: old\n  key: other\n", "cannot be read"),
        ("event:\n  key: old\n---\nevent: {}\n", "cannot be read"),
        ("- event\n", "not a mapping"),
    ] {
        let err = set_event_key(input, "new").unwrap_err();
        assert!(err.contains(reason), "{err}");
    }
}
#[test]
fn non_finite_numbers_cannot_pass_as_strings() {
    for s in [".nan", ".NaN", ".NAN", ".Inf", "+.inf", "-.INF", "1.2e+400"] {
        let message = parse(&format!("value: {s}\n")).unwrap_err();
        assert!(
            message.contains("finite number") && message.contains("column 8"),
            "{message}"
        );
        for explicit in [format!("\"{s}\""), format!("!!str {s}")] {
            assert_eq!(
                parse(&format!("value: {explicit}")).unwrap().value["value"],
                s
            );
        }
        let doc = json!({"value":s});
        let yaml = opentp::parser::yaml::stringify(&doc);
        assert_eq!(parse(&yaml).unwrap().value, doc);
    }
    for s in ["inf", "NaN", "x.inf", "NaN1", "-.nan", ".nAn"] {
        assert_eq!(parse(s).unwrap().value, s);
    }
}

#[test]
fn multiline_and_long_quoted_values_are_lossless() {
    let doc = json!({"outer":{"item":[
        "  \n", "\n   \n", "\n\n", "a\nb ", " leading space\n\nnext\n",
        format!("first\n{}end","two words ".repeat(20)),format!("@{}","🧭".repeat(150)),
        format!("string: {}","abc\\\\x".repeat(90)),
        format!("before\n{}\n  note\nend\n","word ".repeat(26))
    ]}});
    let generated = opentp::parser::yaml::stringify(&doc);
    assert_eq!(parse(&generated).unwrap().value, doc, "{generated}");
    assert!(generated.contains(">-"));
}
#[test]
fn numeric_identity_and_rendering() {
    use opentp::{model::display, parser::yaml::stringify};
    let values = parse(
        r#"[0, -0.0, 0x0, 0o0, 9007199254740992, 9007199254740993, 0x20000000000001, "9007199254740993", 1e-6, -1.5e-7, 1e20, 1e21]"#,
    ).unwrap().value;
    for i in [1, 2, 3] {
        assert_eq!(values[0], values[i]);
    }
    assert_eq!(display(&values[1]), "0");
    assert_eq!(values[4], values[5]);
    assert_eq!(values[4], values[6]);
    assert_eq!(values[7], "9007199254740993");
    assert_eq!(display(&values[8]), "0.000001");
    assert_eq!(display(&values[9]), "-1.5e-7");
    assert_eq!(display(&values[10]), "100000000000000000000");
    assert_eq!(display(&values[11]), "1e+21");
    let rendered = stringify(&values);
    assert!(rendered.starts_with("- 0\n- -0\n"));
    assert_eq!(parse(&rendered).unwrap().value, values);

    // In a power-of-two radix, distinguish an exact tie from a single
    // extra low bit beyond the width of a machine integer.
    let remainder = "0".repeat(40);
    let half = parse(&format!("0x20000000000001{remainder}0"))
        .unwrap()
        .value;
    let above = parse(&format!("0x20000000000001{remainder}1"))
        .unwrap()
        .value;
    assert_eq!(
        half.as_f64().unwrap().to_bits() + 1,
        above.as_f64().unwrap().to_bits()
    );
    assert!(
        parse(&format!("0x1{}", "0".repeat(256)))
            .unwrap_err()
            .contains("finite number")
    );
}

#[test]
fn string_round_trips_and_scalar_resolution() {
    let fixtures: serde_json::Value =
        serde_json::from_str(include_str!("compat/yaml.json")).unwrap();
    for row in fixtures["cases"].as_array().unwrap() {
        let doc = json!({"outer":{"item":{"key":row[0]}}});
        let yaml = opentp::parser::yaml::stringify(&doc);
        assert_eq!(parse(&yaml).unwrap().value, doc, "{yaml}");
        assert!(!yaml.contains('\u{fffd}'));
        // Ambiguous whitespace and escape sequences only require lossless output.
        if let Some(expected) = row[1].as_str() {
            assert_eq!(yaml, expected);
        }
    }
    for row in fixtures["typed"].as_array().unwrap() {
        let input = format!("k: {}\n", row[0].as_str().unwrap());
        let result = parse(&input);
        if let Some(expected) = row.get(1) {
            let value = result.unwrap().value;
            if expected.is_number() {
                assert_eq!(value["k"].as_f64(), expected.as_f64(), "{input}");
            } else {
                assert_eq!(value["k"], *expected, "{input}");
            }
        } else {
            assert!(result.unwrap_err().contains("finite number"), "{input}");
        }
    }
}
