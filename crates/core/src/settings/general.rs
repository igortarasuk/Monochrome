use serde::{Deserialize, Serialize};

use super::{Key, Result, Scope, Setting, Settings};

pub(super) const FONT_MIN: u16 = 8;
pub(super) const FONT_MAX: u16 = 32;
pub(super) const OPACITY_MIN: u16 = 30;
pub(super) const OPACITY_MAX: u16 = 100;
pub(super) const OPACITY_DEFAULT: u16 = 70;
pub(super) const THEMES: [&str; 4] = ["graphite", "soft_black", "stone", "black"];
pub(super) const CODE_COLOURS: [&str; 2] = ["muted", "vivid"];
pub(super) const TRAILING: [&str; 3] = ["keep", "ensure", "strip"];
pub(super) const DIFF_LAYOUTS: [&str; 2] = ["mirror", "stacked"];
pub(super) const SOFT_WRAPS: [&str; 2] = ["editor_width", "none"];
pub(super) const LOG_LEVELS: [&str; 4] = ["error", "warn", "info", "debug"];
pub(super) const FILE_ICON_SETS: [&str; 2] = ["material", "seti_grey"];

pub(super) const EDITOR: Key<String> = Key::new(Setting::Editor, String::new);
pub(super) const MORE_EDITORS: Key<Vec<String>> = Key::new(Setting::MoreEditors, Vec::new);
pub(super) const THEME: Key<Theme> = Key::new(Setting::Theme, Theme::default_theme);
pub(super) const CODE_COLOURS_KEY: Key<CodeColours> =
    Key::new(Setting::CodeColours, CodeColours::default);
pub(super) const GLASS: Key<bool> = Key::new(Setting::Glass, bool::default);
pub(super) const GLASS_OPACITY: Key<u16> = Key::new(Setting::GlassOpacity, default_opacity);
pub(super) const UI_FONT_SIZE: Key<u16> = Key::new(Setting::UiFontSize, default_ui_font);
pub(super) const MONO_FONT_SIZE: Key<u16> = Key::new(Setting::MonoFontSize, default_mono_font);
pub(super) const TRAILING_NEWLINE: Key<TrailingNewline> =
    Key::new(Setting::TrailingNewline, TrailingNewline::default);
pub(super) const INLINE_BLAME: Key<bool> = Key::new(Setting::InlineBlame, default_inline_blame);
pub(super) const DIFF_LAYOUT: Key<DiffLayout> = Key::new(Setting::DiffLayout, DiffLayout::default);
pub(super) const DIFF_WRAP: Key<bool> = Key::new(Setting::DiffWrap, default_diff_wrap);
pub(super) const SOFT_WRAP: Key<SoftWrap> = Key::new(Setting::SoftWrap, SoftWrap::default);
pub(super) const FILE_ICONS: Key<FileIcons> = Key::new(Setting::FileIcons, FileIcons::default);
pub(super) const MINIMAP: Key<bool> = Key::new(Setting::Minimap, default_minimap);
pub(super) const MOTION: Key<bool> = Key::new(Setting::Motion, default_motion);
pub(super) const TERMINAL_COPY: Key<bool> = Key::new(Setting::TerminalCopy, default_terminal_copy);
pub(super) const LOG_LEVEL: Key<LogLevel> = Key::new(Setting::LogLevel, LogLevel::default);

fn default_inline_blame() -> bool {
    true
}

fn default_minimap() -> bool {
    true
}

fn default_motion() -> bool {
    true
}

fn default_terminal_copy() -> bool {
    true
}

fn default_diff_wrap() -> bool {
    true
}

fn default_opacity() -> u16 {
    OPACITY_DEFAULT
}

fn default_ui_font() -> u16 {
    13
}

fn default_mono_font() -> u16 {
    14
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    Graphite,
    SoftBlack,
    #[serde(alias = "one", alias = "grey")]
    Stone,
    Black,
}

