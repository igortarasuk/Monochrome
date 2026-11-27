use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::widget::text::Wrapping;
use iced::widget::{column, container, rich_text, row, span};
use iced::{Border, Element, Length};
use mono_core::domain::RepoId;
use mono_core::memory::RecordId;
use mono_core::store::profiles::Profiled;
use mono_core::store::{Store, shares, tenancy};
use mono_sync::share::{Choice, Dest, Item, Preview, Scope};

use crate::icons::ui::{self, Ui};
use crate::kit;
use crate::theme::{self, Look, color};
use crate::views::board::jobs::{git_for, open};

pub(crate) const TITLE: &str = "Share to…";
pub(crate) const MY_DEVICES: &str = "My devices";
pub(crate) const TEAM: &str = "Team";
pub(crate) const EXACT: &str = "These exact bytes, nothing else";
pub(crate) const NO_MASK: &str = "No span is masked.";
pub(crate) const TEAM_GLOBAL_ONLY: &str = "Team takes global memory only";
pub(crate) const NOT_JOINED: &str =
    "This profile has not joined a sync server; set it up in Settings → Sync.";
pub(crate) const THIS_DEVICE: &str = "this device only";
pub(crate) const CANCEL: &str = "Cancel";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Badge {
    MyDevices,
    Team,
}

impl Badge {
    pub(crate) fn of(tenant: &str) -> Self {
        if tenant.starts_with("personal:") {
            Badge::MyDevices
        } else {
            Badge::Team
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Badge::MyDevices => MY_DEVICES,
            Badge::Team => TEAM,
        }
    }

    fn icon(self) -> Ui {
        match self {
            Badge::MyDevices => Ui::Laptop,
            Badge::Team => Ui::Users,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) badge: Option<Badge>,
    pub(crate) origin: Option<String>,
    pub(crate) shares: Vec<RecordId>,
}

impl Mark {
    pub(crate) fn foreign(&self) -> bool {
        self.origin.is_some()
    }
}

pub(crate) fn chip<'a, M: 'a>(l: Look, b: Badge) -> Element<'a, M> {
    let face = row![
        ui::bare(b.icon(), l.meta()).color(color(theme::TEXT_MUTED)),
        l.text(b.word())
            .size(l.meta())
            .color(color(theme::TEXT))
            .wrapping(Wrapping::None),
    ]
    .spacing(4)
    .align_y(iced::alignment::Vertical::Center);
    container(face)
        .padding([1.0, 6.0])
        .style(move |_| container::Style {
            border: Border {
                color: color(l.border_strong()),
                width: 1.0,
                radius: l.radius_row().into(),
            },
            ..container::Style::default()
        })
        .into()
}

pub(crate) fn chip_width(l: Look, b: Badge) -> f32 {
    l.meta() + 4.0 + crate::views::repo::chrome::ui_width(b.word(), l.meta()) + 14.0
}

