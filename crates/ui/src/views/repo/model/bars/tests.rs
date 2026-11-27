use super::super::fixtures::{kinds, loaded};
use super::super::{EditorInput, Input, Msg};
use super::*;
use mono_core::editor::Command;

fn opened(rel: &str, body: &str) -> RepoModel {
    let mut m = loaded();
    m.update(Msg::OpenAt(rel.into(), 1));
    m.update(Msg::DocLoaded(
        rel.into(),
        Ok(Arc::new(crate::testing::editor_model(rel, body))),
    ));
    m
}

fn act(m: &mut RepoModel, a: BarAct) -> Vec<Effect> {
    m.update(Msg::Bar { group: 0, act: a })
}

fn run_searches(m: &mut RepoModel, fx: Vec<Effect>) -> Vec<Effect> {
    let mut out = Vec::new();
    for e in fx {
        if let Effect::Find(group, rel, job) = e {
            out.extend(m.update(Msg::Found {
                group,
                rel,
                found: Arc::new(job.run()),
            }));
        }
    }
    out
}

fn settle(m: &mut RepoModel, mut fx: Vec<Effect>) {
    for _ in 0..5 {
        fx = run_searches(m, fx);
        if !fx.iter().any(|e| matches!(e, Effect::Find(..))) {
            return;
        }
    }
    panic!("searches never settle");
}

fn selection(m: &RepoModel, rel: &str) -> std::ops::Range<usize> {
    m.editors.model(rel).unwrap().doc().selection().range()
}

#[test]
fn go_to_text_parses_line_and_column() {
    for (text, want) in [
        ("12", Some((11, 0))),
        (" 12:4 ", Some((11, 3))),
        ("12,4", Some((11, 3))),
        ("1", Some((0, 0))),
        ("0", None),
        ("12:0", None),
        ("x", None),
        ("", None),
        (":4", None),
        ("-3", None),
    ] {
        assert_eq!(parse_goto(text), want, "{text:?}");
    }
}

#[test]
fn ctrl_f_opens_the_bar_with_the_selection_focuses_it_and_searches() {
    let mut m = opened("a.txt", "bus x bus\n");
    if let Some(super::super::Doc::Open(d)) = m.editors.docs.get_mut("a.txt") {
        d.select_range(0..3);
    }
    let fx = m.update(Msg::Edit {
        group: 0,
        rel: "a.txt".into(),
        input: EditorInput {
            input: Input::Bar(BarKind::Find),
            rows: 10,
            cols: 40,
        },
    });
    assert_eq!(kinds(&fx), ["focus", "find"]);
    assert!(matches!(fx[0], Effect::Focus(Focus::Bar(0, BarKind::Find))));
    let bar = &m.editors.bars[&0];
    assert_eq!(bar.query.text, "bus");
    assert!(act(&mut m, BarAct::Query("x".into())).is_empty());
    let again = run_searches(&mut m, fx);
    assert_eq!(kinds(&again), ["find"], "the result was behind the query");
    settle(&mut m, again);
    let bar = &m.editors.bars[&0];
    let version = m.editors.model("a.txt").unwrap().version();
    let matches = &bar.live("a.txt", version).unwrap().matches;
    assert_eq!((matches.len(), matches[0].clone()), (1, 4..5));
    act(&mut m, BarAct::Close);
    if let Some(super::super::Doc::Open(d)) = m.editors.docs.get_mut("a.txt") {
        d.select_range(0..10);
    }
    act(&mut m, BarAct::Open(BarKind::Find));
    assert_eq!(m.editors.bars[&0].query.text, "");
}

#[test]
fn an_empty_query_clears_the_result_and_toggles_search_again() {
    let mut m = opened("a.txt", "Bus bus busy\n");
    let fx = act(&mut m, BarAct::Open(BarKind::Find));
    assert_eq!(kinds(&fx), ["focus"], "nothing to search for");
    let fx = act(&mut m, BarAct::Query("bus".into()));
    settle(&mut m, fx);
    let n = |m: &RepoModel| m.editors.bars[&0].drawn("a.txt").map(|f| f.matches.len());
    assert_eq!(n(&m), Some(3));
    let fx = act(&mut m, BarAct::Case(true));
    settle(&mut m, fx);
    assert_eq!(n(&m), Some(2));
    let fx = act(&mut m, BarAct::Word(true));
    settle(&mut m, fx);
    assert_eq!(n(&m), Some(1));
    assert!(act(&mut m, BarAct::Query(String::new())).is_empty());
    assert_eq!(n(&m), None);
    assert!(
        m.update(Msg::Bar {
            group: 9,
            act: BarAct::Query("x".into())
        })
        .is_empty()
    );
}