impl Theme {
    fn default_theme() -> Self {
        Theme::Graphite
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeColours {
    #[default]
    Muted,
    Vivid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrailingNewline {
    #[default]
    Keep,
    Ensure,
    Strip,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffLayout {
    #[default]
    Mirror,
    Stacked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoftWrap {
    #[default]
    EditorWidth,
    None,
}

impl SoftWrap {
    pub fn wraps(self) -> bool {
        self == SoftWrap::EditorWidth
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileIcons {
    #[default]
    Material,
    SetiGrey,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneralSettings {
    pub editor: String,
    pub theme: Theme,
    pub code_colours: CodeColours,
    pub glass: bool,
    pub glass_opacity: u16,
    pub ui_font_size: u16,
    pub mono_font_size: u16,
    pub trailing_newline: TrailingNewline,
    pub inline_blame: bool,
    pub diff_layout: DiffLayout,
    pub diff_wrap: bool,
    pub soft_wrap: SoftWrap,
    pub file_icons: FileIcons,
    pub minimap: bool,
    pub motion: bool,
    pub terminal_copy: bool,
}

impl GeneralSettings {
    pub fn load(settings: &Settings) -> Result<Self> {
        let g = Scope::Global;
        Ok(Self {
            editor: settings.get(&g, &EDITOR)?,
            theme: settings.get(&g, &THEME)?,
            code_colours: settings.get(&g, &CODE_COLOURS_KEY)?,
            glass: settings.get(&g, &GLASS)?,
            glass_opacity: settings.get(&g, &GLASS_OPACITY)?,
            ui_font_size: settings.get(&g, &UI_FONT_SIZE)?,
            mono_font_size: settings.get(&g, &MONO_FONT_SIZE)?,
            trailing_newline: settings.get(&g, &TRAILING_NEWLINE)?,
            inline_blame: settings.get(&g, &INLINE_BLAME)?,
            diff_layout: settings.get(&g, &DIFF_LAYOUT)?,
            diff_wrap: settings.get(&g, &DIFF_WRAP)?,
            soft_wrap: settings.get(&g, &SOFT_WRAP)?,
            file_icons: settings.get(&g, &FILE_ICONS)?,
            minimap: settings.get(&g, &MINIMAP)?,
            motion: settings.get(&g, &MOTION)?,
            terminal_copy: settings.get(&g, &TERMINAL_COPY)?,
        })
    }

    pub fn log_level(settings: &Settings) -> Result<LogLevel> {
        settings.get(&Scope::Global, &LOG_LEVEL)
    }

    pub fn editors(settings: &Settings) -> Result<Vec<String>> {
        let g = Scope::Global;
        let first = settings.get(&g, &EDITOR)?;
        let more = settings.get(&g, &MORE_EDITORS)?;
        let mut out: Vec<String> = Some(first.trim().to_owned())
            .filter(|e| !e.is_empty())
            .into_iter()
            .collect();
        out.extend(more.into_iter().filter(|e| !e.trim().is_empty()));
        Ok(out)
    }

    pub fn save(&self, settings: &Settings) -> Result<()> {
        let g = Scope::Global;
        settings.set(&g, &EDITOR, &self.editor)?;
        settings.set(&g, &THEME, &self.theme)?;
        settings.set(&g, &CODE_COLOURS_KEY, &self.code_colours)?;
        settings.set(&g, &GLASS, &self.glass)?;
        settings.set(&g, &GLASS_OPACITY, &self.glass_opacity)?;
        settings.set(&g, &UI_FONT_SIZE, &self.ui_font_size)?;
        settings.set(&g, &MONO_FONT_SIZE, &self.mono_font_size)?;
        settings.set(&g, &TRAILING_NEWLINE, &self.trailing_newline)?;
        settings.set(&g, &INLINE_BLAME, &self.inline_blame)?;
        settings.set(&g, &DIFF_LAYOUT, &self.diff_layout)?;
        settings.set(&g, &DIFF_WRAP, &self.diff_wrap)?;
        settings.set(&g, &SOFT_WRAP, &self.soft_wrap)?;
        settings.set(&g, &FILE_ICONS, &self.file_icons)?;
        settings.set(&g, &MINIMAP, &self.minimap)?;
        settings.set(&g, &MOTION, &self.motion)?;
        settings.set(&g, &TERMINAL_COPY, &self.terminal_copy)?;
        Ok(())
    }
}