pub(crate) fn marks(
    store: &Store,
    kind: &str,
    incoming: Vec<(String, tenancy::Mark)>,
) -> Result<HashMap<String, Mark>, String> {
    let mut out: HashMap<String, Mark> = HashMap::new();
    for (key, m) in incoming {
        out.insert(
            key,
            Mark {
                badge: Some(Badge::of(&m.tenant)),
                origin: m.origin,
                shares: Vec::new(),
            },
        );
    }
    let mine = shares::shared(store.conn()).map_err(|e| e.to_string())?;
    for s in mine
        .into_iter()
        .filter(|s| !s.retracted && s.item_kind == kind)
    {
        let m = out.entry(s.item_key).or_default();
        let b = Badge::of(&s.tenant);
        if m.badge != Some(Badge::Team) {
            m.badge = Some(b);
        }
        m.shares.push(s.id);
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Loaded {
    pub(crate) preview: Preview,
    pub(crate) joined: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    pub(crate) item: Item,
    pub(crate) repo: RepoId,
    pub(crate) loaded: Option<Result<Arc<Loaded>, String>>,
    pub(crate) picked: Option<Choice>,
    pub(crate) vector_open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CardMsg {
    Pick(Choice),
    Confirm,
    Cancel,
    Vector,
}

impl Card {
    pub(crate) fn new(item: Item, repo: RepoId) -> Self {
        Self {
            item,
            repo,
            loaded: None,
            picked: None,
            vector_open: false,
        }
    }

    fn ready(&self) -> Option<&Loaded> {
        self.loaded.as_ref()?.as_ref().ok().map(AsRef::as_ref)
    }

    pub(crate) fn choice(&self) -> Choice {
        let pre = self
            .ready()
            .map_or(Choice::MyDevices, |l| l.preview.preselected);
        match self.picked.unwrap_or(pre) {
            Choice::Team if !self.team_open() => Choice::MyDevices,
            c => c,
        }
    }

    fn team_open(&self) -> bool {
        self.ready()
            .is_some_and(|l| l.preview.team_denied.is_none() && l.preview.team.is_some())
    }

    pub(crate) fn dest(&self) -> Option<Dest> {
        let l = self.ready()?;
        if !l.joined || l.preview.denied.is_some() {
            return None;
        }
        match self.choice() {
            Choice::MyDevices => Some(Dest::MyDevices),
            Choice::Team => l.preview.team.clone().map(Dest::Team),
        }
    }

    pub(crate) fn sendable(&self) -> Option<(Item, Dest, String)> {
        let dest = self.dest()?;
        let bytes = self.ready()?.preview.bytes.clone();
        Some((self.item.clone(), dest, bytes))
    }

    pub(crate) fn pick(&mut self, c: Choice) {
        if c == Choice::Team && !self.team_open() {
            return;
        }
        self.picked = Some(c);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Send {
    pub(crate) repo: RepoId,
    pub(crate) item: Item,
    pub(crate) dest: Dest,
    pub(crate) seen: String,
}

pub(crate) fn step(card: &mut Option<Card>, busy: &mut bool, m: CardMsg) -> Option<Send> {
    match m {
        CardMsg::Pick(c) => {
            if let Some(card) = card.as_mut() {
                card.pick(c);
            }
            None
        }
        CardMsg::Cancel => {
            *card = None;
            None
        }
        CardMsg::Vector => {
            if let Some(c) = card.as_mut() {
                c.vector_open = !c.vector_open;
            }
            None
        }
        CardMsg::Confirm => {
            if *busy {
                return None;
            }
            let c = card.as_ref()?;
            let (item, dest, seen) = c.sendable()?;
            *busy = true;
            Some(Send {
                repo: c.repo,
                item,
                dest,
                seen,
            })
        }
    }
}

pub(crate) fn previewed(card: &mut Option<Card>, item: &Item, r: Result<Arc<Loaded>, String>) {
    if let Some(c) = card.as_mut().filter(|c| &c.item == item) {
        c.loaded = Some(r);
    }
}

pub(crate) fn button_word(c: Choice) -> String {
    match c {
        Choice::MyDevices => format!("Share to {MY_DEVICES}"),
        Choice::Team => format!("Share to {TEAM}"),
    }
}

pub(crate) fn reason_line(l: &Loaded) -> String {
    let to = match l.preview.preselected {
        Choice::MyDevices => MY_DEVICES,
        Choice::Team => TEAM,
    };
    format!("preselected · {to}: {}", l.preview.reason)
}

pub(crate) fn shut_line(p: &Preview) -> Option<String> {
    let why = p.team_denied.as_deref()?;
    Some(if why == mono_sync::share::NOTE_MINE {
        TEAM_GLOBAL_ONLY.to_owned()
    } else {
        format!("Team: {why}")
    })
}

pub(crate) fn mask_lines(p: &Preview) -> Vec<(String, String)> {
    p.masked
        .iter()
        .map(|m| {
            let span = p
                .bytes
                .get(m.start..m.start + m.len)
                .unwrap_or_default()
                .to_owned();
            (span, m.rule.clone())
        })
        .collect()
}

pub(crate) fn vector_word(v: &mono_sync::share::VectorLine) -> String {
    format!("vector: {} floats, model {}", v.dims, v.model)
}

fn vector_at(p: &Preview) -> Option<(usize, String)> {
    let v = p.vector()?;
    let line = p.bytes.get(..v.start)?.matches('\n').count();
    Some((line, vector_word(&v)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Fold(String),
    Unfold(String),
    Bytes(Vec<(String, bool)>),
}

pub(crate) fn shown_lines(p: &Preview, open: bool) -> Vec<Shown> {
    let vector = vector_at(p);
    let mut out = Vec::new();
    for (ix, line) in byte_lines(p).into_iter().enumerate() {
        match vector.as_ref().filter(|(at, _)| *at == ix) {
            Some((_, word)) if !open => out.push(Shown::Fold(format!("▸ {word}"))),
            Some((_, word)) => {
                out.push(Shown::Unfold(format!("▾ {word}")));
                out.push(Shown::Bytes(line));
            }
            None => out.push(Shown::Bytes(line)),
        }
    }
    out
}

fn byte_lines(p: &Preview) -> Vec<Vec<(String, bool)>> {
    let mut lines: Vec<Vec<(String, bool)>> = vec![Vec::new()];
    let mut at = 0;
    let mut spans: Vec<(usize, usize)> = p
        .masked
        .iter()
        .filter(|m| m.len > 0)
        .map(|m| (m.start, m.start + m.len))
        .collect();
    spans.sort_unstable();
    let push = |text: &str, masked: bool, lines: &mut Vec<Vec<(String, bool)>>| {
        for (ix, part) in text.split('\n').enumerate() {
            if ix > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                lines
                    .last_mut()
                    .into_iter()
                    .for_each(|l| l.push((part.to_owned(), masked)));
            }
        }
    };
    for (s, e) in spans {
        if s < at || e > p.bytes.len() {
            continue;
        }
        push(p.bytes.get(at..s).unwrap_or_default(), false, &mut lines);
        push(p.bytes.get(s..e).unwrap_or_default(), true, &mut lines);
        at = e;
    }
    push(p.bytes.get(at..).unwrap_or_default(), false, &mut lines);
    while lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    lines
}

fn masked_span<'a>(l: Look, text: String) -> iced::widget::text::Span<'a> {
    span(text)
        .color(color(theme::WARNING))
        .background(theme::mix(l.surface(), theme::WARNING, 0.18))
        .border(Border {
            color: theme::mix(l.surface(), theme::WARNING, 0.5),
            width: 1.0,
            radius: l.radius_row().into(),
        })
}

fn vector_fold<'a, M: Clone + 'a>(l: Look, word: String, press: M) -> Element<'a, M> {
    iced::widget::button(
        l.text(word)
            .font(theme::mono_font())
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None),
    )
    .padding(0)
    .style(iced::widget::button::text)
    .on_press(press)
    .into()
}

fn meta<'a, M: 'a>(l: Look, s: String, tone: u32) -> Element<'a, M> {
    l.text(s)
        .size(l.meta())
        .color(color(tone))
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}

pub(crate) fn card<'a, M: Clone + 'a>(
    l: Look,
    c: &Card,
    busy: bool,
    on: impl Fn(CardMsg) -> M,
) -> Element<'a, M> {
    const GAP: f32 = 8.0;
    let mut col =
        column![l.text(TITLE).size(l.meta()).color(color(theme::TEXT_MUTED))].spacing(GAP);
    let choice = c.choice();
    let group = segments(
        l,
        [
            (
                Badge::MyDevices,
                choice == Choice::MyDevices,
                (choice != Choice::MyDevices).then(|| on(CardMsg::Pick(Choice::MyDevices))),
            ),
            (
                Badge::Team,
                choice == Choice::Team,
                (choice != Choice::Team && c.team_open()).then(|| on(CardMsg::Pick(Choice::Team))),
            ),
        ],
    );
    let mut seg = row![group]
        .spacing(GAP)
        .align_y(iced::alignment::Vertical::Center);
    match c.loaded.as_ref() {
        None => {
            col = col
                .push(seg)
                .push(meta(l, "masking…".into(), theme::TEXT_FAINT));
        }
        Some(Err(e)) => col = col.push(seg).push(meta(l, e.clone(), theme::ERROR)),
        Some(Ok(loaded)) => {
            let why = shut_line(&loaded.preview).unwrap_or_else(|| reason_line(loaded));
            seg = seg.push(meta(l, why, theme::TEXT_MUTED));
            col = col.push(seg.wrap());
            col = col.push(
                l.text(EXACT)
                    .size(l.meta())
                    .font(iced::Font {
                        weight: iced::font::Weight::Semibold,
                        ..theme::ui_font()
                    })
                    .color(color(theme::TEXT_STRONG)),
            );
            let p = &loaded.preview;
            let mono = l.meta();
            let lines = column(shown_lines(p, c.vector_open).into_iter().map(|shown| {
                let line = match shown {
                    Shown::Fold(word) | Shown::Unfold(word) => {
                        return vector_fold(l, word, on(CardMsg::Vector));
                    }
                    Shown::Bytes(line) => line,
                };
                let spans: Vec<iced::widget::text::Span<'a>> = line
                    .into_iter()
                    .map(|(t, masked)| {
                        if masked {
                            masked_span(l, t)
                        } else {
                            span(t).color(color(theme::TEXT))
                        }
                    })
                    .collect();
                rich_text(spans)
                    .font(theme::mono_font())
                    .size(mono)
                    .wrapping(Wrapping::WordOrGlyph)
                    .into()
            }))
            .spacing(2);
            col = col.push(
                container(lines)
                    .padding(GAP)
                    .width(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(color(l.surface()).into()),
                        border: Border {
                            radius: l.radius_row().into(),
                            ..Border::default()
                        },
                        ..container::Style::default()
                    }),
            );
            let masks = mask_lines(p);
            if masks.is_empty() {
                col = col.push(meta(l, NO_MASK.into(), theme::TEXT_FAINT));
            }
            for (text, rule) in masks {
                let shown = if text.is_empty() {
                    "~".to_owned()
                } else {
                    text
                };
                col = col.push(
                    rich_text([
                        masked_span(l, shown),
                        span(format!("  masked by {rule}")).color(color(theme::TEXT_MUTED)),
                    ])
                    .font(theme::mono_font())
                    .size(mono),
                );
            }
            if let Some(rule) = &p.denied {
                col = col.push(meta(
                    l,
                    format!("Refused: rule {rule} denies this text."),
                    theme::ERROR,
                ));
            }
            if !loaded.joined {
                col = col.push(meta(l, NOT_JOINED.into(), theme::WARNING));
            }
        }
    }
    let go = (!busy && c.sendable().is_some()).then(|| on(CardMsg::Confirm));
    let actions = row![
        kit::button::primary(l, button_word(choice), go),
        kit::button::ghost(l, CANCEL, Some(on(CardMsg::Cancel))),
    ]
    .spacing(GAP);
    kit::card::lined(l, theme::ACCENT, col.push(actions))
}

pub(crate) const SEG_PAD: f32 = 2.0;
const SEG_SIDE: f32 = 10.0;
const SEG_TRIM: f32 = 6.0;

fn segment_style(
    l: Look,
    on: bool,
    status: iced::widget::button::Status,
) -> iced::widget::button::Style {
    use iced::widget::button::Status;
    let (fill, ink) = if on {
        (Some(l.selected()), theme::TEXT_STRONG)
    } else if status == Status::Disabled {
        (None, theme::TEXT_FAINT)
    } else if matches!(status, Status::Hovered | Status::Pressed) {
        (Some(l.raised()), theme::TEXT)
    } else {
        (None, theme::TEXT_MUTED)
    };
    iced::widget::button::Style {
        background: fill.map(|f| color(f).into()),
        text_color: color(ink),
        border: Border {
            radius: l.radius_row().into(),
            ..Border::default()
        },
        ..iced::widget::button::Style::default()
    }
}

pub(crate) fn segments<'a, M: Clone + 'a>(
    l: Look,
    items: impl IntoIterator<Item = (Badge, bool, Option<M>)>,
) -> Element<'a, M> {
    let faces = items.into_iter().map(|(b, on, press)| {
        let face = row![
            ui::bare(b.icon(), l.icon_sm()),
            l.text(b.word()).wrapping(Wrapping::None),
        ]
        .spacing(4)
        .align_y(iced::alignment::Vertical::Center);
        iced::widget::button(
            container(face)
                .center_y(l.ctrl() - SEG_TRIM)
                .padding([0.0, SEG_SIDE]),
        )
        .padding(0)
        .on_press_maybe(press)
        .style(move |_, status| segment_style(l, on, status))
        .into()
    });
    container(row(faces).spacing(SEG_PAD))
        .padding(SEG_PAD)
        .style(move |_| container::Style {
            background: Some(color(l.surface()).into()),
            border: Border {
                color: color(l.border_strong()),
                width: kit::line::HAIRLINE,
                radius: l.radius_row().into(),
            },
            ..container::Style::default()
        })
        .into()
}

