//! App state that lives in the settings table without being a setting: layout widths, the
//! embedding pair, the base refresh memo, the Linear label cache. They have no page, no default
//! and no scope rule of their own, so they are not a `Setting`; this is the one place that spells
//! their keys and touches their rows. Values are stored as the caller formats them.

use rusqlite::Connection;

use super::Scope;
use crate::store::{Result, settings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    WorkspaceWidth,
    RailWidth,
    ExplorerShowIgnored,
    WindowProfile,
    Splits,
    EmbedHost,
    EmbedModel,
    BaseRefreshMemo,
}

impl State {
    const fn key(self) -> &'static str {
        match self {
            State::WorkspaceWidth => "ui.workspace_width",
            State::RailWidth => "ui.rail_width",
            State::ExplorerShowIgnored => "ui.explorer_show_ignored",
            State::WindowProfile => "ui.window_profile",
            State::Splits => "ui.splits",
            State::EmbedHost => "memory.embed_host",
            State::EmbedModel => "memory.embed_model",
            State::BaseRefreshMemo => "base_refresh_memo",
        }
    }

    pub fn read(self, conn: &Connection, scope: &str) -> Result<Option<String>> {
        settings::get_text(conn, scope, self.key())
    }

    pub fn write(self, conn: &Connection, scope: &str, text: &str) -> Result<()> {
        settings::set_text(conn, scope, self.key(), text)
    }

    pub fn clear(self, conn: &Connection, scope: &str) -> Result<bool> {
        settings::delete(conn, scope, self.key())
    }

    pub fn read_global(self, conn: &Connection) -> Result<Option<String>> {
        self.read(conn, &Scope::Global.text())
    }

    pub fn write_global(self, conn: &Connection, text: &str) -> Result<()> {
        self.write(conn, &Scope::Global.text(), text)
    }

    pub fn clear_global(self, conn: &Connection) -> Result<bool> {
        self.clear(conn, &Scope::Global.text())
    }
}

/// The labels last seen on each Linear issue, one row per issue identifier.
pub mod issue_labels {
    use super::{Connection, Result, settings};

    const SCOPE: &str = "linear:labels";

    pub fn read(conn: &Connection, identifier: &str) -> Result<Option<String>> {
        settings::get_text(conn, SCOPE, identifier)
    }

    pub fn write(conn: &Connection, identifier: &str, text: &str) -> Result<()> {
        settings::set_text(conn, SCOPE, identifier, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    const OLD_KEYS: [(State, &str); 8] = [
        (State::WorkspaceWidth, "ui.workspace_width"),
        (State::RailWidth, "ui.rail_width"),
        (State::ExplorerShowIgnored, "ui.explorer_show_ignored"),
        (State::WindowProfile, "ui.window_profile"),
        (State::Splits, "ui.splits"),
        (State::EmbedHost, "memory.embed_host"),
        (State::EmbedModel, "memory.embed_model"),
        (State::BaseRefreshMemo, "base_refresh_memo"),
    ];

    #[test]
    fn a_row_written_under_the_old_key_reads_back_through_each_state() {
        let store = Store::open_in_memory().unwrap();
        let conn = store.conn();
        for (state, key) in OLD_KEYS {
            let text = format!("\"stored under {key}\"");
            settings::set_text(conn, "global", key, &text).unwrap();
            settings::set_text(conn, "repo-7", key, "7").unwrap();
            assert_eq!(state.read_global(conn).unwrap().as_deref(), Some(&*text));
            assert_eq!(state.read(conn, "repo-7").unwrap().as_deref(), Some("7"));
        }
    }

    #[test]
    fn a_state_writes_the_row_the_old_code_read_and_clears_it() {
        let store = Store::open_in_memory().unwrap();
        let conn = store.conn();
        for (state, key) in OLD_KEYS {
            state.write_global(conn, "1").unwrap();
            state.write(conn, "repo-7", "2").unwrap();
            assert_eq!(
                settings::get_text(conn, "global", key).unwrap().as_deref(),
                Some("1")
            );
            assert_eq!(
                settings::get_text(conn, "repo-7", key).unwrap().as_deref(),
                Some("2")
            );
            assert!(state.clear_global(conn).unwrap());
            assert!(!state.clear(conn, "global").unwrap());
            assert_eq!(
                settings::get_text(conn, "repo-7", key).unwrap().as_deref(),
                Some("2")
            );
        }
    }

    #[test]
    fn the_linear_label_cache_reads_and_writes_the_old_scope() {
        let store = Store::open_in_memory().unwrap();
        let conn = store.conn();
        settings::set_text(conn, "linear:labels", "ENG-15", "[\"a\"]").unwrap();
        assert_eq!(
            issue_labels::read(conn, "ENG-15").unwrap().as_deref(),
            Some("[\"a\"]")
        );
        issue_labels::write(conn, "ENG-16", "42").unwrap();
        assert_eq!(
            settings::get_text(conn, "linear:labels", "ENG-16")
                .unwrap()
                .as_deref(),
            Some("42")
        );
        assert_eq!(issue_labels::read(conn, "ENG-17").unwrap(), None);
    }
}
