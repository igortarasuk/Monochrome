use super::*;
use crate::views::repo::start::{Msg as StartMsg, Pick};
use crate::views::session::{ALLOW, ALWAYS, SKIP};
use crate::views::settings::env::Msg as EnvMsg;
use crate::views::settings::model::Msg as SettingsMsg;
use crate::widgets::menu;
use mono_core::settings::{
    Branches, Checkout, EnvKind, EnvOp, EnvRow, EnvSettings, EnvValue, EnvVar, Settings,
};

fn env_msg(m: EnvMsg) -> Message {
    Message::Settings(views::settings::Msg::Env(m))
}

fn stored(f: &Flow) -> Vec<EnvRow> {
    let settings = Settings::open_at(&f.fx.db()).unwrap();
    EnvSettings::rows(&settings, &Scope::Global).unwrap()
}

fn store_token(fx: &Fixture, branches: Branches) {
    let settings = Settings::open_at(&fx.db()).unwrap();
    let token = EnvVar {
        name: "TOKEN".into(),
        value: EnvValue::Vault("acme-token".into()),
        kind: EnvKind::Masked,
        branches,
    };
    EnvSettings::edit(&settings, &Scope::Global, EnvOp::Put(token), &|_| Ok(())).unwrap();
}

fn on_feat() -> Flow {
    let mut f = Flow::start(|fx| {
        fx.git(&["checkout", "-q", "feat"]);
        store_token(fx, Branches::default_only());
        let settings = Settings::open_at(&fx.db()).unwrap();
        let work = mono_core::settings::parse_profile("Work = /srv/acme/cfg").unwrap();
        mono_core::settings::AgentSettings::set_profiles(&settings, &[work]).unwrap();
    });
    let pick = Pick::Checkout(Checkout::Current);
    f.act(repo::Msg::Start(StartMsg::Menu(menu::Msg::Act(pick))));
    f
}

fn start_and_see_the_prompt(f: &mut Flow) {
    f.act(repo::Msg::Start(StartMsg::Press));
    assert!(
        f.sees("Session variables not allowed on feat"),
        "the prompt"
    );
    assert!(
        f.sees("TOKEN (masked, default branch)"),
        "name, kind, branches"
    );
    assert!(
        f.fake.spawned.lock().unwrap().is_empty(),
        "nothing runs yet"
    );
}

fn spawned(f: &Flow) -> Vec<(Option<String>, Vec<String>)> {
    f.fake
        .spawned
        .lock()
        .unwrap()
        .iter()
        .map(|s| (s.branch.clone(), s.allow.clone()))
        .collect()
}

fn notices(f: &Flow) -> Vec<String> {
    let page = &f.project().session_page.model;
    let id = page.active.unwrap();
    page.agent(id)
        .unwrap()
        .transcript
        .input()
        .0
        .iter()
        .map(|e| format!("{e:?}"))
        .collect()
}

#[test]
fn flow_a_start_on_a_feature_branch_asks_and_allow_for_this_session_gives_it() {
    let mut f = on_feat();
    start_and_see_the_prompt(&mut f);
    f.click(ALLOW);
    assert_eq!(
        spawned(&f),
        [(Some("feat".into()), vec!["TOKEN".to_owned()])]
    );
    assert!(!f.sees(ALLOW), "the prompt is gone");
    let rows = stored(&f);
    assert_eq!(
        rows[0].branches,
        Branches::default_only(),
        "the policy is untouched"
    );
}

#[test]
fn flow_always_on_this_branch_adds_it_to_the_policy_and_the_next_start_does_not_ask() {
    let mut f = on_feat();
    start_and_see_the_prompt(&mut f);
    f.click(ALWAYS);
    let rows = stored(&f);
    assert!(
        rows[0].branches.allows(Some("feat"), Some("main")),
        "{:?}",
        rows[0].branches
    );
    assert_eq!(
        spawned(&f),
        [(Some("feat".into()), Vec::new())],
        "given by policy"
    );
    f.act(repo::Msg::Start(StartMsg::Press));
    assert!(!f.sees(ALWAYS), "no prompt the second time");
    assert_eq!(spawned(&f).len(), 2);
}