pub(crate) fn sync_dir(data: &Path, who: &Profiled) -> PathBuf {
    let identity = match who {
        Profiled::Only(Some(p)) => Some(p.as_str()),
        _ => None,
    };
    mono_sync::local::dir(data, identity)
}

fn scope_parts(
    db: Option<&Path>,
    repo: RepoId,
) -> Result<(Store, mono_git::run::Git, mono_core::redact::Rules), String> {
    let store = open(db)?;
    let git = git_for(db)?;
    let rules = crate::views::memory::jobs::share_rules(db, repo)?;
    Ok((store, git, rules))
}

pub(crate) fn load(
    db: Option<&Path>,
    (repo, who): (RepoId, &Profiled),
    item: &Item,
) -> Result<Arc<Loaded>, String> {
    let (store, git, rules) = scope_parts(db, repo)?;
    let scope = Scope {
        store: &store,
        git: &git,
        rules: &rules,
    };
    let preview = mono_sync::share::preview(&scope, item).map_err(|e| e.to_string())?;
    let data = db.and_then(Path::parent);
    let dir = data.map(|d| sync_dir(d, who));
    let joined = dir.as_deref().is_some_and(mono_sync::local::enrolled);
    Ok(Arc::new(Loaded { preview, joined }))
}

pub(crate) fn send(
    db: Option<&Path>,
    (repo, who): (RepoId, &Profiled),
    (item, dest, seen): (&Item, &Dest, &str),
) -> Result<String, String> {
    let (store, git, rules) = scope_parts(db, repo)?;
    let scope = Scope {
        store: &store,
        git: &git,
        rules: &rules,
    };
    let data = db
        .and_then(Path::parent)
        .ok_or("no Monochrome data folder")?;
    let audit = crate::wiring::current().audit;
    let now = time::OffsetDateTime::now_utc();
    mono_sync::share::share(
        &scope,
        &sync_dir(data, who),
        (item, dest, seen),
        audit.as_deref(),
        now,
    )
    .map_err(|e| format!("share refused: {e}"))?;
    let to = match dest {
        Dest::MyDevices => MY_DEVICES,
        Dest::Team(_) => TEAM,
    };
    Ok(format!("shared to {to}"))
}

