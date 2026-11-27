use serde_json::Value;

pub(crate) fn load(name: &str) -> Value {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/transcript/"
    );
    let text = std::fs::read_to_string(format!("{dir}{name}.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

pub(crate) fn cases(name: &str) -> Vec<Value> {
    load(name)["cases"].as_array().unwrap().clone()
}

#[test]
fn every_fixture_has_cases() {
    for name in [
        "quick_reply",
        "command_label",
        "trail",
        "run_detect",
        "file_refs",
    ] {
        assert!(!cases(name).is_empty(), "{name}");
    }
}
