use std::collections::HashSet;

use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::{Point, Rectangle, Renderer, Size, Theme, mouse};
use mono_git::graph::{Graph, Row, layout};
use mono_git::parse::log::Commit;

use super::model::short_id;
use crate::theme;
use crate::widgets::virtual_list::px;

pub(crate) const LANE_W: f32 = 9.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChipKind {
    Branch { head: bool },
    Remote,
    Tag,
    Head,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chip {
    pub text: String,
    pub kind: ChipKind,
    pub default: bool,
}

pub(crate) fn chips(refs: &[String], default: &str, remotes: &[String]) -> Vec<Chip> {
    let remote_of = |r: &str| {
        remotes
            .iter()
            .find(|name| {
                r.strip_prefix(name.as_str())
                    .is_some_and(|b| b.starts_with('/'))
            })
            .map(String::len)
    };
    refs.iter()
        .map(|r| {
            let (text, kind) = if let Some(t) = r.strip_prefix("tag: ") {
                (t, ChipKind::Tag)
            } else if let Some(b) = r.strip_prefix("HEAD -> ") {
                (b, ChipKind::Branch { head: true })
            } else if r == "HEAD" {
                (r.as_str(), ChipKind::Head)
            } else if remote_of(r).is_some() {
                (r.as_str(), ChipKind::Remote)
            } else {
                (r.as_str(), ChipKind::Branch { head: false })
            };
            let default = match kind {
                ChipKind::Branch { .. } => text == default,
                ChipKind::Remote => remote_of(text).is_some_and(|n| text[n + 1..] == *default),
                ChipKind::Tag | ChipKind::Head => false,
            };
            Chip {
                text: text.to_owned(),
                kind,
                default,
            }
        })
        .collect()
}

#[derive(Clone, Debug)]
pub(crate) struct LogDoc {
    pub commits: Vec<Commit>,
    pub graph: Graph,
    pub short: Vec<String>,
    pub refs: Vec<Vec<Chip>>,
    pub dates: Vec<String>,
    pub head: Option<usize>,
    pub scope: mono_git::read::RefScope,
    pub upstream_only: Vec<bool>,
    pub upstream_tag: Option<String>,
}

impl LogDoc {
    pub(crate) fn current_lane(&self) -> Option<usize> {
        self.graph.rows.get(self.head?).map(|r| r.lane)
    }

    pub(crate) fn row_of(&self, id: &str) -> Option<usize> {
        self.commits.iter().position(|c| c.id == id)
    }

    pub(crate) fn upstream_tag_of(&self, ix: usize) -> Option<&str> {
        let only = self.upstream_only.get(ix).copied().unwrap_or(false);
        self.upstream_tag.as_deref().filter(|_| only)
    }

    pub(crate) fn mark(&mut self, upstream: Option<&str>, marked: &HashSet<String>) {
        self.upstream_only = self
            .commits
            .iter()
            .map(|c| marked.contains(&c.id))
            .collect();
        self.upstream_tag = upstream.map(upstream_tag);
    }
}

pub(crate) fn upstream_tag(full: &str) -> String {
    let short = match full.strip_prefix("refs/remotes/") {
        Some(rest) => rest.split('/').next().unwrap_or(rest),
        None => full.strip_prefix("refs/heads/").unwrap_or(full),
    };
    format!("on {short}")
}

pub(crate) fn build(commits: Vec<Commit>, default: &str, remotes: &[String]) -> LogDoc {
    let graph = layout(&commits);
    let short = commits.iter().map(|c| short_id(&c.id)).collect();
    let refs = commits
        .iter()
        .map(|c| chips(&c.refs, default, remotes))
        .collect();
    let dates = commits
        .iter()
        .map(|c| super::diff::commit_date(c.time))
        .collect();
    let head = commits.iter().position(|c| {
        c.refs
            .iter()
            .any(|r| r == "HEAD" || r.starts_with("HEAD -> "))
    });
    LogDoc {
        commits,
        graph,
        short,
        refs,
        dates,
        head,
        scope: mono_git::read::RefScope::default(),
        upstream_only: Vec::new(),
        upstream_tag: None,
    }
}

pub(crate) fn lane_colour(lane: usize) -> u32 {
    theme::LANES[lane % theme::LANES.len()]
}

pub(crate) fn column_of(lane: usize, columns: usize) -> usize {
    lane.min(columns.max(1) - 1)
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to >= 1, a few hundred pixels"
)]
pub(crate) fn lanes_in(width: f32) -> usize {
    (width / LANE_W).floor().max(1.0) as usize
}