static PUBLISHING: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn publish_team(db: Option<&Path>) -> Result<usize, String> {
    let _one = PUBLISHING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let data = db
        .and_then(Path::parent)
        .ok_or("no Monochrome data folder")?;
    let store = open(db)?;
    let git = git_for(db)?;
    let audit = crate::wiring::current().audit;
    let now = time::OffsetDateTime::now_utc();
    let said = |e: mono_sync::share::ShareError| e.to_string();
    let mut sent = 0;
    for profile in mono_sync::share::team_profiles(&store).map_err(said)? {
        let dir = mono_sync::local::dir(data, profile.as_deref());
        if !mono_sync::local::enrolled(&dir) {
            continue;
        }
        let mut by_repo: Vec<(RepoId, Vec<Item>)> = Vec::new();
        for (repo, item) in
            mono_sync::share::awaiting_team(&store, profile.as_deref()).map_err(said)?
        {
            match by_repo.iter_mut().find(|(r, _)| *r == repo) {
                Some((_, items)) => items.push(item),
                None => by_repo.push((repo, vec![item])),
            }
        }
        for (repo, items) in by_repo {
            let rules = match crate::views::memory::jobs::share_rules(db, repo) {
                Ok(r) => r,
                Err(e) => {
                    tracing::debug!("team publish waits: {e}");
                    continue;
                }
            };
            let scope = Scope {
                store: &store,
                git: &git,
                rules: &rules,
            };
            for item in items {
                match mono_sync::share::publish(&scope, &dir, &item, audit.as_deref(), now) {
                    Ok(Some(_)) => sent += 1,
                    Ok(None) => {}
                    Err(e) => tracing::warn!("team publish skipped one: {e}"),
                }
            }
        }
    }
    Ok(sent)
}

pub(crate) fn retract(
    db: Option<&Path>,
    (repo, who): (RepoId, &Profiled),
    shares: &[RecordId],
) -> Result<usize, String> {
    if shares.is_empty() {
        return Ok(0);
    }
    let (store, git, rules) = scope_parts(db, repo)?;
    let scope = Scope {
        store: &store,
        git: &git,
        rules: &rules,
    };
    let data = db
        .and_then(Path::parent)
        .ok_or("no Monochrome data folder")?;
    let dir = sync_dir(data, who);
    let audit = crate::wiring::current().audit;
    let now = time::OffsetDateTime::now_utc();
    for s in shares {
        mono_sync::share::retract(&scope, &dir, s, audit.as_deref(), now)
            .map_err(|e| format!("retract refused: {e}"))?;
    }
    Ok(shares.len())
}

#[cfg(test)]
mod tests;
