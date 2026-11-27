use std::collections::VecDeque;

use iced::alignment::Vertical;
use iced::widget::text::Wrapping;
use iced::widget::{checkbox, column, container, row};
use iced::{Element, Length};
use mono_core::domain::RepoId;
use mono_core::settings::{Branches, EnvKind, EnvOp, EnvRow, EnvValue, EnvVar, Scope, check_var};

use super::model::Masked;
use crate::icons::ui::Ui;
use crate::kit;
use crate::theme::{self, Look, color};
use crate::widgets::virtual_list::{Port, VirtualList, px};

pub(crate) const ROWS: usize = 6;
pub(crate) const TOO_SHORT: &str = "not masked: too short";
const CHOOSE: &str = "choose where it is given: any branch, default branch only or branches";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Where {
    Any,
    Default,
    Globs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Read { seq: u64, ended: u64, scope: Scope },
    Edit { job: u64, scope: Scope, op: EnvOp },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Msg {
    Name(String),
    Source(bool),
    Value(Masked),
    Masked(bool),
    Where(Where),
    Globs(String),
    ForProject(bool),
    Add,
    Remove(Scope, String),
    Clear(Scope),
    SetKind {
        scope: Scope,
        name: String,
        kind: EnvKind,
    },
    Read {
        seq: u64,
        ended: u64,
        scope: Scope,
        result: Result<Vec<EnvRow>, String>,
    },
    Done {
        job: u64,
        scope: Scope,
        result: Result<Vec<EnvRow>, String>,
    },
    Scrolled(Port),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Form {
    name: String,
    vault: bool,
    value: Masked,
    masked: bool,
    place: Option<Where>,
    globs: String,
    for_project: bool,
}

#[derive(Debug, Default)]
pub(crate) struct EnvModel {
    global: Vec<EnvRow>,
    repo: Option<RepoId>,
    repo_rows: Vec<EnvRow>,
    form: Form,
    queue: VecDeque<(Scope, EnvOp)>,
    flight: Option<(u64, Scope)>,
    job: u64,
    reads: u64,
    ended: u64,
    error: Option<String>,
    broken: Vec<Scope>,
}

impl EnvModel {
    pub(crate) fn repo(&self) -> Option<RepoId> {
        self.repo
    }

    pub(crate) fn read(&mut self, repo: Option<RepoId>) -> Vec<Effect> {
        if self.repo != repo {
            self.repo_rows.clear();
            self.form.for_project &= repo.is_some();
            self.broken.retain(|s| *s == Scope::Global);
        }
        self.repo = repo;
        self.reads += 1;
        let mut scopes = vec![Scope::Global];
        scopes.extend(repo.map(Scope::Repo));
        scopes
            .into_iter()
            .map(|scope| Effect::Read {
                seq: self.reads,
                ended: self.ended,
                scope,
            })
            .collect()
    }

    pub(crate) fn rows(&self) -> Vec<(Scope, &EnvRow)> {
        let mut out: Vec<(Scope, &EnvRow)> =
            self.global.iter().map(|r| (Scope::Global, r)).collect();
        if let Some(id) = self.repo {
            out.extend(self.repo_rows.iter().map(|r| (Scope::Repo(id), r)));
        }
        out
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn broken(&self) -> &[Scope] {
        &self.broken
    }

    pub(crate) fn busy(&self) -> bool {
        self.flight.is_some() || !self.queue.is_empty()
    }

    fn draft(&self) -> Result<(Scope, EnvVar), String> {
        let f = &self.form;
        let value = if f.vault {
            EnvValue::Vault(f.value.expose().trim().to_owned())
        } else {
            EnvValue::Plain(f.value.expose().to_owned())
        };
        let branches = match f.place.ok_or(CHOOSE)? {
            Where::Any => Branches::Any,
            Where::Default => Branches::default_only(),
            Where::Globs => Branches::Only {
                default: false,
                globs: f.globs.split_whitespace().map(str::to_owned).collect(),
            },
        };
        let v = EnvVar {
            name: f.name.trim().to_owned(),
            value,
            kind: if f.masked {
                EnvKind::Masked
            } else {
                EnvKind::Public
            },
            branches,
        };
        check_var(&v)?;
        let scope = match (f.for_project, self.repo) {
            (true, Some(id)) => Scope::Repo(id),
            _ => Scope::Global,
        };
        Ok((scope, v))
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Name(n) => self.form.name = n,
            Msg::Source(vault) => {
                self.form.vault = vault;
                self.form.masked &= vault;
            }
            Msg::Value(v) => self.form.value = v,
            Msg::Masked(m) => self.form.masked = m && self.form.vault,
            Msg::Where(w) => self.form.place = Some(w),
            Msg::Globs(g) => self.form.globs = g,
            Msg::ForProject(p) => self.form.for_project = p && self.repo.is_some(),
            Msg::Add => match self.draft() {
                Ok((scope, v)) => {
                    self.error = None;
                    self.form.name.clear();
                    self.form.value = Masked::default();
                    self.queue.push_back((scope, EnvOp::Put(v)));
                }
                Err(e) => self.error = Some(e),
            },
            Msg::Remove(scope, name) => self.queue.push_back((scope, EnvOp::Remove(name))),
            Msg::Clear(scope) => self.queue.push_back((scope, EnvOp::Clear)),
            Msg::SetKind { scope, name, kind } => {
                self.flag(&scope, &name, |r| r.kind = kind);
                self.queue.push_back((scope, EnvOp::SetKind { name, kind }));
            }
            Msg::Read {
                seq,
                ended,
                scope,
                result,
            } => {
                if seq == self.reads && ended == self.ended && !self.busy() {
                    self.land(&scope, result);
                }
                return Vec::new();
            }
            Msg::Done { job, scope, result } => {
                if self.flight.as_ref().map(|(j, _)| *j) != Some(job) {
                    return Vec::new();
                }
                self.flight = None;
                self.ended += 1;
                let waiting = self.queue.iter().any(|(s, _)| *s == scope);
                match result {
                    Ok(rows) if !waiting => self.land(&scope, Ok(rows)),
                    Ok(_) => {}
                    Err(e) => {
                        self.error = Some(e);
                        if !self.busy() {
                            return self.read(self.repo);
                        }
                    }
                }
            }
            Msg::Scrolled(_) => return Vec::new(),
        }
        self.pump()
    }

    fn flag(&mut self, scope: &Scope, name: &str, set: impl FnOnce(&mut EnvRow)) {
        let rows = match scope {
            Scope::Global => &mut self.global,
            Scope::Repo(id) if Some(*id) == self.repo => &mut self.repo_rows,
            Scope::Repo(_) => return,
        };
        if let Some(r) = rows.iter_mut().find(|r| r.name == name) {
            set(r);
        }
    }

    fn land(&mut self, scope: &Scope, result: Result<Vec<EnvRow>, String>) {
        let listed = match scope {
            Scope::Global => true,
            Scope::Repo(id) => Some(*id) == self.repo,
        };
        self.broken.retain(|s| s != scope);
        if result.is_err() && listed {
            self.broken.push(scope.clone());
        }
        match (result, scope) {
            (Err(e), _) => self.error = Some(e),
            (Ok(rows), Scope::Global) => self.global = rows,
            (Ok(rows), Scope::Repo(id)) if Some(*id) == self.repo => self.repo_rows = rows,
            (Ok(_), Scope::Repo(_)) => {}
        }
    }

    fn pump(&mut self) -> Vec<Effect> {
        if self.flight.is_some() {
            return Vec::new();
        }
        let Some((scope, op)) = self.queue.pop_front() else {
            return Vec::new();
        };
        self.job += 1;
        self.flight = Some((self.job, scope.clone()));
        vec![Effect::Edit {
            job: self.job,
            scope,
            op,
        }]
    }
}

pub(crate) fn view<'a>(
    l: Look,
    m: &'a EnvModel,
    list: &'a VirtualList,
    repo_name: Option<&'a str>,
) -> Element<'a, Msg> {
    let rows = m.rows();
    let mut col = column![kit::section::label_text(l, "Environment")].spacing(4.0);
    if rows.is_empty() {
        col = col.push(muted(l, "No session variables."));
    } else {
        let n = rows.len();
        let body = list.view(
            n,
            move |ix| row_view(l, rows.get(ix), repo_name),
            Msg::Scrolled,
        );
        col = col.push(container(body).height(px(n.min(ROWS), l.row_h())));
    }
    for scope in m.broken() {
        let label = match scope {
            Scope::Global => "Clear every project's list".to_owned(),
            Scope::Repo(_) => format!("Clear {}'s list", repo_name.unwrap_or("this project")),
        };
        col = col.push(kit::button::secondary(
            l,
            label,
            Some(Msg::Clear(scope.clone())),
        ));
    }
    col = col.push(form(l, m, repo_name));
    let note = match m.error() {
        Some(e) => l.text(e.to_owned()).color(color(theme::ERROR)),
        None => muted(
            l,
            "masked values come from the vault (8+ characters); public ones of 8+ characters are masked in output; off its branches a variable is asked about at start",
        ),
    };
    col.push(note).width(Length::Fill).into()
}

