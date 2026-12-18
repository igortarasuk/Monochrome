use std::sync::Arc;
use std::time::Instant;

use iced::widget::text_editor;
use mono_agents::session_checkout::Retired;
use mono_core::domain::SessionId;

use super::agent::{self, Answer, Out, Started};
use super::grid::{Cells, GridSnap};
use super::model::{self, Focus, TabId};
use super::{Shared, choice, clip_menu, guard, slash, term, transcript};
use crate::clipboard;
use crate::widgets::virtual_list::Port;
use mono_core::layout::splits::Axis;
use transcript::Laid;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refused {
    pub(super) tab: TabId,
    pub(super) text: String,
    pub(super) lines: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefusedAct {
    FirstLine,
    Run,
    Copy,
    Dismiss,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    NewShell,
    Lead,
    LeadClose,
    HideDock,
    ShellStarted(TabId, Result<Shared<term::Started>, String>),
    Frame(TabId, Arc<GridSnap>),
    FramesEnded(TabId),
    Key(TabId, Vec<u8>),
    Scroll(TabId, model::Scrolled),
    Resize(TabId, Cells),
    Copy(String),
    SendText(String),
    ShellPaste(TabId),
    ShellPasted(TabId, Option<String>),
    Refused(RefusedAct),
    PasteTimeout(TabId),
    SaveNote(TabId),
    NoteSaved(TabId, Result<String, String>),
    Focus(Focus),
    Blur(TabId),
    Select(TabId),
    MouseCapture(TabId),
    Close(TabId),
    Split(Axis),
    Unsplit,
    Zoom,
    AgentStarted(TabId, u64, Result<Shared<Started>, agent::Failed>, Instant),
    EnvAnswer(TabId, u64, Answer),
    Abandoned,
    Agent(TabId, u64, u64, Instant, Out),
    Permit(TabId, u64, String, bool),
    Answer(TabId, u64, String, String),
    Pick(TabId, String),
    Typed(TabId, String),
    GateNoticeClose,
    Toggle(TabId, usize),
    ToggleRun(TabId, usize),
    Laid(TabId, u64, Arc<Laid>),
    Gated(
        TabId,
        Vec<String>,
        Result<Vec<(String, Option<transcript::Gate>)>, String>,
        model::Lookup,
    ),
    Scrolled(TabId, Port),
    ToEnd(TabId),
    Composer(TabId, text_editor::Action),
    Send(TabId),
    Guarded(TabId, String, guard::Scanned),
    BranchChecked(TabId, Result<mono_agents::session_branch::Outcome, String>),
    GuardStore(TabId),
    GuardStored(TabId, Result<Vec<String>, String>),
    GuardMasked(TabId),
    GuardCancel(TabId),
    GuardLost(TabId),
    Stop(TabId),
    Interrupt(TabId),
    ForceSend(TabId),
    Escape(TabId),
    StopCommand(TabId, usize),
    CheckCommand(TabId, usize),
    CommandChecked(
        TabId,
        usize,
        Result<(u32, mono_agents::harness::watch::Verdict), String>,
    ),
    CommandStopped(TabId, Result<(), String>),
    Finished(Result<bool, String>),
    Learned(
        TabId,
        Result<Option<crate::views::memory::model::PassRow>, String>,
    ),
    UndoPass(TabId, usize),
    PassUndone(TabId, usize, Result<String, String>),
    Retired(SessionId, Result<Retired, String>),
    Review(TabId),
    SecondOpinion(TabId),
    OpenAudit(String),
    Knob(TabId, choice::Knob, (f32, f32)),
    Slash(TabId, slash::Act),
    Paste(TabId),
    Pasted(TabId, Result<Option<Box<clipboard::Pasted>>, String>),
    DictateDown(TabId),
    DictateUp(TabId),
    DictateTick(TabId),
    DictateStarted(TabId, Result<Shared<mono_agents::speech::Recorder>, String>),
    Dictated(TabId, Result<String, String>),
    PasteText(TabId, Option<String>),
    Unpaste(TabId),
    UnpasteOne(TabId, usize),
    ShotSend(TabId),
    Menu(crate::widgets::menu::Msg<choice::Pick>),
    ClipOpen(crate::widgets::clip::Open<clip_menu::Pick>),
    Clip(crate::widgets::menu::Msg<crate::widgets::clip::Act>),
    SelectAll(clip_menu::ClipOn),
    Cached(TabId, Option<Box<mono_agents::audit::CacheState>>),
    LeasesLost(Vec<(String, String)>),
    CacheResume(TabId),
    CacheFresh(TabId),
}
