use mono_agents::forge::create_mr::CreateMrError;
use mono_core::domain::MergeRequest;
use mono_git::ops::Policy;
use mono_git::run::redact;
use mono_git::state::{HeadState, Op, Snapshot};

use super::branches::Binding;
use super::panels::{OpEnd, Pending, STALE};
use super::primary::{BUSY, refusal};
use super::{Effect, ErrorCard, Primary, RemoteState, RepoModel, WorkspaceTab};

const URL_MAX: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MrAsk {
    pub generation: u64,
    pub branch: String,
    pub title: String,
    pub base: String,
    pub files: Vec<String>,
    pub body: String,
    pub linear_ids: Vec<String>,
    pub composer: String,
}

#[derive(Clone, Debug)]
pub(crate) struct MrJob {
    pub branch: String,
    pub policy: Policy,
    pub base: String,
    pub title: String,
    pub linear_ids: Vec<String>,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MrLink {
    pub branch: String,
    pub number: u64,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MrEnd {
    pub end: OpEnd,
    pub created: Option<MrLink>,
}

fn first_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|l| !l.is_empty())
}

pub(super) fn prefill(
    branch: &str,
    binding: Option<&Binding>,
    composer: &str,
) -> (String, Vec<String>) {
    if let Some(Binding::Task {
        identifier, title, ..
    }) = binding
    {
        return match identifier {
            Some(id) => (format!("[{id}] {title}"), vec![id.clone()]),
            None => (title.clone(), Vec::new()),
        };
    }
    let line = first_line(composer).map_or_else(|| format!("Update {branch}"), str::to_owned);
    (line, Vec::new())
}

