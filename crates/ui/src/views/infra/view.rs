use iced::alignment::{Horizontal, Vertical};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, responsive, row, space};
use iced::{Element, Length};
use mono_core::domain::{InfraKind, ToolKind};

use super::model::{
    self, Field, Form, KINDS, NodeForm, Pane, TOOL_KINDS, ToolForm, kind_word, tool_word,
};
use super::{FILTER_ID, InfraView, Msg};
use crate::icons::ui::Ui;
use crate::kit::block;
use crate::kit::button::{ghost, primary, secondary, tool_button};
use crate::kit::chip::choice;
use crate::kit::input::input;
use crate::kit::notice::notice;
use crate::kit::row::{GAP, PAD, RowState, fit_meta, text_room, two_line_text};
use crate::kit::section::label_text;
use crate::kit::tabs::pill_tabs;
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;

const LIST_ROWS: f32 = 16.0;
const NARROW_ROWS: f32 = 34.0;
pub(crate) const CONFIRM: &str = "Delete? Press again";

pub(crate) fn list_w(l: Look) -> f32 {
    l.row_h() * LIST_ROWS
}

pub(crate) fn stacked(l: Look, width: f32) -> bool {
    width < l.row_h() * NARROW_ROWS
}

pub(crate) fn field_meta(f: Field) -> (&'static str, &'static str) {
    match f {
        Field::Name => ("infra-name", "Name"),
        Field::Location => ("infra-location", "Where it runs"),
        Field::Access => ("infra-access", "Access (a role, bastion or secret name)"),
        Field::Logs => ("infra-logs", "Where the logs are"),
        Field::Check => ("infra-check", "Check command"),
        Field::Notes => ("infra-notes", "Notes: how to diagnose it"),
        Field::Target => ("infra-target", "Command (absolute) or URL"),
        Field::Args => ("infra-args", "Arguments"),
        Field::Secrets => ("infra-secrets", "Secrets: VAR=vault-name, …"),
        Field::EnvNames => ("infra-env", "Deliver as env (vault names)"),
        Field::RpcReads => ("infra-rpc", "Read methods (*.get, …)"),
    }
}

pub(crate) fn secret_hint(k: ToolKind) -> &'static str {
    match k {
        ToolKind::McpStdio => {
            "A secret reaches the command only as env, which this session's commands \
             can read; list it under Deliver as env, or the tool refuses to start."
        }
        ToolKind::McpHttp => "Each secret is sent as a header named by VAR.",
        ToolKind::HttpApi => "Sessions call it through infra_call; writes ask you first.",
    }
}

pub(super) fn page(v: &InfraView, l: Look) -> Element<'_, Msg> {
    responsive(move |size| body(v, l, size.width)).into()
}

fn body(v: &InfraView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    let mut page = column![block::bar(l, toolbar(v, l))].spacing(block::GAP);
    let inner = block::room(l, width);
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
    let main: Element<'_, Msg> = if stacked(l, width) {
        column![
            block::body(l, list(v, l, inner)),
            block::body(l, detail(v, l)),
        ]
        .spacing(block::GAP)
        .into()
    } else {
        let side = list_w(l);
        row![
            block::block(l, block::Level::Body, list(v, l, block::room(l, side)))
                .width(side)
                .height(Length::Fill),
            block::body(l, detail(v, l)),
        ]
        .spacing(block::GAP)
        .into()
    };
    page.push(main).height(Length::Fill).into()
}

fn toolbar(v: &InfraView, l: Look) -> Element<'_, Msg> {
    let m = &v.model;
    let chips = m.projects().iter().map(|p| {
        let on = m.repo() == Some(p.id);
        choice(l, p.name.as_str(), on, Msg::Model(model::Msg::Pick(p.id)))
    });
    let panes = Pane::ALL.map(|p| {
        let press = Msg::Model(model::Msg::Pane(p));
        (p.label().to_owned(), m.pane == p, press)
    });
    let has = m.repo().is_some();
    let new = match m.pane {
        Pane::Nodes => secondary(
            l,
            "New node",
            has.then_some(Msg::Model(model::Msg::NewNode)),
        ),
        Pane::Tools | Pane::Access => secondary(
            l,
            "New tool",
            has.then_some(Msg::Model(model::Msg::NewTool)),
        ),
    };
    let mut tools = row![pill_tabs(l, panes)]
        .spacing(GAP)
        .align_y(Vertical::Center);
    if m.pane == Pane::Nodes {
        let filter = input(
            l,
            FILTER_ID,
            Some(Ui::MagnifyingGlass),
            "Filter nodes",
            &m.filter,
            |t| Msg::Model(model::Msg::Filter(t)),
        );
        tools = tools.push(container(filter).width(Length::Fill));
    } else {
        tools = tools.push(space().width(Length::Fill));
    }
    let refresh = Some(Msg::Model(model::Msg::Reload));
    tools = tools.push(new).push(tool_button(
        l,
        Ui::ArrowsClockwise,
        "Refresh".into(),
        refresh,
    ));
    let mut col = column![row(chips).spacing(GAP).wrap().vertical_spacing(GAP), tools];
    if m.pane == Pane::Nodes {
        let all = choice(
            l,
            "all",
            m.kind.is_none(),
            Msg::Model(model::Msg::KindFilter(None)),
        );
        let kinds = KINDS.map(|k| {
            let press = Msg::Model(model::Msg::KindFilter(Some(k)));
            choice(l, kind_word(k), m.kind == Some(k), press)
        });
        let line = std::iter::once(all).chain(kinds);
        col = col.push(row(line).spacing(GAP).wrap().vertical_spacing(GAP));
    }
    col.spacing(GAP).padding([GAP, PAD]).into()
}

