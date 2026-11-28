use crate::wiring::Trust;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iced::futures::StreamExt;
use iced_test::runtime::{Action, clipboard, task};
use mono_agents::audit::AuditStore;
use mono_agents::broker::VaultSlot;
use mono_agents::policy::Gatekeeper;
use mono_agents::proxy::{Hub, Resolve};
use mono_agents::secrets::{Catalog, Delivery, Key, Place, Record, Source, VaultState};
use mono_agents::vault::{Vault, mock};
use mono_core::domain::SecretApproval;
use mono_core::redact::Masked;
use mono_core::settings::{
    Branches, EnvKind, EnvOp, EnvSettings, EnvValue, EnvVar, Scope, Settings,
};
use mono_core::zone::LocalZone;

use super::model::{Msg as M, Op};
use super::view::{COPY_LABEL, HOLD_LABEL};
use super::*;
use crate::testing::simulator;

pub(super) const VALUE: &str = "tok-0123456789-value";

pub(super) struct Rig {
    pub(super) rt: tokio::runtime::Runtime,
    pub(super) _tmp: tempfile::TempDir,
    pub(super) db: PathBuf,
    pub(super) vault: Arc<Vault>,
    pub(super) archive: Arc<AuditStore>,
    pub(super) gate: Arc<Gatekeeper>,
}

pub(super) fn rig() -> Rig {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("m.db");
    let vault = Arc::new(Vault::open(&db, &mock()).unwrap());
    let archive = Arc::new(AuditStore::open(&tmp.path().join("audit.db"), None).unwrap());
    let slot = VaultSlot::default();
    slot.set(vault.clone()).unwrap();
    let resolve: Arc<Resolve> = Arc::new(|_| Err("no settings".into()));
    let hub = Hub::new(rt.handle().clone(), None, resolve).with_vault(slot);
    let gate = Arc::new(Gatekeeper::new(None).with_proxy(Arc::new(hub)));
    Rig {
        rt,
        _tmp: tmp,
        db,
        vault,
        archive,
        gate,
    }
}

impl Rig {
    pub(super) fn env(&self) -> jobs::Env {
        jobs::Env {
            db: Some(self.db.clone()),
            gate: Some(self.gate.clone()),
            archive: Some(self.archive.clone()),
        }
    }

    pub(super) fn settings(&self) -> Settings {
        Settings::open_at(&self.db).unwrap()
    }

    pub(super) fn secret(&self, name: &str) {
        self.vault
            .set(name, VALUE, Vec::new(), SecretApproval::AlwaysAsk)
            .unwrap();
    }

    pub(super) fn plain(&self, name: &str, value: &str) {
        let v = EnvVar {
            name: name.into(),
            value: EnvValue::Plain(value.into()),
            kind: EnvKind::Public,
            branches: Branches::Any,
        };
        EnvSettings::edit(&self.settings(), &Scope::Global, EnvOp::Put(v), &|_| Ok(())).unwrap();
    }

    fn page(&self, shut: bool) -> SecretsView {
        let mut v = SecretsView::new(
            Pool::new(self.rt.handle().clone()),
            Some(self.db.clone()),
            LocalZone::utc(),
            Trust::default(),
        );
        if shut {
            v.env.gate = None;
        } else {
            v.env = self.env();
        }
        v.clear_after = Duration::from_millis(1);
        v
    }
}

#[derive(Clone, Default)]
struct Board(Arc<Mutex<Option<String>>>, Arc<AtomicBool>);

impl Board {
    fn get(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }

    fn set(&self, t: &str) {
        *self.0.lock().unwrap() = Some(t.to_owned());
    }

    fn blind(&self) {
        self.1.store(true, Ordering::SeqCst);
    }

    fn clearer(&self) -> Arc<dyn Fn(&str) -> Cleared + Send + Sync> {
        let b = self.clone();
        Arc::new(move |v| crate::clipboard::clear_on(&mut b.clone(), v))
    }
}

impl crate::clipboard::Board for Board {
    fn text(&mut self) -> Result<Option<String>, String> {
        if self.1.load(Ordering::SeqCst) {
            return Err("client doesn't have focus".into());
        }
        Ok(self.get())
    }

