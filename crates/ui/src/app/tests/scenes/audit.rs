use crate::wiring::Trust;
use std::sync::Arc;

use mono_agents::audit::{AuditStore, Entry, Kind, Source};

use super::*;
use crate::views::audit::model::{Msg as A, Pane as P};
use crate::views::audit::shape::Section;

const SESSION: &str = "0192f0a0-0000-7000-8000-000000000000";

fn events(store: &AuditStore, from: usize, n: usize) {
    for i in from..from + n {
        let subject = format!("event {i:02}");
        let mut e =
            Entry::new(Kind::Command, "agent", &subject, "allowed").with_source(Source::Shim);
        e.session = Some(SESSION.into());
        e.payload = Some(format!("stdout:\nline of {subject}"));
        store.append(e).unwrap();
    }
    store.flush().unwrap();
}

fn put(store: &AuditStore, mut e: Entry) -> i64 {
    e.session = Some(SESSION.into());
    store.append(e).unwrap()
}

fn traffic(store: &AuditStore) {
    let body = format!(
        "{{\"model\":\"m\",\"messages\":[{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
        "token=******** and a long tail of ordinary words ".repeat(4)
    );
    let hits: Vec<serde_json::Value> = body
        .match_indices("********")
        .take(2)
        .map(|(at, _)| {
            serde_json::json!({"rule": "assign", "action": "mask", "start": at,
                "len": 8, "class": 8, "part": "text"})
        })
        .collect();
    let payload = serde_json::json!({
        "method": "POST",
        "path": "/v1/messages",
        "body": body,
        "hits": hits,
    });
    let mut req = Entry::new(Kind::Request, "agent", "POST /v1/messages", "allowed")
        .with_source(Source::Proxy);
    req.wire_bytes = Some(12 * 1024);
    req.hits = Some(2);
    req.payload = Some(payload.to_string());
    let req = put(store, req);
    let answer = serde_json::json!({
        "status": 200,
        "blocks": [
            {"kind": "thinking", "text": "The user wants the list."},
            {"kind": "text", "text": "Here it is."},
        ],
        "hits": [],
    });
    let mut resp =
        Entry::new(Kind::Response, "agent", "200 msg_1", "status:200").with_source(Source::Proxy);
    resp.parent = Some(req);
    resp.wire_bytes = Some(48 * 1024);
    resp.payload = Some(answer.to_string());
    put(store, resp);
    let mut shim = Entry::new(
        Kind::Command,
        "agent",
        r#"["/usr/bin/ssh","deploy@db.example.com","uptime"]"#,
        "denied",
    )
    .with_source(Source::Shim);
    shim.policy_rule = Some("prod-hosts".into());
    put(store, shim);
    let mut ls = Entry::new(Kind::Command, "agent", r#"["ls","-la"]"#, "allowed")
        .with_source(Source::PreHook);
    ls.payload = Some("{\"decision\":\"allow\"}".into());
    let ls = put(store, ls);
    store.flush().unwrap();
    let mut out =
        Entry::new(Kind::Output, "agent", r#"["ls","-la"]"#, "done").with_source(Source::PostHook);
    out.parent = Some(ls);
    out.hits = Some(1);
    out.payload = Some("stdout:\nkey=********\nnotes.txt\nstderr:\n".into());
    let out = put(store, out);
    store.flush().unwrap();
    let mut hit = Entry::new(Kind::Redaction, "agent", "key=********", "masked")
        .with_source(Source::PostHook);
    hit.parent = Some(out);
    hit.policy_rule = Some("assign".into());
    hit.payload = Some(
        serde_json::json!({"rule": "assign", "action": "mask", "class": 8,
            "start": 12, "len": 8, "part": "output"})
        .to_string(),
    );
    put(store, hit);
    let words: Vec<String> = (0..40).map(|i| format!("--flag-{i:02}")).collect();
    let argv = serde_json::to_string(&[vec!["make".to_owned()], words].concat()).unwrap();
    put(
        store,
        Entry::new(Kind::Command, "agent", &argv, "allowed").with_source(Source::Shim),
    );
    store.flush().unwrap();
}

fn nested(store: &AuditStore) {
    let raw = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/proxy/messages-tools.json"
    ))
    .replacen(
        "3c4f0b1e9a7d2c5b8e6f4a3d2c1b0a9f8e7d6c5b4a39281706f5e4d3c2b1a090",
        "****************",
        1,
    );
    let body = {
        let dir = tempfile::tempdir().unwrap();
        let first = AuditStore::open(&dir.path().join("first.db"), None).unwrap();
        let mut e = Entry::new(Kind::Request, "agent", "POST /v1/messages", "allowed");
        e.payload = Some(serde_json::json!({ "body": raw }).to_string());
        let id = first.append(e).unwrap();
        first.flush().unwrap();
        let stored: serde_json::Value =
            serde_json::from_str(&first.payload(id).unwrap().unwrap()).unwrap();
        stored["body"].as_str().unwrap().to_owned()
    };
    let key = r#"device_id\":\""#;
    let at = body.find(key).unwrap() + key.len();
    assert_eq!(&body[at..at + 16], "****************");
    let payload = serde_json::json!({
        "method": "POST",
        "path": "/v1/messages",
        "body": body,
        "hits": [{"rule": "assign", "action": "mask", "start": at, "len": 16,
            "class": 16, "part": "text"}],
    });
    let mut req = Entry::new(Kind::Request, "agent", "POST /v1/messages", "allowed")
        .with_source(Source::Proxy);
    req.hits = Some(1);
    req.payload = Some(payload.to_string());
    let req = put(store, req);
    let input = r#"{"command":"git rev-parse --short main; git log --oneline -20 --decorate --graph --all","description":"Show the recent history of every branch"}"#;
    let answer = serde_json::json!({
        "status": 200,
        "blocks": [
            {"kind": "text", "text": "Checking the history."},
            {"kind": "tool_use", "id": "toolu_1", "name": "Bash", "text": input},
        ],
        "hits": [],
    });
    let mut resp =
        Entry::new(Kind::Response, "agent", "200 msg_1", "status:200").with_source(Source::Proxy);
    resp.parent = Some(req);
    resp.payload = Some(answer.to_string());
    put(store, resp);
    store.flush().unwrap();
}

