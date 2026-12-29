//! Tests of app.yaml and test files as [`super`] reads them (config.rs).
use super::*;
use serde_json::json;

#[test]
fn workers_settings() {
    let c = check_config(&json!({"workers": {"name": "my-api", "d1": "06691309-B533-42ac-b7a9-13f45bbf9c1e", "r2": "my-files"}})).unwrap();
    assert_eq!(c.workers, WorkersConfig { name: Some("my-api".into()), d1: Some("06691309-b533-42ac-b7a9-13f45bbf9c1e".into()), r2: Some("my-files".into()), ..Default::default() });
    let c = check_config(&json!({"env": ["KEEP_DAYS", "MODE"], "workers": {"vars": {"KEEP_DAYS": 1, "MODE": "demo"}, "logs": false}})).unwrap();
    assert_eq!((c.workers.vars, c.workers.logs), (vec![("KEEP_DAYS".into(), "1".into()), ("MODE".into(), "demo".into())], Some(false)));
    assert!(check_config(&json!({"workers": {"vars": {"KEEP_DAYS": 1}}})).unwrap_err().contains("isn't in env"));
    assert_eq!(check_config(&json!({"workers": null})).unwrap().workers, WorkersConfig::default());
    for bad in [json!({"d1": "nope"}), json!({"name": "My_API"}), json!({"r2": "x"}), json!({"zone": "a"}), json!({"d1": 5}), json!("my-api"), json!({"vars": ["A"]}), json!({"vars": {"A": [1]}}), json!({"logs": "yes"})] {
        assert!(check_config(&json!({"workers": bad})).is_err(), "{bad}");
    }
}

#[test]
fn config_defaults_and_keys() {
    assert_eq!(check_config(&Value::Null).unwrap(), AppConfig::default());
    let c = check_config(&json!({"port": 9000, "limits": {"cpu-ms": 20}, "fetch": ["api.example.com"], "env": "KEY"})).unwrap();
    assert_eq!((c.port, c.cpu_ms, c.fetch.len(), c.env), (9000, 20.0, 1, vec!["KEY".to_string()]));
    assert!(check_config(&json!({"prot": 1})).unwrap_err().contains("unknown key \"prot\""));
    assert!(check_config(&json!({"limits": {"cpu": 1}})).is_err());
    assert!(check_config(&json!({"port": 70000})).is_err());
    assert!(check_config(&json!({"main": "../x.ys"})).is_err());
    assert!(check_config(&json!({"fetch": ["https://x.com/"]})).is_err());
    let c = check_config(&json!({"limits": {"memory-mb": 64, "drain-ms": 0}, "tls": {"cert": "c.pem", "key": "k.pem"}, "metrics": "127.0.0.1:9090"})).unwrap();
    assert_eq!((c.memory_mb, c.drain_ms, c.tls, c.metrics), (64, 0, Some(("c.pem".into(), "k.pem".into())), Some("127.0.0.1:9090".into())));
    assert!(check_config(&json!({"tls": {"cert": "c.pem"}})).is_err());
    assert!(check_config(&json!({"metrics": "localhost"})).is_err());
    let c = check_config(&json!({"content": ["content/", "views"], "static": "public", "static-cache": "public, max-age=60"})).unwrap();
    assert_eq!((c.content, c.static_dir, c.static_cache), (vec!["content".into(), "views".into()], Some("public".into()), Some("public, max-age=60".into())));
    let c = check_config(&json!({"error-headers": {"Content-Security-Policy": "default-src 'none'", "cache-control": "no-store"}})).unwrap();
    assert_eq!(c.error_headers, [("content-security-policy".to_string(), "default-src 'none'".to_string()), ("cache-control".to_string(), "no-store".to_string())]);
    for bad in ["Content-Type", "content-length", "a b"] {
        let e = check_config(&json!({"error-headers": {bad: "x"}})).unwrap_err();
        assert!(e.contains("app.yaml: error-headers"), "{e}");
    }
    assert!(check_config(&json!({"error-headers": {"x-a": "b\r\nc: d"}})).unwrap_err().contains("line break"));
    for bad in ["a\u{1}b", "a\u{7f}"] {
        assert!(check_config(&json!({"error-headers": {"x-a": bad}})).unwrap_err().contains("control character"));
    }
    assert!(check_config(&json!({"error-headers": {"x-a": "a\tb 日"}})).is_ok());
    let c = check_config(&json!({"static-headers": {"Access-Control-Allow-Origin": "*", "x-n": 1}})).unwrap();
    assert_eq!(c.static_headers, [("access-control-allow-origin".to_string(), "*".to_string()), ("x-n".to_string(), "1".to_string())]);
    for bad in [json!({"content": "../x"}), json!({"content": "/etc"}), json!({"static": "a/../b"}), json!({"static": ["a", "b"]}), json!({"static": "C:x"}), json!({"static": "."}), json!({"static-cache": "x\ny"}), json!({"static-headers": ["x"]}), json!({"static-headers": {"cache-control": "x"}}), json!({"static-headers": {"a b": "x"}}), json!({"static-headers": {"x-a": "1\n2"}}), json!({"static-headers": {"x-a": [1]}})] {
        assert!(check_config(&bad).is_err(), "{bad}");
    }
}