    fn wipe(&mut self) -> Result<(), String> {
        self.set("");
        Ok(())
    }
}

fn run(task: Task<Msg>, board: &Board) -> Vec<Msg> {
    let Some(mut stream) = task::into_stream(task) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    iced::futures::executor::block_on(async {
        while let Some(a) = stream.next().await {
            match a {
                Action::Output(m) => out.push(m),
                Action::Clipboard(clipboard::Action::Write { contents, .. }) => {
                    board.set(&contents);
                }
                Action::Clipboard(clipboard::Action::Read { channel, .. }) => {
                    let _ = channel.send(board.get());
                }
                _ => {}
            }
        }
    });
    out
}

fn settle_with(v: &mut SecretsView, task: Task<Msg>, board: &Board, tamper: Option<&str>) {
    v.clearer = board.clearer();
    let mut queue = run(task, board);
    while let Some(m) = queue.pop() {
        if let (Msg::Model(M::ClearDue(_)), Some(t)) = (&m, tamper) {
            board.set(t);
        }
        let t = v.update(m);
        queue.extend(run(t, board));
    }
}

fn settle(v: &mut SecretsView, task: Task<Msg>) {
    settle_with(v, task, &Board::default(), None);
}

fn send(v: &mut SecretsView, m: M) {
    let t = v.apply(m);
    settle(v, t);
}

fn pick(v: &mut SecretsView, name: &str) {
    let k = key(v, name);
    send(v, M::Select(k));
}

fn open(v: &mut SecretsView) {
    let t = v.open();
    settle(v, t);
}

fn key(v: &SecretsView, name: &str) -> Key {
    v.model
        .catalog()
        .unwrap()
        .as_ref()
        .unwrap()
        .records
        .iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no record {name}"))
        .key
        .clone()
}

fn has(v: &SecretsView, text: &str) -> bool {
    simulator(v.view(Look::DEFAULT)).find(text).is_ok()
}

fn clicked(v: &SecretsView, text: &str) -> Vec<Msg> {
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click(text).unwrap();
    ui.into_messages().collect()
}

#[test]
fn opening_reads_the_secrets_in_the_pool_and_draws_one_list_of_both_kinds() {
    let r = rig();
    r.secret("acme-token");
    r.plain("LOG_LEVEL", "debug");
    let mut v = r.page(false);
    assert!(has(&v, "Reading the secrets…"));
    open(&mut v);
    assert!(v.model.fresh());
    for text in [
        "acme-token",
        "LOG_LEVEL",
        "2 secrets",
        "broker",
        "env",
        "Always ask",
    ] {
        assert!(has(&v, text), "{text}");
    }
    assert!(has(&v, "Global • never used"));
    assert!(
        simulator(v.view(Look::DEFAULT))
            .snapshot(&Look::DEFAULT.iced_theme())
            .is_ok()
    );
}

#[test]
fn an_empty_catalog_and_a_failed_read_say_so() {
    let r = rig();
    let mut v = r.page(false);
    open(&mut v);
    assert!(has(&v, "No secrets yet: add one with New secret"));
    let mut broken = SecretsView::new(
        Pool::new(r.rt.handle().clone()),
        None,
        LocalZone::utc(),
        Trust::default(),
    );
    open(&mut broken);
    assert!(has(&broken, "the settings are not open"));
}

#[test]
fn the_detail_shows_a_plain_value_as_text_and_a_vault_value_only_while_held() {
    let r = rig();
    r.secret("acme-token");
    r.plain("LOG_LEVEL", "debug");
    let mut v = r.page(false);
    open(&mut v);
    pick(&mut v, "LOG_LEVEL");
    assert!(has(&v, "debug"), "a plain value is public text");
    assert!(!has(&v, HOLD_LABEL), "and has nothing to reveal");
    assert!(has(&v, "Move to vault"));
    pick(&mut v, "acme-token");
    assert!(has(&v, HOLD_LABEL) && has(&v, COPY_LABEL));
    assert!(!has(&v, VALUE));
    send(&mut v, M::HoldDown);
    assert!(has(&v, VALUE), "drawn while held");
    send(&mut v, M::HoldUp);
    assert!(!has(&v, VALUE), "dropped at release");
    let rows = v.model.trail().rows.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].action, mono_core::domain::SecretAction::Reveal);
    assert!(has(&v, "reveal") || has(&v, "Usage"));
}