pub(super) fn files_of(snap: &Snapshot) -> Vec<String> {
    let mut paths: Vec<String> = snap
        .staged
        .iter()
        .chain(&snap.unstaged)
        .map(|c| c.path.clone())
        .chain(snap.untracked.iter().cloned())
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

pub(super) fn summary(title: &str, ids: &[String]) -> String {
    let t = title.trim();
    if ids.is_empty() {
        return t.to_owned();
    }
    let prefix = format!("[{}]", ids.join("]["));
    t.strip_prefix(&prefix)
        .map_or(t, str::trim_start)
        .to_owned()
}

pub(super) fn is_web_url(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    url.len() <= URL_MAX
        && rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/'))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub(crate) fn failure(e: &CreateMrError) -> ErrorCard {
    ErrorCard::plain("Create MR failed", redact(&e.to_string()))
}

impl RepoModel {
    pub(crate) fn mr_link(&self) -> Option<&MrLink> {
        let HeadState::OnBranch { name } = &self.snapshot.as_ref()?.head else {
            return None;
        };
        self.remote.mr_link.as_ref().filter(|l| l.branch == *name)
    }

    pub(crate) fn mr_running(&self) -> bool {
        matches!(&self.pending, Some(p) if p.op == Op::CreateMr && !p.finished)
    }

    pub(crate) fn branches_live(&self) -> bool {
        self.branch_state.branches.live(self.latest()).is_some()
    }

    pub(super) fn nothing_ahead(&self) -> Option<String> {
        let HeadState::OnBranch { name } = &self.snapshot.as_ref()?.head else {
            return None;
        };
        let card = self
            .branch_state
            .branches
            .get()?
            .cards
            .iter()
            .find(|c| c.name == *name)?;
        card.merged.then(|| {
            format!(
                "Create MR: nothing is committed ahead of {}",
                self.policy().default_branch
            )
        })
    }

    pub(crate) fn current_mr(&self) -> Option<&MergeRequest> {
        let HeadState::OnBranch { name } = &self.snapshot.as_ref()?.head else {
            return None;
        };
        let card = self
            .branch_state
            .branches
            .get()?
            .cards
            .iter()
            .find(|c| c.name == *name)?;
        match &card.binding {
            Binding::Task { mr, .. } => mr.as_ref(),
            _ => None,
        }
    }

    pub(super) fn ask_mr(&mut self, generation: u64, snap: &Snapshot) -> Vec<Effect> {
        let HeadState::OnBranch { name } = &snap.head else {
            return Vec::new();
        };
        if self.branch_state.branches.get().is_some()
            && self.branch_state.branches.live(generation).is_none()
        {
            self.set_notice(STALE);
            return Vec::new();
        }
        let binding = self
            .branch_state
            .branches
            .get()
            .and_then(|b| b.cards.iter().find(|c| c.name == *name))
            .map(|c| &c.binding);
        let (title, linear_ids) = prefill(name, binding, &self.message);
        self.remote.confirm_mr = Some(MrAsk {
            generation,
            branch: name.clone(),
            title,
            base: self.policy().default_branch,
            files: files_of(snap),
            body: self.message.trim().to_owned(),
            linear_ids,
            composer: self.message.clone(),
        });
        self.commit.confirm_push = None;
        self.workspace = WorkspaceTab::Changes;
        Vec::new()
    }

    pub(super) fn follow_mr_ask(&mut self, snap: &Snapshot) {
        let Some(ask) = &self.remote.confirm_mr else {
            return;
        };
        if snap.generation <= ask.generation {
            return;
        }
        let why = match &snap.head {
            HeadState::OnBranch { name } if *name == ask.branch => {
                refusal(Primary::CreateMr, snap, &self.policy())
            }
            _ => Some(format!("Create MR: {} is no longer the branch", ask.branch)),
        };
        if let Some(text) = why {
            self.remote.confirm_mr = None;
            self.notice = Some((snap.generation, text));
            return;
        }
        let files = files_of(snap);
        let changed = files != ask.files;
        if let Some(ask) = &mut self.remote.confirm_mr {
            ask.generation = snap.generation;
            ask.files = files;
        }
        if changed {
            self.notice = Some((
                snap.generation,
                "Create MR: the files changed, look again".into(),
            ));
        }
    }

    pub(super) fn confirm_mr(&mut self, generation: u64, yes: bool) -> Vec<Effect> {
        if !yes {
            self.remote.confirm_mr = None;
            return Vec::new();
        }
        let Some(ask) = self.remote.confirm_mr.clone() else {
            self.set_notice(STALE);
            return Vec::new();
        };
        let Some(snap) = self.snapshot.clone() else {
            return Vec::new();
        };
        if generation != snap.generation || ask.generation != snap.generation {
            self.set_notice(STALE);
            return Vec::new();
        }
        if self.pending.is_some() {
            self.set_notice(BUSY);
            return Vec::new();
        }
        let policy = self.policy();
        if let Some(why) = self.act_refusal(Primary::CreateMr, &snap) {
            self.remote.confirm_mr = None;
            self.set_notice(why);
            return Vec::new();
        }
        let title = summary(&ask.title, &ask.linear_ids);
        if title.is_empty() || ask.base.trim().is_empty() {
            self.set_notice("Create MR: the title and the base branch cannot be empty");
            return Vec::new();
        }
        self.remote.confirm_mr = None;
        self.notice = None;
        self.pending = Some(Pending {
            op: Op::CreateMr,
            sent: Some(ask.composer),
            generation,
            finished: false,
        });
        vec![Effect::PushMr(Box::new(MrJob {
            branch: ask.branch,
            policy,
            base: ask.base.trim().to_owned(),
            title,
            linear_ids: ask.linear_ids,
            body: ask.body,
        }))]
    }

    pub(super) fn mr_end(&mut self, done: MrEnd) -> Vec<Effect> {
        let url = done.created.as_ref().map(|l| l.url.clone());
        if let Some(link) = done.created {
            self.remote.mr_link = Some(link);
        }
        let _ = self.panel_end(done.end);
        url.map_or_else(Vec::new, |u| self.open_url(u))
    }

    pub(super) fn open_url(&mut self, url: String) -> Vec<Effect> {
        if is_web_url(&url) {
            vec![Effect::OpenUrl(url)]
        } else {
            self.error(ErrorCard::plain(
                "Cannot open the link",
                "it is not an http or https address",
            ));
            Vec::new()
        }
    }

    pub(super) fn open_mr(&mut self, generation: u64, url: String) -> Vec<Effect> {
        let known = self
            .branch_state
            .branches
            .live(self.latest())
            .is_some_and(|b| {
                b.cards.iter().any(
                    |c| matches!(&c.binding, Binding::Task { mr: Some(m), .. } if m.url == url),
                )
            });
        if generation != self.latest() || !known {
            self.set_notice(STALE);
            return Vec::new();
        }
        self.open_url(url)
    }
}

impl RemoteState {
    pub(crate) fn mr_ask(&self) -> Option<&MrAsk> {
        self.confirm_mr.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{at, kinds, linear, on_feature, open_mr};
    use super::super::{Gen, Msg};
    use super::*;
    use mono_git::ops::Error as OpError;
    use mono_git::run::GitError;
    use std::sync::Arc;

    fn press(m: &mut RepoModel) -> Vec<Effect> {
        let generation = m.latest();
        m.update(Msg::Primary {
            generation,
            act: Primary::CreateMr,
        })
    }

    fn answer(m: &mut RepoModel, generation: u64, yes: bool) -> Vec<Effect> {
        m.update(Msg::ConfirmMr { generation, yes })
    }

    fn job(fx: &[Effect]) -> &MrJob {
        match fx {
            [Effect::PushMr(job)] => job,
            other => panic!("one push-mr effect: {:?}", kinds(other)),
        }
    }

    #[test]
    fn the_title_starts_from_the_task_else_the_composer_else_the_branch() {
        let linear_task = linear(None);
        let local = match linear(None) {
            Binding::Task { task, .. } => Binding::Task {
                task,
                identifier: None,
                title: "fix the thing".into(),
                stage: "doing".into(),
                mr: None,
            },
            other => other,
        };
        let cases = [
            (
                Some(&linear_task),
                "",
                "[ENG-1] fix the thing",
                vec!["ENG-1"],
            ),
            (Some(&local), "x", "fix the thing", vec![]),
            (
                Some(&Binding::Orphan),
                "\n Fix flags \nmore",
                "Fix flags",
                vec![],
            ),
            (None, "", "Update feat/x", vec![]),
            (Some(&Binding::NoStore), "  \n ", "Update feat/x", vec![]),
        ];
        for (binding, composer, title, ids) in cases {
            let (got, got_ids) = prefill("feat/x", binding, composer);
            assert_eq!(got, title, "{composer:?}");
            assert_eq!(got_ids, ids, "{composer:?}");
        }
    }

    #[test]
    fn the_summary_drops_the_prefix_create_mr_adds_back() {
        let one = vec!["ENG-1".to_owned()];
        let two = vec!["ENG-1".to_owned(), "ENG-2".to_owned()];
        for (title, ids, want) in [
            ("[ENG-1] fix", &one, "fix"),
            ("  [ENG-1]   fix  ", &one, "fix"),
            ("[ENG-1] [ENG-1] fix", &one, "[ENG-1] fix"),
            ("fix", &one, "fix"),
            ("[ENG-1]", &one, ""),
            ("[ENG-1][ENG-2] fix", &two, "fix"),
            ("[ENG-1] fix", &Vec::new(), "[ENG-1] fix"),
        ] {
            assert_eq!(summary(title, ids), want, "{title:?}");
        }
    }

    #[test]
    fn only_plain_web_addresses_are_opened() {
        for (url, ok) in [
            ("https://forge.example.com/acme/x/-/merge_requests/12", true),
            ("http://localhost:8080/pr/1", true),
            ("https://", false),
            ("https:///x", false),
            ("ftp://example.com/x", false),
            ("file:///etc/passwd", false),
            ("-https://example.com", false),
            ("https://example.com/a b", false),
            ("https://example.com/a\nb", false),
            ("javascript:alert(1)", false),
            ("", false),
        ] {
            assert_eq!(is_web_url(url), ok, "{url:?}");
        }
        let long = format!("https://example.com/{}", "a".repeat(URL_MAX));
        assert!(!is_web_url(&long));
    }

    #[test]
    fn the_files_are_every_path_the_commit_takes_once() {
        assert_eq!(
            files_of(&at(1)),
            ["letters.txt", "notes.txt", "src/a.rs", "src/new.rs"]
        );
    }

    #[test]
    fn every_error_shows_its_own_message() {
        let secret = "https://bob:tok123@gitlab.example.com/x";
        let cases: Vec<(CreateMrError, &str)> = vec![
            (
                CreateMrError::NothingToCommit("main".into()),
                "nothing to commit",
            ),
            (CreateMrError::NoRemote, "no origin remote"),
            (
                CreateMrError::DefaultBranch("main".into()),
                "direct commits to main",
            ),
            (
                CreateMrError::ConfirmRequired,
                "needs the engineer's confirmation",
            ),
            (
                CreateMrError::NotOffered(HeadState::Detached {
                    commit: "abc".into(),
                }),
                "not offered while HEAD is",
            ),
            (
                CreateMrError::Invalid {
                    what: "title",
                    reason: "empty".into(),
                },
                "invalid title: empty",
            ),
            (CreateMrError::NotFound, "cannot be found"),
            (
                CreateMrError::Push(OpError::ConfirmRequired),
                "the commit stays local",
            ),
            (
                CreateMrError::Op(OpError::ConfirmRequired),
                "push needs the engineer",
            ),
            (CreateMrError::Git(GitError::NotFound), "git"),
            (
                CreateMrError::Forge(mono_agents::forge::Error::MissingTool("glab")),
                "glab is not installed",
            ),
            (
                CreateMrError::Forge(mono_agents::forge::Error::Tool {
                    tool: "glab",
                    message: format!("could not reach {secret}"),
                }),
                "glab failed",
            ),
        ];
        for (e, part) in &cases {
            let card = failure(e);
            assert_eq!(card.title, "Create MR failed");
            assert!(card.detail.contains(part), "{part}: {}", card.detail);
            assert!(!card.detail.contains("tok123"), "{}", card.detail);
        }
    }

    #[test]
    fn a_press_opens_the_card_for_the_workstream() {
        let mut m = on_feature(linear(None));
        m.update(Msg::MessageEdited("Why it matters".into()));
        assert!(press(&mut m).is_empty());
        let ask = m.remote.mr_ask().unwrap();
        assert_eq!(ask.generation, 1);
        assert_eq!(ask.branch, "feat/x");
        assert_eq!(ask.title, "[ENG-1] fix the thing");
        assert_eq!(ask.base, "main");
        assert_eq!(ask.body, "Why it matters");
        assert_eq!(ask.linear_ids, ["ENG-1"]);
        assert_eq!(
            ask.files,
            ["letters.txt", "notes.txt", "src/a.rs", "src/new.rs"]
        );
        assert_eq!(m.notice(), None);
        assert_eq!(m.workspace, WorkspaceTab::Changes);
    }

    #[test]
    fn a_branch_without_a_workstream_uses_the_composer_or_its_name() {
        let mut m = on_feature(Binding::Orphan);
        m.update(Msg::MessageEdited("Fix flags\n\nbody".into()));
        press(&mut m);
        let ask = m.remote.mr_ask().unwrap();
        assert_eq!((ask.title.as_str(), ask.linear_ids.len()), ("Fix flags", 0));
        let mut m = on_feature(Binding::Orphan);
        press(&mut m);
        assert_eq!(m.remote.mr_ask().unwrap().title, "Update feat/x");
        assert_eq!(m.remote.mr_ask().unwrap().body, "");
    }

    #[test]
    fn a_press_before_any_cards_still_opens_the_card() {
        let mut m = on_feature(linear(None));
        m.branch_state.branches = Gen::default();
        press(&mut m);
        assert_eq!(m.remote.mr_ask().unwrap().title, "Update feat/x");
    }

    #[test]
    fn a_press_over_cards_of_an_older_snapshot_says_so() {
        let mut m = on_feature(linear(None));
        m.update(Msg::Changed(Arc::new((*at(2)).clone())));
        assert!(press(&mut m).is_empty());
        assert!(m.remote.mr_ask().is_none());
        assert_eq!(m.notice(), Some(STALE));
    }

    #[test]
    fn a_refused_press_keeps_the_refusal_text_and_opens_no_card() {
        let mut m = on_feature(linear(None));
        m.update(snapshot_with(2, |s| {
            s.head = HeadState::OnBranch {
                name: "main".into(),
            }
        }));
        assert!(press(&mut m).is_empty());
        assert!(m.remote.mr_ask().is_none());
        assert!(m.notice().unwrap().contains("read-only"));
        let mut m = on_feature(linear(None));
        m.update(Msg::Primary {
            generation: 0,
            act: Primary::CreateMr,
        });
        assert_eq!(m.notice(), Some(STALE));
        assert!(m.remote.mr_ask().is_none());
    }

    #[test]
    fn the_fields_are_edited_and_cancel_drops_the_card() {
        let mut m = on_feature(linear(None));
        m.update(Msg::MrTitle("ignored".into()));
        press(&mut m);
        m.update(Msg::MrTitle("[ENG-1] better".into()));
        m.update(Msg::MrBase("release".into()));
        let ask = m.remote.mr_ask().unwrap();
        assert_eq!(
            (ask.title.as_str(), ask.base.as_str()),
            ("[ENG-1] better", "release")
        );
        m.update(Msg::MrBase("x".into()));
        assert!(answer(&mut m, 1, false).is_empty());
        assert!(m.remote.mr_ask().is_none());
        m.update(Msg::MrBase("lost".into()));
        assert!(m.remote.mr_ask().is_none());
    }

    #[test]
    fn escape_closes_the_card() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        assert!(m.update(Msg::Escape).is_empty());
        assert!(m.remote.mr_ask().is_none());
    }

    #[test]
    fn a_yes_runs_create_mr_confirmed_with_the_edited_fields() {
        let mut m = on_feature(linear(None));
        m.update(Msg::MessageEdited("Why".into()));
        press(&mut m);
        m.update(Msg::MrTitle("[ENG-1] fix it".into()));
        m.update(Msg::MrBase(" release ".into()));
        let fx = answer(&mut m, 1, true);
        let j = job(&fx);
        assert_eq!(j.branch, "feat/x");
        assert_eq!((j.title.as_str(), j.base.as_str()), ("fix it", "release"));
        assert_eq!(
            (j.linear_ids.as_slice(), j.body.as_str()),
            (&["ENG-1".to_owned()][..], "Why")
        );
        assert_eq!(j.policy.default_branch, "main");
        assert!(m.remote.mr_ask().is_none(), "the card is answered");
        assert!(press(&mut m).is_empty());
        assert_eq!(m.notice(), Some(BUSY));
        assert!(m.remote.mr_ask().is_none());
    }

    #[test]
    fn a_yes_while_another_op_runs_keeps_the_card() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        m.pending = Some(Pending {
            op: Op::Fetch,
            sent: None,
            generation: 1,
            finished: false,
        });
        assert!(answer(&mut m, 1, true).is_empty());
        assert_eq!(m.notice(), Some(BUSY));
        assert!(m.remote.mr_ask().is_some());
    }

    #[test]
    fn a_card_follows_its_snapshot_and_a_late_yes_keeps_it_and_says_so() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        m.update(Msg::MrTitle("[ENG-1] my words".into()));
        m.update(Msg::Changed(Arc::new((*at(2)).clone())));
        assert_eq!(m.remote.mr_ask().unwrap().generation, 2);
        assert!(answer(&mut m, 1, true).is_empty());
        assert_eq!(m.notice(), Some(STALE));
        assert_eq!(m.remote.mr_ask().unwrap().title, "[ENG-1] my words");
        assert_eq!(kinds(&answer(&mut m, 2, true)), ["push-mr"]);
    }

    #[test]
    fn a_yes_from_an_old_frame_is_refused_and_keeps_the_card() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        assert!(answer(&mut m, 0, true).is_empty());
        assert_eq!(m.notice(), Some(STALE));
        assert!(m.remote.mr_ask().is_some());
    }

    #[test]
    fn a_yes_after_the_state_stopped_allowing_it_says_why() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        let mut s = (*at(1)).clone();
        s.head = HeadState::Detached {
            commit: "abc".into(),
        };
        m.snapshot = Some(Arc::new(s));
        assert!(answer(&mut m, 1, true).is_empty());
        assert!(m.notice().unwrap().contains("HEAD is detached"));
        assert!(m.remote.mr_ask().is_none());
    }

    #[test]
    fn an_empty_title_or_base_keeps_the_card_open() {
        for (title, base) in [("[ENG-1]  ", "main"), ("", "main"), ("fix", "  ")] {
            let mut m = on_feature(linear(None));
            press(&mut m);
            m.update(Msg::MrTitle(title.into()));
            m.update(Msg::MrBase(base.into()));
            assert!(answer(&mut m, 1, true).is_empty(), "{title:?} {base:?}");
            assert!(m.notice().unwrap().contains("cannot be empty"));
            assert!(m.remote.mr_ask().is_some());
        }
    }

    #[test]
    fn a_yes_with_no_card_or_no_snapshot_does_nothing_visible() {
        let mut m = on_feature(linear(None));
        assert!(answer(&mut m, 1, true).is_empty());
        assert_eq!(m.notice(), Some(STALE));
        let mut m = on_feature(linear(None));
        press(&mut m);
        m.snapshot = None;
        assert!(answer(&mut m, 1, true).is_empty());
    }

    fn link() -> MrLink {
        MrLink {
            branch: "feat/x".into(),
            number: 12,
            url: open_mr().url,
        }
    }

    #[test]
    fn a_finished_job_leaves_a_link_on_its_branch_until_dismissed() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        answer(&mut m, 1, true);
        m.update(Msg::MrEnd(Box::new(MrEnd {
            end: OpEnd::Done,
            created: Some(link()),
        })));
        assert_eq!(m.mr_link(), Some(&link()));
        assert_eq!(m.notice(), None);
        let mut other = (*at(1)).clone();
        other.head = HeadState::OnBranch {
            name: "other".into(),
        };
        let keep = m.snapshot.replace(Arc::new(other));
        assert_eq!(m.mr_link(), None, "another branch does not show it");
        m.snapshot = keep;
        m.update(Msg::DismissMrLink);
        assert_eq!(m.mr_link(), None);
    }

    #[test]
    fn the_model_says_while_the_job_runs() {
        let mut m = on_feature(linear(None));
        assert!(!m.mr_running());
        press(&mut m);
        assert!(!m.mr_running(), "a card is not a job");
        answer(&mut m, 1, true);
        assert!(m.mr_running());
        m.update(Msg::MrEnd(Box::new(MrEnd {
            end: OpEnd::Done,
            created: None,
        })));
        assert!(!m.mr_running());
    }

    #[test]
    fn a_failed_job_shows_its_card_and_frees_the_panel() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        answer(&mut m, 1, true);
        m.update(Msg::MrEnd(Box::new(MrEnd {
            end: OpEnd::Failed(failure(&CreateMrError::NotFound)),
            created: None,
        })));
        assert_eq!(m.errors.len(), 1);
        assert!(m.errors[0].detail.contains("cannot be found"));
        assert_eq!(m.mr_link(), None);
        assert!(press(&mut m).is_empty());
        assert!(m.remote.mr_ask().is_some(), "a new press is not busy");
    }

    #[test]
    fn a_failure_after_the_merge_request_exists_keeps_both() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        answer(&mut m, 1, true);
        m.update(Msg::MrEnd(Box::new(MrEnd {
            end: OpEnd::Failed(ErrorCard::plain("not recorded", "disk full")),
            created: Some(link()),
        })));
        assert_eq!((m.errors.len(), m.mr_link().is_some()), (1, true));
    }

    #[test]
    fn the_chip_and_the_link_open_only_web_addresses() {
        let mut m = on_feature(linear(Some(open_mr())));
        let url = open_mr().url;
        assert_eq!(m.current_mr(), Some(&open_mr()));
        assert!(m.branches_live());
        let fx = m.update(Msg::OpenMr {
            generation: 1,
            url: url.clone(),
        });
        assert!(matches!(fx.as_slice(), [Effect::OpenUrl(u)] if *u == url));
        let fx = m.update(Msg::OpenLink(url));
        assert_eq!(kinds(&fx), ["open-url"]);
        assert!(
            m.update(Msg::OpenLink("file:///etc/passwd".into()))
                .is_empty()
        );
        assert_eq!(m.errors.last().unwrap().title, "Cannot open the link");
    }

    #[test]
    fn a_chip_press_from_an_old_frame_or_for_a_foreign_url_is_refused() {
        let mut m = on_feature(linear(Some(open_mr())));
        let url = open_mr().url;
        assert!(m.update(Msg::OpenMr { generation: 0, url }).is_empty());
        assert_eq!(m.notice(), Some(STALE));
        m.notice = None;
        let foreign = "https://evil.example.com/x".to_owned();
        assert!(
            m.update(Msg::OpenMr {
                generation: 1,
                url: foreign
            })
            .is_empty()
        );
        assert_eq!(m.notice(), Some(STALE));
    }

    #[test]
    fn the_current_merge_request_needs_a_task_card_on_this_branch() {
        let m = on_feature(Binding::Orphan);
        assert_eq!(m.current_mr(), None);
        let m = on_feature(linear(None));
        assert_eq!(m.current_mr(), None);
        let mut m = on_feature(linear(Some(open_mr())));
        m.branch_state.branches = Gen::default();
        assert_eq!(m.current_mr(), None);
        assert!(!m.branches_live());
        m.snapshot = None;
        assert_eq!((m.current_mr(), m.mr_link()), (None, None));
    }

    #[test]
    fn a_link_that_could_not_be_opened_is_a_card() {
        let mut m = on_feature(linear(None));
        assert!(m.update(Msg::UrlOpened(Ok(()))).is_empty());
        assert!(m.errors.is_empty());
        m.update(Msg::UrlOpened(Err("`xdg-open` not found on PATH".into())));
        assert!(m.errors[0].detail.contains("xdg-open"));
    }

    fn snapshot_with(g: u64, f: impl FnOnce(&mut Snapshot)) -> Msg {
        let mut s = (*at(g)).clone();
        f(&mut s);
        Msg::Changed(Arc::new(s))
    }

    #[test]
    fn a_card_follows_newer_snapshots_and_says_when_the_files_change() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        m.update(Msg::MrTitle("[ENG-1] mine".into()));
        m.update(snapshot_with(2, |_| {}));
        let ask = m.remote.mr_ask().unwrap();
        assert_eq!((ask.generation, ask.title.as_str()), (2, "[ENG-1] mine"));
        assert_eq!(m.notice(), None, "same files: nothing to say");
        m.update(snapshot_with(3, |s| s.untracked.push("zzz.txt".into())));
        assert!(
            m.remote
                .mr_ask()
                .unwrap()
                .files
                .contains(&"zzz.txt".to_owned())
        );
        assert!(m.notice().unwrap().contains("files changed"));
        let fx = answer(&mut m, 3, true);
        assert_eq!(kinds(&fx), ["push-mr"]);
    }

    #[test]
    fn a_card_is_dropped_when_the_branch_or_the_policy_changed() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        m.update(Msg::MrBase("release".into()));
        m.update(snapshot_with(2, |s| {
            s.head = HeadState::OnBranch {
                name: "other".into(),
            }
        }));
        assert!(m.remote.mr_ask().is_none());
        assert!(m.notice().unwrap().contains("no longer the branch"));
        let mut m = on_feature(linear(None));
        press(&mut m);
        m.update(Msg::MrTitle("mine".into()));
        m.branch_state.branches = Gen::default();
        m.store_policy = Some(Policy {
            default_branch: "feat/x".into(),
            direct_commits_allowed: false,
            remote: None,
        });
        m.update(snapshot_with(2, |_| {}));
        assert!(m.remote.mr_ask().is_none());
        assert!(m.notice().unwrap().contains("read-only"));
    }

    #[test]
    fn a_snapshot_of_the_same_generation_leaves_the_card_alone() {
        let mut m = on_feature(linear(None));
        press(&mut m);
        m.update(Msg::MrTitle("mine".into()));
        m.follow_mr_ask(&at(1));
        assert_eq!(m.remote.mr_ask().unwrap().generation, 1);
        let mut none = RepoModel::default();
        none.follow_mr_ask(&at(5));
        assert!(none.remote.mr_ask().is_none() && none.notice().is_none());
    }

    #[test]
    fn a_created_request_clears_the_composer_it_committed() {
        let mut m = on_feature(linear(None));
        m.update(Msg::MessageEdited("Why it matters".into()));
        let epoch = m.message_epoch();
        press(&mut m);
        answer(&mut m, 1, true);
        m.update(Msg::MrEnd(Box::new(MrEnd {
            end: OpEnd::Done,
            created: Some(link()),
        })));
        assert_eq!(m.message(), "");
        assert_ne!(m.message_epoch(), epoch, "the box follows");
    }

    #[test]
    fn text_typed_after_the_press_stays_in_the_composer() {
        let mut m = on_feature(linear(None));
        m.update(Msg::MessageEdited("Why".into()));
        press(&mut m);
        answer(&mut m, 1, true);
        m.update(Msg::MessageEdited("Why, and more".into()));
        m.update(Msg::MrEnd(Box::new(MrEnd {
            end: OpEnd::Done,
            created: Some(link()),
        })));
        assert_eq!(m.message(), "Why, and more");
    }
}