#[test]
fn errors_name_the_key_and_what_it_wants() {
    let err = |v: Value| check_config(&v).unwrap_err();
    // Unknown keys, at each level, with the known ones.
    let e = err(json!({"prot": 1})); assert!(e.starts_with("app.yaml: unknown key \"prot\" (known: port, host, isolates,"), "{e}");
    assert_eq!(err(json!({"limits": {"cpu": 1}})), "app.yaml: limits: unknown key \"cpu\" (known: cpu-ms, body-kb, upload-mb, deadline-ms, asks, memory-mb, drain-ms, hashes, connections, jobs-at-once, job-asks)");
    assert_eq!(err(json!({"tls": {"cert": "c", "kye": "k"}})), "app.yaml: tls: unknown key \"kye\" (known: cert, key)");
    assert_eq!(err(json!({"workers": {"zone": "a"}})), "app.yaml: workers: unknown key \"zone\" (known: name, d1, r2, mail, vars, logs)");
    assert_eq!(err(json!({"webtransport": {"prot": 1}})), "app.yaml: webtransport: unknown key \"prot\" (known: port)");
    assert!(err(json!({"actors": {"a": {"paht": "/:n"}}})).starts_with("app.yaml: actors.a: unknown key \"paht\" (known: path, index,"));
    assert!(err(json!({"actors": {"a": {"limits": {"socket": 1}}}})).starts_with("app.yaml: actors.a.limits: unknown key \"socket\" (known: message-bytes,"));
    // Wrong types.
    assert_eq!(err(json!({"port": "80"})), "app.yaml: port: invalid type: text \"80\", expected a whole number");
    assert_eq!(err(json!({"limits": {"asks": 1.5}})), "app.yaml: limits.asks: invalid type: floating point `1.5`, expected a whole number");
    assert_eq!(err(json!({"trust-proxy": "yes"})), "app.yaml: trust-proxy: invalid type: text \"yes\", expected a boolean");
    assert_eq!(err(json!({"limits": 5})), "app.yaml: limits: invalid type: integer `5`, expected a map like {cpu-ms: 50}");
    assert_eq!(err(json!({"tls": "c.pem"})), "app.yaml: tls: invalid type: text \"c.pem\", expected a map like {cert: cert.pem, key: key.pem}");
    assert_eq!(err(json!({"workers": "my-api"})), "app.yaml: workers: invalid type: text \"my-api\", expected a map like {name: my-app, d1: <database id>, r2: my-bucket, mail: me@example.com}");
    assert_eq!(err(json!("x")), "app.yaml: wants a map of settings, not \"x\"");
    assert_eq!(err(json!([8080, "0.0.0.0"])), "app.yaml: wants a map of settings, not [8080,\"0.0.0.0\"]");
    assert_eq!(err(json!({"actors": {"a": {"webtransport": 1}}})), "app.yaml: actors.a.webtransport: invalid type: integer `1`, expected a boolean");
    assert_eq!(err(json!({"actors": {"a": null}})), "app.yaml: actors.a: invalid type: null, expected a map like {path: /room/:name, handler: actor}");
    // Keys that take two shapes.
    assert_eq!(err(json!({"fetch": 5})), "app.yaml: fetch: expected a name, or a list of names");
    assert_eq!(err(json!({"env": ["A", 1]})), "app.yaml: env: expected a name, or a list of names");
    assert_eq!(err(json!({"metrics": 5})), "app.yaml: metrics: expected an address like 127.0.0.1:9090, or false");
    assert_eq!(check_config(&json!({"env": ["A", "B"]})).unwrap().env, ["A", "B"]);
    // secrets: names, or each name with where a fetch may send it.
    assert_eq!(check_config(&json!({"secrets": ["A", "B"]})).unwrap().secrets, ["A", "B"]);
    let c = check_config(&json!({"fetch": ["h.dev", "*.x.dev"], "secrets": {"A": null, "B": {"hosts": "h.dev"}, "C": {"hosts": ["h.dev", "*.x.dev"], "in": ["url", "body", "header:X-Key"]}, "D": {}}})).unwrap();
    assert_eq!(c.secrets, ["A", "B", "C", "D"]);
    let rule = |hosts: &[&str], headers: &[&str], url, body| SecretRule { hosts: hosts.iter().map(|s| s.to_string()).collect(), headers: headers.iter().map(|s| s.to_string()).collect(), url, body };
    assert_eq!(c.secret_rules, [("B".to_string(), rule(&["h.dev"], &["authorization"], false, false)), ("C".to_string(), rule(&["h.dev", "*.x.dev"], &["x-key"], true, true))].into());
    assert_eq!(err(json!({"secrets": {"A": {"hosts": "h.dev"}}})), "app.yaml: secrets.A.hosts has h.dev, which fetch doesn't list, so no request could take the secret there");
    // A host may be one of those a wider entry of fetch lets through.
    for (f, h, ok) in [("*.x.dev", "a.x.dev", true), ("h.dev", "h.dev:8080", true), ("h.dev:80", "h.dev:81", false), ("*.x.dev", "x.dev", false), ("*.x.dev", "ax.dev", false), ("[::1]:80", "[::1]", true), ("*", "a.dev", true)] {
        assert_eq!(check_config(&json!({"fetch": f, "secrets": {"A": {"hosts": h}}})).is_ok(), ok, "{f} {h}");
    }
    assert_eq!(err(json!({"fetch": "*", "secrets": {"A": {"hosts": "*"}}})), "app.yaml: secrets.A.hosts wants host names like api.example.com, not \"*\"");
    assert_eq!(err(json!({"fetch": "h.dev", "secrets": {"A": {"hosts": "h.dev", "in": "query"}}})), "app.yaml: secrets.A.in wants header, header:<name>, url or body (or a list of them), not \"query\"");
    assert_eq!(err(json!({"secrets": {"A": {"in": "url"}}})), "app.yaml: secrets.A has in but no hosts: name the hosts a fetch may send it to");
    assert!(err(json!({"secrets": {"A": {"host": "h.dev"}}})).starts_with("app.yaml: secrets.A"), "{}", err(json!({"secrets": {"A": {"host": "h.dev"}}})));
    let c = check_config(&json!({"fetch": "h.dev", "secrets": {"A": {"opaque": true}, "B": {"hosts": "h.dev", "opaque": true}, "C": {"hosts": "h.dev", "opaque": false}}})).unwrap();
    assert_eq!((c.secret_opaque, c.secret_rules.len()), (vec!["A".to_string(), "B".to_string()], 2));
    assert!(err(json!({"secrets": {"A": {"opaque": "yes"}}})).starts_with("app.yaml: secrets.A"));
    let c = check_config(&json!({"fetch": "h.dev", "env": ["BASE"], "secrets": {"A": {"hosts": ["h.dev", "env:BASE"]}}})).unwrap();
    assert_eq!(c.secret_rules["A"].hosts, ["h.dev", "env:BASE"]);
    assert_eq!(err(json!({"secrets": {"A": {"hosts": "env:BASE"}}})), "app.yaml: secrets.A.hosts has env:BASE, but BASE isn't in env");
    assert_eq!(err(json!({"secrets": {"a-b": null}})), "app.yaml: secrets wants names of letters, digits and _, like API_KEY, not \"a-b\"");
    assert_eq!(check_config(&json!({"env": "A"})).unwrap().env, ["A"]);
    assert_eq!(check_config(&json!({"metrics": false})).unwrap().metrics, None);
    assert!(err(json!({"metrics": true})).contains("not true"));
    // Ranges and meanings keep their words, with the value.
    assert_eq!(err(json!({"port": 70000})), "app.yaml: port wants a whole number from 0 to 65535, not 70000");
    assert_eq!(err(json!({"limits": {"cpu-ms": 0}})), "app.yaml: limits.cpu-ms wants a whole number from 1 to 60000, not 0");
    assert_eq!(err(json!({"port": -1})), "app.yaml: port: invalid value: integer `-1`, expected a whole number");
    assert_eq!(err(json!({"tls": {"cert": "c.pem"}})), "app.yaml: tls wants {cert: cert.pem, key: key.pem}, both as file names");
    assert_eq!(err(json!({"webtransport": {"port": 0}})), "app.yaml: webtransport.port wants a UDP port, 1 to 65535, not 0");
    assert!(err(json!({"actors": {"a": {"limits": {"sockets": 0}}}})).contains("actors.a.limits.sockets wants a whole number from 1 to 100000, not 0"));
    assert!(err(json!({"actors": {"a": {"path": "/room"}}})).contains("actors.a.path wants a path with the key last"));
    assert!(err(json!({"workers": {"d1": 5}})).starts_with("app.yaml: workers.d1: invalid type: integer `5`, expected text"));
    assert_eq!(check_config(&json!({"webtransport": {"port": 7878}})).unwrap().webtransport_port, Some(7878));
    assert_eq!(workers_config(&json!({"zone": 1})).unwrap_err(), "app.yaml: workers: unknown key \"zone\" (known: name, d1, r2, mail, vars, logs)");
}

