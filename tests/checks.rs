use opentp::{
    checks::{
        plugins::Plugins,
        webhook::{Client, Failure},
        *,
    },
    config::settings::Severity::*,
    validation::document::CheckRef,
};
use serde_json::{Value, json};

#[test]
fn check_environment() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("echo");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("index.js"),
        r#"export default { name:"echo", validate(value, params) {
        return value===params?{valid:true}:{valid:false,error:"got params "+params}
    }}"#,
    )
    .unwrap();
    let mut plugins = Plugins::default();
    plugins.load("validate", root.path()).unwrap();
    let spec = json!({"jira-key":{"pattern":"^[A-Z]"},"starts-with":{"minLength":1},"short":{"maxLength":2},"score":{"minimum":0,"maximum":10},"email":{"format":"email"}});
    let bindings = json!({"bound":{"rule":"echo","params":"default"},"usr-prefix":{"rule":"starts-with","params":"usr_"},"from-plugin":{"rule":"not-loaded-plugin-rule"},"ticket-exists":{"webhook":{"url":"http://127.0.0.1:1/"}}});
    let env = Checks::new(&spec, &bindings, &plugins, false);
    use Kind::*;
    for (name, k) in [
        ("jira-key", Portable),
        ("starts-with", Portable),
        ("ticket-exists", Binding),
        ("usr-prefix", Binding),
        ("not-empty", Rule),
        ("webhook", Reserved),
        ("mytool.starts-with", Unknown),
        ("from-plugin", Unknown),
    ] {
        assert_eq!(env.kind(name), k)
    }
    assert!(env.is_webhook("ticket-exists") && !env.is_webhook("usr-prefix"));
    assert_eq!(
        json!(env.shadow_warnings()),
        json!([{"event":"opentp.yaml","path":"spec.checks.starts-with","message":"spec.checks.starts-with shadows the tool check 'starts-with'","severity":"warning"}])
    );
    let classify = |id: &str, params: Value, level| {
        env.classify(
            &CheckRef {
                id: id.into(),
                params,
                path: "x.checks".into(),
                field: None,
            },
            level,
        )
    };
    let unknown = classify("mytool.x", true.into(), Warning).unwrap();
    assert_eq!(unknown.rule.as_deref(), Some("unknownCheck"));
    assert_eq!(unknown.path, "x.checks.mytool.x");
    assert_eq!(unknown.severity, "warning");
    assert_eq!(unknown.message, opentp::checks::unknown("mytool.x"));
    assert!(classify("mytool.x", true.into(), Error).unwrap().is_error());
    assert!(classify("mytool.x", true.into(), Off).is_none());
    assert!(classify("mytool.x", false.into(), Error).is_none());
    assert_eq!(
        classify("webhook", json!({"url":"x"}), Off)
            .unwrap()
            .message,
        opentp::validation::document::WEBHOOK
    );
    assert_eq!(
        classify("jira-key", "yes".into(), Warning).unwrap().message,
        "Check 'jira-key' is defined in spec.checks: set it to true or false"
    );
    assert!(classify("jira-key", true.into(), Error).is_none());
    assert!(classify("ticket-exists", true.into(), Error).is_none());
    let run = |v: Value, c: Value| env.run(&v, &c, &Value::Null);
    assert!(run("😀😀".into(), json!({"short":true})).is_empty());
    assert_eq!(
        run("abc".into(), json!({"short":true})),
        [
            json!({"valid":false,"error":"Expected length <= 2 (check 'short')","code":"PORTABLE_CHECK_FAILED"})
        ]
    );
    assert_eq!(
        run(11.into(), json!({"short":true,"score":true})),
        [
            json!({"valid":false,"error":"Expected <= 10 (check 'score')","code":"PORTABLE_CHECK_FAILED"})
        ]
    );
    assert_eq!(run("bad".into(), json!({"email":true})).len(), 1);
    assert!(run("abc".into(), json!({"short":{"strict":true}})).is_empty());
    assert_eq!(
        env.portable_only(&json!({"short":true,"not-empty":true,"nope":true})),
        json!({"short":true})
    );
    assert!(run("default".into(), json!({"bound":true})).is_empty());
    assert!(run("custom".into(), json!({"bound":"custom"})).is_empty());
    assert_eq!(
        run("custom".into(), json!({"bound":true})),
        [json!({"valid":false,"error":"got params default"})]
    );
    assert!(
        run(
            "".into(),
            json!({"webhook":true,"not-empty":false,"unknown":true})
        )
        .is_empty()
    );
    assert!(run("bad".into(), json!({"ticket-exists":true})).is_empty());
    assert_eq!(json!(*env.skipped.borrow()), json!(["ticket-exists"]));
}
fn context() -> Value {
    json!({"fieldName":"test","fieldPath":"test","eventKey":"test::event","eventPath":"not-sent"})
}
#[test]
fn webhook_contract() {
    let client = Client::default();
    let value = json!("test-value");
    let ctx = context();
    assert_eq!(
        client.call(&value, &json!({}), &ctx, &json!(true))["code"],
        "WEBHOOK_MISSING_URL"
    );
    for (status, body, error) in [
        (200, json!({}), ""),
        (400, json!({"message":"x","error":"bad"}), "bad"),
        (422, json!({"message":"missing"}), "missing"),
        (500, Value::Null, "Webhook returned 500"),
    ] {
        let result=client.execute(&value,&json!({"url":"https://example.org"}),&ctx,&json!(true),|_|None,|r|{
            assert_eq!(r.method,"POST");
            assert_eq!(r.body,Some(json!({"field":"test","value":"test-value","params":true,"context":{"eventKey":"test::event","fieldPath":"test"}})));
            Ok((status,body.clone()))
        });
        if status == 200 {
            assert_eq!(result, json!({"valid":true}))
        } else {
            assert_eq!(
                result,
                json!({"valid":false,"code":"WEBHOOK_VALIDATION_FAILED","error":error})
            )
        }
    }
    for method in ["GET", "PUT"] {
        let config = json!({"url":"https://example.org/\u{24}{ID}","method":method,"headers":{"Authorization":"Bearer \u{24}{TOKEN}","X-Example":"custom"}});
        let env = |name: &str| {
            Some(
                match name {
                    "OPENTP_WEBHOOK_ENV" => "TOKEN, ID",
                    "ID" => "sample",
                    "TOKEN" => "key",
                    _ => panic!(),
                }
                .to_owned(),
            )
        };
        let res = client.execute(&value, &config, &ctx, &json!(true), env, |request| {
            assert_eq!(request.url, "https://example.org/sample");
            assert_eq!(request.method, method);
            assert_eq!(request.body.is_some(), method == "PUT");
            assert!(
                request
                    .headers
                    .contains(&("Authorization".into(), "Bearer key".into()))
            );
            assert!(
                request
                    .headers
                    .contains(&("X-Example".into(), "custom".into()))
            );
            Ok((204, Value::Null))
        });
        assert_eq!(res["valid"], true);
        for allowed in [Some("ID"), Some(""), None] {
            let result = client.execute(
                &value,
                &config,
                &ctx,
                &json!(true),
                |k| match k {
                    "OPENTP_WEBHOOK_ENV" => allowed.map(str::to_owned),
                    "ID" if allowed == Some("ID") => Some("sample".into()),
                    _ => panic!("read a denied variable"),
                },
                |_| panic!("sent a denied request"),
            );
            assert_eq!(result["code"], "WEBHOOK_ENV_NOT_ALLOWED");
            let message = result["error"].as_str().unwrap();
            assert!(message.contains("TOKEN"));
            assert_eq!(message.contains("ID"), allowed != Some("ID"));
        }
    }
}
#[test]
fn webhook_errors_and_cache() {
    let client = Client::default();
    let url = "https://example.org";
    let config = json!({"url":url,"timeout":100});
    let ctx = context();
    let v = json!("v");
    let p = json!(true);
    let timeout = client.execute(
        &v,
        &config,
        &ctx,
        &p,
        |_| None,
        |r| {
            assert_eq!(r.timeout, 100);
            Err(Failure::Timeout)
        },
    );
    assert_eq!(timeout["code"], "WEBHOOK_TIMEOUT");
    assert_eq!(timeout["error"], "Webhook timeout after 100ms");
    let error = client.execute(
        &v,
        &config,
        &ctx,
        &p,
        |_| None,
        |_| Err(Failure::Network("Network error".into())),
    );
    assert_eq!(error["code"], "WEBHOOK_ERROR");
    assert_eq!(error["error"], "Webhook error: Network error");
    let mut calls = 0;
    let success = client.execute(
        &v,
        &json!({"url":url,"retries":2}),
        &ctx,
        &p,
        |_| None,
        |_| {
            calls += 1;
            if calls < 3 {
                Err(Failure::Network("unavailable".into()))
            } else {
                Ok((200, Value::Null))
            }
        },
    );
    assert_eq!(calls, 3);
    assert_eq!(success["valid"], true);
    for (status, ttl, count) in [(200, 60000, 2), (400, 60000, 2), (200, 0, 3)] {
        let mut calls = vec![];
        for project in ["WEB", "WEB", "APP"] {
            let params = json!({"project":project});
            let result = client.execute(
                &json!(status),
                &json!({"url":url,"cache":ttl}),
                &ctx,
                &params,
                |_| None,
                |r| {
                    let p = r.body.as_ref().unwrap()["params"].clone();
                    assert_eq!(p, params);
                    calls.push(p);
                    Ok((status, json!({"error":"bad"})))
                },
            );
            assert_eq!(result["valid"], status == 200);
            if status == 400 {
                assert_eq!(result["error"], "bad")
            }
        }
        assert_eq!(calls.len(), count);
        assert_eq!(calls.last().unwrap()["project"], "APP");
    }
}
#[test]
fn local_webhook() {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        time::Duration,
    };
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/check", server.local_addr().unwrap());
    let thread = std::thread::spawn(move || {
        let mut requests = vec![];
        for code in [200, 422] {
            let (mut socket, _) = server.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut size = 0;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length: ") {
                    size = n.trim().parse().unwrap()
                }
            }
            let mut body = vec![0; size];
            reader.read_exact(&mut body).unwrap();
            requests.push(serde_json::from_slice::<Value>(&body).unwrap());
            let response = r#"{"error":"rejected by the service"}"#;
            write!(socket,"HTTP/1.1 {code} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",response.len()).unwrap();
        }
        requests
    });
    let bindings = json!({"ticket-exists":{"webhook":{"url":url}}});
    let plugins = Plugins::default();
    let caller = Checks::new(&Value::Null, &bindings, &plugins, true);
    let ctx =
        json!({"fieldName":"name","fieldPath":"payload.web.schema.name.value","eventKey":"e"});
    assert!(
        caller
            .run(
                &json!("good"),
                &json!({"ticket-exists":{"project":"WEB"}}),
                &ctx
            )
            .is_empty()
    );
    assert_eq!(
        caller.run(&json!("bad"), &json!({"ticket-exists":true}), &ctx),
        [
            json!({"valid":false,"code":"WEBHOOK_VALIDATION_FAILED","error":"rejected by the service"})
        ]
    );
    let requests = thread.join().unwrap();
    assert_eq!(
        requests[0],
        json!({"field":"name","value":"good","params":{"project":"WEB"},"context":{"eventKey":"e","fieldPath":"payload.web.schema.name.value"}})
    );
    assert_eq!(requests[1]["value"], "bad");
    assert_eq!(requests[1]["params"], true);
}
