#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Pane {
    Workspace,
    Detail,
    Rail,
}

impl Pane {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Pane::Workspace => "workspace",
            Pane::Detail => "detail",
            Pane::Rail => "project rail",
        }
    }
}

pub(crate) const PROJECTS_W: f32 = 180.0;
pub(crate) const RAIL_MIN: f32 = 140.0;
pub(crate) const RAIL_MAX: f32 = 320.0;
pub(crate) const WORKSPACE_W: f32 = 280.0;
pub(crate) const WORKSPACE_MIN: f32 = 240.0;
pub(crate) const WORKSPACE_MAX: f32 = 300.0;
const WIDTH_KEY: &str = "ui.workspace_width";
const RAIL_KEY: &str = "ui.rail_width";
const IGNORED_KEY: &str = "ui.explorer_show_ignored";
const WINDOW_PROFILE_KEY: &str = "ui.window_profile";
pub(crate) const DETAIL_W: f32 = 320.0;

pub(crate) fn elide_start(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_owned();
    }
    let keep: String = s.chars().skip(n - max.saturating_sub(1)).collect();
    format!("…{keep}")
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to >= 0, a handful of chars"
)]
pub(crate) fn chars_in(width: f32, size: f32) -> usize {
    (width / (size * 0.6).max(1.0)).max(0.0) as usize
}

