use super::*;
use repo_model::{ChangesTarget, FileAct, Section};

fn file_act(f: &Flow, section: Section, path: &str, act: FileAct) -> repo_model::Msg {
    repo_model::Msg::FileAct {
        generation: f.model().latest(),
        section,
        path: path.into(),
        act,
    }
}

fn message_box() -> iced::widget::Id {
    iced::widget::Id::new(crate::views::repo::commit_panel::MESSAGE_ID)
}

fn staged(f: &Flow) -> Vec<String> {
    let s = f.model().snapshot.as_ref().unwrap();
    s.staged.iter().map(|c| c.path.clone()).collect()
}

fn unstaged(f: &Flow) -> Vec<String> {
    let s = f.model().snapshot.as_ref().unwrap();
    s.unstaged.iter().map(|c| c.path.clone()).collect()
}

#[test]
fn flow_stage_a_file_and_commit_it_from_the_changes_tab() {
    let mut f = Flow::start(|fx| {
        fx.git(&["checkout", "-q", "feat"]);
    });
    f.act(repo_model::Msg::Workspace(WorkspaceTab::Changes));
    assert!(f.sees("a.txt") && f.sees("new.txt"));
    f.act(file_act(&f, Section::Unstaged, "a.txt", FileAct::Stage));
    assert_eq!(staged(&f), ["a.txt"], "the snapshot after the op");
    assert!(unstaged(&f).is_empty());
    assert_eq!(f.fx.git(&["diff", "--cached", "--name-only"]), "a.txt");
    f.type_into(message_box(), "Count to four");
    assert_eq!(f.model().message(), "Count to four");
    f.click("Commit");
    assert_eq!(f.fx.git(&["log", "-1", "--format=%s"]), "Count to four");
    assert_eq!(f.fx.git(&["log", "-1", "--format=%D"]), "HEAD -> feat");
    assert!(staged(&f).is_empty(), "the commit's snapshot is shown");
    assert!(f.model().message().is_empty(), "the box is emptied");
    assert!(f.model().errors.is_empty(), "{:?}", f.model().errors);
    let s = f.model().snapshot.clone().unwrap();
    assert_eq!(s.untracked, ["new.txt"]);
    assert!(f.sees("new.txt"));
}

#[test]
fn flow_discard_asks_first_and_then_restores_the_file_on_disk() {
    let mut f = Flow::start(|_| {});
    assert_eq!(unstaged(&f), ["a.txt"]);
    let question = "Discard changes to a.txt? This cannot be undone";
    let discard = |f: &Flow| file_act(f, Section::Unstaged, "a.txt", FileAct::Discard);
    f.act_until_seen(discard, question);
    assert_eq!(
        f.fx.read("a.txt").as_deref(),
        Some("one\n2\nthree\nfour\n"),
        "nothing is thrown away before the answer"
    );
    f.click("Cancel");
    assert!(!f.sees(question));
    assert_eq!(f.fx.read("a.txt").as_deref(), Some("one\n2\nthree\nfour\n"));
    f.act_until_seen(discard, "Discard");
    f.click("Discard");
    assert_eq!(f.fx.read("a.txt").as_deref(), Some("one\ntwo\nthree\n"));
    assert!(unstaged(&f).is_empty(), "the snapshot after the discard");
    assert!(f.fx.git(&["status", "--porcelain", "a.txt"]).is_empty());
    assert!(f.model().errors.is_empty(), "{:?}", f.model().errors);
}

#[test]
fn flow_amend_is_refused_on_a_branch_without_a_commit_of_its_own() {
    let mut f = Flow::start(|fx| {
        fx.git(&["checkout", "-q", "feat"]);
    });
    let head = f.fx.git(&["rev-parse", "HEAD"]);
    f.act(file_act(&f, Section::Unstaged, "a.txt", FileAct::Stage));
    f.type_into(message_box(), "Rewrite base");
    let menu = |_: &Flow| repo_model::Msg::ChangesMenu {
        target: ChangesTarget::Commit,
        at: (600.0, 400.0),
    };
    f.act_until_seen(menu, "Amend");
    f.click("Amend");
    assert_eq!(f.fx.git(&["rev-parse", "HEAD"]), head, "HEAD is untouched");
    assert_eq!(f.fx.git(&["rev-parse", "main"]), head);
    assert_eq!(f.fx.git(&["log", "-1", "--format=%s"]), "base");
    let said = format!("{:?} {:?}", f.model().notice(), f.model().errors);
    assert!(said.contains("no commit of its own"), "{said}");
    assert_eq!(staged(&f), ["a.txt"], "the staged change is kept");
    assert_eq!(f.model().message(), "Rewrite base", "the draft is kept");
}

#[test]
fn flow_amend_is_not_offered_on_the_default_branch() {
    let mut f = Flow::start(|fx| {
        fx.git(&["add", "a.txt"]);
    });
    let head = f.fx.git(&["rev-parse", "HEAD"]);
    mono_agents::forge::mode::shared().push_refused(f.id);
    f.act(repo_model::Msg::PolicyChanged);
    let menu = |_: &Flow| repo_model::Msg::ChangesMenu {
        target: ChangesTarget::Commit,
        at: (600.0, 400.0),
    };
    f.act_until_seen(menu, "Amend");
    let why = "Amend: default branch is read-only here";
    let shown = crate::widgets::menu::fit_hint(crate::theme::Look::DEFAULT, "Amend", why);
    assert!(f.sees(shown.as_str()), "{shown}");
    f.click("Amend");
    assert_eq!(f.fx.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(f.fx.git(&["log", "-1", "--format=%s"]), "base");
}

#[test]
fn flow_a_commit_from_the_ui_is_archived_as_an_engineer_row() {
    use mono_agents::audit::{AuditStore, Filters};
    let mut f = Flow::start(|fx| {
        fx.git(&["checkout", "-q", "feat"]);
    });
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(AuditStore::open(&dir.path().join("audit.db"), None).unwrap());
    f.project()
        .open_session()
        .expect("the project is open")
        .attach_audit(store.clone());
    f.act(repo_model::Msg::Workspace(WorkspaceTab::Changes));
    f.act(file_act(&f, Section::Unstaged, "a.txt", FileAct::Stage));
    f.type_into(message_box(), "Count to four");
    f.click("Commit");
    assert_eq!(f.fx.git(&["log", "-1", "--format=%s"]), "Count to four");
    store.flush().unwrap();
    let filters = Filters {
        actor: Some("engineer".into()),
        ..Filters::default()
    };
    let rows = store.search("", &filters).unwrap();
    let subjects: Vec<&str> = rows.iter().map(|h| h.subject.as_str()).collect();
    assert!(
        subjects.contains(&"[\"git\",\"commit\",\"Count to four\"]"),
        "{subjects:?}"
    );
    assert!(
        subjects.contains(&"[\"git\",\"add\",\"1 path\"]"),
        "{subjects:?}"
    );
    let commit = rows.iter().find(|h| h.subject.contains("commit")).unwrap();
    assert_eq!(
        (
            commit.actor.as_str(),
            commit.outcome.as_str(),
            commit.kind.as_str()
        ),
        ("engineer", "allowed", "command")
    );
    assert_eq!(commit.repo.as_deref(), Some(f.id.0.to_string().as_str()));
    assert_eq!(
        commit.cwd.as_deref(),
        Some(f.project().open_session().unwrap().root.to_str().unwrap())
    );
}
