pub(crate) mod jobs;
pub(crate) mod model;
mod widgets;

#[cfg(test)]
pub(crate) use widgets::gutter_id;

use std::path::PathBuf;

use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::Wrapping;
use iced::widget::text_editor::{self, Binding, KeyPress};
use iced::widget::{column, container, mouse_area, responsive, row, space};
use iced::{Element, Length, Point, Task};
use mono_core::domain::{RepoId, SkillId, TaskSource};
use mono_core::events::Event;
use mono_core::store::profiles::Profiled;

use self::model::{BoardAction, BoardModel, Effect, TaskDoc, stage_word};
use self::widgets::{
    GAP, NEAR, STAGES, Tree, content_room, jump, mr_look, source_badge, source_width, stage_tag,
    stage_tag_width,
};
use crate::icons::ui::{self as glyphs, Ui};
use crate::kit::block;
use crate::kit::button::{ghost, primary, secondary_at, tool_button};
use crate::kit::chip::choice_or;
use crate::kit::notice::notice;
use crate::kit::row::{PAD, RowState, SCROLLBAR, list_button, list_row};
use crate::kit::section::section_label;
use crate::layout::elide_to;
use crate::pages::{Ask, Env, Host, Keys, Roster, Stage, Step, menu_key};
use crate::pool::Pool;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;
use crate::widgets::menu;
use crate::widgets::tree::strong_guide;
use crate::widgets::virtual_list::{Port, VirtualList, px};

const LIST_ID: &str = "board-tree";
pub(crate) const LADDER_ID: &str = "board-ladder";
const PURPOSE_ROWS: f32 = 4.0;
const DETAIL_ROWS: f32 = 14.0;
const NARROW_ROWS: f32 = 32.0;

pub(crate) fn detail_w(l: Look) -> f32 {
    l.row_h() * DETAIL_ROWS
}

pub(crate) fn stacked(l: Look, width: f32) -> bool {
    width < l.row_h() * NARROW_ROWS
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Model(model::Msg),
    Scrolled(Port),
    Purpose(text_editor::Action),
    Jump { repo: RepoId, branch: String },
    SkillMade { repo: RepoId, skill: SkillId },
}

impl From<model::Msg> for Msg {
    fn from(m: model::Msg) -> Self {
        Msg::Model(m)
    }
}

pub(crate) struct BoardView {
    pool: Pool,
    db: Option<PathBuf>,
    pub(crate) model: BoardModel,
    list: VirtualList,
    purpose: text_editor::Content,
    epoch: u64,
    git_path: std::ffi::OsString,
}

fn job<T: Send + 'static>(
    pool: &Pool,
    f: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(Option<T>) -> model::Msg + Send + 'static,
) -> Task<Msg> {
    pool.task(f, move |r| Msg::Model(done(r)))
}

fn died<T>() -> Result<T, String> {
    Err("the job died".into())
}

impl BoardView {
    pub(crate) fn new(pool: Pool, db: Option<PathBuf>) -> Self {
        Self {
            pool,
            db,
            model: BoardModel::default(),
            list: VirtualList::rows(LIST_ID),
            purpose: text_editor::Content::new(),
            epoch: 0,
            git_path: std::ffi::OsString::new(),
        }
    }

    #[must_use]
    pub(crate) fn with_git_path(mut self, path: std::ffi::OsString) -> Self {
        self.git_path = path;
        self
    }

    pub(crate) fn open(&mut self) -> Task<Msg> {
        let fx = self.model.start();
        self.run(fx)
    }

    pub(crate) fn on_bus(&mut self, event: &Event) -> Task<Msg> {
        match event {
            Event::TaskChanged(_) if self.model.started() => self.apply(model::Msg::Reload),
            _ => Task::none(),
        }
    }

    pub(crate) fn apply(&mut self, msg: model::Msg) -> Task<Msg> {
        let fx = self.model.update(msg);
        if self.model.draft_epoch() != self.epoch {
            self.epoch = self.model.draft_epoch();
            let text = self.model.draft.as_ref().map_or("", |d| d.text.as_str());
            self.purpose = text_editor::Content::with_text(text);
        }
        self.run(fx)
    }