fn redrawn(app: &mut App) {
    let msgs: Vec<Message> = {
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), WINDOW, app.view());
        let _ = ui.simulate([iced::Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        ))]);
        ui.into_messages().collect()
    };
    for m in msgs {
        pump(app, |a| a.update(m));
    }
}

fn detail_texts_inside(app: &App, f: &Frame, what: &str) {
    for id in crate::views::audit::BLOCK_IDS {
        let b = widget_bounds(app, id);
        for s in &f.seen {
            let (x, y) = (s.bounds.x, s.bounds.y);
            let starts = x >= b.x - 0.5 && x < b.x + b.width && y >= b.y && y < b.y + b.height;
            let l = app.look;
            let own = crate::views::repo::chrome::ui_width(&s.text, l.meta())
                .min(crate::views::repo::chrome::mono_width(&s.text, l.mono));
            if starts && s.height < 2.0 * l.mono {
                assert!(
                    x + own <= b.x + b.width + 0.5,
                    "{what}: {:?} runs past {id} {b:?}: {:?}",
                    s.text,
                    s.bounds
                );
            }
        }
    }
}

fn audit_with(
    cfg: Cfg,
    fill: impl FnOnce(&AuditStore),
) -> (
    App,
    tokio::runtime::Runtime,
    Arc<AuditStore>,
    tempfile::TempDir,
) {
    let (mut app, rt, _) = with_projects(&["acme"]);
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    fill(&store);
    app.pages.audit = crate::views::audit::AuditView::new(
        Pool::new(rt.handle().clone()),
        Trust::audited(Some(store.clone())),
        Some(dir.path().join("settings.db")),
        mono_core::zone::LocalZone::utc(),
    );
    configure(&mut app, cfg);
    pump(&mut app, |a| {
        a.update(Message::Run(Action::OpenPage(Page::Audit)))
    });
    pump(&mut app, |a| {
        a.update(Message::Page(pages::Msg::Audit(
            A::Upstream(Some("api.example.com".into())).into(),
        )))
    });
    (app, rt, store, dir)
}

fn audit_app(
    cfg: Cfg,
    n: usize,
) -> (
    App,
    tokio::runtime::Runtime,
    Arc<AuditStore>,
    tempfile::TempDir,
) {
    audit_with(cfg, |s| events(s, 1, n))
}

fn audit(app: &mut App, m: A) {
    pump(app, |a| {
        a.update(Message::Page(pages::Msg::Audit(m.into())))
    });
}

fn areas(app: &App, f: &Frame, l: Look) -> (Rectangle, Rectangle) {
    let nav = widget_bounds(app, crate::views::audit::NAV_ID);
    assert!((nav.width - crate::views::audit::nav_width(l)).abs() < 0.5);
    let (gap, inset) = (crate::kit::block::GAP, crate::kit::block::inset(l));
    let x = nav.x + nav.width + gap + inset;
    let right = f.main.x + f.main.width - gap - inset;
    let main = rect(x, nav.y + inset, right - x, nav.height - 2.0 * inset);
    (nav, main)
}

