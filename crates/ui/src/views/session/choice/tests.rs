use super::*;

const HELP: &str = include_str!("../../../../../../tests/fixtures/claude/help.txt");

fn choices() -> Result<ModelChoices, String> {
    mono_agents::harness::models::parse_help(HELP).map_err(|e| e.to_string())
}

fn rows(items: &[Item<Pick, ()>]) -> Vec<String> {
    items
        .iter()
        .map(|i| match i {
            Item::Act {
                label,
                enabled,
                checked,
                ..
            } => format!(
                "{}{}{label}",
                if *enabled { "" } else { "!" },
                if *checked { "*" } else { "" }
            ),
            _ => "?".into(),
        })
        .collect()
}

#[test]
fn each_knob_lists_what_the_captured_help_names() {
    let c = choices();
    let model = rows(&items(Knob::Model, None, Some(&c), true));
    assert_eq!(
        model,
        ["Fable", "Opus", "Sonnet", "!Save as project setting"]
    );
    let mode = rows(&items(Knob::Mode, Some("plan"), Some(&c), true));
    assert!(mode.contains(&"*Plan".to_owned()) && mode.contains(&"Manual".to_owned()));
    assert_eq!(mode.last().unwrap(), SAVE_ROW);
    let manual = rows(&items(Knob::Mode, Some("default"), Some(&c), true));
    assert!(manual.contains(&"*Manual".to_owned()), "{manual:?}");
    assert_eq!(manual.len(), mode.len(), "the alias adds no row");
    let bypass = rows(&items(
        Knob::Mode,
        Some("bypassPermissions"),
        Some(&c),
        true,
    ));
    assert!(
        bypass.contains(&"*Bypass permissions".to_owned()),
        "{bypass:?}"
    );
    let effort = rows(&items(Knob::Effort, Some("high"), Some(&c), true));
    assert_eq!(effort, ["Low", "Medium", "*High", "Xhigh", "Max", SAVE_ROW]);
    let picks: Vec<Pick> = items(Knob::Effort, Some("high"), Some(&c), true)
        .into_iter()
        .filter_map(|i| match i {
            Item::Act { act, .. } => Some(act),
            _ => None,
        })
        .collect();
    assert_eq!(picks[0], Pick::Set(Knob::Effort, Some("low".into())));
    assert_eq!(
        picks.last(),
        Some(&Pick::Project(Knob::Effort, Some("high".into())))
    );
}

#[test]
fn bypass_is_greyed_unless_the_project_allows_it() {
    let c = choices();
    let off = items(Knob::Mode, Some("plan"), Some(&c), false);
    let row = rows(&off);
    assert!(row.contains(&"!Bypass permissions".to_owned()), "{row:?}");
    assert!(row.contains(&"*Plan".to_owned()) && row.contains(&"Manual".to_owned()));
    let why = off.iter().find_map(|i| match i {
        Item::Act { label, hint, .. } if label == "Bypass permissions" => hint.clone(),
        _ => None,
    });
    assert_eq!(why.as_deref(), Some(BYPASS_OFF));
    let on = rows(&items(Knob::Mode, Some("plan"), Some(&c), true));
    assert!(on.contains(&"Bypass permissions".to_owned()), "{on:?}");
    let held = rows(&items(Knob::Mode, Some(BYPASS_MODE), Some(&c), false));
    assert!(held.contains(&"*Bypass permissions".to_owned()), "{held:?}");
}

#[test]
fn a_value_the_help_names_not_is_kept_and_a_missing_list_says_so() {
    let c = choices();
    let model = rows(&items(Knob::Model, Some("claude-x-1"), Some(&c), true));
    assert_eq!(model[model.len() - 2], "*claude-x-1");
    let none = Ok(ModelChoices::default());
    assert_eq!(
        rows(&items(Knob::Mode, None, Some(&none), true)),
        ["!The harness names none", "!Save as project setting"]
    );
    let err = Err("claude not found on PATH".to_owned());
    assert_eq!(
        rows(&items(Knob::Effort, None, Some(&err), true)),
        ["!Choices unavailable"]
    );
    assert_eq!(
        rows(&items(Knob::Model, None, None, true)),
        ["!Reading choices…"]
    );
}

fn reported(fixture: &str) -> Choice {
    let started =
        fixture
            .lines()
            .find_map(|l| match mono_agents::harness::claude::parse_line(l)? {
                mono_agents::harness::SessionEvent::Started { model, mode, .. } => {
                    Some((model, mode))
                }
                _ => None,
            });
    let (model, mode) = started.expect("an init line");
    Choice {
        model: Some(model),
        mode: Some(mode),
        effort: None,
    }
}