#[test]
fn flow_skip_leaves_the_variable_out_and_the_session_names_it() {
    let mut f = on_feat();
    start_and_see_the_prompt(&mut f);
    f.click(SKIP);
    assert_eq!(spawned(&f), [(Some("feat".into()), Vec::new())]);
    let said = notices(&f);
    assert!(
        said.iter()
            .any(|n| n.contains("session variable TOKEN skipped: not allowed on feat")),
        "{said:?}"
    );
    assert_eq!(stored(&f)[0].branches, Branches::default_only());
}

#[test]
fn flow_an_answer_given_for_another_branch_is_not_applied() {
    let mut f = on_feat();
    start_and_see_the_prompt(&mut f);
    f.fx.git(&["checkout", "-q", "main"]);
    f.click(ALWAYS);
    assert_eq!(
        spawned(&f),
        [(Some("main".into()), Vec::new())],
        "given on main by its own policy, no allowance carried over"
    );
    assert_eq!(
        stored(&f)[0].branches,
        Branches::default_only(),
        "Always for feat was not written"
    );
}

fn open_agents(f: &mut Flow) {
    f.press(Message::Run(Action::OpenSettings));
    f.press(Message::Settings(views::settings::Msg::Model(
        SettingsMsg::Query("Agents".into()),
    )));
}

#[test]
fn flow_an_unmask_and_an_always_from_a_start_each_change_their_own_field() {
    let mut f = Flow::start(|fx| store_token(fx, Branches::default_only()));
    open_agents(&mut f);
    assert!(f.sees("vault: acme-token"), "the row is listed");
    f.send(env_msg(EnvMsg::SetKind {
        scope: Scope::Global,
        name: "TOKEN".into(),
        kind: EnvKind::Public,
    }));
    let settings = Settings::open_at(&f.fx.db()).unwrap();
    let always = EnvOp::AllowBranch {
        name: "TOKEN".into(),
        branch: "feat".into(),
    };
    EnvSettings::edit(&settings, &Scope::Global, always, &|_| Ok(())).unwrap();
    f.settle();
    let rows = stored(&f);
    assert_eq!(rows[0].kind, EnvKind::Public);
    assert!(rows[0].branches.allows(Some("feat"), Some("main")));
}

#[test]
fn flow_a_stored_list_that_stopped_validating_is_listed_removed_and_cleared() {
    let mut f = Flow::start(|fx| {
        let store = mono_core::store::Store::open(&fx.db()).unwrap();
        let list = r#"[{"name":"NODE_OPTIONS","value":{"plain":"--require x"}},{"name":"RUST_LOG","value":{"plain":"debug"}}]"#;
        mono_core::store::settings::set_text(
            store.conn(),
            "global",
            "agents.env",
            &serde_json::to_string(list).unwrap(),
        )
        .unwrap();
    });
    let settings = Settings::open_at(&f.fx.db()).unwrap();
    let audit = mono_core::settings::SessionAudit::load(&settings, &Scope::Global).unwrap();
    assert!(!audit.rules.is_empty());
    assert_eq!(audit.env.unwrap().skipped.len(), 1);
    open_agents(&mut f);
    assert!(f.sees("invalid: NODE_OPTIONS is set by the session itself"));
    f.press(env_msg(EnvMsg::Remove(
        Scope::Global,
        "NODE_OPTIONS".into(),
    )));
    let names: Vec<String> = stored(&f).into_iter().map(|r| r.name).collect();
    assert_eq!(names, ["RUST_LOG"]);
    let store = mono_core::store::Store::open(&f.fx.db()).unwrap();
    mono_core::store::settings::set_text(store.conn(), "global", "agents.env", "\"[\"").unwrap();
    open_agents(&mut f);
    assert!(f.sees("Clear every project's list"), "the way out is drawn");
    f.click("Clear every project's list");
    assert!(stored(&f).is_empty());
    assert!(f.sees("No session variables."));
}

#[test]
fn flow_the_variables_prompt_is_drawn_with_a_waiting_border() {
    let mut f = on_feat();
    start_and_see_the_prompt(&mut f);
    let dir = tempfile::tempdir().unwrap();
    f.ui()
        .snapshot(&f.app.look.iced_theme())
        .unwrap()
        .matches_image(dir.path().join("frame.png"))
        .unwrap();
    let written = dir.path().read_dir().unwrap().next().unwrap().unwrap();
    let file = std::fs::File::open(written.path()).unwrap();
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut buf).unwrap();
    let [_, r, g, b] = crate::theme::WAITING.to_be_bytes();
    let amber = buf
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[..3] == [r, g, b])
        .count();
    assert!(amber > 100, "the border is painted: {amber} pixels");
}
