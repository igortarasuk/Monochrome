use crate::theme::Look;
use mono_agents::forge::{Pipeline, StageStatus, Status};
use mono_git::state::HeadState;

use super::panels::STALE;
use super::{Effect, RemoteState, RepoModel};
use crate::theme;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CiRow {
    Stage {
        name: String,
        status: Status,
        jobs: usize,
        folded: bool,
    },
    Job {
        name: String,
        status: Status,
        url: Option<String>,
    },
}

pub(crate) fn tone(l: Look, stages: &[StageStatus]) -> u32 {
    let is = |s: Status| stages.iter().any(|x| x.status == s);
    let done = stages
        .iter()
        .all(|x| matches!(x.status, Status::Success | Status::Skipped));
    if is(Status::Failed) {
        theme::ERROR
    } else if is(Status::Running) {
        theme::ACCENT
    } else if is(Status::Pending) {
        theme::WAITING
    } else if done && is(Status::Success) {
        theme::ADDED
    } else {
        l.ink_muted()
    }
}

pub(crate) fn status_tone(l: Look, status: Status) -> u32 {
    match status {
        Status::Failed => theme::ERROR,
        Status::Success => theme::ADDED,
        Status::Running => theme::ACCENT,
        Status::Pending => theme::WAITING,
        _ => l.ink_muted(),
    }
}

pub(crate) fn chip_text(p: &Pipeline) -> String {
    let marks: String = p.stages.iter().map(|s| s.status.mark()).collect();
    let sep = if marks.is_empty() { "" } else { " " };
    let count = |s: Status| p.jobs.iter().filter(|j| j.status == s).count();
    let mut moving: Vec<String> = Vec::new();
    for s in [Status::Running, Status::Pending] {
        let n = count(s);
        if n > 0 {
            moving.push(format!("{n} {}", s.word()));
        }
    }
    match p.jobs.len() {
        0 => format!("CI {marks}{sep}#{}", p.number),
        _ if !moving.is_empty() => format!("CI {marks}{sep}#{} · {}", p.number, moving.join(" · ")),
        n => format!("CI {marks}{sep}#{} · jobs {n}", p.number),
    }
}

#[cfg(test)]
pub(crate) fn rows(p: &Pipeline) -> Vec<CiRow> {
    rows_folded(p, &std::collections::HashSet::new())
}