    fn run(&self, fx: Vec<Effect>) -> Task<Msg> {
        Task::batch(fx.into_iter().map(|e| self.effect(e)))
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Model(m) => self.apply(m),
            Msg::Scrolled(v) => {
                self.list.scrolled(v);
                Task::none()
            }
            Msg::Purpose(action) => {
                let edit = action.is_edit();
                self.purpose.perform(action);
                if edit {
                    self.apply(model::Msg::PurposeEdited(self.purpose.text()))
                } else {
                    Task::none()
                }
            }
            Msg::Jump { .. } | Msg::SkillMade { .. } => Task::none(),
        }
    }

    pub(crate) fn perform(&mut self, action: BoardAction) -> Task<Msg> {
        let open = self.open();
        Task::batch([open, self.apply(model::Msg::Action(action))])
    }

    pub(crate) fn available(&self, action: BoardAction) -> bool {
        self.model.available(action)
    }

    pub(crate) fn takes_keys(&self) -> bool {
        self.model.menu.is_some()
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.list.follow(look);
    }

    fn effect(&self, e: Effect) -> Task<Msg> {
        let db = self.db.clone();
        let git_path = self.git_path.clone();
        match e {
            Effect::Load {
                generation,
                seq,
                expanded,
            } => job(
                &self.pool,
                move || jobs::load(db.as_deref(), &expanded),
                move |r| model::Msg::Loaded {
                    generation,
                    seq,
                    result: r.unwrap_or_else(died),
                },
            ),
            Effect::Fold {
                generation,
                seq,
                doc,
                expanded,
            } => {
                let laid = self.pool.run(move || model::layout(&doc, &expanded));
                Task::perform(laid, move |r| match r {
                    Some(l) => Msg::Model(model::Msg::Folded {
                        generation,
                        seq,
                        layout: std::sync::Arc::new(l),
                    }),
                    None => Msg::Model(model::Msg::Reload),
                })
            }
            Effect::SavePurpose { task, text } => {
                let sent = text.clone();
                job(
                    &self.pool,
                    move || jobs::save_purpose(db.as_deref(), task, &sent),
                    move |r| model::Msg::PurposeSaved {
                        task,
                        text,
                        result: r.unwrap_or_else(died),
                    },
                )
            }
            Effect::WriteStage { task, stage } => job(
                &self.pool,
                move || jobs::write_stage(db.as_deref(), task, stage).map(Box::new),
                move |r| model::Msg::StageWritten {
                    task,
                    stage,
                    result: r.unwrap_or_else(died),
                },
            ),
            Effect::PushStage { task, stage } => {
                let identifier = match &task.source {
                    TaskSource::Linear { identifier, .. } => identifier.clone(),
                    TaskSource::Local => String::new(),
                };
                job(
                    &self.pool,
                    move || jobs::push_stage(db.as_deref(), &task, stage),
                    move |r| model::Msg::StagePushed {
                        identifier,
                        stage,
                        result: r.unwrap_or_else(died),
                    },
                )
            }
            Effect::CreateTask { parent, title } => job(
                &self.pool,
                move || jobs::create_task(db.as_deref(), parent, &title),
                move |r| model::Msg::TaskCreated {
                    parent,
                    result: r.unwrap_or_else(died),
                },
            ),
            Effect::CreateWorkstream { task, repo, name } => job(
                &self.pool,
                move || {
                    let git = jobs::git_for(db.as_deref(), &git_path)?;
                    jobs::create_workstream(db.as_deref(), &git, task, repo, &name)
                },
                move |r| model::Msg::WorkstreamCreated {
                    task,
                    result: r.unwrap_or_else(died),
                },
            ),
            Effect::Pull => job(
                &self.pool,
                move || jobs::pull(db.as_deref()),
                |r| model::Msg::Pulled(r.unwrap_or_else(died)),
            ),
            Effect::Jump { repo, branch } => Task::done(Msg::Jump { repo, branch }),
            Effect::MakeSkill(ws) => job(
                &self.pool,
                move || jobs::make_skill(db.as_deref(), &git_path, ws),
                |r| model::Msg::SkillMade(r.unwrap_or_else(died)),
            ),
            Effect::ShowSkill { repo, skill } => Task::done(Msg::SkillMade { repo, skill }),
            Effect::Focus(id) => iced::widget::operation::focus(id),
        }
    }

    pub(crate) fn menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        let open = self.model.menu.as_ref()?;
        let at = menu::Placement::At(Point::new(open.at.0, open.at.1));
        let view = menu::view_plain(l, self.model.menu_items(), open.nav.clone(), at);
        Some(view.map(|m| Msg::Model(model::Msg::Menu(m))))
    }

    pub(crate) fn view(&self, l: Look) -> Element<'_, Msg> {
        let page = responsive(move |size| self.page(l, size.width));
        mouse_area(page)
            .on_press(Msg::Model(model::Msg::Blur))
            .into()
    }

    fn page(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let mut page = column![block::bar(l, self.toolbar(l))].spacing(block::GAP);
        let inner = block::room(l, width);
        if let Some(p) = &m.prompt {
            page = page.push(block::bar(l, self.prompt(l, p, inner)));
        }
        if let Some(n) = &m.notice {
            let (icon, tone) = if n.error {
                (Ui::Warning, theme::ERROR)
            } else {
                (Ui::Info, theme::TEXT_MUTED)
            };
            let dismiss = Some(Msg::Model(model::Msg::Dismiss));
            page = page.push(block::bar(
                l,
                notice(l, icon, tone, &n.text, inner, dismiss),
            ));
        }
        page.push(self.body(l, width)).height(Length::Fill).into()
    }

    fn toolbar(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let count = m.doc.get().map_or(0, |d| d.tasks.len());
        let act = |a| Some(Msg::Model(model::Msg::Action(a)));
        let sub = m
            .available(BoardAction::NewSubtask)
            .then_some(Msg::Model(model::Msg::Action(BoardAction::NewSubtask)));
        let sub_tip = if sub.is_some() {
            "New subtask"
        } else {
            "New subtask: select a task first"
        };
        let pull_tip = if m.pulling {
            "Pulling from Linear…"
        } else {
            "Pull from Linear"
        };
        let count = l
            .text(format!("{count} tasks"))
            .size(l.meta())
            .color(color(theme::TEXT_MUTED))
            .wrapping(Wrapping::None);
        let reload = Some(Msg::Model(model::Msg::Reload));
        let bar = row![
            container(count).width(Length::Fill).clip(true),
            tool_button(l, Ui::Plus, "New task".into(), act(BoardAction::NewTask)),
            tool_button(l, Ui::TreeStructure, sub_tip.into(), sub),
            tool_button(
                l,
                Ui::DownloadSimple,
                pull_tip.into(),
                act(BoardAction::Pull)
            ),
            tool_button(l, Ui::ArrowsClockwise, "Refresh".into(), reload),
        ]
        .align_y(Vertical::Center);
        container(bar).padding([0.0, PAD]).center_y(l.ctrl()).into()
    }

    fn prompt(&self, l: Look, p: &model::Prompt, width: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let under = p.parent.and_then(|id| m.doc.get()?.task(&id)).map_or_else(
            || "Title of the new task".to_owned(),
            |t| format!("Title of the subtask of {}", t.task.title),
        );
        let field = crate::kit::input::input_submit(
            l,
            model::PROMPT_ID,
            None,
            &under,
            &p.title,
            |t| Msg::Model(model::Msg::PromptEdited(t)),
            Some(Msg::Model(model::Msg::PromptSubmit)),
        );
        let hint = "Enter creates · Esc cancels";
        let mut line = row![field].spacing(GAP).align_y(Vertical::Center);
        if ui_width(hint, l.meta()) + GAP <= (width - 2.0 * PAD) / 2.0 {
            line = line.push(
                l.text(hint)
                    .size(l.meta())
                    .color(color(theme::TEXT_FAINT))
                    .wrapping(Wrapping::None),
            );
        }
        container(line).padding([NEAR, PAD]).into()
    }

    fn body(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let inner = block::room(l, width);
        if stacked(l, width) {
            return column![
                block::body(l, self.tree(l, inner)),
                block::body(l, self.detail(l, inner)),
            ]
            .spacing(block::GAP)
            .into();
        }
        let side = detail_w(l);
        let tree = block::split(l, width, side);
        row![
            block::body(l, self.tree(l, tree)),
            block::block(l, block::Level::Body, self.detail(l, block::room(l, side)))
                .width(side)
                .height(Length::Fill),
        ]
        .spacing(block::GAP)
        .into()
    }

    fn tree(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let m = &self.model;
        let (Some(doc), Some(laid)) = (m.doc.get(), m.layout.get()) else {
            return empty(l, "reading tasks…");
        };
        if laid.rows.is_empty() {
            return empty(
                l,
                "No tasks yet. Pull from Linear, or add one: palette, New local task.",
            );
        }
        let selected = m.selected.and_then(|s| laid.row_of(&s));
        let gutter = px(laid.lanes(), l.lane());
        let depths: Vec<usize> = laid.rows.iter().map(|r| r.depth).collect();
        let tree = Tree {
            l,
            laid,
            gutter,
            width: (width - gutter).max(0.0),
            selected,
            strong: strong_guide(&depths, selected),
        };
        let row_h = self.list.row_height();
        self.list.view(
            laid.rows.len(),
            |ix| {
                let r = &laid.rows[ix];
                let Some(t) = doc.task(&r.id) else {
                    return space().height(row_h).into();
                };
                tree.row(ix, r, t)
            },
            Msg::Scrolled,
        )
    }

    fn detail(&self, l: Look, width: f32) -> Element<'_, Msg> {
        let body = match self.model.selected_doc() {
            None => empty(l, "Select a task to see its detail."),
            Some(t) => crate::kit::scroll::vertical(self.detail_column(l, t, width))
                .height(Length::Fill)
                .into(),
        };
        container(body).width(width).height(Length::Fill).into()
    }

    fn detail_column<'a>(&'a self, l: Look, t: &'a TaskDoc, width: f32) -> Element<'a, Msg> {
        let m = &self.model;
        let room = content_room(width);
        let text_room = (width - 2.0 * PAD - SCROLLBAR).max(0.0);
        let title = l
            .text(t.task.title.as_str())
            .size(l.title())
            .font(iced::Font {
                weight: iced::font::Weight::Semibold,
                ..theme::ui_font()
            })
            .color(color(theme::TEXT_STRONG))
            .wrapping(Wrapping::WordOrGlyph);
        let mut meta = row![source_badge(l, &t.task.source)]
            .spacing(GAP)
            .align_y(Vertical::Center);
        if let TaskSource::Linear { url, .. } = &t.task.source {
            let left = text_room - source_width(l, &t.task.source) - GAP;
            let cut = elide_to(url, left, &|s: &str| ui_width(s, l.meta()));
            meta = meta.push(
                l.text(cut)
                    .size(l.meta())
                    .color(color(theme::TEXT_FAINT))
                    .wrapping(Wrapping::None),
            );
        }
        let mut col = column![
            container(title)
                .width(Length::Fill)
                .padding(iced::Padding::from([0.0, PAD]).top(PAD)),
            container(meta).padding([NEAR, PAD]),
            section_label(l, "Stage", None),
            self.ladder(l, t),
        ];
        if t.parts > 0 {
            col = col.push(muted(
                l,
                format!("rolls up from {} open workstreams and subtasks", t.parts),
            ));
        }
        if let Some(why) = &m.refusal {
            col = col.push(notice(
                l,
                Ui::Warning,
                theme::ERROR,
                why,
                width - SCROLLBAR,
                None,
            ));
        }
        let dirty = m.draft.as_ref().is_some_and(model::Draft::dirty);
        let unsaved = dirty.then(|| {
            l.text(crate::keymap::keys("unsaved · Ctrl+S"))
                .size(l.meta())
                .color(color(theme::TEXT_FAINT))
                .wrapping(Wrapping::None)
                .into()
        });
        let area = crate::kit::input::area(l, &self.purpose, "Why this task exists", PURPOSE_ROWS)
            .id(model::PURPOSE_ID)
            .on_action(Msg::Purpose)
            .key_binding(purpose_keys);
        col = col
            .push(section_label(l, "Purpose", unsaved))
            .push(container(crate::kit::card::card(l, area)).padding([0.0, PAD]))
            .push(section_label(l, "Tags", None));
        for tag in &t.task.tags {
            let cut = elide_to(tag, room, &|s: &str| ui_width(s, l.ui));
            col = col.push(list_row(
                l,
                l.text(cut).wrapping(Wrapping::None),
                RowState::Rest,
            ));
        }
        if t.task.tags.is_empty() {
            col = col.push(list_row(l, faint(l, "none"), RowState::Rest));
        }
        col = col
            .push(section_label(l, "Notes", None))
            .push(list_row(l, faint(l, "no notes yet"), RowState::Rest))
            .push(section_label(l, "Blocked by", None));
        col = self.blockers(l, t, room, col);
        col = col.push(section_label(l, "Workstreams", None));
        let generation = m.doc.generation();
        for c in &t.chips {
            col = col.push(workstream(l, c, room));
            if c.merged() {
                let press = (!m.making).then_some(Msg::Model(model::Msg::MakeSkill {
                    generation,
                    workstream: c.workstream.id,
                }));
                col = col.push(
                    container(crate::kit::button::secondary(l, "Make a skill…", press))
                        .padding([NEAR, PAD]),
                );
            }
        }
        if t.chips.is_empty() {
            col = col.push(list_row(l, faint(l, "none"), RowState::Rest));
        }
        let open = |p: Point| Msg::Model(model::Msg::OpenRepoMenu { at: (p.x, p.y) });
        col = col
            .push(container(secondary_at(l, "New workstream in repo…", open)).padding([NEAR, PAD]));
        if let Some(f) = &m.branch {
            col = col.push(self.branch_form(l, f));
        }
        col.padding(iced::Padding::ZERO.bottom(PAD)).into()
    }

    fn ladder<'a>(&'a self, l: Look, t: &'a TaskDoc) -> Element<'a, Msg> {
        let generation = self.model.doc.generation();
        let chips = STAGES.iter().map(|&s| {
            let press = match model::refusal(t, s) {
                Some(why) => Err(why),
                None => Ok(Msg::Model(model::Msg::SetStage { generation, to: s })),
            };
            choice_or(l, stage_word(s), s == t.stage, press)
        });
        container(row(chips).spacing(GAP).wrap().vertical_spacing(NEAR))
            .id(LADDER_ID)
            .width(Length::Fill)
            .padding([0.0, PAD])
            .into()
    }

    fn blockers<'a>(
        &'a self,
        l: Look,
        t: &'a TaskDoc,
        room: f32,
        mut col: iced::widget::Column<'a, Msg>,
    ) -> iced::widget::Column<'a, Msg> {
        if t.task.blocked_by.is_empty() {
            return col.push(list_row(l, faint(l, "nothing"), RowState::Rest));
        }
        let doc = self.model.doc.get();
        for b in &t.task.blocked_by {
            let Some(bt) = doc.and_then(|d| d.task(b)) else {
                col = col.push(list_row(l, faint(l, "a task that is gone"), RowState::Rest));
                continue;
            };
            let left = room - stage_tag_width(l, bt.stage) - GAP;
            let name = elide_to(&bt.task.title, left, &|s: &str| ui_width(s, l.ui));
            let line = row![
                stage_tag(l, bt.stage),
                l.text(name).wrapping(Wrapping::None)
            ]
            .spacing(GAP)
            .align_y(Vertical::Center);
            let press = Some(Msg::Model(model::Msg::Select(*b)));
            col = col.push(list_button(l, line, RowState::Rest, press));
        }
        col
    }

    fn branch_form<'a>(&'a self, l: Look, f: &'a model::BranchForm) -> Element<'a, Msg> {
        let create = (!self.model.creating).then_some(Msg::Model(model::Msg::CreateBranch));
        let name = crate::kit::input::field(l, "branch name", &f.name, |t| {
            Msg::Model(model::Msg::BranchEdited(t))
        })
        .id(model::BRANCH_ID)
        .on_submit(Msg::Model(model::Msg::CreateBranch));
        column![
            muted(
                l,
                format!("branch in {}, from its default branch", f.repo_name)
            ),
            container(name).padding([0.0, PAD]),
            container(
                row![
                    primary(l, "Create", create),
                    ghost(l, "Cancel", Some(Msg::Model(model::Msg::CancelBranch))),
                ]
                .spacing(GAP)
            )
            .padding([NEAR, PAD]),
        ]
        .into()
    }
}