const ASK: &str = include_str!("../../../../../../tests/fixtures/claude/permission-ask.jsonl");
const BYPASS: &str =
    include_str!("../../../../../../tests/fixtures/claude/permission-bypass-launch.jsonl");

#[test]
fn before_a_start_the_chips_show_the_project_values_else_unknown() {
    let project = Choice {
        model: Some("opus".into()),
        mode: Some("plan".into()),
        effort: Some("high".into()),
    };
    let none = Choice::default();
    for k in Knob::ALL {
        let s = shown(k, &project, &none, &project);
        assert_eq!(s.source, Source::Project, "{k:?}");
        assert!(!s.own && !s.muted());
        assert!(s.tip(k, project.get(k)).contains("project setting"));
    }
    assert_eq!(shown(Knob::Mode, &project, &none, &project).text, "Plan");
    let model = shown(Knob::Model, &none, &none, &none);
    assert_eq!((model.text.as_str(), model.muted()), ("model —", true));
    assert_eq!(model.value, None);
    let effort = shown(Knob::Effort, &none, &none, &none);
    assert_eq!((effort.text.as_str(), effort.muted()), ("effort —", true));
    let mode = shown(Knob::Mode, &none, &none, &none);
    assert_eq!(
        (mode.text.as_str(), mode.source, mode.muted()),
        ("Auto", Source::Fallback, false),
        "the launch passes auto: not made up"
    );
    assert!(mode.tip(Knob::Mode, None).contains("launch in auto"));
}

#[test]
fn after_the_init_line_the_chips_show_what_the_harness_reported() {
    let project = Choice {
        model: Some("haiku".into()),
        mode: Some("manual".into()),
        effort: Some("low".into()),
    };
    let said = reported(ASK);
    let model = shown(Knob::Model, &project, &said, &project);
    assert_eq!(
        (model.text.as_str(), model.source, model.own),
        ("claude-haiku-5-5", Source::Harness, false)
    );
    assert!(
        model
            .tip(Knob::Model, Some("haiku"))
            .contains("from the harness")
    );
    let mode = shown(Knob::Mode, &project, &said, &project);
    assert_eq!(
        (mode.text.as_str(), mode.value.as_deref(), mode.own),
        ("Manual", Some("manual"), false),
        "the reported default is manual, the saved value"
    );
    let effort = shown(Knob::Effort, &project, &said, &project);
    assert_eq!(
        (effort.text.as_str(), effort.source),
        ("Low", Source::Project)
    );
    assert!(
        effort
            .tip(Knob::Effort, Some("low"))
            .contains("app's choice")
    );
    let bypass = shown(
        Knob::Mode,
        &Choice::default(),
        &reported(BYPASS),
        &Choice::default(),
    );
    assert_eq!(
        (bypass.text.as_str(), bypass.source),
        ("Bypass permissions", Source::Harness),
        "the user's bypass shows as itself"
    );
}

#[test]
fn a_value_unlike_the_project_setting_is_marked_this_session() {
    let project = Choice {
        model: Some("opus".into()),
        mode: Some("auto".into()),
        effort: None,
    };
    let mine = Choice {
        mode: Some("plan".into()),
        effort: Some("max".into()),
        ..project.clone()
    };
    let none = Choice::default();
    let mode = shown(Knob::Mode, &mine, &none, &project);
    assert_eq!((mode.source, mode.own), (Source::Session, true));
    let tip = mode.tip(Knob::Mode, project.get(Knob::Mode));
    assert!(
        tip.contains("this session") && tip.contains("Auto"),
        "{tip}"
    );
    let effort = shown(Knob::Effort, &mine, &none, &project);
    assert!(effort.own);
    assert!(effort.tip(Knob::Effort, None).contains("nothing"));
    assert!(!shown(Knob::Model, &mine, &none, &project).own);
    let said = Choice {
        mode: Some("plan".into()),
        ..Choice::default()
    };
    let live = shown(Knob::Mode, &mine, &said, &project);
    assert_eq!((live.source, live.own), (Source::Harness, true));
    assert!(live.tip(Knob::Mode, Some("auto")).contains("this session"));
    assert_eq!(SESSION_MARK, "this session");
}