fn muted<'a>(l: Look, t: impl Into<String>) -> iced::widget::Text<'a> {
    l.text(t.into()).color(color(theme::TEXT_MUTED))
}

fn row_view<'a>(
    l: Look,
    at: Option<&(Scope, &'a EnvRow)>,
    repo_name: Option<&'a str>,
) -> Element<'a, Msg> {
    let Some((scope, r)) = at.map(|(s, r)| (s.clone(), (*r).clone())) else {
        return iced::widget::space().height(l.row_h()).into();
    };
    let source = match (&r.invalid, &r.vault, &r.value) {
        (Some(why), _, _) => format!("invalid: {why}"),
        (None, Some(v), _) => format!("vault: {v}"),
        (None, None, Some(p)) if r.short => format!("{p} ({TOO_SHORT})"),
        (None, None, Some(p)) => p.clone(),
        (None, None, None) => String::new(),
    };
    let valid = r.invalid.is_none();
    let place = match &scope {
        Scope::Global => "every project".to_owned(),
        Scope::Repo(_) => repo_name.unwrap_or("this project").to_owned(),
    };
    let branches = if valid {
        r.branches.describe()
    } else {
        String::new()
    };
    let (s1, n1) = (scope.clone(), r.name.clone());
    let masked = checkbox(r.kind == EnvKind::Masked)
        .label("masked")
        .text_size(l.ui)
        .font(theme::ui_font())
        .style(move |_, status| kit::input::check_style(l, status));
    let masked = if valid && r.vault.is_some() {
        masked.on_toggle(move |on| Msg::SetKind {
            scope: s1.clone(),
            name: n1.clone(),
            kind: if on { EnvKind::Masked } else { EnvKind::Public },
        })
    } else {
        masked
    };
    let remove = kit::button::tool_button(
        l,
        Ui::Trash,
        format!("Remove {}", r.name),
        Some(Msg::Remove(scope, r.name.clone())),
    );
    let clip = |t: String, w: Length| {
        container(l.text(t).wrapping(Wrapping::None))
            .width(w)
            .clip(true)
    };
    let mut said = l.text(source).wrapping(Wrapping::None);
    if !valid {
        said = said.color(color(theme::ERROR));
    }
    let source = container(said).width(Length::FillPortion(3)).clip(true);
    row![
        clip(r.name, Length::FillPortion(3)),
        source,
        clip(place, Length::FillPortion(2)),
        clip(branches, Length::FillPortion(2)),
        masked,
        remove,
    ]
    .spacing(theme::MAX_PAD)
    .align_y(Vertical::Center)
    .height(l.row_h())
    .into()
}