fn columns(app: &App, f: &Frame, l: Look, detail: bool) -> (Rectangle, Rectangle) {
    let (_, main) = areas(app, f, l);
    let block = widget_bounds(app, crate::views::audit::FILTERS_ID);
    let top = block.y + block.height + crate::kit::line::HAIRLINE;
    let hair = crate::kit::line::HAIRLINE;
    let (stream_w, detail_w) = crate::views::audit::widths(main.width, detail);
    let h = main.y + main.height - top;
    let stream = rect(main.x, top, stream_w, h);
    let detail = rect(main.x + stream_w + hair, top, detail_w, h);
    (stream, detail)
}

fn whole(s: &Seen, look: Look, size: f32) -> bool {
    (s.bounds.height - s.height).abs() < 0.5
        && s.bounds.width >= natural_width(look, &s.text, size) - 0.5
        && (s.shown.width - s.bounds.width).abs() < 0.5
}

fn painted_ends(frame: &(Vec<u8>, usize), s: &Seen, size: f32, pane: Rectangle, what: &str) {
    let b = s.bounds;
    let want = crate::views::repo::chrome::ui_width(&s.text, size);
    let mid = b.y + b.height / 2.0;
    let own = pixel_at(frame, b.x - 2.0, mid);
    let outer = pixel_at(frame, pane.x + pane.width - 2.0, mid);
    let q = (want / 4.0).max(2.0);
    let head = rect(b.x, b.y, q, b.height);
    let tail = rect(b.x + want - q, b.y, q, b.height);
    for (r, end) in [(head, "start"), (tail, "end")] {
        for fill in [own, outer] {
            assert!(
                ink_span(frame, r, fill).is_some(),
                "{what}: {:?} has no ink at its {end}",
                s.text
            );
        }
    }
    assert!(
        b.x + want <= pane.x + pane.width,
        "{what}: {:?} leaves",
        s.text
    );
}

fn all_in<'f>(f: &'f Frame, word: &str, r: Rectangle) -> Vec<&'f Seen> {
    f.seen
        .iter()
        .filter(|s| s.text == word && inside(s.bounds, r))
        .collect()
}