pub(crate) fn hidden_edges(row: &Row, shown: Option<&[usize]>) -> Vec<bool> {
    row.edges
        .iter()
        .map(|e| match (shown, e.parent_row) {
            (None, _) => false,
            (Some(rows), Some(p)) => rows.binary_search(&p).is_err(),
            (Some(_), None) => true,
        })
        .collect()
}

fn lane_paint(lane: usize, current: Option<usize>) -> iced::Color {
    let a = if current == Some(lane) {
        1.0
    } else {
        theme::LANE_DIM
    };
    theme::alpha(lane_colour(lane), a)
}

pub(crate) struct GraphCell<'a> {
    pub row: &'a Row,
    pub head: bool,
    pub current: Option<usize>,
    pub columns: usize,
    pub hidden: Vec<bool>,
    pub border: u32,
}

impl<M> canvas::Program<M> for GraphCell<'_> {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (row, current) = (self.row, self.current);
        let x = |lane: usize| px(column_of(lane, self.columns), LANE_W) + LANE_W / 2.0;
        let width = |lane: usize| if current == Some(lane) { 2.0 } else { 1.5 };
        let (top, mid, bottom) = (0.0, bounds.height / 2.0, bounds.height);
        let vertical = |frame: &mut Frame, lane: usize, from: f32, to: f32| {
            let w = width(lane);
            frame.fill_rectangle(
                Point::new(x(lane) - w / 2.0, from),
                Size::new(w, to - from),
                lane_paint(lane, current),
            );
        };
        for l in &row.through {
            vertical(&mut frame, l.lane, top, bottom);
        }
        if !row.tip {
            vertical(&mut frame, row.lane, top, mid);
        }
        for (ix, e) in row.edges.iter().enumerate() {
            if self.hidden.get(ix).copied().unwrap_or(false) {
                let paint = theme::color(self.border);
                let stroke = Stroke::default().with_width(1.0).with_color(paint);
                let end = Point::new(x(e.lane), bottom);
                frame.stroke(&Path::line(Point::new(x(row.lane), mid), end), stroke);
            } else if e.lane == row.lane {
                vertical(&mut frame, e.lane, mid, bottom);
            } else {
                let stroke = Stroke::default()
                    .with_width(width(e.lane))
                    .with_color(lane_paint(e.lane, current));
                frame.stroke(
                    &Path::line(Point::new(x(row.lane), mid), Point::new(x(e.lane), bottom)),
                    stroke,
                );
            }
        }
        let node = if self.head {
            theme::color(theme::COMMIT)
        } else {
            lane_paint(row.lane, current)
        };
        frame.fill(&Path::circle(Point::new(x(row.lane), mid), 3.5), node);
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mono_git::parse::log::parse_log;

    #[test]
    fn marked_rows_carry_the_upstream_remote_as_their_tag() {
        assert_eq!(upstream_tag("refs/remotes/origin/main"), "on origin");
        assert_eq!(upstream_tag("refs/remotes/up/team/main"), "on up");
        assert_eq!(upstream_tag("refs/heads/main"), "on main");
        let raw = include_bytes!("../../../../../tests/fixtures/git/log.txt");
        let mut d = build(parse_log(raw).unwrap(), "main", &[]);
        assert_eq!(d.upstream_tag_of(0), None, "unmarked by default");
        let marked = std::iter::once(d.commits[1].id.clone()).collect();
        d.mark(Some("refs/remotes/origin/main"), &marked);
        assert_eq!(d.upstream_tag_of(1), Some("on origin"));
        assert_eq!((d.upstream_tag_of(0), d.upstream_tag_of(99)), (None, None));
    }

    #[test]
    fn fixture_log_builds_with_head_and_refs() {
        let raw = include_bytes!("../../../../../tests/fixtures/git/log.txt");
        let commits = parse_log(raw).unwrap();
        let d = build(commits, "main", &["origin".into()]);
        assert_eq!(d.short.len(), 50);
        assert_eq!(d.short[0].len(), 7);
        assert_eq!(d.head, Some(0));
        assert_eq!(
            d.refs[0],
            [Chip {
                text: "main".into(),
                kind: ChipKind::Branch { head: true },
                default: true
            }]
        );
        assert_eq!(d.dates[0], "6 Sep 2026 11:00");
        assert_eq!(d.current_lane(), Some(d.graph.rows[0].lane));
        assert_eq!(d.row_of(&d.commits[3].id), Some(3));
        assert_eq!(d.row_of("nope"), None);
        let tags = d.refs.iter().flatten().filter(|c| c.kind == ChipKind::Tag);
        assert!(tags.count() > 0, "the fixture has tags");
    }

    #[test]
    fn decorations_become_chips() {
        let refs: Vec<String> = [
            "HEAD -> feat",
            "origin/main",
            "acme/fork/main",
            "feat/x",
            "main",
            "tag: v1.0",
            "HEAD",
        ]
        .iter()
        .map(ToString::to_string)
        .collect();
        let remotes = ["origin".to_owned(), "acme/fork".to_owned()];
        let got: Vec<(String, ChipKind, bool)> = chips(&refs, "main", &remotes)
            .into_iter()
            .map(|c| (c.text, c.kind, c.default))
            .collect();
        assert_eq!(
            got,
            [
                ("feat".into(), ChipKind::Branch { head: true }, false),
                ("origin/main".into(), ChipKind::Remote, true),
                ("acme/fork/main".into(), ChipKind::Remote, true),
                ("feat/x".into(), ChipKind::Branch { head: false }, false),
                ("main".into(), ChipKind::Branch { head: false }, true),
                ("v1.0".into(), ChipKind::Tag, false),
                ("HEAD".into(), ChipKind::Head, false),
            ]
        );
    }

    #[test]
    fn lanes_take_the_eight_hues_in_order_and_cap_their_columns() {
        for (lane, hue) in theme::LANES.iter().enumerate() {
            assert_eq!(lane_colour(lane), *hue);
        }
        assert_eq!(lane_colour(0), lane_colour(theme::LANES.len()));
        assert_eq!(column_of(3, 6), 3);
        assert_eq!(column_of(30, 6), 5);
        assert_eq!(column_of(3, 0), 0, "one column at least");
        assert_eq!(lanes_in(240.0), 26);
        assert_eq!(lanes_in(2.0), 1);
        assert!(lane_paint(2, Some(2)).a > lane_paint(1, Some(2)).a);
    }

    #[test]
    fn an_edge_to_a_row_the_filter_hides_is_marked() {
        let raw = include_bytes!("../../../../../tests/fixtures/git/log.txt");
        let d = build(parse_log(raw).unwrap(), "main", &[]);
        let merge = &d.graph.rows[2];
        assert_eq!(merge.edges.len(), 2);
        assert_eq!(hidden_edges(merge, None), [false, false]);
        let parents: Vec<usize> = merge.edges.iter().filter_map(|e| e.parent_row).collect();
        let mut shown = vec![2, parents[0]];
        shown.sort_unstable();
        assert_eq!(hidden_edges(merge, Some(&shown)), [false, true]);
        let last = d.graph.rows.last().unwrap();
        assert!(
            hidden_edges(last, Some(&[])).is_empty(),
            "a root has no edge"
        );
    }
}
