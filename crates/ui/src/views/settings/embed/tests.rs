use std::io::{Read as _, Write as _};

use super::*;
use crate::testing::drain;

const TAGS: &str = include_str!("../../../../../../tests/fixtures/ollama/tags.json");

fn view() -> (EmbedView, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    (EmbedView::new(Pool::new(rt.handle().clone()), None), rt)
}

fn settings() -> Arc<Settings> {
    Arc::new(Settings::new(
        mono_core::store::Store::open_in_memory().unwrap(),
    ))
}

fn ollama(answers: usize) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().take(answers) {
            let mut s = stream.unwrap();
            let mut seen = Vec::new();
            let mut buf = [0u8; 1024];
            while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = s.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                seen.extend_from_slice(&buf[..n]);
            }
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                TAGS.len()
            );
            s.write_all(head.as_bytes()).unwrap();
            s.write_all(TAGS.as_bytes()).unwrap();
        }
    });
    host
}

fn settle(v: &mut EmbedView, t: Task<Msg>, store: &Arc<Settings>) {
    let mut queue = drain(t);
    while let Some(m) = queue.pop() {
        queue.extend(drain(v.update(m, Some(store.clone()))));
    }
}

#[test]
fn without_an_answering_ollama_there_is_no_section() {
    let (mut v, _rt) = view();
    let store = settings();
    let dead = tokio::net::TcpSocket::new_v4().unwrap();
    dead.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let host = format!("http://{}", dead.local_addr().unwrap());
    let saved = Embedding {
        host: Some(host.clone()),
        model: None,
    };
    write(Some(&store), &saved).unwrap();
    let t = v.update(Msg::Load, Some(store.clone()));
    settle(&mut v, t, &store);
    assert!(matches!(v.models, Some(Err(_))), "{:?}", v.models);
    assert_eq!(v.host, host);
    assert!(
        v.view(Look::DEFAULT).is_none(),
        "docs/05: no tool, no field"
    );
}

#[test]
fn an_answering_ollama_shows_host_and_models_and_a_pick_is_stored() {
    let (mut v, _rt) = view();
    let store = settings();
    let host = ollama(1);
    write(
        Some(&store),
        &Embedding {
            host: Some(host.clone()),
            model: None,
        },
    )
    .unwrap();
    let t = v.update(Msg::Load, Some(store.clone()));
    settle(&mut v, t, &store);
    assert_eq!(
        v.models,
        Some(Ok(Vec::new())),
        "the captured tags hold no embedding model"
    );
    assert!(v.shown);
    let _ = v.update(
        Msg::Loaded(
            v.asked,
            v.saved.clone(),
            Ok(vec!["bge-m3".into(), "embeddinggemma".into()]),
        ),
        Some(store.clone()),
    );
    let l = Look::DEFAULT;
    {
        let mut ui = crate::testing::simulator(v.view(l).unwrap());
        for want in [EMBEDDINGS, HOST, MODEL, HOST_NOTE, MODEL_NOTE] {
            assert!(ui.find(want).is_ok(), "{want}");
        }
    }
    let t = v.update(Msg::Pick("bge-m3".into()), Some(store.clone()));
    settle(&mut v, t, &store);
    let back = read(Some(&store)).unwrap();
    assert_eq!(back.model.as_deref(), Some("bge-m3"));
    assert_eq!(back.host.as_deref(), Some(host.as_str()));
    assert_eq!(v.saved, back);
    let _ = v.update(Msg::Host(mono_agents::embed::HOST_DEFAULT.into()), None);
    let _ = v.update(Msg::Loaded(v.asked, back, Err("unreachable".into())), None);
    let mut ui = crate::testing::simulator(v.view(l).unwrap());
    assert!(
        ui.find("unreachable").is_ok(),
        "shown once, a later miss is a note"
    );
}