#[test]
fn an_older_result_never_replaces_a_newer_one_and_edits_search_again() {
    let mut m = opened("a.txt", "a a\n");
    let first = act(&mut m, BarAct::Open(BarKind::Find));
    let first = act(&mut m, BarAct::Query("a".into()))
        .into_iter()
        .chain(first)
        .collect::<Vec<_>>();
    settle(&mut m, first);
    let fx = m.update(Msg::Edit {
        group: 0,
        rel: "a.txt".into(),
        input: EditorInput {
            input: Input::Command(Command::Type("a".into())),
            rows: 10,
            cols: 40,
        },
    });
    let Some(Effect::Find(_, _, job)) = fx.iter().find(|e| matches!(e, Effect::Find(..))) else {
        panic!("{:?}", kinds(&fx));
    };
    let newer = Arc::new(job.clone().run());
    assert_eq!(newer.matches.len(), 3);
    let stale = Arc::new(Found {
        version: 0,
        ..(*newer).clone()
    });
    m.update(Msg::Found {
        group: 0,
        rel: "a.txt".into(),
        found: newer,
    });
    m.update(Msg::Found {
        group: 0,
        rel: "a.txt".into(),
        found: stale,
    });
    let version = m.editors.model("a.txt").unwrap().version();
    assert!(m.editors.bars[&0].live("a.txt", version).is_some());
    let fx = act(&mut m, BarAct::Query("aa".into()));
    assert_eq!(kinds(&fx), ["find"]);
    m.update(Msg::FindLost(0));
    assert!(!m.errors.is_empty());
    assert_eq!(kinds(&act(&mut m, BarAct::Query("aaa".into()))), ["find"]);
    let fx = act(&mut m, BarAct::Query("a".into()));
    run_searches(&mut m, fx);
    assert!(act(&mut m, BarAct::Query("a".into())).is_empty());
}

#[test]
fn enter_steps_forward_shift_enter_back_and_wraps() {
    let mut m = opened("a.txt", "x a b a c a\n");
    let fx = act(&mut m, BarAct::Open(BarKind::Find));
    settle(&mut m, fx);
    let fx = act(&mut m, BarAct::Query("a".into()));
    settle(&mut m, fx);
    act(&mut m, BarAct::Step { back: false });
    assert_eq!(selection(&m, "a.txt"), 2..3);
    act(&mut m, BarAct::Step { back: false });
    assert_eq!(selection(&m, "a.txt"), 6..7);
    act(&mut m, BarAct::Step { back: true });
    assert_eq!(selection(&m, "a.txt"), 2..3);
    act(&mut m, BarAct::Step { back: true });
    assert_eq!(selection(&m, "a.txt"), 10..11, "wrapped");
    if let Some(bar) = m.editors.bars.get_mut(&0) {
        bar.query.text = "c".into();
    }
    assert_eq!(kinds(&act(&mut m, BarAct::Step { back: false })), ["find"]);
    assert_eq!(
        selection(&m, "a.txt"),
        10..11,
        "not moved by a stale result"
    );
}