#[test]
fn pressing_the_hold_button_reveals_and_leaving_the_page_lets_go() {
    use iced::{Event, mouse};
    let r = rig();
    r.secret("acme-token");
    let mut v = r.page(false);
    open(&mut v);
    pick(&mut v, "acme-token");
    let mut ui = simulator(v.view(Look::DEFAULT));
    let at = ui.find(HOLD_LABEL).unwrap().bounds().center();
    ui.point_at(at);
    let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(
        mouse::Button::Left,
    ))]);
    let msgs: Vec<_> = ui.into_messages().collect();
    assert!(
        matches!(msgs.as_slice(), [Msg::Model(M::HoldDown)]),
        "{msgs:?}"
    );
    for m in msgs {
        let t = v.update(m);
        settle(&mut v, t);
    }
    assert!(v.model.shown().is_some());
    v.release();
    assert!(v.model.shown().is_none() && !v.model.holding());
    v.release();
    assert!(!v.model.holding(), "letting go twice changes nothing");
}

#[test]
fn a_copy_puts_the_value_on_the_clipboard_and_clears_it_only_if_unchanged() {
    let r = rig();
    r.secret("acme-token");
    let _guard = r.rt.handle().enter();
    let mut v = r.page(false);
    open(&mut v);
    pick(&mut v, "acme-token");
    let board = Board::default();
    let t = v.apply(M::Copy);
    settle_with(&mut v, t, &board, None);
    assert_eq!(
        board.get().as_deref(),
        Some(""),
        "unchanged: cleared after the wait"
    );
    assert_eq!(
        v.model.notice().map(|n| n.text.as_str()),
        Some("Clipboard cleared")
    );
    let rows = v.model.trail().rows.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(rows[0].action, mono_core::domain::SecretAction::Copy);
    let board = Board::default();
    let t = v.apply(M::Copy);
    settle_with(&mut v, t, &board, Some("my own copy"));
    assert_eq!(board.get().as_deref(), Some("my own copy"));
}

#[test]
fn a_clipboard_that_cannot_be_read_at_clear_time_is_said_and_kept_in_view() {
    let r = rig();
    r.secret("acme-token");
    let _guard = r.rt.handle().enter();
    let mut v = r.page(false);
    open(&mut v);
    pick(&mut v, "acme-token");
    let board = Board::default();
    let t = v.apply(M::Copy);
    let mut queue = run(t, &board);
    board.blind();
    v.clearer = board.clearer();
    while let Some(m) = queue.pop() {
        let t = v.update(m);
        queue.extend(run(t, &board));
    }
    assert_eq!(
        board.get().as_deref(),
        Some(VALUE),
        "nothing could clear it"
    );
    let n = v.model.notice().unwrap();
    assert!(n.text.starts_with("Clipboard not cleared"), "{}", n.text);
}

#[test]
fn a_copied_secret_is_wiped_on_exit_before_its_timer_fires() {
    let r = rig();
    r.secret("acme-token");
    let _guard = r.rt.handle().enter();
    let mut v = r.page(false);
    open(&mut v);
    pick(&mut v, "acme-token");
    let board = Board::default();
    v.clearer = board.clearer();
    // Run the copy but never deliver the delayed ClearDue.
    let t = v.apply(M::Copy);
    let mut queue = run(t, &board);
    queue.retain(|m| !matches!(m, Msg::Model(M::ClearDue(_))));
    while let Some(m) = queue.pop() {
        let t = v.update(m);
        queue.extend(
            run(t, &board)
                .into_iter()
                .filter(|m| !matches!(m, Msg::Model(M::ClearDue(_)))),
        );
    }
    assert_eq!(
        board.get().as_deref(),
        Some(VALUE),
        "still on the clipboard"
    );
    v.clear_pending();
    assert_eq!(board.get().as_deref(), Some(""), "wiped at exit");
    board.set("something else");
    v.clear_pending();
    assert_eq!(
        board.get().as_deref(),
        Some("something else"),
        "nothing pending"
    );
}

