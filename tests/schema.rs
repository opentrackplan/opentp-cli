use opentp::{
    parser::parse,
    validation::{
        constraints::*,
        schema::{File, issues},
    },
};
use serde_json::{Value, json};

#[test]
fn formats_match_the_supported_spec() {
    let field: Value =
        serde_json::from_str(include_str!("../schemas/spec/field.schema.json")).unwrap();
    assert_eq!(field["definitions"]["format"]["enum"], json!(FORMATS));
    let cases: Vec<(String, Vec<String>, Vec<String>)> =
        serde_json::from_str(include_str!("compat/formats.json")).unwrap();
    for (name, valid, invalid) in cases {
        for s in valid {
            assert!(matches_format(&name, &s), "{name}: {s}")
        }
        for s in invalid {
            assert!(!matches_format(&name, &s), "{name}: {s}")
        }
    }
    assert!(matches_format("hostname", "not a host name"));
}
#[test]
fn constraint_diagnostics() {
    for (s, n) in [
        ("", 0),
        ("abc", 3),
        ("😀", 1),
        ("日本語", 3),
        ("e\u{301}", 2),
    ] {
        assert!(string_problems(s, &json!({"minLength":n,"maxLength":n}), true).is_empty());
    }
    assert_eq!(
        string_problems(
            "😀😀😀",
            &json!({"minLength":4,"maxLength":2,"pattern":"^a","format":"email"}),
            false
        ),
        [
            "Expected length >= 4",
            "Expected length <= 2",
            "Value does not match pattern \"^a\"",
            "Value is not a valid email"
        ]
    );
    for (s, p) in [("x😀y", "^x.y$"), ("xay", "a")] {
        assert!(string_problems(s, &json!({"pattern":p}), true).is_empty())
    }
    assert!(string_problems("a", &json!({"pattern":"("}), false).is_empty());
    assert!(
        string_problems("a", &json!({"pattern":"("}), true)[0]
            .starts_with("Invalid regex pattern \"(\": SyntaxError: ")
    );
    assert_eq!(
        number_problems(
            5.,
            &json!({"minimum":6,"maximum":4,"exclusiveMinimum":5,"exclusiveMaximum":5,"multipleOf":2})
        ),
        [
            "Expected >= 6",
            "Expected <= 4",
            "Expected > 5",
            "Expected < 5",
            "Expected multipleOf 2"
        ]
    );
    assert!(number_problems(0.3, &json!({"multipleOf":0.1})).is_empty());
    let check = json!({"maxLength":3,"maximum":10});
    assert_eq!(portable(&json!("abcd"), &check), ["Expected length <= 3"]);
    assert_eq!(portable(&json!(11), &check), ["Expected <= 10"]);
    assert!(portable(&json!(true), &check).is_empty());
}
#[test]
fn offline_schema_and_precise_paths() {
    let cases: Value = serde_json::from_str(include_str!("compat/contracts.json")).unwrap();
    for (name, data) in cases["inputs"].as_object().unwrap() {
        if !name.starts_with("examples/") && !name.starts_with("tests/data/coverage-valid/") {
            continue;
        }
        if !name.ends_with(".yaml") && !name.ends_with(".yml") {
            continue;
        }
        let doc = parse(data.as_str().unwrap()).unwrap().value;
        let f = if name.contains("opentp.cli.") {
            File::Settings
        } else if name.contains("opentp.") {
            File::Plan
        } else if name.contains("/dictionaries/") {
            File::Dict
        } else {
            File::Event
        };
        let errors = issues(f, &doc);
        assert!(errors.is_empty(), "{name}: {errors:?}");
    }
    let mut event = json!({"opentp":"2026-09","event":{"key":"e","taxonomy":{},"payload":{"schema":{"f":{"required":"true"}}}}});
    let errors = issues(File::Event, &event);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].path, "payload.schema.f.required");
    assert_eq!(errors[0].message, "Expected boolean, got string");
    for bad in [
        json!({"type":"object"}),
        json!({"type":"string","value":2}),
        json!({"enum":[]}),
        json!({"dict":"a","value":"b"}),
        json!({"required":false,"value":1}),
        json!({"policy":"fixed"}),
        json!({"unknown":true}),
        json!({"multipleOf":0}),
        json!({"x-opentp":{}}),
    ] {
        event["event"]["payload"]["schema"]["f"] = bad;
        assert!(!issues(File::Event, &event).is_empty(), "{event}")
    }
    let dict = json!({"opentp":"2026-09","dict":{"type":"string","values":["ok",1]}});
    let errors = issues(File::Dict, &dict);
    assert_eq!(errors[0].path, "dict.values[1]");
    assert_eq!(errors[0].message, "Expected string, got number");
}