fn line_row<'a>(
    l: Look,
    width: f32,
    title: &str,
    word: (&str, u32),
    parts: &[&str],
    state: RowState,
    press: Option<Msg>,
) -> Element<'a, Msg> {
    let room = text_room(width);
    let left = room - ui_width(word.0, l.meta()) - GAP;
    let title = elide_to(title, left, &|s: &str| ui_width(s, l.ui));
    let first = row![
        l.text(title).wrapping(Wrapping::None),
        space().width(Length::Fill),
        l.text(word.0.to_owned())
            .size(l.meta())
            .color(color(word.1))
            .wrapping(Wrapping::None),
    ]
    .spacing(GAP)
    .align_y(Vertical::Center)
    .into();
    two_line_text(l, first, fit_meta(l, parts, room), state, press)
}

fn state(on: bool) -> RowState {
    if on {
        RowState::Selected
    } else {
        RowState::Rest
    }
}

fn list(v: &InfraView, l: Look, width: f32) -> Element<'_, Msg> {
    let m = &v.model;
    if m.repo().is_none() {
        return empty(l, "No projects yet.");
    }
    let Some(doc) = m.doc.get() else {
        return empty(l, "reading the registry…");
    };
    let open_node = match &m.form {
        Some(Form::Node(f)) => f.id,
        _ => None,
    };
    let open_tool = match &m.form {
        Some(Form::Tool(f)) => f.id,
        _ => None,
    };
    match m.pane {
        Pane::Nodes => {
            let nodes = m.shown_nodes();
            if nodes.is_empty() {
                return empty(l, "No nodes. New node records a host, service or cluster.");
            }
            v.list.view(
                nodes.len(),
                |ix| {
                    let n = nodes[ix];
                    let shared = if n.repo.is_none() { "shared" } else { "" };
                    let parts: Vec<&str> = [n.location.as_str(), n.access.as_str(), shared]
                        .into_iter()
                        .filter(|p| !p.is_empty())
                        .collect();
                    let word = (kind_word(n.kind), theme::TEXT_MUTED);
                    let press = Some(Msg::Model(model::Msg::SelectNode(n.id)));
                    let on = open_node == Some(n.id);
                    line_row(l, width, &n.name, word, &parts, state(on), press)
                },
                Msg::Scrolled,
            )
        }
        Pane::Tools | Pane::Access => {
            if doc.tools.is_empty() {
                return empty(l, "No tools. New tool adds an MCP server or an HTTP API.");
            }
            let access = m.access_line();
            v.list.view(
                doc.tools.len(),
                |ix| {
                    let t = &doc.tools[ix];
                    let names: Vec<&str> = t.secrets.iter().map(|s| s.name.as_str()).collect();
                    let secrets = names.join(", ");
                    let parts: Vec<&str> = if m.pane == Pane::Access {
                        vec![access.as_str()]
                    } else {
                        [t.target.as_str(), secrets.as_str()]
                            .into_iter()
                            .filter(|p| !p.is_empty())
                            .collect()
                    };
                    let word = if t.enabled {
                        (tool_word(t.kind), theme::TEXT_MUTED)
                    } else {
                        ("off", theme::TEXT_FAINT)
                    };
                    let press = Some(Msg::Model(model::Msg::SelectTool(t.id)));
                    let on = open_tool == Some(t.id);
                    line_row(l, width, &t.name, word, &parts, state(on), press)
                },
                Msg::Scrolled,
            )
        }
    }
}

