use serde_json::Value;

use super::*;
use crate::linear::testserver::{Server, serve};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/ollama");

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!("{FIXTURES}/{name}")).unwrap()
}

fn host(s: &Server) -> String {
    s.endpoint.trim_end_matches("/graphql").to_owned()
}

fn tags_with_an_embedder() -> Vec<u8> {
    let mut v: Value = serde_json::from_str(&fixture("tags.json")).unwrap();
    let models = v["models"].as_array_mut().unwrap();
    let mut e = models
        .iter()
        .find(|m| m["name"] == "qwen2.5-coder:3b")
        .unwrap()
        .clone();
    e["name"] = "bge-m3:latest".into();
    e["model"] = "bge-m3:latest".into();
    e["capabilities"] = serde_json::json!(["embedding"]);
    models.push(e);
    serde_json::to_vec(&v).unwrap()
}

fn answer(vectors: &[Vec<f32>]) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({"model": "bge-m3:latest", "embeddings": vectors}))
        .unwrap()
}

fn body_of(request: &str) -> Value {
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[test]
fn the_real_tag_list_offers_no_embedder_and_names_why_each_model_is_refused() {
    let tags = fixture("tags.json").into_bytes();
    let s = serve(vec![
        (200, tags.clone()),
        (200, tags.clone()),
        (200, tags.clone()),
        (200, tags),
    ]);
    let h = host(&s);
    assert_eq!(models(&h).unwrap(), Vec::<String>::new());
    let why = |name: &str| match Ollama::connect(&h, name) {
        Err(EmbedError::NoModel { why, .. }) => why,
        other => panic!("{other:?}"),
    };
    assert!(why("qwen2.5-coder:3b").contains("does not make embeddings"));
    assert!(why("minimax-m2.5:cloud").contains("cloud model"));
    assert!(why("bge-m3").contains("not installed"));
    let seen = s.finish();
    assert!(seen.iter().all(|r| r.starts_with("GET /api/tags ")));
}

#[test]
fn an_embedding_model_is_tagged_with_its_digest_and_texts_go_in_batches_of_32() {
    let digest = "f72c60cabf62";
    let one = vec![3.0f32, 4.0];
    let first: Vec<Vec<f32>> = vec![one.clone(); 32];
    let s = serve(vec![
        (200, tags_with_an_embedder()),
        (200, answer(&first)),
        (200, answer(&[one])),
    ]);
    let o = Ollama::connect(&host(&s), "bge-m3").unwrap();
    assert!(o.tag().starts_with("ollama:bge-m3:latest@"));
    assert!(o.tag().contains(digest));
    let texts: Vec<String> = (0..33).map(|i| format!("record {i}")).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let got = o.embed(Role::Document, &refs).unwrap();
    assert_eq!(got.len(), 33);
    assert_eq!(got[32], vec![0.6, 0.8], "normalised");
    let seen = s.finish();
    let asked: Vec<Value> = seen[1..].iter().map(|r| body_of(r)).collect();
    assert_eq!(asked[0]["input"].as_array().unwrap().len(), 32);
    assert_eq!(asked[1]["input"], serde_json::json!(["record 32"]));
    assert_eq!(
        asked[0]["keep_alive"], KEEP_ALIVE,
        "the model leaves memory soon after"
    );
    assert_eq!(asked[0]["model"], "bge-m3:latest");
    assert!(seen[1].starts_with("POST /api/embed "));
}

#[test]
fn the_real_refusals_of_ollama_become_a_missing_model_or_a_refusal() {
    let none = read_answer("no-such-model", 404, &fixture("embed-no-model.json"), 1);
    assert!(
        matches!(&none, Err(EmbedError::NoModel { why, .. }) if why.contains("try pulling it")),
        "{none:?}"
    );
    let chat = read_answer(
        "qwen2.5-coder:3b",
        501,
        &fixture("embed-not-supported.json"),
        1,
    );
    assert!(
        matches!(&chat, Err(EmbedError::Refused(w)) if w.contains("does not support embeddings")),
        "{chat:?}"
    );
    let short = read_answer("m", 200, r#"{"embeddings":[[1.0]]}"#, 2);
    assert!(matches!(short, Err(EmbedError::Malformed(_))));
    let ragged = read_answer("m", 200, r#"{"embeddings":[[1.0],[1.0,2.0]]}"#, 2);
    assert!(matches!(ragged, Err(EmbedError::Malformed(_))));
}

#[test]
fn a_host_without_ollama_is_unreachable_and_prefixes_follow_the_model_card() {
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let addr = held.local_addr().unwrap();
    let gone = Ollama::connect(&format!("http://{addr}"), "bge-m3");
    assert!(matches!(gone, Err(EmbedError::Unreachable(_))), "{gone:?}");
    assert!(matches!(
        models(&format!("http://{addr}")),
        Err(EmbedError::Unreachable(_))
    ));
    assert_eq!(
        prefix("nomic-embed-text:latest", Role::Query),
        "search_query: "
    );
    assert_eq!(
        prefix("nomic-embed-text", Role::Document),
        "search_document: "
    );
    assert_eq!(
        prefix("embeddinggemma:300m", Role::Document),
        "title: none | text: "
    );
    assert!(prefix("qwen3-embedding:0.6b", Role::Query).ends_with("Query: "));
    assert_eq!(prefix("qwen3-embedding:0.6b", Role::Document), "");
    assert_eq!(prefix("bge-m3", Role::Query), "");
}

#[test]
fn a_real_answer_of_ollama_gives_one_normalised_vector_per_text() {
    let got = read_answer(
        "nomic-embed-text:latest",
        200,
        &fixture("embed-nomic.json"),
        1,
    )
    .unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].len(), 768);
    let norm: f32 = got[0].iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-4, "{norm}");
    let two = read_answer(
        "nomic-embed-text:latest",
        200,
        &fixture("embed-nomic.json"),
        2,
    );
    assert!(
        matches!(two, Err(EmbedError::Malformed(_))),
        "one vector for two texts"
    );
}