#[test]
fn replace_one_and_replace_all_from_a_live_result() {
    let mut m = opened("a.txt", "a b a b\n");
    let fx = act(&mut m, BarAct::Open(BarKind::Replace));
    settle(&mut m, fx);
    let fx = act(&mut m, BarAct::Query("a".into()));
    settle(&mut m, fx);
    act(&mut m, BarAct::Replacement("zz".into()));
    let fx = act(&mut m, BarAct::ReplaceOne);
    assert_eq!(selection(&m, "a.txt"), 0..1);
    settle(&mut m, fx);
    let fx = act(&mut m, BarAct::ReplaceOne);
    assert_eq!(
        m.editors.model("a.txt").unwrap().doc().text().to_string(),
        "zz b a b\n"
    );
    assert!(kinds(&fx).contains(&"find"), "the edit searches again");
    let before = m.editors.model("a.txt").unwrap().doc().text().to_string();
    act(&mut m, BarAct::ReplaceAll);
    assert_eq!(
        m.editors.model("a.txt").unwrap().doc().text().to_string(),
        before
    );
    settle(&mut m, fx);
    let fx = act(&mut m, BarAct::Query("b".into()));
    settle(&mut m, fx);
    let fx = act(&mut m, BarAct::ReplaceAll);
    assert_eq!(
        m.editors.model("a.txt").unwrap().doc().text().to_string(),
        "zz zz a zz\n"
    );
    assert!(kinds(&fx).contains(&"find"));
    m.update(Msg::Edit {
        group: 0,
        rel: "a.txt".into(),
        input: EditorInput {
            input: Input::Command(Command::Undo),
            rows: 10,
            cols: 40,
        },
    });
    assert_eq!(
        m.editors.model("a.txt").unwrap().doc().text().to_string(),
        "zz b a b\n",
        "replace all is one undo step"
    );
}

#[test]
fn go_to_moves_the_cursor_closes_the_bar_and_refuses_nonsense() {
    let mut m = opened("a.txt", &"line\n".repeat(100));
    let fx = act(&mut m, BarAct::Open(BarKind::GoTo));
    assert_eq!(kinds(&fx), ["focus"], "go to never searches");
    act(&mut m, BarAct::Line("abc".into()));
    assert!(act(&mut m, BarAct::GoTo).is_empty());
    assert!(m.editors.bars[&0].error.is_some());
    act(&mut m, BarAct::Line("50:3".into()));
    assert!(
        m.editors.bars[&0].error.is_none(),
        "typing clears the error"
    );
    let fx = act(&mut m, BarAct::GoTo);
    assert!(matches!(fx[0], Effect::Focus(Focus::Editor(0))));
    let doc = m.editors.model("a.txt").unwrap().doc();
    assert_eq!(doc.line_col(doc.selection().head), (49, 2));
    assert!(!m.editors.bars.contains_key(&0));
    assert!(m.editors.view(0, "a.txt").top > 0, "in view");
}

#[test]
fn closing_the_bar_gives_the_keyboard_back_and_no_file_does_nothing() {
    let mut m = opened("a.txt", "a\n");
    act(&mut m, BarAct::Open(BarKind::Find));
    act(&mut m, BarAct::Replacement("x".into()));
    assert_eq!(m.editors.bars[&0].replacement, "x");
    let fx = act(&mut m, BarAct::Close);
    assert!(matches!(fx[..], [Effect::Focus(Focus::Editor(0))]));
    let mut d = loaded();
    for a in [
        BarAct::Step { back: false },
        BarAct::ReplaceOne,
        BarAct::ReplaceAll,
        BarAct::GoTo,
        BarAct::Line("1".into()),
        BarAct::Case(true),
    ] {
        assert!(d.update(Msg::Bar { group: 0, act: a }).is_empty());
    }
    assert!(d.search(0).is_empty());
}

fn drop_view(m: &mut RepoModel) {
    m.editors.views.remove(&(0, "a.txt".to_owned()));
}

#[test]
fn a_step_a_replace_and_a_go_to_make_the_view_a_file_lacks() {
    let mut m = opened("a.txt", &"a b a\n".repeat(30));
    let fx = act(&mut m, BarAct::Open(BarKind::Replace));
    settle(&mut m, fx);
    let fx = act(&mut m, BarAct::Query("a".into()));
    settle(&mut m, fx);
    drop_view(&mut m);
    act(&mut m, BarAct::Step { back: false });
    assert!(m.editors.views.contains_key(&(0, "a.txt".to_owned())));
    act(&mut m, BarAct::Replacement("z".into()));
    drop_view(&mut m);
    act(&mut m, BarAct::ReplaceOne);
    assert!(m.editors.views.contains_key(&(0, "a.txt".to_owned())));
    let fx = act(&mut m, BarAct::Open(BarKind::GoTo));
    drop(fx);
    act(&mut m, BarAct::Line("20".into()));
    drop_view(&mut m);
    act(&mut m, BarAct::GoTo);
    assert!(m.editors.views.contains_key(&(0, "a.txt".to_owned())));
}