#[test]
fn the_nav_and_the_filter_block_frame_the_stream_whole() {
    for cfg in CFGS {
        let (app, _rt, _store, _dir) = audit_with(cfg, traffic);
        let l = app.look;
        let what = format!("audit {cfg:?}");
        let f = scene(&app, cfg, "audit");
        let pixels = frame_pixels(&app, WINDOW);
        let (nav, main) = areas(&app, &f, l);
        assert!(nav.x >= f.main.x - 0.5, "{what}: {nav:?} at the left");
        let rows: Vec<&Seen> = ["Gateway API", "Command", "Rules"]
            .iter()
            .map(|t| f.get_in(t, nav))
            .collect();
        let boxes: Vec<Rectangle> = rows.iter().map(|s| s.bounds).collect();
        assert!(row_order(&boxes), "{what}: nav top-down");
        for s in &rows {
            let natural = natural_width(l, &s.text, l.ui);
            assert!(inside(s.bounds, nav), "{what}: {s:?} in {nav:?}");
            assert!(whole(s, l, l.ui), "{what}: {s:?} {natural}");
            painted_ends(&pixels, s, l.ui, nav, &what);
        }
        let block = widget_bounds(&app, crate::views::audit::FILTERS_ID);
        assert!((block.x - main.x).abs() < 0.5, "{what}: {block:?} {main:?}");
        assert!((block.y - main.y).abs() < 0.5, "{what}: at the top");
        let query = widget_bounds(&app, crate::views::audit::QUERY_ID);
        assert!(inside(query, block), "{what}: {query:?}");
        assert!((query.height - l.ctrl()).abs() < 0.5, "{what}: {query:?}");
        let mut chips = Vec::new();
        for word in [
            "Project",
            "Actor",
            "Kind",
            "Outcome",
            "Since",
            "Anyone",
            "Every kind",
            "command",
            "output",
            "Denied",
            "7 days",
            "Has hits",
        ] {
            let s = f.get_in(word, main);
            assert!(inside(s.bounds, block), "{what}: {word:?} {s:?}");
            assert!(whole(s, l, l.meta()), "{what}: {word:?} cut {s:?}");
            chips.push(s.bounds);
        }
        assert!(first_overlap(&chips).is_none(), "{what}: filters overlap");
        let (stream, _) = columns(&app, &f, l, false);
        let deny = all_in(&f, "Deny", stream);
        assert_eq!(deny.len(), 1, "{what}: one refusal");
        let ssh = f.get_in("ssh", stream);
        let summary = f
            .seen
            .iter()
            .find(|s| s.text.starts_with("/usr/bin/ssh") && inside(s.bounds, stream))
            .unwrap_or_else(|| panic!("{what}: no ssh summary"));
        let mid = |b: Rectangle| b.y + b.height / 2.0;
        for chip in [deny[0], ssh] {
            assert!(whole(chip, l, l.meta()), "{what}: {chip:?} cut");
            painted_ends(&pixels, chip, l.meta(), stream, &what);
            assert!(chip.bounds.x >= summary.bounds.x + summary.bounds.width);
            assert!(
                (mid(chip.bounds) - mid(summary.bounds)).abs() < 1.0,
                "{what}: line one"
            );
        }
        assert!(
            deny[0].bounds.x + deny[0].bounds.width <= ssh.bounds.x,
            "{what}: tag, method"
        );
        assert!(
            summary.text == "/usr/bin/ssh deploy@db.example.com uptime"
                || summary.text.ends_with('…'),
            "{what}: only the summary is cut: {:?}",
            summary.text
        );
        let long = f
            .seen
            .iter()
            .find(|s| s.text.starts_with("make --flag-00") && inside(s.bounds, stream))
            .unwrap_or_else(|| panic!("{what}: no long row"));
        assert!(long.text.ends_with('…'), "{what}: {:?}", long.text);
        assert!(whole(long, l, l.ui), "{what}: the cut text fits {long:?}");
        painted_ends(&pixels, long, l.ui, stream, &what);
        let make = all_in(&f, "make", stream);
        let chips: Vec<&Seen> = f
            .seen
            .iter()
            .filter(|s| {
                inside(s.bounds, stream)
                    && (mid(s.bounds) - mid(long.bounds)).abs() < 1.0
                    && s.text != long.text
            })
            .collect();
        assert_eq!(make.len(), 1, "{what}: the method chip");
        for c in &chips {
            assert!(whole(c, l, l.meta()), "{what}: {c:?} cut");
            assert!(
                long.bounds.x + long.bounds.width <= c.bounds.x,
                "{what}: {:?} runs under {:?}",
                long.text,
                c.text
            );
        }
        for word in ["Bash", "Allow"] {
            for s in all_in(&f, word, stream) {
                assert!(whole(s, l, l.meta()), "{what}: {word:?} cut");
            }
        }
    }
}

#[test]
fn gateway_rows_keep_their_decision_and_method_and_drop_the_domain_first() {
    for cfg in CFGS {
        let (mut app, _rt, _store, _dir) = audit_with(cfg, traffic);
        audit(&mut app, A::Section(Section::Gateway));
        let l = app.look;
        let what = format!("gateway {cfg:?}");
        let f = scene(&app, cfg, "audit gateway");
        let pixels = frame_pixels(&app, WINDOW);
        let (stream, _) = columns(&app, &f, l, false);
        let summary = f
            .seen
            .iter()
            .find(|s| s.text.starts_with("/v1/messages") && inside(s.bounds, stream))
            .unwrap_or_else(|| panic!("{what}: no request row"));
        let mid = |b: Rectangle| b.y + b.height / 2.0;
        let line: Vec<&Seen> = f
            .seen
            .iter()
            .filter(|s| {
                inside(s.bounds, stream)
                    && (mid(s.bounds) - mid(summary.bounds)).abs() < 1.0
                    && s.bounds.x > summary.bounds.x
            })
            .collect();
        let words: Vec<&str> = line.iter().map(|s| s.text.as_str()).collect();
        assert!(words.ends_with(&["Mask", "POST"]), "{what}: {words:?}");
        assert!(words.len() <= 3, "{what}: {words:?}");
        for s in &line {
            assert!(whole(s, l, l.meta()), "{what}: {s:?} cut");
            painted_ends(&pixels, s, l.meta(), stream, &what);
        }
        let boxes: Vec<Rectangle> = line.iter().map(|s| s.bounds).collect();
        assert!(first_overlap(&boxes).is_none(), "{what}: chips overlap");
        assert!(
            summary.text.contains("200 ← 48 KB"),
            "{what}: {}",
            summary.text
        );
    }
}