#[test]
fn the_auto_pick_prefers_an_offered_model_in_offer_order() {
    let got =
        |names: &[&str]| pick_auto(&names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>());
    assert_eq!(got(&[]), None);
    assert_eq!(got(&["bge-m3:latest"]), Some("bge-m3:latest".into()));
    assert_eq!(
        got(&["embeddinggemma:latest", "nomic-embed-text:latest"]),
        Some("nomic-embed-text:latest".into()),
        "the small English model leads"
    );
    assert_eq!(
        got(&["all-minilm:latest", "qwen3-embedding:0.6b"]),
        Some("qwen3-embedding:0.6b".into())
    );
}

#[test]
fn a_pull_follows_the_bytes_and_ends_on_success_or_an_error() {
    let ok = concat!(
        "{\"status\":\"pulling manifest\"}\n",
        "{\"status\":\"pulling abc\",\"digest\":\"abc\",\"total\":100,\"completed\":40}\n",
        "{\"status\":\"pulling abc\",\"digest\":\"abc\",\"total\":100,\"completed\":100}\n",
        "{\"status\":\"success\"}\n",
    );
    let refused = "{\"error\":\"pull model manifest: file does not exist\"}\n";
    let early = "{\"status\":\"pulling manifest\"}\n";
    let s = serve(vec![
        (200, ok.as_bytes().to_vec()),
        (200, refused.as_bytes().to_vec()),
        (200, early.as_bytes().to_vec()),
    ]);
    let h = host(&s);
    let seen = std::sync::Mutex::new(Vec::new());
    pull(&h, "embeddinggemma", &|c, t| {
        seen.lock().unwrap().push((c, t));
    })
    .unwrap();
    assert_eq!(*seen.lock().unwrap(), [(40, 100), (100, 100)]);
    let why = pull(&h, "nope", &|_, _| {}).unwrap_err().to_string();
    assert!(why.contains("does not exist"), "{why}");
    assert!(
        pull(&h, "embeddinggemma", &|_, _| {}).is_err(),
        "no success line"
    );
}