#[test]
fn cron_schedules() {
    // 2026-12-02 (a Wednesday) 09:07 UTC.
    let wed = 1_796_202_420;
    assert_eq!(civil(wed / 86400), (2026, 12, 2));
    assert_eq!(utc_time(wed * 1000 + 7), "2026-12-02T09:07:00.007Z");
    assert_eq!(utc_time(0), "1970-01-01T00:00:00.000Z");
    let c = |e: &str| Cron::parse(e).unwrap();
    assert!(c("* * * * *").matches(wed));
    assert!(c("*/7 9 * * *").matches(wed));
    assert!(!c("*/5 * * * *").matches(wed));
    assert!(c("7 9 2 dec wed").matches(wed));
    assert!(c("0-10/7 9 * * mon-fri").matches(wed));
    assert!(c("7 9 * * mon,wed").matches(wed));
    assert!(!c("7 9 * * sun").matches(wed));
    // Weekday numbers mean different days on Cloudflare: names only.
    for bad in ["7 9 * * 3", "* * * * 0", "* * * * 7", "* * * * 1-5", "* * * * mon,3", "* * * * 1/2"] {
        assert!(Cron::parse(bad).unwrap_err().contains("names"), "{bad}");
    }
    // From mon on with a step ends at sat (as Cloudflare's 2/2: Mon Wed Fri).
    assert_eq!(c("* * * * mon/2").weekdays, c("* * * * mon,wed,fri").weekdays);
    assert_eq!(c("* * * * */2").weekdays, c("* * * * sun,tue,thu,sat").weekdays);
    // Both day fields restricted: either one.
    assert!(c("7 9 15 * wed").matches(wed));
    assert!(!c("7 9 15 * thu").matches(wed));
    assert!(c("7 9 * * SUN").matches(wed + 4 * 86400));
    assert_eq!(c("  */5   * * * * ").expr, "*/5 * * * *");
    assert_eq!(c("*/5 * * * *").next(wed), Some(wed + 3 * 60));
    assert_eq!(c("*/5 * * * *").next(wed + 3 * 60), Some(wed + 3 * 60));
    assert_eq!(c("0 0 1 jan *").next(wed), Some(1_798_761_600), "2027-01-01");
    assert_eq!(c("0 0 29 2 *").next(wed).map(|t| civil(t / 86400)), Some((2028, 2, 29)));
    assert_eq!(c("0 0 31 2 *").next(wed), None);
    for bad in ["* * * *", "60 * * * *", "* 24 * * *", "* * 0 * *", "* * * 13 *", "* * * * sat-sun", "5-1 * * * *", "*/0 * * * *", "x * * * *", "@daily"] {
        assert!(Cron::parse(bad).is_err(), "{bad}");
    }
    assert_eq!(check_config(&json!({"cron": ["*/5 * * * *", "0 3 * * *"]})).unwrap().cron.len(), 2);
    assert!(check_config(&json!({"cron": "61 * * * *"})).unwrap_err().contains("minute wants 0 to 59"));
}