#[test]
fn an_exit_leaves_a_clipboard_that_moved_on_alone() {
    let r = rig();
    r.secret("acme-token");
    let _guard = r.rt.handle().enter();
    let mut v = r.page(false);
    open(&mut v);
    pick(&mut v, "acme-token");
    let board = Board::default();
    v.clearer = board.clearer();
    let queue = run(v.apply(M::Copy), &board);
    for m in queue {
        if !matches!(m, Msg::Model(M::ClearDue(_))) {
            run(v.update(m), &board);
        }
    }
    board.set("my own text");
    v.clear_pending();
    assert_eq!(board.get().as_deref(), Some("my own text"));
}

#[test]
fn the_clipboard_effects_write_wait_and_clear_if_ours() {
    let r = rig();
    let mut v = r.page(false);
    let board = Board::default();
    v.clearer = board.clearer();
    let secret = mono_agents::secrets::Revealed::for_test(VALUE);
    assert!(run(v.effect(Effect::Write(secret.clone())), &board).is_empty());
    assert_eq!(board.get().as_deref(), Some(VALUE));
    let _guard = r.rt.handle().enter();
    let due = run(v.effect(Effect::ClearLater(secret.clone())), &board);
    assert!(matches!(due.as_slice(), [Msg::Model(M::ClearDue(_))]));
    let done = run(v.effect(Effect::ClearIfOurs(secret)), &board);
    assert!(matches!(
        done.as_slice(),
        [Msg::Model(M::Cleared(Cleared::Wiped))]
    ));
    assert_eq!(board.get().as_deref(), Some(""));
}

#[test]
fn an_edit_runs_in_the_pool_says_what_it_did_and_the_list_is_read_again() {
    let r = rig();
    r.secret("acme-token");
    let mut v = r.page(false);
    open(&mut v);
    pick(&mut v, "acme-token");
    send(&mut v, M::Edit(Op::Approval(SecretApproval::Allow)));
    assert_eq!(
        v.model.notice().map(|n| n.text.as_str()),
        Some("acme-token: Allow")
    );
    assert!(has(&v, "acme-token: Allow"));
    assert_eq!(
        v.model.record().unwrap().approval,
        Some(SecretApproval::Allow)
    );
    assert!(v.model.fresh());
    send(&mut v, M::RenameText("beta-token".into()));
    send(&mut v, M::Edit(Op::Rename));
    assert_eq!(v.model.record().unwrap().name, "beta-token");
    send(&mut v, M::Value(Masked::new("")));
    send(&mut v, M::Edit(Op::SetValue));
    assert_eq!(v.model.notice().unwrap().tone, model::Tone::Error);
    assert!(r.vault.names().unwrap().contains(&"beta-token".to_owned()));
    let tall = iced::Size::new(1024.0, 1400.0);
    let mut ui =
        iced_test::Simulator::with_size(crate::testing::settings(), tall, v.view(Look::DEFAULT));
    ui.click("Delete…").unwrap();
    assert_eq!(ui.into_messages().count(), 1);
    send(&mut v, M::Edit(Op::AskDelete));
    assert!(has(
        &v,
        "Delete beta-token? Its value and history go with it."
    ));
    send(&mut v, M::Edit(Op::ConfirmDelete));
    assert!(v.model.selected().is_none());
    assert!(r.vault.names().unwrap().is_empty());
}