#[test]
fn the_four_blocks_keep_their_titles_whole_side_by_side_or_stacked() {
    for cfg in CFGS {
        for (section, pressed, titles) in [
            (
                Section::Gateway,
                1,
                [
                    "Model thinking",
                    "Text pushed to Claude",
                    "Changed",
                    "Text pushed to person",
                    "Policy log",
                ],
            ),
            (
                Section::Command,
                4,
                [
                    "Why it ran",
                    "Command",
                    "Changed",
                    "Console out",
                    "Policy log",
                ],
            ),
        ] {
            let (mut app, _rt, _store, _dir) = audit_with(cfg, traffic);
            audit(&mut app, A::Section(section));
            audit(&mut app, A::Press(pressed));
            redrawn(&mut app);
            let l = app.look;
            let what = format!("{section:?} blocks {cfg:?}");
            let f = scene(&app, cfg, &what);
            detail_texts_inside(&app, &f, &what);
            let pixels = frame_pixels(&app, WINDOW);
            let (_, detail) = columns(&app, &f, l, true);
            let pane = widget_bounds(&app, crate::views::audit::DETAIL_ID);
            assert!(inside(pane, detail), "{what}: {pane:?} in {detail:?}");
            let blocks: Vec<Rectangle> = crate::views::audit::BLOCK_IDS
                .iter()
                .map(|id| widget_bounds(&app, id))
                .collect();
            for (b, t) in blocks.iter().zip(titles) {
                assert!(inside(*b, pane), "{what}: {t} {b:?}");
                let s = all_in(&f, t, *b);
                assert_eq!(s.len(), 1, "{what}: {t} once in its block");
                assert!(whole(s[0], l, l.meta()), "{what}: {t} cut");
                painted_ends(&pixels, s[0], l.meta(), pane, &what);
            }
            assert!(first_overlap(&blocks).is_none(), "{what}: blocks overlap");
            assert!(blocks[0].y + blocks[0].height <= blocks[1].y, "{what}");
            let room = pane.width - 2.0 * crate::kit::row::PAD;
            let side = crate::views::audit::pair_side(l, section, [P::Sent, P::Changed], room);
            let beside = (blocks[1].y - blocks[2].y).abs() < 0.5;
            assert_eq!(beside, side, "{what}: {:?} {:?}", blocks[1], blocks[2]);
            assert!(
                blocks[1].y + blocks[1].height <= blocks[3].y + 0.5,
                "{what}"
            );
            let texts: Vec<Rectangle> = f
                .seen
                .iter()
                .filter(|s| inside(s.bounds, pane))
                .map(|s| s.bounds)
                .collect();
            assert!(first_overlap(&texts).is_none(), "{what}: texts overlap");
        }
    }
}

#[test]
fn a_request_detail_wraps_every_line_inside_its_block_and_shows_json_as_keys() {
    let (mut app, _rt, _store, _dir) = audit_with(CFGS[0], nested);
    audit(&mut app, A::Section(Section::Gateway));
    audit(&mut app, A::Press(1));
    redrawn(&mut app);
    let what = "nested request";
    let f = scene(&app, CFGS[0], what);
    detail_texts_inside(&app, &f, what);
    let sent = widget_bounds(&app, crate::views::audit::BLOCK_IDS[1]);
    assert!(
        !all_in(&f, "model", sent).is_empty(),
        "{what}: a top key is its own row"
    );
    let changed = widget_bounds(&app, crate::views::audit::BLOCK_IDS[2]);
    let named = f.seen.iter().any(|s| {
        s.text.contains("user_id") && s.text.contains("device_id") && inside(s.bounds, changed)
    });
    assert!(named, "{what}: Changed names the embedded key's path");
    audit(
        &mut app,
        A::Expand {
            id: 1,
            pane: P::Sent,
        },
    );
    redrawn(&mut app);
    let f = scene(&app, CFGS[0], "nested request full");
    let full = widget_bounds(&app, crate::views::audit::FULL_ID);
    let l = app.look;
    let mut lines = 0;
    for s in f.seen.iter().filter(|s| inside(s.bounds, full)) {
        let own = crate::views::repo::chrome::mono_width(&s.text, l.mono);
        assert!(
            s.bounds.x + own <= full.x + full.width + 0.5,
            "{:?} runs past the full block",
            s.text
        );
        lines += usize::from(s.text.starts_with("Codebase and user"));
    }
    assert_eq!(lines, 1, "the reminder's second line is a row");
    assert!(app.pages.audit.full_wraps() > 0, "some row wraps");
}

