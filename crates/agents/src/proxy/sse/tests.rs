use super::*;

fn texts(m: &Message) -> Vec<String> {
    m.blocks
        .iter()
        .filter(|b| b.kind == "text")
        .map(|b| b.text.clone())
        .collect()
}

fn calls(m: &Message) -> Vec<(String, String, String)> {
    m.blocks
        .iter()
        .filter(|b| b.kind == "tool_use")
        .map(|b| {
            let field = |v: &Option<String>| v.clone().unwrap_or_default();
            (field(&b.id), field(&b.name), b.text.clone())
        })
        .collect()
}

fn fixture(name: &str) -> String {
    let path = format!(
        "{}/../../tests/fixtures/proxy/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn a_captured_stream_with_two_tool_calls_reads_into_its_blocks() {
    let m = read(&fixture("sse-tools.bin"));
    assert_eq!(m.id.as_deref(), Some("msg_01AcmeMessage000000000001"));
    assert_eq!(m.stop_reason.as_deref(), Some("tool_use"));
    assert_eq!(texts(&m), ["Running echo and reading note.txt."]);
    let calls = calls(&m);
    assert_eq!(calls.len(), 2);
    assert_eq!(
        (calls[0].0.as_str(), calls[0].1.as_str()),
        ("toolu_01AcmeBash0000000000001", "Bash")
    );
    let input: Value = serde_json::from_str(&calls[0].2).unwrap_or_default();
    assert_eq!(input["command"], "echo hello");
    let read_input: Value = serde_json::from_str(&calls[1].2).unwrap_or_default();
    assert_eq!(read_input["file_path"], "/srv/acme/widget/note.txt");
}

#[test]
fn a_captured_text_stream_reads_whole() {
    let m = read(&fixture("sse-text.bin"));
    assert_eq!(m.stop_reason.as_deref(), Some("end_turn"));
    assert!(calls(&m).is_empty());
    let text = texts(&m).join("");
    assert!(text.starts_with("Hello!") && text.contains("hello from acme"));
}

#[test]
fn a_whole_json_answer_reads_like_a_stream() {
    let m = read(
        r#"{"id":"msg_1","content":[{"type":"text","text":"hi"},
        {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}],
        "stop_reason":"tool_use"}"#,
    );
    assert_eq!(texts(&m), ["hi"]);
    assert_eq!(
        calls(&m),
        [("t1".into(), "Bash".into(), r#"{"command":"ls"}"#.into())]
    );
    assert_eq!(read("").blocks.len(), 0);
    assert_eq!(
        read("data: {bad\ndata: {\"type\":\"ping\"}").blocks.len(),
        0
    );
}

#[test]
fn a_block_index_past_the_cap_is_ignored() {
    let m = read(
        r#"data: {"type":"content_block_start","index":99999999,"content_block":{"type":"text","text":"x"}}"#,
    );
    assert!(m.blocks.is_empty());
}

#[test]
fn a_captured_stream_names_its_model_and_counts_its_tokens() {
    let tools = read(&fixture("sse-tools.bin"));
    assert_eq!(tools.model.as_deref(), Some("claude-fable-5-1"));
    assert_eq!(tools.tokens, Some(2 + 12454 + 209));
    let text = read(&fixture("sse-text.bin"));
    assert_eq!(text.model.as_deref(), Some("claude-fable-5-1"));
    assert_eq!(text.tokens, Some(32 + 300 + 12454 + 40));
    assert_eq!(read("").tokens, None);
}

#[test]
fn a_closing_count_of_output_alone_keeps_the_opening_input() {
    let body = concat!(
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"usage\":{\"input_tokens\":10,\"cache_read_input_tokens\":90,\"output_tokens\":1}}}\n",
        "data: {\"type\":\"message_delta\",\"delta\":{},\"usage\":{\"output_tokens\":7}}\n",
    );
    assert_eq!(read(body).tokens, Some(10 + 90 + 7));
}

#[test]
fn a_stream_and_a_whole_answer_report_four_counts() {
    let m = read(&fixture("sse-text.bin"));
    let u = m.usage.unwrap();
    assert_eq!(
        (u.input, u.cache_read, u.cache_write, u.output),
        (32, 12_454, 300, 40)
    );
    let whole = r#"{"id":"m","content":[],"usage":{"input_tokens":1,"output_tokens":2}}"#;
    let u = read(whole).usage.unwrap();
    assert_eq!(
        (u.input, u.cache_read, u.cache_write, u.output),
        (1, 0, 0, 2)
    );
    assert_eq!(read("{}").usage, None);
}