#[test]
fn a_new_secret_is_made_from_the_form_and_picked() {
    let r = rig();
    let mut v = r.page(false);
    open(&mut v);
    assert_eq!(clicked(&v, "New secret").len(), 1);
    send(&mut v, M::NewOpen);
    assert!(has(&v, "Create"));
    send(&mut v, M::NewName("acme-token".into()));
    send(&mut v, M::NewValue(Masked::new(VALUE)));
    send(&mut v, M::NewWay(model::Way::Broker));
    send(&mut v, M::NewCreate);
    assert!(v.model.new_form().is_none());
    assert_eq!(v.model.record().unwrap().name, "acme-token");
    let stored = mono_agents::secrets::reveal(
        Some(&r.vault),
        None,
        &r.settings(),
        &Key::Entry("acme-token".into()),
        mono_agents::secrets::Use::Copy,
    )
    .unwrap();
    assert_eq!(stored.expose(), VALUE);
    assert!(has(&v, "acme-token added"));
}

#[test]
fn a_shut_vault_says_why_and_disables_the_value_actions() {
    let r = rig();
    r.secret("acme-token");
    let mut v = r.page(true);
    open(&mut v);
    assert!(matches!(
        v.model.vault(),
        Some(VaultState::Shut(why)) if why == mono_agents::secrets::VAULT_SHUT
    ));
    assert!(has(&v, "The vault is shut: the vault is not open"));
    pick(&mut v, "acme-token");
    assert!(clicked(&v, HOLD_LABEL).is_empty(), "disabled");
    assert!(clicked(&v, COPY_LABEL).is_empty(), "disabled");
    assert!(!has(&v, "Replace"));
}

#[test]
fn only_the_rows_in_view_are_built() {
    let r = rig();
    let mut v = r.page(false);
    let _ = v.model.update(M::Opened);
    let records: Vec<Record> = (0..500)
        .map(|i| Record {
            key: Key::Plain(Scope::Global, format!("VAR_{i}")),
            name: format!("VAR_{i}"),
            place: Place::Global,
            source: Source::Plain { value: "x".into() },
            approval: None,
            delivery: Delivery::Env,
            env: Vec::new(),
            last_used: None,
            created_at: None,
            note: String::new(),
            allow_shell: false,
            profile: None,
        })
        .collect();
    let _ = v.model.update(M::Read {
        generation: 1,
        result: Ok(Catalog {
            vault: VaultState::Open,
            file: None,
            records,
            unreadable: Vec::new(),
        }),
    });
    let seen = v.list.visible(500);
    assert!(seen.len() < 500 && seen.start == 0, "{seen:?}");
    assert!(has(&v, "VAR_0"));
    assert!(!has(&v, "VAR_499"));
    let t = v.update(Msg::Scrolled(Port {
        offset: 1000.0,
        height: 400.0,
        content: 500.0 * 44.0,
        width: 400.0,
    }));
    drop(t);
    let t = v.update(Msg::Trail(Port {
        offset: 0.0,
        height: 100.0,
        content: 100.0,
        width: 400.0,
    }));
    drop(t);
    assert!(v.list.visible(500).start > 0);
}