#[test]
fn a_masked_line_is_tinted_and_the_changed_block_names_its_rule() {
    let (mut app, _rt, _store, _dir) = audit_with(CFGS[0], traffic);
    audit(&mut app, A::Press(4));
    let l = app.look;
    let f = scene(&app, CFGS[0], "audit output");
    let pixels = frame_pixels(&app, WINDOW);
    let out = widget_bounds(&app, crate::views::audit::BLOCK_IDS[3]);
    let line = all_in(&f, "key=********", out);
    let drawn: Vec<&str> = f
        .seen
        .iter()
        .filter(|s| inside(s.bounds, out))
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(
        line.len(),
        1,
        "the output line is drawn: {drawn:?} in {out:?}"
    );
    let b = line[0].bounds;
    let mono = |t: &str| crate::views::repo::chrome::mono_width(t, l.mono);
    let x = b.x + mono("key=") + mono("****") / 2.0;
    let tint = pixel_at(&pixels, x, b.y + 1.0);
    let plain = pixel_at(&pixels, b.x + mono("key") / 2.0, b.y + 1.0);
    assert_ne!(tint, plain, "the mask has a tint behind it");
    let changed = widget_bounds(&app, crate::views::audit::BLOCK_IDS[2]);
    assert_eq!(all_in(&f, "key=‹assign›", changed).len(), 1);
    assert_eq!(all_in(&f, "key=********", changed).len(), 1);
    let log = widget_bounds(&app, crate::views::audit::BLOCK_IDS[4]);
    assert_eq!(all_in(&f, "assign", log).len(), 1);
}

#[test]
fn make_a_rule_opens_a_card_with_whole_choices_and_one_primary() {
    for cfg in CFGS {
        let (mut app, _rt, _store, _dir) = audit_with(cfg, traffic);
        audit(&mut app, A::Press(4));
        audit(&mut app, A::Pick(P::Answer, 1));
        audit(&mut app, A::MakeRule);
        let l = app.look;
        let what = format!("make a rule {cfg:?}");
        let f = scene(&app, cfg, &what);
        let card = widget_bounds(&app, crate::views::audit::RULE_ID);
        let (_, detail) = columns(&app, &f, l, true);
        assert!(inside(card, detail), "{what}: {card:?} in {detail:?}");
        let text = widget_bounds(&app, crate::views::audit::RULE_TEXT_ID);
        assert!(inside(text, card), "{what}");
        let mut boxes = Vec::new();
        for word in [
            "Make a rule",
            "Pattern",
            "Literal",
            "Vault secret",
            "Mask",
            "Deny",
            "Allow",
            "Session",
            "Project",
            "All",
            "Save rule",
            "Cancel",
        ] {
            let s = all_in(&f, word, card);
            assert_eq!(s.len(), 1, "{what}: {word:?} once in the card");
            let size = if word == "Save rule" || word == "Cancel" {
                l.ui
            } else {
                l.meta()
            };
            assert!(whole(s[0], l, size), "{what}: {word:?} cut");
            boxes.push(s[0].bounds);
        }
        assert!(
            first_overlap(&boxes).is_none(),
            "{what}: card texts overlap"
        );
        let draft = app
            .pages
            .audit
            .model
            .selected()
            .unwrap()
            .draft
            .clone()
            .unwrap();
        assert_eq!(draft.text, "key=********");
    }
}

#[test]
fn the_rules_page_lists_every_built_in_and_its_form_whole() {
    for cfg in CFGS {
        let (mut app, _rt, _store, _dir) = audit_with(cfg, traffic);
        audit(&mut app, A::Section(Section::Rules));
        let l = app.look;
        let what = format!("rules {cfg:?}");
        let f = scene(&app, cfg, &what);
        let (_, main) = areas(&app, &f, l);
        let (list_w, _) = crate::views::audit::widths(main.width, true);
        let list = rect(main.x, main.y, list_w, main.height);
        let form = rect(main.x + list_w, main.y, main.width - list_w, main.height);
        let ids = ["vault", "pk-block", "aws-key", "github"];
        let rows: Vec<Rectangle> = ids.iter().map(|t| f.get_in(t, list).bounds).collect();
        assert!(row_order(&rows), "{what}: in order");
        for w in rows.windows(2) {
            assert!(
                (w[1].y - w[0].y - l.row2()).abs() < 0.5,
                "{what}: a row2 apart"
            );
        }
        for word in [
            "Add a rule",
            "Test a string",
            "Save",
            "Clear",
            "Pattern",
            "Mask",
        ] {
            let s = f.get_in(word, form);
            assert!(inside(s.bounds, form), "{what}: {word:?}");
        }
        let test = widget_bounds(&app, crate::views::audit::TEST_ID);
        assert!(inside(test, form), "{what}: {test:?}");
        assert!(f.has("built-in finder") || f.seen.iter().any(|s| s.text.starts_with("built-in")));
    }
}

