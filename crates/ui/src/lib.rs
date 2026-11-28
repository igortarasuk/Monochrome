mod app;
mod clipboard;
mod glass;
mod glyphs;
pub mod highlight;
mod hud;
mod icons;
mod keymap;
mod kit;
mod layout;
mod notify;
mod pages;
mod palette;
pub mod pdf;
mod pool;
mod refresher;
mod tabs;
pub mod theme;
mod views;
pub mod widgets;
mod wiring;

#[cfg(test)]
mod testing;

pub use app::run;
pub use wiring::AgentWiring;

pub mod repo {
    pub use crate::views::repo::{diff, jobs, model};
}
