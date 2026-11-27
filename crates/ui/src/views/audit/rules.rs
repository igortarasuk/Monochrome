use mono_core::domain::RepoId;
use mono_core::redact::{Action, Match, Rule, RuleError, Scope, builtin_rules};
use mono_core::settings::{pin_to_project, project_key};

use super::shape::RuleHit;

pub(crate) const VAULT_NOTE: &str =
    "Vault rules are not tested here: vault values never leave the session.";

pub(crate) const TEST_NOTE: &str = "Paste text to see which rules would mask, deny or \
     allow it. Rules match shapes and assignments; try one of these:";

pub(crate) const NO_SECRET_ALLOW: &str = "a vault secret is masked or denied, never allowed";

pub(crate) const NO_HIT: &str =
    "No rule hits it \u{2014} a bare word is not a secret; rules match shapes and assignments";

pub(crate) const EXAMPLES: [(&str, &str, &str); 3] = [
    ("password=\u{2026}", "password=hunter2-fake-2026", "assign"),
    ("AWS key", "AKIAIOSFODNN7EXAMPLE", "aws-key"),
    (
        "GitHub token",
        "ghp_0123456789abcdefghijklmnopqrstuvwxyz",
        "github",
    ),
];

pub(crate) fn hit_line(h: &RuleHit, text: &str) -> String {
    let end = h.start + h.len;
    let span = text.get(h.start..end).unwrap_or_default();
    format!(
        "{} \u{b7} {} \u{b7} characters {}\u{2013}{} \u{b7} {}",
        h.rule, h.action, h.start, end, span
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tested {
    pub(crate) text: String,
    pub(crate) hits: Vec<RuleHit>,
    pub(crate) denied: Option<String>,
}

pub(crate) const FAULTY: &str = "Sessions do not start until every marked rule is fixed \
     or removed";

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Listed {
    pub(crate) rules: Vec<Rule>,
    pub(crate) own: bool,
    pub(crate) faults: Vec<Mark>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    pub(crate) rule: Rule,
    pub(crate) nth: usize,
    pub(crate) error: RuleError,
}

#[cfg(test)]
impl Listed {
    pub(crate) fn clean(rules: Vec<Rule>, own: bool) -> Self {
        Self {
            rules,
            own,
            faults: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Matcher {
    #[default]
    Pattern,
    Secret,
}

impl Matcher {
    pub(crate) const ALL: [Matcher; 2] = [Matcher::Pattern, Matcher::Secret];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Matcher::Pattern => "Pattern",
            Matcher::Secret => "Vault secret",
        }
    }
}

pub(crate) const ACTIONS: [Action; 3] = [Action::Mask, Action::Deny, Action::Allow];

pub(crate) fn action_label(a: Action) -> &'static str {
    match a {
        Action::Mask => "Mask",
        Action::Deny => "Deny",
        Action::Allow => "Allow",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Form {
    pub(crate) editing: Option<String>,
    pub(crate) id: String,
    pub(crate) matcher: Matcher,
    pub(crate) value: String,
    pub(crate) action: Action,
}

impl Form {
    pub(crate) fn rule(&self) -> Result<Rule, String> {
        let id = self.id.trim();
        if id.is_empty() {
            return Err("name the rule".into());
        }
        let value = self.value.trim();
        if value.is_empty() {
            return Err(match self.matcher {
                Matcher::Pattern => "type a pattern".into(),
                Matcher::Secret => "name a vault entry".into(),
            });
        }
        let matcher = match self.matcher {
            Matcher::Pattern => Match::Pattern(value.to_owned()),
            Matcher::Secret if self.action == Action::Allow => {
                return Err(NO_SECRET_ALLOW.into());
            }
            Matcher::Secret => Match::Secret(value.to_owned()),
        };
        let mut rule = Rule::new(id, matcher);
        rule.action = self.action;
        Ok(rule)
    }

    fn of(r: &Rule) -> Option<Self> {
        let (matcher, value) = match &r.matcher {
            Match::Pattern(p) => (Matcher::Pattern, p.clone()),
            Match::Secret(n) => (Matcher::Secret, n.clone()),
            _ => return None,
        };
        Some(Self {
            editing: Some(r.id.clone()),
            id: r.id.clone(),
            matcher,
            value,
            action: r.action,
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Scope(Option<RepoId>),
    Loaded {
        job: u64,
        result: Result<Listed, String>,
    },
    Toggle(usize),
    Up(usize),
    Down(usize),
    Remove(usize),
    Restore(usize),
    Edit(usize),
    Id(String),
    Matcher(Matcher),
    Value(String),
    Action(Action),
    Save,
    Clear,
    Written {
        job: u64,
        result: Result<Listed, String>,
    },
    Test(String),
    Tested {
        ticket: u64,
        result: Result<Tested, String>,
    },
    Remask,
    Remasked(Result<String, String>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Effect {
    Load {
        job: u64,
        scope: Option<RepoId>,
    },
    Write {
        job: u64,
        scope: Option<RepoId>,
        base: Vec<Rule>,
        rules: Vec<Rule>,
    },
    Test {
        ticket: u64,
        rules: Vec<Rule>,
        text: String,
    },
    Remask,
}

#[derive(Debug, Default)]
pub(crate) struct RulesPage {
    scope: Option<RepoId>,
    rules: Vec<Rule>,
    order: Vec<usize>,
    loaded: Option<Result<(), String>>,
    own: bool,
    faults: Vec<Mark>,
    job: u64,
    writing: Option<(u64, Option<RepoId>)>,
    wrote: u64,
    queued: Option<(Option<RepoId>, Vec<Rule>, Vec<Rule>)>,
    reread: bool,
    submitted: Option<Form>,
    form: Form,
    test: String,
    ticket: u64,
    tested: Option<Result<Tested, String>>,
    status: Option<Result<String, String>>,
    remasking: bool,
    remasked: Option<Result<String, String>>,
}

impl RulesPage {
    pub(crate) fn scope(&self) -> Option<RepoId> {
        self.scope
    }

    pub(crate) fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub(crate) fn shown(&self, row: usize) -> usize {
        self.order.get(row).copied().unwrap_or(row)
    }

    pub(crate) fn pinned(&self, ix: usize) -> bool {
        self.rules.get(ix).is_some_and(Rule::is_gateway)
    }

    pub(crate) fn movable(&self, ix: usize) -> bool {
        self.own_rule(ix) && !self.pinned(ix)
    }

    fn neighbour(&self, ix: usize, up: bool) -> Option<usize> {
        if up {
            (0..ix).rev().find(|j| !self.pinned(*j))
        } else {
            (ix + 1..self.rules.len()).find(|j| !self.pinned(*j))
        }
    }

    fn reorder(&mut self) {
        let (top, rest): (Vec<usize>, Vec<usize>) =
            (0..self.rules.len()).partition(|ix| self.pinned(*ix));
        self.order = top.into_iter().chain(rest).collect();
    }

    pub(crate) fn loaded(&self) -> Option<&Result<(), String>> {
        self.loaded.as_ref()
    }

    pub(crate) fn own(&self) -> bool {
        self.own
    }

    pub(crate) fn faults(&self) -> &[Mark] {
        &self.faults
    }

    pub(crate) fn fault(&self, ix: usize) -> Option<&str> {
        let r = self.rules.get(ix)?;
        let nth = self.rules[..ix].iter().filter(|x| *x == r).count();
        self.faults
            .iter()
            .find(|m| m.rule == *r && m.nth == nth)
            .map(|m| m.error.reason.as_str())
    }

    pub(crate) fn restorable(&self, ix: usize) -> bool {
        let builtin = self.rules.get(ix).is_some_and(Rule::is_builtin);
        builtin && self.editable(ix) && self.fault(ix).is_some()
    }

    pub(crate) fn form(&self) -> &Form {
        &self.form
    }

    pub(crate) fn test(&self) -> &str {
        &self.test
    }

    pub(crate) fn tested(&self) -> Option<&Result<Tested, String>> {
        self.tested.as_ref()
    }

    pub(crate) fn test_key(&self) -> u64 {
        self.ticket
    }

    pub(crate) fn status(&self) -> Option<&Result<String, String>> {
        self.status.as_ref()
    }

    pub(crate) fn stale(&mut self) {
        self.loaded = None;
    }

    pub(crate) fn open(&mut self) -> Vec<Effect> {
        if self.loaded.is_some() {
            return Vec::new();
        }
        self.load()
    }

    fn load(&mut self) -> Vec<Effect> {
        if self.writing.is_some() || self.queued.is_some() {
            self.reread = true;
            return Vec::new();
        }
        self.reread = false;
        self.job += 1;
        vec![Effect::Load {
            job: self.job,
            scope: self.scope,
        }]
    }

    fn drain(&mut self) -> Vec<Effect> {
        if self.writing.is_some() {
            return Vec::new();
        }
        let Some((scope, base, rules)) = self.queued.take() else {
            return if self.reread { self.load() } else { Vec::new() };
        };
        self.wrote += 1;
        self.writing = Some((self.wrote, scope));
        vec![Effect::Write {
            job: self.wrote,
            scope,
            base,
            rules,
        }]
    }

    pub(crate) fn remasking(&self) -> bool {
        self.remasking
    }

    pub(crate) fn remasked(&self) -> Option<&Result<String, String>> {
        self.remasked.as_ref()
    }

    pub(crate) fn editable(&self, ix: usize) -> bool {
        let Some(r) = self.rules.get(ix) else {
            return false;
        };
        match self.scope {
            None => r.project.is_none(),
            Some(id) => r.project.as_deref() == Some(project_key(id).as_str()),
        }
    }

    pub(crate) fn own_rule(&self, ix: usize) -> bool {
        self.editable(ix) && self.rules.get(ix).is_some_and(|r| !r.is_builtin())
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Scope(s) => {
                self.scope = s;
                self.loaded = None;
                self.load()
            }
            Msg::Loaded { job, result } if job == self.job => self.read(result),
            Msg::Written { job, result } if self.writing.map(|w| w.0) == Some(job) => {
                self.written(result)
            }
            Msg::Toggle(ix) if self.editable(ix) => self.change(|r| {
                if let Some(rule) = r.get_mut(ix) {
                    rule.enabled = !rule.enabled;
                }
            }),
            Msg::Up(ix) | Msg::Down(ix) if !self.movable(ix) => Vec::new(),
            Msg::Up(ix) => match self.neighbour(ix, true).filter(|j| self.editable(*j)) {
                Some(j) => self.change(|r| r.swap(j, ix)),
                None => Vec::new(),
            },
            Msg::Down(ix) => match self.neighbour(ix, false).filter(|j| self.editable(*j)) {
                Some(j) => self.change(|r| r.swap(ix, j)),
                None => Vec::new(),
            },
            Msg::Remove(ix) if self.own_rule(ix) => self.change(|r| {
                r.remove(ix);
            }),
            Msg::Restore(ix) if self.restorable(ix) => self.change(|r| {
                let shipped = builtin_rules().into_iter().find(|b| b.id == r[ix].id);
                if let Some(mut b) = shipped {
                    b.enabled = r[ix].enabled;
                    r[ix] = b;
                }
            }),
            Msg::Save if self.submitted.is_none() => self.save(),
            Msg::Remask if !self.remasking => {
                self.remasking = true;
                self.remasked = None;
                vec![Effect::Remask]
            }
            Msg::Loaded { .. }
            | Msg::Written { .. }
            | Msg::Toggle(_)
            | Msg::Remove(_)
            | Msg::Restore(_)
            | Msg::Remask
            | Msg::Save => Vec::new(),
            Msg::Edit(ix) => {
                if let Some(r) = self.rules.get(ix).filter(|_| self.own_rule(ix)) {
                    match Form::of(r) {
                        Some(f) => self.form = f,
                        None => self.status = Some(Err("this match is not edited here".into())),
                    }
                }
                Vec::new()
            }
            Msg::Id(t) => self.form_edit(|f| f.id = t),
            Msg::Matcher(m) => self.form_edit(|f| f.matcher = m),
            Msg::Value(t) => self.form_edit(|f| f.value = t),
            Msg::Action(a) => self.form_edit(|f| f.action = a),
            Msg::Clear => {
                self.form = Form::default();
                Vec::new()
            }
            Msg::Test(t) => {
                self.test = t;
                self.retest()
            }
            Msg::Tested { ticket, result } => {
                if ticket == self.ticket {
                    self.tested = Some(result);
                }
                Vec::new()
            }
            Msg::Remasked(result) => {
                self.remasking = false;
                self.remasked = Some(result);
                Vec::new()
            }
        }
    }

    fn form_edit(&mut self, change: impl FnOnce(&mut Form)) -> Vec<Effect> {
        change(&mut self.form);
        Vec::new()
    }

    fn read(&mut self, result: Result<Listed, String>) -> Vec<Effect> {
        match result {
            Ok(Listed { rules, own, faults }) => {
                self.rules = rules;
                self.reorder();
                self.own = own;
                self.faults = faults;
                self.loaded = Some(Ok(()));
                self.retest()
            }
            Err(e) => {
                if self.loaded.is_none() {
                    self.loaded = Some(Err(e));
                } else {
                    self.status = Some(Err(e));
                }
                Vec::new()
            }
        }
    }

    fn written(&mut self, result: Result<Listed, String>) -> Vec<Effect> {
        let scope = self.writing.take().and_then(|w| w.1);
        match result {
            Ok(Listed { rules, own, faults }) => {
                let mut fx = Vec::new();
                if scope == self.scope {
                    self.own = own;
                    self.faults = faults;
                    self.status = Some(Ok("Saved".into()));
                    if self.queued.is_none() && !self.reread {
                        self.rules = rules;
                        self.reorder();
                        fx = self.retest();
                    }
                }
                if self.submitted.take().is_some_and(|f| f == self.form) {
                    self.form = Form::default();
                }
                fx.extend(self.drain());
                fx
            }
            Err(e) => {
                self.queued = None;
                self.submitted = None;
                self.status = Some(Err(e));
                self.reread = true;
                self.drain()
            }
        }
    }

    fn save(&mut self) -> Vec<Effect> {
        if self.loaded != Some(Ok(())) {
            return Vec::new();
        }
        let mut rule = match self.form.rule() {
            Ok(r) => r,
            Err(e) => {
                self.status = Some(Err(e));
                return Vec::new();
            }
        };
        if let Some(id) = self.scope {
            pin_to_project(&mut rule, id);
        }
        let editing = self.form.editing.clone();
        self.submitted = Some(self.form.clone());
        self.change(
            |r| match editing.and_then(|id| r.iter().position(|x| x.id == id)) {
                Some(at) => r[at] = rule,
                None => r.insert(0, rule),
            },
        )
    }

    fn change(&mut self, change: impl FnOnce(&mut Vec<Rule>)) -> Vec<Effect> {
        if self.loaded != Some(Ok(())) {
            return Vec::new();
        }
        let base = match self.queued.take() {
            Some((_, base, _)) => base,
            None => self.rules.clone(),
        };
        change(&mut self.rules);
        self.reorder();
        self.status = None;
        self.queued = Some((self.scope, base, self.rules.clone()));
        self.drain()
    }

    fn retest(&mut self) -> Vec<Effect> {
        self.ticket += 1;
        if self.test.is_empty() {
            self.tested = None;
            return Vec::new();
        }
        vec![Effect::Test {
            ticket: self.ticket,
            rules: self.rules.clone(),
            text: self.test.clone(),
        }]
    }

    pub(crate) fn scope_label(s: Scope) -> &'static str {
        match s {
            Scope::Session => "session",
            Scope::Project => "project",
            Scope::All => "all",
        }
    }
}

pub(crate) fn match_text(r: &Rule) -> String {
    match &r.matcher {
        Match::Builtin => "built-in finder".into(),
        Match::Vault => "every vault value".into(),
        Match::Literal(l) | Match::Plain(l) => "•".repeat(l.chars().count().min(12)),
        Match::Secret(n) => format!("vault entry {n}"),
        Match::Pattern(p) => p.clone(),
        Match::Entropy {
            threshold, min_len, ..
        } => format!("entropy {threshold} bits, {min_len}+ chars"),
    }
}

#[cfg(test)]
mod tests;