fn form<'a>(l: Look, m: &'a EnvModel, repo_name: Option<&'a str>) -> Element<'a, Msg> {
    let f = &m.form;
    let name = kit::input::field(l, "NAME", &f.name, Msg::Name)
        .on_submit(Msg::Add)
        .width(Length::FillPortion(2));
    let hint = if f.vault { "vault entry name" } else { "value" };
    let value = kit::input::field(l, hint, f.value.expose(), |t| Msg::Value(Masked::new(t)))
        .on_submit(Msg::Add)
        .width(Length::FillPortion(3));
    let source = kit::tabs::pill_wrap(
        l,
        [
            ("vault".to_owned(), f.vault, Some(Msg::Source(true))),
            ("plain".to_owned(), !f.vault, Some(Msg::Source(false))),
        ],
    );
    let check = |label: &'static str, on: bool, set: Option<fn(bool) -> Msg>| {
        let c = checkbox(on)
            .label(label)
            .text_size(l.ui)
            .font(theme::ui_font())
            .style(move |_, status| kit::input::check_style(l, status));
        match set {
            Some(s) => c.on_toggle(s),
            None => c,
        }
    };
    let masked = check(
        "masked",
        f.masked,
        f.vault.then_some(Msg::Masked as fn(bool) -> Msg),
    );
    let place = kit::tabs::pill_wrap(
        l,
        [
            (
                "any branch".to_owned(),
                f.place == Some(Where::Any),
                Some(Msg::Where(Where::Any)),
            ),
            (
                "default branch only".to_owned(),
                f.place == Some(Where::Default),
                Some(Msg::Where(Where::Default)),
            ),
            (
                "branches".to_owned(),
                f.place == Some(Where::Globs),
                Some(Msg::Where(Where::Globs)),
            ),
        ],
    );
    let mut wheres = column![place].spacing(4.0);
    if f.place == Some(Where::Globs) {
        wheres = wheres.push(
            kit::input::field(l, "release/* ENG-*", &f.globs, Msg::Globs)
                .on_submit(Msg::Add)
                .width(Length::Fill),
        );
    }
    let mut places = vec![(
        "every project".to_owned(),
        !f.for_project,
        Some(Msg::ForProject(false)),
    )];
    if let Some(n) = repo_name {
        places.push((n.to_owned(), f.for_project, Some(Msg::ForProject(true))));
    }
    let ready = !f.name.trim().is_empty()
        && (!f.vault || !f.value.expose().trim().is_empty())
        && f.place.is_some();
    let add = kit::button::secondary(l, "Add", ready.then_some(Msg::Add));
    column![
        row![name, source, value]
            .spacing(theme::MAX_PAD)
            .align_y(Vertical::Center),
        wheres,
        row![masked, kit::tabs::pill_wrap(l, places), add]
            .spacing(theme::MAX_PAD)
            .align_y(Vertical::Center)
            .wrap()
            .vertical_spacing(4.0),
    ]
    .spacing(4.0)
    .into()
}

#[cfg(test)]
mod tests;