#[test]
fn tests_file() {
    let t = check_tests("t.yaml", &json!([{
        "name": "post", "request": {"method": "post", "path": "/u?x=1", "body": {"a": 1}},
        "answers": [{"answer": [1]}, {"ask": {"sleep": 1}, "answer": null}],
        "reply": {"status": 201}
    }]))
    .unwrap();
    assert_eq!(t[0].method, "POST");
    assert_eq!(t[0].content_type.as_deref(), Some("application/json"));
    assert_eq!(t[0].body, br#"{"a":1}"#);
    assert_eq!(t[0].answers.len(), 2);
    assert!(check_tests("t.yaml", &json!([{"request": {"path": "x"}, "reply": {}}])).is_err());
    assert!(check_tests("t.yaml", &json!([{"request": {"path": "/"}, "reply": {"stauts": 1}}])).is_err());
    assert!(check_tests("t.yaml", &json!([{"request": {"path": "/"}}])).is_err());
    let t = check_tests("t.yaml", &json!([{"scheduled": {"cron": "0  3 * * *", "time": 60000}, "answers": [{"answer": 1}]}])).unwrap();
    assert_eq!((t[0].scheduled.as_deref(), t[0].now, t[0].answers.len(), t[0].reply.len()), (Some("0 3 * * *"), 60000, 1, 0));
    assert!(check_tests("t.yaml", &json!([{"scheduled": {"cron": "nope"}}])).is_err());
    assert!(check_tests("t.yaml", &json!([{"scheduled": {}, "request": {"path": "/"}, "reply": {}}])).is_err());
}

#[test]
fn partial_matches() {
    assert!(partial(&json!({"a": 1}), &json!({"a": 1.0, "b": 2})));
    assert!(!partial(&json!({"a": {"c": 1}}), &json!({"a": {"c": 2}})));
    assert!(partial(&json!([1, {"x": 2}]), &json!([1, {"x": 2.0}])));
    assert!(!partial(&json!([1]), &json!([1, 2])));
}