#[test]
fn the_page_splits_in_halves_only_while_a_detail_shows() {
    assert_eq!(view::widths(1000.0, false), (1000.0, 0.0));
    let (list, detail) = view::widths(1001.0, true);
    assert!((list + detail + crate::kit::line::HAIRLINE - 1001.0).abs() < 0.01);
    assert!((list - detail).abs() <= 1.0);
    let acme = mono_core::domain::RepoId::new();
    let projects = [model::Project {
        id: acme,
        name: "acme".into(),
    }];
    let words = |now: &Place| {
        view::place_choices(&projects, now)
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(words(&Place::Global), ["✓ Global", "   acme"]);
    assert_eq!(words(&Place::Repos(vec![acme])), ["   Global", "✓ acme"]);
}

#[test]
fn a_project_pick_toggles_it_and_every_project_clears_the_list() {
    let (a, b) = (
        mono_core::domain::RepoId::new(),
        mono_core::domain::RepoId::new(),
    );
    let one = model::toggled(&Place::Global, Some(a));
    assert_eq!(one, Place::Repos(vec![a]));
    let two = model::toggled(&one, Some(b));
    assert_eq!(two, Place::Repos(vec![a, b]));
    assert_eq!(model::toggled(&two, Some(a)), Place::Repos(vec![b]));
    assert_eq!(
        model::toggled(&one, Some(a)),
        Place::Global,
        "none left: every project"
    );
    assert_eq!(model::toggled(&two, None), Place::Global);
}

#[test]
fn a_page_without_the_app_reads_nothing_and_a_lost_job_is_an_error() {
    let r = rig();
    let v = r.page(false);
    assert_eq!(died::<u8>(), Err("the job died".to_owned()));
    assert!(format!("{:?}", v.env).starts_with("Env"));
    let mut v = v;
    v.follow(Look::DEFAULT);
}

#[test]
fn the_page_says_where_values_and_key_live_and_how_an_agent_gets_a_secret() {
    let r = rig();
    r.secret("acme-token");
    let mut v = r.page(false);
    open(&mut v);
    let dir = r.db.parent().unwrap().canonicalize().unwrap();
    let file = dir.join("secrets.vault");
    assert!(has(&v, &format!("Values: {}", file.display())));
    assert!(has(
        &v,
        &format!("Key: {}", mono_agents::secrets::KEY_PLACE)
    ));
    pick(&mut v, "acme-token");
    assert!(has(&v, "For agents"));
    let how = mono_agents::secrets::usage(v.model.record().unwrap());
    assert!(how.contains("secret_run(name=\"acme-token\""), "{how}");
    assert!(has(&v, &how));
    let msgs = clicked(&v, "Save");
    assert!(msgs.is_empty(), "nothing to save before typing: {msgs:?}");
    send(&mut v, M::NoteText("deploys acme".into()));
    assert!(matches!(
        clicked(&v, "Save").as_slice(),
        [Msg::Model(M::Edit(Op::SaveNote))]
    ));
}

#[test]
fn the_new_form_takes_a_note() {
    let r = rig();
    let mut v = r.page(false);
    open(&mut v);
    send(&mut v, M::NewOpen);
    assert!(has(&v, "What it is for, for agents"));
    send(&mut v, M::NewNote("deploys acme".into()));
    assert_eq!(v.model.new_form().unwrap().note, "deploys acme");
}

fn typed(v: &SecretsView, hint: &str, text: &str) -> Vec<M> {
    let mut ui = simulator(v.view(Look::DEFAULT));
    ui.click(hint).unwrap_or_else(|_| panic!("no field {hint}"));
    ui.typewrite(text);
    ui.into_messages()
        .filter_map(|m| match m {
            Msg::Model(m) => Some(m),
            _ => None,
        })
        .collect()
}

fn injected(r: &Rig) -> SecretsView {
    let mut v = r.page(false);
    let _ = v.model.update(M::Opened);
    let id = mono_core::domain::SecretId::new();
    let rec = Record {
        key: Key::Secret(id),
        name: "acme-token".into(),
        place: Place::Global,
        source: Source::Vault { stored: Some(true) },
        approval: Some(SecretApproval::RunOnly),
        delivery: Delivery::Env,
        env: vec![mono_agents::secrets::EnvUse {
            scope: Scope::Global,
            var: "ACME_TOKEN".into(),
            kind: EnvKind::Masked,
            branches: Branches::Any,
        }],
        last_used: Some(time::OffsetDateTime::UNIX_EPOCH),
        created_at: None,
        note: String::new(),
        allow_shell: false,
        profile: None,
    };
    let _ = v.model.update(M::Read {
        generation: 1,
        result: Ok(Catalog {
            vault: VaultState::Open,
            file: None,
            records: vec![rec],
            unreadable: vec![(
                Scope::Repo(mono_core::domain::RepoId::new()),
                "list unreadable".into(),
            )],
        }),
    });
    v
}

#[test]
fn the_detail_fields_send_what_is_typed_and_enable_their_buttons() {
    let r = rig();
    let mut v = injected(&r);
    let c = v.model.catalog().unwrap().as_ref().unwrap();
    let row = &super::model::rows(c, &[], None, &mono_core::zone::LocalZone::utc())[0];
    let used = row.last_used.clone().unwrap();
    assert!(has(&v, &format!("Global • used {used}")), "{used}");
    let (scope, why) = &c.unreadable[0];
    let shown = format!("{}: {why}", super::model::scope_label(scope, &[]));
    assert!(has(&v, &shown), "{shown}");
    pick(&mut v, "acme-token");
    assert!(
        has(&v, "masked") && has(&v, "public"),
        "the kind chips of the variable"
    );
    let sent = typed(&v, "New value", "n3w");
    assert!(matches!(sent.as_slice(), [M::Value(_), ..]), "{sent:?}");
    send(&mut v, M::Value(Masked::new("n3w-value-0123")));
    assert!(matches!(
        clicked(&v, "Replace").as_slice(),
        [Msg::Model(M::Edit(Op::SetValue))]
    ));
    send(&mut v, M::RenameText(String::new()));
    let sent = typed(&v, "New name", "b");
    assert!(
        matches!(sent.as_slice(), [M::RenameText(t)] if t == "b"),
        "{sent:?}"
    );
    send(&mut v, M::RenameText("beta".into()));
    assert!(matches!(
        clicked(&v, "Rename").as_slice(),
        [Msg::Model(M::Edit(Op::Rename))]
    ));
    let sent = typed(&v, "What it is for", "d");
    assert!(
        matches!(sent.as_slice(), [M::NoteText(t)] if t == "d"),
        "{sent:?}"
    );
}

#[test]
fn the_new_form_fields_send_what_is_typed_and_create_when_ready() {
    let r = rig();
    let mut v = injected(&r);
    send(&mut v, M::NewOpen);
    let sent = typed(&v, "Secret name", "A");
    assert!(
        matches!(sent.as_slice(), [M::NewName(t)] if t == "A"),
        "{sent:?}"
    );
    let sent = typed(&v, "Secret value", "v");
    assert!(matches!(sent.as_slice(), [M::NewValue(_)]), "{sent:?}");
    let sent = typed(&v, "What it is for", "n");
    assert!(
        matches!(sent.as_slice(), [M::NewNote(t)] if t == "n"),
        "{sent:?}"
    );
    send(&mut v, M::NewName("ACME_KEY".into()));
    send(&mut v, M::NewValue(Masked::new("v4lue-0123456")));
    send(&mut v, M::NewWay(super::model::Way::Env));
    assert!(has(&v, "Kind"));
    assert!(matches!(
        clicked(&v, "Create").as_slice(),
        [Msg::Model(M::NewCreate)]
    ));
}

#[test]
fn the_env_hint_and_note_show_only_with_env_and_the_shell_flag_round_trips() {
    use super::model::{ENV_HINT, ENV_NOTE, SHELL_TOGGLE, SHELL_WARN, Way};
    let r = rig();
    r.secret("acme-token");
    let mut v = r.page(false);
    open(&mut v);
    send(&mut v, M::NewOpen);
    assert_eq!(v.model.new_form().unwrap().way, Way::Broker);
    assert!(!has(&v, ENV_HINT), "no hint for the broker");
    send(&mut v, M::NewWay(Way::Env));
    assert!(has(&v, ENV_HINT), "the hint under Delivery with env");
    send(&mut v, M::NewCancel);
    pick(&mut v, "acme-token");
    assert!(!has(&v, ENV_NOTE) && !has(&v, ENV_HINT));
    assert!(has(&v, SHELL_WARN));
    assert!(matches!(
        clicked(&v, SHELL_TOGGLE).as_slice(),
        [Msg::Model(M::Edit(Op::AllowShell(true)))]
    ));
    send(&mut v, M::Edit(Op::AllowShell(true)));
    assert!(v.model.record().unwrap().allow_shell, "read again");
    let stored = |name: &str| {
        let s = r.settings();
        s.with_store(|st| mono_core::store::secrets::get_by_name(st.conn(), name))
            .unwrap()
            .unwrap()
            .allow_shell
    };
    assert!(stored("acme-token"), "in the store");
    send(&mut v, M::Edit(Op::AllowShell(false)));
    assert!(!v.model.record().unwrap().allow_shell);
    assert!(!stored("acme-token"));
    let mut env = injected(&r);
    pick(&mut env, "acme-token");
    assert!(has(&env, ENV_NOTE) && has(&env, ENV_HINT), "an env entry");
}