pub(crate) fn rows_folded<S: std::hash::BuildHasher>(
    p: &Pipeline,
    folded: &std::collections::HashSet<String, S>,
) -> Vec<CiRow> {
    let job_rows = |stage: &str| {
        p.jobs
            .iter()
            .filter(|j| j.stage == stage)
            .map(|j| CiRow::Job {
                name: j.name.clone(),
                status: j.status,
                url: Some(j.url.clone()).filter(|u| !u.is_empty()),
            })
            .collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    for s in &p.stages {
        let jobs = job_rows(&s.name);
        let shut = folded.contains(&s.name);
        out.push(CiRow::Stage {
            name: s.name.clone(),
            status: s.status,
            jobs: jobs.len(),
            folded: shut,
        });
        if !shut {
            out.extend(jobs);
        }
    }
    out
}

impl RepoModel {
    pub(crate) fn pipeline(&self) -> Option<&(u64, Pipeline)> {
        let HeadState::OnBranch { name } = &self.snapshot.as_ref()?.head else {
            return None;
        };
        self.remote
            .pipeline
            .as_ref()
            .filter(|(_, p)| p.branch == *name)
    }

    pub(crate) fn ci_open(&self) -> bool {
        self.remote.ci_open && self.pipeline().is_some()
    }

    pub(super) fn toggle_ci(&mut self) {
        self.remote.ci_open = !self.ci_open() && self.pipeline().is_some();
    }

    pub(super) fn open_ci(&mut self, generation: u64, url: String) -> Vec<Effect> {
        let known = self.pipeline().is_some_and(|(g, p)| {
            *g == generation && (p.url == url || p.jobs.iter().any(|j| j.url == url))
        });
        if !known {
            self.set_notice(STALE);
            return Vec::new();
        }
        self.open_url(url)
    }
}

impl RemoteState {
    pub(super) fn set_pipeline(&mut self, entry: Option<(u64, Pipeline)>) {
        match entry {
            None => {
                self.pipeline = None;
                self.ci_open = false;
            }
            Some((g, _)) if self.pipeline.as_ref().is_some_and(|(old, _)| g < *old) => {}
            some => self.pipeline = some,
        }
    }

    pub(crate) fn ci_folded(&self) -> &std::collections::HashSet<String> {
        &self.ci_folded
    }

    pub(super) fn fold_ci_stage(&mut self, stage: String) {
        if !self.ci_folded.remove(&stage) {
            self.ci_folded.insert(stage);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Msg;
    use super::super::fixtures::at;
    use super::*;
    use mono_agents::forge::Job;
    use mono_git::state::HeadState;

    fn job(id: u64, name: &str, stage: &str, status: Status, url: &str) -> Job {
        Job {
            id,
            name: name.into(),
            stage: stage.into(),
            status,
            url: url.into(),
            allow_failure: false,
        }
    }

    fn stage(name: &str, status: Status) -> StageStatus {
        StageStatus {
            name: name.into(),
            status,
        }
    }

    fn pipe(branch: &str, stages: &[(&str, Status)], jobs: Vec<Job>) -> Pipeline {
        Pipeline {
            number: 12,
            url: "https://forge.example.com/acme/x/-/pipelines/12".into(),
            branch: branch.into(),
            status: Status::Running,
            stages: stages.iter().map(|(n, s)| stage(n, *s)).collect(),
            jobs,
        }
    }

    fn model_with(p: Pipeline, generation: u64) -> RepoModel {
        let mut m = RepoModel {
            snapshot: Some(at(1)),
            ..RepoModel::default()
        };
        m.update(Msg::Pipeline(Some(Box::new((generation, p)))));
        m
    }

    #[test]
    fn the_chip_has_one_mark_per_stage_then_the_number_and_jobs() {
        let jobs = vec![job(1, "a", "build", Status::Success, "")];
        let p = pipe(
            "feat/x",
            &[
                ("build", Status::Success),
                ("test", Status::Running),
                ("lint", Status::Failed),
                ("ship", Status::Manual),
            ],
            jobs,
        );
        assert_eq!(chip_text(&p), "CI ✓›✗? #12 · jobs 1");
        let moving = pipe(
            "feat/x",
            &[("build", Status::Running)],
            vec![
                job(1, "a", "build", Status::Running, ""),
                job(2, "b", "build", Status::Pending, ""),
                job(3, "c", "build", Status::Pending, ""),
            ],
        );
        assert_eq!(chip_text(&moving), "CI › #12 · 1 running · 2 pending");
        let bare = pipe("feat/x", &[], Vec::new());
        assert_eq!(chip_text(&bare), "CI #12");
    }

    #[test]
    fn the_chip_takes_the_colour_of_the_worst_stage_only() {
        let t = |v: &[(&str, Status)]| {
            let stages: Vec<StageStatus> = v.iter().map(|(n, s)| stage(n, *s)).collect();
            tone(Look::DEFAULT, &stages)
        };
        let table = [
            (
                vec![("a", Status::Success), ("b", Status::Failed)],
                theme::ERROR,
            ),
            (
                vec![("a", Status::Failed), ("b", Status::Running)],
                theme::ERROR,
            ),
            (
                vec![("a", Status::Success), ("b", Status::Success)],
                theme::ADDED,
            ),
            (
                vec![("a", Status::Success), ("b", Status::Skipped)],
                theme::ADDED,
            ),
            (
                vec![("a", Status::Success), ("b", Status::Running)],
                theme::ACCENT,
            ),
            (
                vec![("a", Status::Success), ("b", Status::Manual)],
                Look::DEFAULT.ink_muted(),
            ),
            (
                vec![("a", Status::Success), ("b", Status::Canceled)],
                Look::DEFAULT.ink_muted(),
            ),
            (vec![("a", Status::Pending)], theme::WAITING),
            (vec![("a", Status::Skipped)], Look::DEFAULT.ink_muted()),
            (vec![], Look::DEFAULT.ink_muted()),
        ];
        for (stages, want) in table {
            assert_eq!(t(&stages), want, "{stages:?}");
        }
    }

    #[test]
    fn a_mark_in_the_panel_is_red_green_moving_or_muted() {
        assert_eq!(status_tone(Look::DEFAULT, Status::Failed), theme::ERROR);
        assert_eq!(status_tone(Look::DEFAULT, Status::Success), theme::ADDED);
        assert_eq!(status_tone(Look::DEFAULT, Status::Running), theme::ACCENT);
        assert_eq!(status_tone(Look::DEFAULT, Status::Pending), theme::WAITING);
        for s in [Status::Manual, Status::Skipped] {
            assert_eq!(
                status_tone(Look::DEFAULT, s),
                Look::DEFAULT.ink_muted(),
                "{s:?}"
            );
        }
    }

    #[test]
    fn rows_group_jobs_under_their_stage_in_pipeline_order() {
        let jobs = vec![
            job(
                1,
                "fmt",
                "check",
                Status::Success,
                "https://f.example.com/1",
            ),
            job(2, "unit", "test", Status::Failed, ""),
            job(
                3,
                "clippy",
                "check",
                Status::Running,
                "https://f.example.com/3",
            ),
        ];
        let p = pipe(
            "feat/x",
            &[
                ("check", Status::Running),
                ("test", Status::Failed),
                ("deploy", Status::Skipped),
            ],
            jobs,
        );
        let job_row = |n: &str, s, u: Option<&str>| CiRow::Job {
            name: n.into(),
            status: s,
            url: u.map(str::to_owned),
        };
        let head = |n: &str, s, jobs| CiRow::Stage {
            name: n.into(),
            status: s,
            jobs,
            folded: false,
        };
        assert_eq!(
            rows(&p),
            vec![
                head("check", Status::Running, 2),
                job_row("fmt", Status::Success, Some("https://f.example.com/1")),
                job_row("clippy", Status::Running, Some("https://f.example.com/3")),
                head("test", Status::Failed, 1),
                job_row("unit", Status::Failed, None),
                head("deploy", Status::Skipped, 0),
            ]
        );
    }

    #[test]
    fn a_folded_stage_keeps_its_heading_and_hides_its_jobs() {
        let p = pipe(
            "feat/x",
            &[("build", Status::Success), ("test", Status::Running)],
            vec![
                job(1, "a", "build", Status::Success, ""),
                job(2, "b", "test", Status::Running, ""),
            ],
        );
        let shut: std::collections::HashSet<String> = ["build".to_owned()].into();
        let got = rows_folded(&p, &shut);
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(matches!(
            &got[0],
            CiRow::Stage {
                folded: true,
                jobs: 1,
                ..
            }
        ));
        assert!(matches!(&got[2], CiRow::Job { name, .. } if name == "b"));
    }

    #[test]
    fn an_empty_pipeline_has_no_rows() {
        assert!(rows(&pipe("feat/x", &[], Vec::new())).is_empty());
    }

    #[test]
    fn a_stage_without_jobs_is_a_heading_alone() {
        let p = pipe("feat/x", &[("early", Status::Success)], Vec::new());
        let want = CiRow::Stage {
            name: "early".into(),
            status: Status::Success,
            jobs: 0,
            folded: false,
        };
        assert_eq!(rows(&p), vec![want]);
    }

    #[test]
    fn only_the_pipeline_of_the_current_branch_is_shown() {
        let m = model_with(pipe("feat/x", &[], Vec::new()), 5);
        assert!(m.pipeline().is_some());
        let other = model_with(pipe("main", &[], Vec::new()), 5);
        assert!(other.pipeline().is_none());
        let unborn = RepoModel::default();
        assert!(unborn.pipeline().is_none());
    }

    #[test]
    fn an_older_pipeline_never_replaces_a_newer_one() {
        let mut m = model_with(pipe("feat/x", &[], Vec::new()), 5);
        let mut old = pipe("feat/x", &[], Vec::new());
        old.number = 11;
        m.update(Msg::Pipeline(Some(Box::new((4, old)))));
        assert_eq!(m.pipeline().unwrap().1.number, 12);
        let mut newer = pipe("feat/x", &[], Vec::new());
        newer.number = 13;
        m.update(Msg::Pipeline(Some(Box::new((6, newer)))));
        assert_eq!(m.pipeline().unwrap().1.number, 13);
        m.update(Msg::Pipeline(None));
        assert!(m.pipeline().is_none());
    }

    #[test]
    fn the_panel_toggles_only_with_a_pipeline_and_closes_with_it() {
        let mut m = RepoModel {
            snapshot: Some(at(1)),
            ..RepoModel::default()
        };
        m.update(Msg::ToggleCi);
        assert!(!m.ci_open(), "nothing to show");
        m.update(Msg::Pipeline(Some(Box::new((
            1,
            pipe("feat/x", &[], Vec::new()),
        )))));
        m.update(Msg::ToggleCi);
        assert!(m.ci_open());
        m.update(Msg::ToggleCi);
        assert!(!m.ci_open());
        m.update(Msg::ToggleCi);
        m.update(Msg::Pipeline(None));
        assert!(!m.ci_open(), "the pipeline went: the panel closes");
    }

    #[test]
    fn a_hidden_panel_takes_no_escape_and_does_not_come_back() {
        let mut m = model_with(pipe("feat/x", &[], Vec::new()), 1);
        m.update(Msg::ToggleCi);
        let mut other = (*at(2)).clone();
        other.head = HeadState::OnBranch {
            name: "main".into(),
        };
        m.update(Msg::Changed(std::sync::Arc::new(other)));
        assert!(!m.ci_open());
        let palette = super::super::RepoAction::ToggleCiJobs;
        assert!(!m.available(palette, 0), "nothing to toggle");
        m.update(Msg::ToggleCi);
        assert!(!m.ci_open(), "a press does not flip a hidden flag");
        let mut back = (*at(3)).clone();
        back.head = HeadState::OnBranch {
            name: "feat/x".into(),
        };
        m.update(Msg::Changed(std::sync::Arc::new(back)));
        assert!(!m.ci_open());
    }

    #[test]
    fn escape_on_another_branch_reaches_the_bar_not_the_panel() {
        use super::super::{BarKind, Msg as M};
        let mut m = model_with(pipe("feat/x", &[], Vec::new()), 1);
        m.update(M::ToggleCi);
        let mut other = (*at(2)).clone();
        other.head = HeadState::OnBranch {
            name: "main".into(),
        };
        m.update(M::Changed(std::sync::Arc::new(other)));
        let group = m.tabs.focus_group();
        m.update(M::Bar {
            group,
            act: super::super::BarAct::Open(BarKind::Find),
        });
        assert!(m.editors.bars.contains_key(&group));
        m.update(M::Escape);
        assert!(!m.editors.bars.contains_key(&group), "the bar took Esc");
    }

    #[test]
    fn escape_closes_the_panel() {
        let mut m = model_with(pipe("feat/x", &[], Vec::new()), 1);
        m.update(Msg::ToggleCi);
        assert!(m.ci_open());
        assert!(m.update(Msg::Escape).is_empty());
        assert!(!m.ci_open());
    }

    #[test]
    fn the_palette_action_toggles_and_needs_a_pipeline() {
        use super::super::RepoAction;
        let mut m = RepoModel {
            snapshot: Some(at(1)),
            ..RepoModel::default()
        };
        assert!(!m.available(RepoAction::ToggleCiJobs, 0));
        m.update(Msg::Pipeline(Some(Box::new((
            1,
            pipe("feat/x", &[], Vec::new()),
        )))));
        assert!(m.available(RepoAction::ToggleCiJobs, 0));
        let act = Msg::Action {
            action: RepoAction::ToggleCiJobs,
            top: 0,
        };
        m.update(act.clone());
        assert!(m.ci_open());
        assert!(m.available(RepoAction::ToggleCiJobs, 0), "open: can close");
        m.update(act);
        assert!(!m.ci_open());
    }

    #[test]
    fn a_link_opens_only_from_the_pipeline_held_now() {
        let jobs = vec![job(
            1,
            "a",
            "build",
            Status::Success,
            "https://f.example.com/j1",
        )];
        let mut m = model_with(pipe("feat/x", &[("build", Status::Success)], jobs), 7);
        let open = |m: &mut RepoModel, g, url: &str| {
            m.update(Msg::OpenCi {
                generation: g,
                url: url.into(),
            })
        };
        let fx = open(&mut m, 7, "https://f.example.com/j1");
        assert!(matches!(&fx[..], [Effect::OpenUrl(u)] if u == "https://f.example.com/j1"));
        let fx = open(&mut m, 7, "https://forge.example.com/acme/x/-/pipelines/12");
        assert_eq!(fx.len(), 1, "the header link");
        assert!(
            open(&mut m, 6, "https://f.example.com/j1").is_empty(),
            "stale"
        );
        assert!(
            open(&mut m, 7, "https://evil.example.com/x").is_empty(),
            "unknown"
        );
        let fx = open(&mut m, 7, "");
        assert!(fx.is_empty());
    }

    #[test]
    fn a_link_that_is_not_a_web_address_is_refused_with_a_card() {
        let jobs = vec![job(1, "a", "build", Status::Success, "file:///etc/passwd")];
        let mut m = model_with(pipe("feat/x", &[("build", Status::Success)], jobs), 7);
        let fx = m.update(Msg::OpenCi {
            generation: 7,
            url: "file:///etc/passwd".into(),
        });
        assert!(fx.is_empty());
        assert_eq!(m.errors.len(), 1);
    }
}