fn workstream<'a>(l: Look, c: &model::Chip, room: f32) -> Element<'a, Msg> {
    let (state, tone) = c.mr().map_or(("no MR", theme::TEXT_MUTED), mr_look);
    let state_w = ui_width(state, l.meta());
    let left = room - l.icon() - GAP - state_w - GAP;
    let label = format!("{} · {}", c.repo_name, c.workstream.branch);
    let name = elide_to(&label, left, &|s: &str| ui_width(s, l.ui));
    let line = row![
        glyphs::view(Ui::GitBranch, l.icon()),
        l.text(name).wrapping(Wrapping::None),
        space().width(Length::Fill),
        l.text(state)
            .size(l.meta())
            .color(color(tone))
            .wrapping(Wrapping::None),
    ]
    .spacing(GAP)
    .align_y(Vertical::Center);
    list_button(l, line, RowState::Rest, Some(jump(c)))
}

fn purpose_keys(kp: KeyPress) -> Option<Binding<Msg>> {
    if !matches!(kp.status, iced::widget::text_editor::Status::Focused { .. }) {
        return None;
    }
    if kp.modifiers.command() && kp.key.to_latin(kp.physical_key) == Some('s') {
        return Some(Binding::Custom(Msg::Model(model::Msg::SavePurpose)));
    }
    Binding::from_key_press(kp)
}