pub(crate) fn elide_to(s: &str, room: f32, width: &dyn Fn(&str) -> f32) -> String {
    if width(s) <= room {
        return s.to_owned();
    }
    let chars: Vec<char> = s.chars().collect();
    let cut = |keep: usize| format!("{}…", chars[..keep].iter().collect::<String>());
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if width(&cut(mid)) <= room {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    cut(lo)
}

pub(crate) fn fit_row(
    labels: &[&str],
    room: f32,
    extra: f32,
    width: &dyn Fn(&str) -> f32,
) -> Vec<String> {
    let mut out: Vec<String> = labels.iter().map(|s| (*s).to_owned()).collect();
    let over = |out: &[String]| out.iter().map(|s| width(s) + extra).sum::<f32>() - room;
    let dots = width("…");
    for ix in (0..out.len()).rev() {
        let short = over(&out);
        if short <= 0.0 {
            break;
        }
        let room_for_label = (width(&out[ix]) - short).max(dots);
        out[ix] = elide_to(&out[ix], room_for_label, width);
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds {
    min: f32,
    max: f32,
    default: f32,
}

impl Bounds {
    pub(crate) const WORKSPACE: Bounds = Bounds {
        min: WORKSPACE_MIN,
        max: WORKSPACE_MAX,
        default: WORKSPACE_W,
    };

    pub(crate) const RAIL: Bounds = Bounds {
        min: RAIL_MIN,
        max: RAIL_MAX,
        default: PROJECTS_W,
    };

    pub(crate) fn clamp(self, w: f32) -> f32 {
        if w.is_nan() {
            self.default
        } else {
            w.clamp(self.min, self.max)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Splitter {
    bounds: Bounds,
    width: f32,
    dragging: bool,
    anchor: Option<(f32, f32)>,
}

impl Default for Splitter {
    fn default() -> Self {
        Self::new(Bounds::WORKSPACE)
    }
}

pub(crate) fn clamp_width(w: f32) -> f32 {
    Bounds::WORKSPACE.clamp(w)
}

impl Splitter {
    pub(crate) fn new(bounds: Bounds) -> Self {
        Self {
            bounds,
            width: bounds.default,
            dragging: false,
            anchor: None,
        }
    }

    pub(crate) fn rail() -> Self {
        Self::new(Bounds::RAIL)
    }

    pub(crate) fn width(self) -> f32 {
        self.width
    }

    pub(crate) fn dragging(self) -> bool {
        self.dragging
    }

    pub(crate) fn restore(&mut self, saved: f32) {
        if !self.dragging {
            self.width = self.bounds.clamp(saved);
        }
    }

    pub(crate) fn press(&mut self) {
        self.dragging = true;
        self.anchor = None;
    }

    #[allow(
        clippy::float_cmp,
        reason = "widths are clamped or copied, never computed"
    )]
    pub(crate) fn moved(&mut self, x: f32) -> bool {
        if !self.dragging {
            return false;
        }
        let Some((x0, w0)) = self.anchor else {
            self.anchor = Some((x, self.width));
            return false;
        };
        let width = self.bounds.clamp(w0 + (x - x0));
        let changed = width != self.width;
        self.width = width;
        changed
    }

    pub(crate) fn release(&mut self) -> Option<f32> {
        self.anchor = None;
        std::mem::take(&mut self.dragging).then_some(self.width)
    }
}

fn read_row(path: &std::path::Path, key: &str) -> Option<String> {
    let store = mono_core::store::Store::open(path).ok()?;
    mono_core::store::settings::get_text(store.conn(), "global", key).ok()?
}

fn read_bounded(path: &std::path::Path, key: &str, bounds: Bounds) -> Option<f32> {
    let w: f32 = read_row(path, key)?.trim().parse().ok()?;
    w.is_finite().then(|| bounds.clamp(w))
}

pub(crate) fn read_width(path: &std::path::Path) -> Option<f32> {
    read_bounded(path, WIDTH_KEY, Bounds::WORKSPACE)
}

pub(crate) fn read_rail_width(path: &std::path::Path) -> Option<f32> {
    read_bounded(path, RAIL_KEY, Bounds::RAIL)
}

pub(crate) fn read_show_ignored(path: &std::path::Path) -> Option<bool> {
    read_row(path, IGNORED_KEY)?.trim().parse().ok()
}

pub(crate) fn read_window_profile(path: &std::path::Path) -> Option<String> {
    let name: String = serde_json::from_str(&read_row(path, WINDOW_PROFILE_KEY)?).ok()?;
    (!name.trim().is_empty()).then_some(name)
}

pub(crate) type WriteGate = std::sync::Arc<std::sync::Mutex<u64>>;

/// The writes of one saved value: each takes the next number, and a writer that holds an older
/// number than the newest one that went through writes nothing.
#[derive(Default)]
pub(crate) struct Saved {
    seq: u64,
    gate: WriteGate,
}

impl Saved {
    pub(crate) fn next(&mut self) -> (u64, WriteGate) {
        self.seq += 1;
        (self.seq, self.gate.clone())
    }
}

fn write_row(
    path: &std::path::Path,
    key: &str,
    json: &str,
    seq: u64,
    gate: &WriteGate,
) -> Result<(), String> {
    let mut newest = gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if seq < *newest {
        return Ok(());
    }
    *newest = seq;
    let store = mono_core::store::Store::open(path).map_err(|e| format!("{e:#}"))?;
    mono_core::store::settings::set_text(store.conn(), "global", key, json)
        .map_err(|e| format!("{e:#}"))
}

pub(crate) fn write_width(
    path: &std::path::Path,
    width: f32,
    seq: u64,
    gate: &WriteGate,
) -> Result<(), String> {
    write_row(path, WIDTH_KEY, &clamp_width(width).to_string(), seq, gate)
}

pub(crate) fn write_rail_width(
    path: &std::path::Path,
    width: f32,
    seq: u64,
    gate: &WriteGate,
) -> Result<(), String> {
    let w = Bounds::RAIL.clamp(width);
    write_row(path, RAIL_KEY, &w.to_string(), seq, gate)
}

pub(crate) fn write_show_ignored(
    path: &std::path::Path,
    show: bool,
    seq: u64,
    gate: &WriteGate,
) -> Result<(), String> {
    write_row(path, IGNORED_KEY, &show.to_string(), seq, gate)
}

pub(crate) fn write_window_profile(
    path: &std::path::Path,
    name: &str,
    seq: u64,
    gate: &WriteGate,
) -> Result<(), String> {
    let json = serde_json::to_string(name).map_err(|e| e.to_string())?;
    write_row(path, WINDOW_PROFILE_KEY, &json, seq, gate)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Panes {
    workspace: bool,
    detail: bool,
    rail: bool,
}

impl Default for Panes {
    fn default() -> Self {
        Self {
            workspace: true,
            detail: false,
            rail: true,
        }
    }
}

impl Panes {
    pub(crate) fn is_open(self, pane: Pane) -> bool {
        match pane {
            Pane::Workspace => self.workspace,
            Pane::Detail => self.detail,
            Pane::Rail => self.rail,
        }
    }

    pub(crate) fn toggle(&mut self, pane: Pane) {
        match pane {
            Pane::Workspace => self.workspace = !self.workspace,
            Pane::Detail => self.detail = !self.detail,
            Pane::Rail => self.rail = !self.rail,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_elided_to_fit() {
        assert_eq!(elide_start("crates/core/src/events.rs", 10), "…events.rs");
        assert_eq!(elide_start("a.rs", 10), "a.rs");
        assert_eq!(chars_in(60.0, 10.0), 10);
        assert_eq!(chars_in(-5.0, 10.0), 0);
    }

    #[test]
    fn panes_start_open_but_detail_and_toggle_independently() {
        let mut panes = Panes::default();
        assert!(panes.is_open(Pane::Workspace) && panes.is_open(Pane::Rail));
        assert!(!panes.is_open(Pane::Detail), "empty until its facts exist");
        for pane in [Pane::Workspace, Pane::Detail, Pane::Rail] {
            assert!(!pane.name().is_empty());
        }
        panes.toggle(Pane::Workspace);
        assert!(!panes.is_open(Pane::Workspace));
        assert!(!panes.is_open(Pane::Detail) && panes.is_open(Pane::Rail));
        panes.toggle(Pane::Workspace);
        assert_eq!(panes, Panes::default());
    }

    fn eight(s: &str) -> f32 {
        f32::from(u16::try_from(s.chars().count()).unwrap()) * 8.0
    }

    #[test]
    fn a_label_is_cut_at_its_end_with_an_ellipsis_to_fit() {
        assert_eq!(elide_to("Explorer", 64.0, &eight), "Explorer");
        assert_eq!(elide_to("Explorer", 63.0, &eight), "Explor…");
        assert_eq!(elide_to("Explorer", 40.0, &eight), "Expl…");
        assert_eq!(elide_to("Explorer", 8.0, &eight), "…");
        assert_eq!(elide_to("Explorer", 0.0, &eight), "…", "never empty");
        assert_eq!(elide_to("", 0.0, &eight), "");
        assert_eq!(elide_to("Ðřýŵíť, šŵíťé", 56.0, &eight), "Ðřýŵíť…");
    }

    #[test]
    fn a_row_gives_up_its_last_label_first() {
        let labels = ["Sessions", "Explorer", "Changes"];
        let fit = |room| fit_row(&labels, room, 16.0, &eight);
        let all = 3.0 * 16.0 + 23.0 * 8.0;
        assert_eq!(fit(all), ["Sessions", "Explorer", "Changes"]);
        assert_eq!(fit(all - 8.0), ["Sessions", "Explorer", "Chang…"]);
        assert_eq!(fit(all - 8.0 * 6.0), ["Sessions", "Explorer", "…"]);
        assert_eq!(fit(all - 8.0 * 7.0), ["Sessions", "Explor…", "…"]);
        assert_eq!(fit(10.0), ["…", "…", "…"], "nothing fits: dots only");
    }

    #[allow(
        clippy::float_cmp,
        reason = "pixel values are clamped or copied, never computed"
    )]
    #[test]
    fn the_rail_has_its_own_range_default_and_row() {
        let mut s = Splitter::rail();
        assert_eq!(s.width(), PROJECTS_W);
        s.press();
        assert!(!s.moved(300.0));
        assert!(s.moved(1000.0));
        assert_eq!(s.width(), RAIL_MAX);
        assert!(s.moved(0.0));
        assert_eq!(s.width(), RAIL_MIN);
        assert_eq!(s.release(), Some(RAIL_MIN));
        s.restore(5000.0);
        assert_eq!(s.width(), RAIL_MAX);
        s.restore(f32::NAN);
        assert_eq!(s.width(), PROJECTS_W);
        assert_eq!(Bounds::RAIL.clamp(f32::NAN), PROJECTS_W);
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("m.db");
        let gate = WriteGate::default();
        assert_eq!(read_rail_width(&db), None);
        write_rail_width(&db, 200.0, 1, &gate).unwrap();
        assert_eq!(read_rail_width(&db), Some(200.0));
        assert_eq!(read_width(&db), None, "its own row, not the workspace's");
        write_rail_width(&db, 9999.0, 2, &gate).unwrap();
        assert_eq!(read_rail_width(&db), Some(RAIL_MAX));
        write_rail_width(&db, 200.0, 1, &gate).unwrap();
        assert_eq!(read_rail_width(&db), Some(RAIL_MAX), "older write dropped");
        let store = mono_core::store::Store::open(&db).unwrap();
        mono_core::store::settings::set_text(store.conn(), "global", RAIL_KEY, "\"wide\"").unwrap();
        assert_eq!(read_rail_width(&db), None);
    }

    #[test]
    fn the_window_profile_is_kept_in_its_own_row() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("m.db");
        let gate = WriteGate::default();
        assert_eq!(read_window_profile(&db), None);
        write_window_profile(&db, "Personal", 1, &gate).unwrap();
        assert_eq!(read_window_profile(&db).as_deref(), Some("Personal"));
        write_window_profile(&db, "Work", 3, &gate).unwrap();
        write_window_profile(&db, "Personal", 2, &gate).unwrap();
        assert_eq!(
            read_window_profile(&db).as_deref(),
            Some("Work"),
            "older write dropped"
        );
        assert_eq!(read_rail_width(&db), None, "its own row");
    }

    #[test]
    fn a_layout_row_that_cannot_be_stored_says_why() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("file");
        crate::testing::put(&file, "x");
        let gate = WriteGate::default();
        let err = write_rail_width(&file.join("m.db"), 200.0, 1, &gate).unwrap_err();
        assert!(err.contains("create"), "{err}");
        let db = d.path().join("m.db");
        std::fs::create_dir(&db).unwrap();
        assert!(write_width(&db, 300.0, 2, &gate).is_err());
        let ok = d.path().join("ok.db");
        write_rail_width(&ok, 200.0, 3, &gate).unwrap();
        let store = mono_core::store::Store::open(&ok).unwrap();
        store.conn().execute_batch("DROP TABLE setting").unwrap();
        drop(store);
        assert!(write_rail_width(&ok, 210.0, 4, &gate).is_err());
    }

    #[test]
    fn the_rail_pane_toggles_apart_from_the_others() {
        let mut panes = Panes::default();
        assert!(panes.is_open(Pane::Rail));
        panes.toggle(Pane::Rail);
        assert!(!panes.is_open(Pane::Rail));
        assert!(panes.is_open(Pane::Workspace) && !panes.is_open(Pane::Detail));
        assert_eq!(Pane::Rail.name(), "project rail");
        panes.toggle(Pane::Rail);
        assert_eq!(panes, Panes::default());
    }

    #[allow(
        clippy::float_cmp,
        reason = "pixel values are clamped or copied, never computed"
    )]
    #[test]
    fn the_width_is_clamped_to_the_spec_range() {
        for (w, want) in [
            (100.0, WORKSPACE_MIN),
            (240.0, 240.0),
            (271.5, 271.5),
            (300.0, 300.0),
            (900.0, WORKSPACE_MAX),
            (f32::NAN, WORKSPACE_W),
            (f32::INFINITY, WORKSPACE_MAX),
        ] {
            assert_eq!(clamp_width(w), want, "{w}");
        }
        assert!((WORKSPACE_MIN..=WORKSPACE_MAX).contains(&WORKSPACE_W));
    }

    #[allow(
        clippy::float_cmp,
        reason = "pixel values are clamped or copied, never computed"
    )]
    #[test]
    fn a_drag_moves_the_width_by_the_cursor_travel_and_the_release_reports_it_once() {
        let mut s = Splitter::default();
        assert_eq!(s.width(), WORKSPACE_W);
        assert!(!s.moved(500.0), "no drag, no change");
        assert_eq!(s.release(), None);
        s.press();
        assert!(s.dragging());
        assert!(!s.moved(PROJECTS_W + WORKSPACE_W + 3.0));
        assert_eq!(s.width(), WORKSPACE_W);
        assert!(s.moved(PROJECTS_W + WORKSPACE_W - 7.0), "10 px left");
        assert_eq!(s.width(), WORKSPACE_W - 10.0);
        assert!(!s.moved(PROJECTS_W + WORKSPACE_W - 7.0), "same place");
        assert!(s.moved(PROJECTS_W + 1000.0));
        assert_eq!(s.width(), WORKSPACE_MAX);
        assert!(s.moved(0.0));
        assert_eq!(s.width(), WORKSPACE_MIN);
        assert_eq!(s.release(), Some(WORKSPACE_MIN));
        assert!(!s.dragging());
        assert_eq!(s.release(), None, "once");
        s.press();
        assert!(!s.moved(100.0));
        assert!(s.moved(110.0));
        assert_eq!(s.width(), WORKSPACE_MIN + 10.0);
    }

    #[allow(
        clippy::float_cmp,
        reason = "pixel values are clamped or copied, never computed"
    )]
    #[test]
    fn a_stored_width_is_taken_clamped_and_never_during_a_drag() {
        let mut s = Splitter::default();
        s.restore(260.0);
        assert_eq!(s.width(), 260.0);
        s.restore(5000.0);
        assert_eq!(s.width(), WORKSPACE_MAX);
        s.press();
        s.restore(250.0);
        assert_eq!(s.width(), WORKSPACE_MAX, "the drag wins");
    }

    #[test]
    fn an_older_write_arriving_late_is_dropped() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("m.db");
        let gate = WriteGate::default();
        write_width(&db, 290.0, 2, &gate).unwrap();
        write_width(&db, 250.0, 1, &gate).unwrap();
        assert_eq!(read_width(&db), Some(290.0));
        write_width(&db, 260.0, 3, &gate).unwrap();
        assert_eq!(read_width(&db), Some(260.0));
    }

    #[test]
    fn show_ignored_round_trips_and_a_damaged_row_reads_as_nothing() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("m.db");
        let gate = WriteGate::default();
        assert_eq!(read_show_ignored(&db), None);
        write_show_ignored(&db, false, 1, &gate).unwrap();
        assert_eq!(read_show_ignored(&db), Some(false));
        write_show_ignored(&db, true, 2, &gate).unwrap();
        write_show_ignored(&db, false, 1, &gate).unwrap();
        assert_eq!(
            read_show_ignored(&db),
            Some(true),
            "the older write is dropped"
        );
        let store = mono_core::store::Store::open(&db).unwrap();
        mono_core::store::settings::set_text(store.conn(), "global", IGNORED_KEY, "\"yes\"")
            .unwrap();
        assert_eq!(read_show_ignored(&db), None);
    }

    #[test]
    fn the_width_round_trips_through_the_settings_store() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("m.db");
        assert_eq!(read_width(&db), None, "nothing stored");
        let gate = WriteGate::default();
        write_width(&db, 265.0, 1, &gate).unwrap();
        assert_eq!(read_width(&db), Some(265.0));
        write_width(&db, 9999.0, 2, &gate).unwrap();
        assert_eq!(read_width(&db), Some(WORKSPACE_MAX));
        let store = mono_core::store::Store::open(&db).unwrap();
        for bad in ["\"wide\"", "null", "1e999"] {
            mono_core::store::settings::set_text(store.conn(), "global", WIDTH_KEY, bad).unwrap();
            assert_eq!(read_width(&db), None, "{bad}");
        }
        assert!(
            write_width(d.path(), 250.0, 3, &gate).is_err(),
            "not a database"
        );
        assert_eq!(read_width(d.path()), None);
    }
}