const LONG_PATH: &str = "/w/acme/crates/an-exceptionally-long-directory/src/deeply/nested/\
     and-deeper-still/and-deeper-again/towards/the/end/of/the/world/file_name.rs";

#[test]
fn the_why_path_tag_is_cut_beside_its_square_inside_the_filter_block() {
    for cfg in CFGS {
        let (mut app, _rt, _store, _dir) = audit_app(cfg, 2);
        audit(&mut app, A::Why(LONG_PATH.into()));
        let l = app.look;
        let f = scene(&app, cfg, "audit why");
        let block = widget_bounds(&app, crate::views::audit::FILTERS_ID);
        let tag = f
            .starting("Path ")
            .into_iter()
            .find(|s| inside(s.bounds, block))
            .unwrap_or_else(|| panic!("{cfg:?}: no path tag"));
        assert!(tag.text.ends_with('…'), "{cfg:?}: cut {:?}", tag.text);
        assert!(whole(tag, l, l.meta()), "{cfg:?}: clipped {tag:?}");
        let clear = widget_bounds(&app, crate::views::audit::CLEAR_ID);
        assert!(inside(clear, block), "{cfg:?}: {clear:?} in {block:?}");
        assert!((clear.width - l.chip()).abs() < 0.5, "{cfg:?}: {clear:?}");
        assert!(
            clear.x >= tag.bounds.x + tag.bounds.width,
            "{cfg:?}: × after it"
        );
        let query = widget_bounds(&app, crate::views::audit::QUERY_ID);
        assert!(row_order(&[query, clear]), "{cfg:?}: box, then path");
    }
}

#[test]
fn follow_keeps_the_newest_row_in_view_after_a_new_event() {
    for cfg in [CFGS[0], CFGS[1]] {
        let (mut app, _rt, store, _dir) = audit_app(cfg, 80);
        let n = app.pages.audit.model.rows().len();
        assert_eq!(n, 80);
        assert!(
            app.pages.audit.stream_visible().contains(&0),
            "{cfg:?}: the newest at open"
        );
        events(&store, 81, 1);
        pump(&mut app, |a| a.update(Message::Bus(Event::Audit(81))));
        assert_eq!(app.pages.audit.model.rows()[0].subject, "event 81");
        assert!(
            app.pages.audit.stream_visible().contains(&0),
            "{cfg:?}: the new one on top"
        );
        for offset in [0.0, 3000.0] {
            let port = crate::widgets::virtual_list::Port {
                offset,
                height: 300.0,
                width: 400.0,
                content: 4000.0,
            };
            pump(&mut app, |a| {
                a.update(Message::Page(pages::Msg::Audit(
                    crate::views::audit::Msg::Scrolled(port),
                )))
            });
        }
        assert!(!app.pages.audit.model.following());
        events(&store, 82, 1);
        pump(&mut app, |a| a.update(Message::Bus(Event::Audit(82))));
        assert_eq!(app.pages.audit.model.rows()[0].subject, "event 82");
        assert!(
            !app.pages.audit.stream_visible().contains(&0),
            "{cfg:?}: stopped"
        );
    }
}

#[test]
fn the_chord_and_the_rail_row_open_the_audit_page() {
    let (mut app, _rt, _) = with_projects(&["acme"]);
    chord(&mut app, Chord::ctrl_shift(Key::Char('a')));
    assert_eq!(app.active_tab(), Some(&Tab::Page(Page::Audit)));
    let _ = app.update(Message::ClosePage(Page::Audit));
    assert!(!app.open.contains(&Page::Audit));
    let msgs = clicked(&app, "Audit");
    assert!(
        matches!(msgs.as_slice(), [Message::Rail(projects::Msg::OpenAudit)]),
        "{msgs:?}"
    );
    apply(&mut app, msgs);
    assert_eq!(app.front_page(), Some(Page::Audit));
}