fn faint<'a>(l: Look, s: &str) -> iced::widget::Text<'a> {
    l.text(s.to_owned())
        .color(color(theme::TEXT_FAINT))
        .wrapping(Wrapping::None)
}

fn muted<'a>(l: Look, s: String) -> Element<'a, Msg> {
    container(l.text(s).size(l.meta()).color(color(theme::TEXT_MUTED)))
        .width(Length::Fill)
        .padding([NEAR, PAD])
        .into()
}

fn empty<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    container(
        l.text(s.to_owned())
            .color(color(theme::TEXT_MUTED))
            .align_x(Horizontal::Center),
    )
    .padding(PAD)
    .center(Length::Fill)
    .into()
}

impl Host for BoardView {
    type Msg = Msg;
    const COVERS: bool = true;

    fn build(env: &Env) -> Self {
        Self::new(env.pool.clone(), env.db.clone()).with_git_path(env.wiring.launch.search_path())
    }

    fn look(&mut self, look: Look) {
        self.follow(look);
    }

    fn page(&self, look: Look) -> Element<'_, Msg> {
        self.view(look)
    }

    fn handle(&mut self, msg: Msg, _at: Roster<'_>) -> Step<Msg> {
        match msg {
            Msg::Jump { repo, branch } => Ask::Jump { repo, branch }.into(),
            Msg::SkillMade { repo, skill } => Ask::SkillMade { repo, skill }.into(),
            m => self.update(m).into(),
        }
    }

    fn opened(&mut self, _at: Roster<'_>, _who: &Profiled) -> Step<Msg> {
        self.open().into()
    }

    fn bus(&mut self, event: &Event) -> Step<Msg> {
        self.on_bus(event).into()
    }

    fn stage(&mut self, stage: Stage) -> Step<Msg> {
        if stage.was && !stage.now {
            return self.apply(model::Msg::Blur).into();
        }
        Step::none()
    }

    fn chord(&self, keys: &Keys<'_>) -> Option<Msg> {
        let key = menu_key(keys.chord)?;
        self.takes_keys()
            .then_some(Msg::Model(model::Msg::MenuKey(key)))
    }

    fn escape(&self) -> Option<Msg> {
        Some(Msg::Model(model::Msg::Escape))
    }

    fn layer(&self, look: Look) -> Option<Element<'_, Msg>> {
        self.menu_view(look)
    }
}

#[cfg(test)]
mod tests;