#[test]
fn the_default_host_is_not_stored_and_an_older_answer_is_dropped() {
    let (mut v, _rt) = view();
    let store = settings();
    v.host = mono_agents::embed::HOST_DEFAULT.into();
    let t = v.update(Msg::Pick("bge-m3".into()), Some(store.clone()));
    settle(&mut v, t, &store);
    assert_eq!(read(Some(&store)).unwrap().host, None);
    assert_eq!(
        host_of(&Embedding::default()),
        mono_agents::embed::HOST_DEFAULT
    );
    let _ = v.update(Msg::Ask, None);
    let _ = v.update(
        Msg::Loaded(0, Embedding::default(), Ok(vec!["x".into()])),
        None,
    );
    assert!(v.models.is_none(), "an older ask");
}

#[test]
fn searching_for_embeddings_finds_the_general_page() {
    let mut m = crate::views::settings::model::SettingsModel::default();
    let _ = m.update(crate::views::settings::model::Msg::Query("embedd".into()));
    let shown: Vec<_> = m.sections().into_iter().map(|r| r.section).collect();
    assert_eq!(shown, [mono_core::settings::Section::General]);
}

static ASKED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn down(
    _: Option<&str>,
    model: &str,
) -> Result<Arc<dyn mono_core::embed::Embedder>, mono_core::embed::EmbedError> {
    ASKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(model.to_owned());
    Err(mono_core::embed::EmbedError::Unreachable(format!(
        "ollama is down for {model}"
    )))
}

fn asked() -> Vec<String> {
    ASKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn waits_for(what: impl Fn() -> bool) -> bool {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !what() && std::time::Instant::now() < until {
        std::thread::yield_now();
    }
    what()
}

#[test]
fn a_progress_line_says_indexing_counts_or_the_error_in_red() {
    use mono_agents::embed::index::Progress;
    let p = |busy, error: Option<&str>| Progress {
        done: 3,
        total: 10,
        busy,
        error: error.map(str::to_owned),
        ..Progress::default()
    };
    assert_eq!(
        progress_line(&p(true, None)),
        Some(("indexing 3 / 10".into(), false))
    );
    assert_eq!(
        progress_line(&p(false, None)),
        Some(("3 / 10".into(), false))
    );
    assert_eq!(
        progress_line(&p(false, Some("down"))),
        Some(("down".into(), true))
    );
    assert_eq!(
        progress_line(&Progress::default()),
        None,
        "nothing indexed yet"
    );
}

#[test]
fn a_saved_model_wakes_the_indexer_and_its_progress_shows_under_model() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("monochrome.db");
    let store = Arc::new(Settings::open_at(&db).unwrap());
    let first = Embedding {
        host: None,
        model: Some("nomic-embed-text".into()),
    };
    write(Some(&store), &first).unwrap();
    let hour = std::time::Duration::from_secs(3600);
    let indexer = mono_agents::embed::index::Indexer::start_with(
        &db,
        mono_agents::embed::Shared::default(),
        (hour, down),
    )
    .unwrap();
    assert!(
        waits_for(|| asked() == ["nomic-embed-text"]),
        "{:?}",
        asked()
    );
    let (mut v, _rt) = view();
    v.vectors = Some(indexer.handle());
    drop(v.update(
        Msg::Loaded(v.asked, first, Ok(vec!["bge-m3".into()])),
        Some(store.clone()),
    ));
    let saving = v.update(Msg::Pick("bge-m3".into()), Some(store.clone()));
    for m in drain(saving) {
        drop(v.update(m, Some(store.clone())));
    }
    assert_eq!(read(Some(&store)).unwrap().model.as_deref(), Some("bge-m3"));
    assert!(
        waits_for(|| asked().last().map(String::as_str) == Some("bge-m3")),
        "woken long before its hour: {:?}",
        asked()
    );
    let handle = indexer.handle();
    assert!(waits_for(|| handle
        .progress()
        .error
        .is_some_and(|e| e.contains("bge-m3"))));
    drop(v.update(Msg::Tick(v.ticks), None));
    let shown = v.progress.as_ref().and_then(|p| p.error.clone()).unwrap();
    let mut ui = crate::testing::simulator(v.view(Look::DEFAULT).unwrap());
    assert!(ui.find(shown.as_str()).is_ok(), "the error under Model");
    indexer.halt();
}