fn why_through(
    tab: WorkspaceTab,
    open: repo_model::Msg,
    pick: repo_model::Msg,
) -> (
    App,
    std::path::PathBuf,
    tokio::runtime::Runtime,
    tempfile::TempDir,
) {
    let dir = crate::testing::temp_repo();
    let (mut app, rt, id) = with_real_repo(dir.path());
    pump(&mut app, |a| a.perform(Action::Workspace(tab)));
    pump(&mut app, |a| {
        a.update(Message::Project(id, repo::Msg::Model(open)))
    });
    assert!(
        app.selected().unwrap().model.takes_keys(),
        "the menu is open"
    );
    pump(&mut app, |a| {
        a.update(Message::Project(id, repo::Msg::Model(pick)))
    });
    let root = dir.path().join("repo");
    (app, root, rt, dir)
}

#[test]
fn why_on_an_explorer_file_opens_audit_on_its_path() {
    let (app, root, _rt, _dir) = why_through(
        WorkspaceTab::Explorer,
        repo_model::Msg::ExplorerMenu {
            path: Some("a.txt".into()),
            at: (10.0, 10.0),
        },
        repo_model::Msg::ExplorerPick(repo_model::explorer_menu::Act::Why),
    );
    assert_eq!(app.front_page(), Some(Page::Audit));
    let want = root
        .canonicalize()
        .unwrap()
        .join("a.txt")
        .display()
        .to_string();
    assert_eq!(
        app.pages.audit.model.query().path.as_deref(),
        Some(want.as_str())
    );
}

#[test]
fn why_on_a_changes_file_opens_audit_on_its_path() {
    let (app, root, _rt, _dir) = why_through(
        WorkspaceTab::Changes,
        repo_model::Msg::ChangesMenu {
            target: repo_model::ChangesTarget::Row {
                section: repo_model::Section::Untracked,
                path: "a.txt".into(),
            },
            at: (10.0, 10.0),
        },
        repo_model::Msg::ChangesPick(repo_model::ChangesAct::Why),
    );
    assert_eq!(app.front_page(), Some(Page::Audit));
    let want = root
        .canonicalize()
        .unwrap()
        .join("a.txt")
        .display()
        .to_string();
    assert_eq!(
        app.pages.audit.model.query().path.as_deref(),
        Some(want.as_str())
    );
}

#[test]
fn a_right_press_on_a_changes_file_row_opens_its_menu() {
    let dir = crate::testing::temp_repo();
    let (mut app, _rt, id) = with_real_repo(dir.path());
    pump(&mut app, |a| {
        a.perform(Action::Workspace(WorkspaceTab::Changes))
    });
    let mut ui = wide(&app);
    let at = ui.find("a.txt").unwrap();
    let p = iced_test::selector::Bounded::visible_bounds(&at)
        .unwrap()
        .center();
    ui.point_at(p);
    ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
        iced::mouse::Button::Right,
    ))]);
    let msgs: Vec<Message> = ui.into_messages().collect();
    assert!(
        msgs.iter().any(|m| matches!(
            m,
            Message::Project(
                p,
                repo::Msg::Model(repo_model::Msg::ChangesMenu {
                    target: repo_model::ChangesTarget::Row { path, .. },
                    ..
                })
            ) if *p == id && path == "a.txt"
        )),
        "{msgs:?}"
    );
}

#[test]
fn the_session_link_opens_the_project_and_its_row_survives_the_load() {
    use crate::views::repo::start;
    let dir = crate::testing::temp_repo();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (mut app, _) = App::boot(Config {
        paths: vec![],
        db: Some(dir.path().join("m.db")),
        bus: Bus::new(),
        agents: crate::wiring::AgentWiring::default(),
        pool: Pool::new(rt.handle().clone()),
        zone: mono_core::zone::LocalZone::utc(),
    });
    let repo = RepoId::new();
    let _ = app.update(Message::Rail(
        projects::model::Msg::Loaded {
            job: 1,
            result: Ok(Loaded {
                ..Loaded::of(Registry {
                    groups: vec![],
                    ungrouped: vec![Project {
                        id: repo,
                        name: "repo".into(),
                        path: dir.path().join("repo"),
                        meta: mono_core::domain::RepoMeta::default(),
                    }],
                    ..Registry::default()
                })
            }),
        }
        .into(),
    ));
    assert!(!app.projects.contains_key(&repo), "not open yet");
    let sid = mono_core::domain::SessionId::new();
    let seen = pump(&mut app, |a| {
        a.ask(crate::pages::Ask::Session { repo, id: sid })
    });
    assert!(app.projects.contains_key(&repo));
    assert!(
        seen.iter().any(|m| matches!(
            m,
            Message::Project(r, repo::Msg::Start(start::Msg::Replayed(s, ..)))
                if *r == repo && *s == sid
        )),
        "the row was read once the repository opened"
    );
}