fn field<'a>(l: Look, f: Field, value: &str) -> Element<'a, Msg> {
    let (id, label) = field_meta(f);
    let edit = input(l, id, None, label, value, move |t| {
        Msg::Model(model::Msg::Edit(f, t))
    });
    column![label_text(l, label), edit].spacing(4).into()
}

fn detail(v: &InfraView, l: Look) -> Element<'_, Msg> {
    let m = &v.model;
    let Some(form) = &m.form else {
        let say = match m.pane {
            Pane::Nodes => "Select a node to edit it, or add one.",
            Pane::Tools => "Select a tool to edit it, or add one.",
            Pane::Access => "Tools reach every session of this project and its Monos.",
        };
        return empty(l, say);
    };
    let generation = m.doc.generation();
    let body = match form {
        Form::Node(f) => node_form(l, f),
        Form::Tool(f) => tool_form(l, f),
    };
    let known = match form {
        Form::Node(f) => f.id.is_some(),
        Form::Tool(f) => f.id.is_some(),
    };
    let save = (!m.busy).then_some(Msg::Model(model::Msg::Save(generation)));
    let del = (!m.busy && known).then_some(Msg::Model(model::Msg::Delete(generation)));
    let del_label = if m.confirm { CONFIRM } else { "Delete" };
    let actions = row![
        primary(l, "Save", save),
        ghost(l, del_label, del),
        ghost(l, "Cancel", Some(Msg::Model(model::Msg::Cancel))),
    ]
    .spacing(GAP);
    crate::kit::scroll::vertical(column![body, actions].spacing(GAP * 2.0).padding(PAD)).into()
}

fn node_form<'a>(l: Look, f: &NodeForm) -> Element<'a, Msg> {
    let title = if f.id.is_some() {
        f.name.as_str()
    } else {
        "New node"
    };
    let kinds = KINDS.map(|k: InfraKind| {
        choice(
            l,
            kind_word(k),
            f.kind == k,
            Msg::Model(model::Msg::NodeKind(k)),
        )
    });
    let scope = row![
        choice(
            l,
            "This project",
            !f.shared,
            Msg::Model(model::Msg::Shared(false))
        ),
        choice(l, "Shared", f.shared, Msg::Model(model::Msg::Shared(true))),
    ]
    .spacing(GAP);
    column![
        l.text(title.to_owned()).size(l.title()),
        row(kinds).spacing(GAP).wrap().vertical_spacing(GAP),
        scope,
        field(l, Field::Name, &f.name),
        field(l, Field::Location, &f.location),
        field(l, Field::Access, &f.access),
        field(l, Field::Logs, &f.logs),
        field(l, Field::Check, &f.check),
        field(l, Field::Notes, &f.notes),
    ]
    .spacing(GAP)
    .into()
}

fn tool_form<'a>(l: Look, f: &ToolForm) -> Element<'a, Msg> {
    let title = if f.id.is_some() {
        f.name.as_str()
    } else {
        "New tool"
    };
    let kinds = TOOL_KINDS.map(|k| {
        choice(
            l,
            tool_word(k),
            f.kind == k,
            Msg::Model(model::Msg::ToolKind(k)),
        )
    });
    let on = row![
        choice(l, "On", f.enabled, Msg::Model(model::Msg::Enabled(true))),
        choice(l, "Off", !f.enabled, Msg::Model(model::Msg::Enabled(false))),
    ]
    .spacing(GAP);
    let mut col = column![
        l.text(title.to_owned()).size(l.title()),
        row(kinds).spacing(GAP).wrap().vertical_spacing(GAP),
        on,
        field(l, Field::Name, &f.name),
        field(l, Field::Target, &f.target),
    ]
    .spacing(GAP);
    if f.kind == ToolKind::McpStdio {
        col = col.push(field(l, Field::Args, &f.args));
    }
    col = col.push(field(l, Field::Secrets, &f.secrets));
    if f.kind == ToolKind::McpStdio {
        col = col.push(field(l, Field::EnvNames, &f.env));
    }
    if f.kind == ToolKind::HttpApi {
        let rpc = row![
            choice(l, "Plain HTTP", !f.rpc, Msg::Model(model::Msg::Rpc(false))),
            choice(l, "JSON-RPC", f.rpc, Msg::Model(model::Msg::Rpc(true))),
        ]
        .spacing(GAP);
        col = col.push(rpc);
        if f.rpc {
            col = col.push(field(l, Field::RpcReads, &f.rpc_reads));
        }
    }
    col.push(faint(l, secret_hint(f.kind)))
        .push(faint(l, "Values stay in the vault; only names are stored."))
        .into()
}

fn faint<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    l.text(s.to_owned())
        .size(l.meta())
        .color(color(theme::TEXT_FAINT))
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