#[test]
fn no_choice_word_says_default() {
    let c = choices();
    let none = Ok(ModelChoices::default());
    let err = Err("x".to_owned());
    let mut said: Vec<String> = vec![SAVE_ROW.into(), SESSION_MARK.into()];
    for k in Knob::ALL {
        let alias = (k == Knob::Mode).then_some("default");
        for chosen in [None, Some("plan"), alias, Some("opus")] {
            for list in [Some(&c), Some(&none), Some(&err), None] {
                said.extend(rows(&items(k, chosen, list, true)));
            }
        }
        let values = [None, alias, Some("manual"), Some("opus")];
        let of = |v: Option<&str>| Choice {
            model: v.map(str::to_owned),
            mode: v.map(str::to_owned),
            effort: v.map(str::to_owned),
        };
        for a in values {
            for b in values {
                for p in values {
                    let s = shown(k, &of(a), &of(b), &of(p));
                    said.push(s.tip(k, p));
                    said.push(s.text);
                }
            }
        }
    }
    for w in &said {
        assert!(!w.to_lowercase().contains("default"), "{w}");
    }
    let source = include_str!("../choice.rs");
    for line in source.lines().filter(|l| !l.contains("MANUAL_ALIAS")) {
        for lit in line.split('"').skip(1).step_by(2) {
            assert!(!lit.to_lowercase().contains("default"), "{line}");
        }
    }
}

#[test]
fn changes_ask_only_what_differs_and_never_a_default_mode_or_effort() {
    let from = Choice {
        model: Some("opus".into()),
        mode: Some("plan".into()),
        effort: Some("low".into()),
    };
    assert!(from.changes(&from).is_empty());
    let to = Choice {
        model: None,
        mode: Some("auto".into()),
        effort: None,
    };
    let asked = to.changes(&from);
    assert_eq!(
        asked,
        [Change::Model(None), Change::Mode("auto".into())],
        "a default effort is not asked"
    );
    let mut now = from;
    for c in &asked {
        now.apply(c);
    }
    assert_eq!(
        now,
        Choice {
            model: None,
            mode: Some("auto".into()),
            effort: Some("low".into()),
        }
    );
    now.apply(&Change::Effort("max".into()));
    assert_eq!(now.effort.as_deref(), Some("max"));
}

#[test]
fn each_chip_has_its_glyph_and_each_named_mode_its_own() {
    use crate::icons::ui::Ui;
    assert_eq!(icon(Knob::Model, None), Ui::Cpu);
    assert_eq!(icon(Knob::Effort, Some("max")), Ui::Gauge);
    let modes = [
        None,
        Some("acceptEdits"),
        Some("auto"),
        Some("bypassPermissions"),
        Some("manual"),
        Some("dontAsk"),
        Some("plan"),
        Some("other"),
    ];
    let glyphs: std::collections::HashSet<char> =
        modes.iter().map(|m| icon(Knob::Mode, *m).glyph()).collect();
    assert_eq!(glyphs.len(), modes.len(), "all distinct");
    assert_eq!(
        icon(Knob::Mode, Some("default")),
        icon(Knob::Mode, Some("manual"))
    );
    assert_eq!(Knob::ALL.map(Knob::name), ["model", "mode", "effort"]);
}

#[test]
fn each_value_row_of_a_knob_menu_has_its_chips_glyph() {
    use crate::icons::ui::Ui;
    let c = choices();
    for k in Knob::ALL {
        for i in items(k, None, Some(&c), true) {
            let Item::Act {
                act, icon: glyph, ..
            } = i
            else {
                continue;
            };
            match act {
                Pick::Set(_, v) => assert_eq!(glyph, Some(icon(k, v.as_deref())), "{v:?}"),
                _ => assert_eq!(glyph, None, "the save row has none"),
            }
        }
    }
    let plan = items(Knob::Mode, Some("plan"), Some(&c), true);
    assert!(plan.iter().any(|i| matches!(
        i,
        Item::Act {
            checked: true,
            icon: Some(Ui::MapTrifold),
            ..
        }
    )));
}

#[test]
fn a_harness_value_reads_as_words_and_a_full_name_is_left_alone() {
    for (raw, said) in [
        ("bypassPermissions", "Bypass permissions"),
        ("acceptEdits", "Accept edits"),
        ("plan", "Plan"),
        ("xhigh", "Xhigh"),
        ("", ""),
        ("claude-opus-5-20260401", "claude-opus-5-20260401"),
        ("Sonnet 4.5", "Sonnet 4.5"),
    ] {
        assert_eq!(words(raw), said, "{raw}");
    }
}

#[test]
fn a_choice_gives_the_picks_a_transcript_stores() {
    let c = Choice {
        model: Some("opus".into()),
        mode: None,
        effort: Some("high".into()),
    };
    let p = c.picks();
    assert_eq!(p.model.as_deref(), Some("opus"));
    assert_eq!(p.mode, None);
    assert_eq!(p.effort.as_deref(), Some("high"));
}

#[test]
fn a_profile_gone_from_settings_is_removed_and_no_profile_is_not() {
    let list = vec![Profile {
        name: "acme".into(),
        config_dir: "/srv/acme/cfg".into(),
        git: None,
    }];
    assert!(is_removed(&list, Some("old")));
    assert!(!is_removed(&list, Some("acme")));
    assert!(!is_removed(&list, None));
    assert!(is_removed(&[], Some("old")), "no profiles left at all");
}
