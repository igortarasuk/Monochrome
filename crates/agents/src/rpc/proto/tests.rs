use serde_json::{Map, Value, json};

use super::*;

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

const ID: &str = "0192f0a0-0000-7000-8000-000000000000";

#[test]
fn every_method_is_listed_once_and_secrets_take_a_session() {
    let mut names: Vec<_> = METHODS.iter().map(|m| m.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), METHODS.len(), "duplicate method names");
    for name in [
        "secret.run",
        "secret.reveal",
        "note.write",
        "memory.search",
        "task.note",
    ] {
        let m = method(name).unwrap();
        assert!(m.ready, "{name}");
        assert!(m.params.contains(&opt("session", Kind::Id)), "{name}");
    }
    assert_eq!(method("version").unwrap().params, &[]);
    assert_eq!(method("task.nope"), None);
}

#[test]
fn a_well_formed_request_is_read_and_params_default_to_empty() {
    let r = parse_request(br#"{"jsonrpc":"2.0","id":7,"method":"task.list"}"#).unwrap();
    assert_eq!(r.id, json!(7));
    assert_eq!(r.method, "task.list");
    assert!(r.params.is_empty());
    let r = parse_request(br#"{"jsonrpc":"2.0","id":"a","method":"m","params":{"x":1}}"#).unwrap();
    assert_eq!(r.id, json!("a"));
    assert_eq!(r.params.get("x"), Some(&json!(1)));
}

#[test]
fn malformed_requests_get_the_right_code_and_id() {
    let err = |line: &[u8]| parse_request(line).unwrap_err();
    assert_eq!(err(b"{nope"), (Value::Null, RpcError::parse()));
    assert_eq!(err(b"[1]").1.code, code::INVALID_REQUEST);
    assert_eq!(err(br#"{"jsonrpc":"2.0","method":"m"}"#).0, Value::Null);
    assert_eq!(
        err(br#"{"jsonrpc":"2.0","id":null,"method":"m"}"#).1.code,
        code::INVALID_REQUEST
    );
    let (id, e) = err(br#"{"jsonrpc":"1.0","id":3,"method":"m"}"#);
    assert_eq!((id, e.code), (json!(3), code::INVALID_REQUEST));
    let (id, e) = err(br#"{"jsonrpc":"2.0","id":3,"method":4}"#);
    assert_eq!((id, e.code), (json!(3), code::INVALID_REQUEST));
    let (id, e) = err(br#"{"jsonrpc":"2.0","id":3,"method":"m","params":[1]}"#);
    assert_eq!((id, e.code), (json!(3), code::INVALID_PARAMS));
}

#[test]
fn params_are_checked_by_name_kind_and_presence_without_echoing_values() {
    let get = method("task.get").unwrap();
    assert_eq!(check_params(get, &obj(json!({"id": ID}))), Ok(()));
    let e = check_params(get, &obj(json!({}))).unwrap_err();
    assert_eq!(e.code, code::INVALID_PARAMS);
    assert!(e.message.contains("missing parameter `id`"), "{e}");
    let e = check_params(get, &obj(json!({"id": "hunter2"}))).unwrap_err();
    assert!(!e.message.contains("hunter2"), "{e}");
    assert!(e.message.contains("UUID"), "{e}");
    let e = check_params(get, &obj(json!({"id": ID, "extra": 1}))).unwrap_err();
    assert!(e.message.contains("unknown parameter `extra`"), "{e}");
    let long = "k".repeat(500);
    let e = check_params(get, &obj(json!({"id": ID, long: 1}))).unwrap_err();
    assert!(e.message.len() < 200, "a long key is clipped");

    let skill = method("skill.get").unwrap();
    assert_eq!(
        check_params(skill, &obj(json!({"name": "x", "repo": null}))),
        Ok(())
    );
    let run = method("secret.run").unwrap();
    let ok = json!({"name": "n", "env_var": "E", "argv": ["a", "b"]});
    assert_eq!(check_params(run, &obj(ok)), Ok(()));
    let bad = json!({"name": "n", "env_var": "E", "argv": ["a", 1]});
    assert!(check_params(run, &obj(bad)).is_err());
    let file = json!({"name": "n", "env_var": "E", "argv": ["a"], "as_file": true});
    assert_eq!(check_params(run, &obj(file)), Ok(()));
    let file = json!({"name": "n", "env_var": "E", "argv": ["a"], "as_file": "yes"});
    let e = check_params(run, &obj(file)).unwrap_err();
    assert!(e.message.contains("true or false"), "{}", e.message);
    let propose = method("skill.propose").unwrap();
    let bad = json!({"name": "n", "body": "b", "sources": ["x"]});
    assert!(check_params(propose, &obj(bad)).is_err());
    let upsert = method("infra.upsert").unwrap();
    assert!(check_params(upsert, &obj(json!({"node": []}))).is_err());
    assert!(check_params(upsert, &obj(json!({"node": {}}))).is_ok());
}

#[test]
fn kinds_are_described_for_every_variant() {
    for kind in [
        Kind::Str,
        Kind::Id,
        Kind::Object,
        Kind::Objects,
        Kind::Strings,
    ] {
        assert!(describe(kind).starts_with('a'), "{kind:?}");
    }
    assert_eq!(clip("abc"), "abc");
    assert_eq!(clip(&"é".repeat(100)).chars().count(), 64);
}

#[test]
fn errors_carry_their_codes_and_display_both_parts() {
    assert_eq!(RpcError::method_not_found().code, code::METHOD_NOT_FOUND);
    assert_eq!(RpcError::internal("x").code, code::INTERNAL);
    assert_eq!(RpcError::refused("x").code, code::REFUSED);
    let e = RpcError::not_implemented("secret.run");
    assert_eq!(e.code, code::NOT_IMPLEMENTED);
    assert_eq!(
        e.to_string(),
        "secret.run is not implemented yet (code -32001)"
    );
}

#[test]
fn a_response_round_trips_and_one_line_each() {
    let ok = encode_response(&json!(1), &Ok(json!({"a": [1]})));
    assert_eq!(ok.split(|b| *b == b'\n').count(), 2, "one line");
    assert!(ok.ends_with(b"\n"));
    let r = parse_response(&ok).unwrap();
    assert_eq!(
        r,
        Response {
            id: json!(1),
            outcome: Ok(json!({"a": [1]}))
        }
    );
    let err = encode_response(&Value::Null, &Err(RpcError::parse()));
    let r = parse_response(&err).unwrap();
    assert_eq!(r.outcome, Err(RpcError::parse()));
    let req = encode_request(9, "task.get", &json!({"id": ID}));
    let parsed = parse_request(req.strip_suffix(b"\n").unwrap()).unwrap();
    assert_eq!((parsed.id, parsed.method.as_str()), (json!(9), "task.get"));
}

#[test]
fn malformed_responses_are_named() {
    let bad = |s: &str| parse_response(s.as_bytes()).unwrap_err();
    assert!(bad("x").starts_with("not JSON"));
    assert_eq!(bad("[]"), "not an object");
    assert_eq!(bad(r#"{"id":1,"result":1}"#), "`jsonrpc` is not \"2.0\"");
    assert_eq!(
        bad(r#"{"jsonrpc":"2.0","id":1}"#),
        "needs exactly one of `result` and `error`"
    );
    assert_eq!(
        bad(r#"{"jsonrpc":"2.0","id":1,"error":{"code":"x"}}"#),
        "malformed error object"
    );
}

#[test]
fn method_and_param_builders_set_their_flags() {
    let p = req("id", Kind::Id);
    assert!(p.required && p.name == "id");
    assert!(ready("a.b", &[]).ready);
    let m = later("a.c", &[]);
    assert!(!m.ready && m.params.is_empty());
}
