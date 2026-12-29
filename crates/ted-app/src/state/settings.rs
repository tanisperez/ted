//! Application settings, persisted to `<OS config dir>/ted/settings.toml` and applied live: there
//! is no explicit "Save" action, every change made through the Settings view writes the file at
//! once.
//!
//! Only what 0.1.0 needs: language, theme, fonts, the editor's gutter and indentation, the save
//! cleanup, the explorer's exclude patterns, the highlighting limit and the log level. Each
//! feature adds its own settings as it lands.

use std::fs;
use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use rust_i18n::t;
use serde::Serialize;
use telaio_ui::translucency::round_opacity;
use telaio_ui::{ColorTheme, Translucency};

use super::config::config_dir;
use super::features::{Features, defaults_before, say_defaults};
use super::keymap::Keymap;
use super::languages::Languages;
use super::locale::LanguageChoice;
use super::plugin_settings::PluginSettings;
use super::whats_new::LastSeen;
use ted_markdown::MarkdownView;

pub use telaio_app::logging::LogLevel;

/// The path, relative to the config directory ([`config_dir`]), of the settings file.
const SETTINGS_FILE: &str = "settings.toml";

/// Step of the UI font size stepper, in points.
pub const UI_FONT_SIZE_STEP: f32 = 1.0;
/// Step of the editor font size stepper, in points.
pub const MONO_FONT_SIZE_STEP: f32 = 0.5;

/// The categories of the Settings modal, in the order of its left column. Languages joins them
/// with its feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsCategory {
    #[default]
    Appearance,
    Editor,
    /// The keymap (#219).
    Keyboard,
    /// What each language changes of Editor (#84).
    Languages,
    Files,
    /// The features of ted and the external plugins.
    Plugins,
    Git,
    About,
}

impl SettingsCategory {
    /// In the order of the left column, the same rule as Postino's (#208): how it looks
    /// (Appearance, Editor), its keys (Keyboard), what is ted's own (Files, Languages), Git, Plugins and About.
    pub const ALL: [SettingsCategory; 8] = [
        SettingsCategory::Appearance,
        SettingsCategory::Editor,
        SettingsCategory::Keyboard,
        SettingsCategory::Files,
        SettingsCategory::Languages,
        SettingsCategory::Git,
        SettingsCategory::Plugins,
        SettingsCategory::About,
    ];

    /// The title in the left column and in the header.
    pub fn label(self) -> String {
        match self {
            SettingsCategory::Appearance => t!("settings.category.appearance"),
            SettingsCategory::Editor => t!("settings.category.editor"),
            SettingsCategory::Keyboard => t!("settings.category.keyboard"),
            SettingsCategory::Languages => t!("settings.category.languages"),
            SettingsCategory::Files => t!("settings.category.files"),
            SettingsCategory::Plugins => t!("settings.category.plugins"),
            SettingsCategory::Git => t!("settings.category.git"),
            SettingsCategory::About => t!("settings.category.about"),
        }
        .into_owned()
    }
}

/// The explorer's exclude patterns as typed in Settings: comma separated, trimmed, the empty ones
/// left out.
pub fn parse_excludes(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .map(String::from)
        .collect()
}

/// The tab sizes Settings offers. `settings.toml` accepts any size from 1 to 16.
pub const TAB_SIZES: [usize; 3] = [2, 4, 8];

/// The columns the right margin line can be at, 0 for none (#116).
pub const RULERS: [usize; 4] = [0, 80, 100, 120];

/// Valid range of [`Settings::ui_font_size`], in points.
pub const UI_FONT_SIZE_RANGE: RangeInclusive<f32> = 11.0..=16.0;

/// Valid range of [`Settings::mono_font_size`], in points.
pub const MONO_FONT_SIZE_RANGE: RangeInclusive<f32> = 10.0..=18.0;

/// Which theme mode the app follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    /// Follow the OS light/dark setting.
    #[default]
    System,
    /// Always use the light theme.
    Light,
    /// Always use the dark theme.
    Dark,
}

impl From<ThemeChoice> for telaio_ui::ThemeChoice {
    fn from(choice: ThemeChoice) -> Self {
        match choice {
            ThemeChoice::System => telaio_ui::ThemeChoice::System,
            ThemeChoice::Light => telaio_ui::ThemeChoice::Light,
            ThemeChoice::Dark => telaio_ui::ThemeChoice::Dark,
        }
    }
}

impl ThemeChoice {
    /// Parses a theme name as read from the settings file, case-insensitive. Returns `None` for
    /// anything else, so the caller can fall back to the default.
    fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "system" => Some(ThemeChoice::System),
            "light" => Some(ThemeChoice::Light),
            "dark" => Some(ThemeChoice::Dark),
            _ => None,
        }
    }
}

/// Writes a color theme as its key (`blue_moon`, `indigo`, `graphite`).
fn serialize_color_theme<S: serde::Serializer>(
    theme: &ColorTheme,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(theme.key())
}

/// The color of the occurrences of the selected word (#133), chosen in Settings, "Editor": one
/// of four presets, each with a light and a dark value that follow the theme mode, or a color of
/// the user's (`#rrggbb`), the same in both modes. Stored in `settings.toml` as
/// `occurrences_color = "theme" | "amber" | "teal" | "pink" | "#rrggbb"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OccurrencesColor {
    /// The accent of the color theme (#200), so it always goes with the code. `indigo`, the
    /// default before 1.6.0, reads as this one.
    #[default]
    Theme,
    Amber,
    Teal,
    Pink,
    /// `0xRRGGBB`.
    Custom(u32),
}

impl OccurrencesColor {
    /// The presets, in the order of the swatches.
    pub const PRESETS: [OccurrencesColor; 4] = [
        OccurrencesColor::Theme,
        OccurrencesColor::Amber,
        OccurrencesColor::Teal,
        OccurrencesColor::Pink,
    ];

    /// Parses a preset name, case-insensitive, or a `#rrggbb` color (the `#` is optional).
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        match text.to_ascii_lowercase().as_str() {
            "theme" | "indigo" => return Some(OccurrencesColor::Theme),
            "amber" => return Some(OccurrencesColor::Amber),
            "teal" => return Some(OccurrencesColor::Teal),
            "pink" => return Some(OccurrencesColor::Pink),
            _ => {}
        }
        let hex = text.strip_prefix('#').unwrap_or(text);
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16)
            .ok()
            .map(OccurrencesColor::Custom)
    }

    /// The name stored in the file: the preset's, or `#rrggbb`.
    pub fn name(self) -> String {
        match self {
            OccurrencesColor::Theme => "theme".to_string(),
            OccurrencesColor::Amber => "amber".to_string(),
            OccurrencesColor::Teal => "teal".to_string(),
            OccurrencesColor::Pink => "pink".to_string(),
            OccurrencesColor::Custom(rgb) => format!("#{rgb:06x}"),
        }
    }

    /// The light and dark values, as `0xRRGGBB`, with `theme` the color theme: strong enough to
    /// stand out on `bg`, the light one darker, the dark one lighter.
    pub fn rgb(self, theme: ColorTheme) -> (u32, u32) {
        let accent = |dark| {
            let tokens = theme.tokens(dark);
            u32::from_str_radix(tokens.accent_text.trim_start_matches('#'), 16).unwrap_or(0x808080)
        };
        match self {
            OccurrencesColor::Theme => (accent(false), accent(true)),
            OccurrencesColor::Amber => (0xb45309, 0xf59e0b),
            OccurrencesColor::Teal => (0x0f766e, 0x2dd4bf),
            OccurrencesColor::Pink => (0xbe185d, 0xf472b6),
            OccurrencesColor::Custom(rgb) => (rgb, rgb),
        }
    }
}

impl Serialize for OccurrencesColor {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.name())
    }
}

/// The shape of the editor's cursor (#195), stored in `settings.toml` as
/// `cursor_shape = "bar" | "block" | "underline"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorShapeChoice {
    #[default]
    Bar,
    Block,
    Underline,
}

impl CursorShapeChoice {
    /// Every shape, in the order the Settings view lists them.
    pub const ALL: [CursorShapeChoice; 3] = [
        CursorShapeChoice::Bar,
        CursorShapeChoice::Block,
        CursorShapeChoice::Underline,
    ];

    fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "bar" => Some(CursorShapeChoice::Bar),
            "block" => Some(CursorShapeChoice::Block),
            "underline" => Some(CursorShapeChoice::Underline),
            _ => None,
        }
    }

    /// The label shown in the Settings view.
    pub fn label(self) -> String {
        match self {
            CursorShapeChoice::Bar => t!("settings.text.cursor_bar"),
            CursorShapeChoice::Block => t!("settings.text.cursor_block"),
            CursorShapeChoice::Underline => t!("settings.text.cursor_underline"),
        }
        .into_owned()
    }
}

/// The height of a line of the editor (#208), stored in `settings.toml` as
/// `line_height = "compact" | "normal" | "relaxed"`: telaio's `LineHeight`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LineHeightChoice {
    Compact,
    #[default]
    Normal,
    Relaxed,
}

impl LineHeightChoice {
    /// Every choice, in the order the Settings view lists them.
    pub const ALL: [LineHeightChoice; 3] = [
        LineHeightChoice::Compact,
        LineHeightChoice::Normal,
        LineHeightChoice::Relaxed,
    ];

    fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "compact" => Some(LineHeightChoice::Compact),
            "normal" => Some(LineHeightChoice::Normal),
            "relaxed" => Some(LineHeightChoice::Relaxed),
            _ => None,
        }
    }

    /// The label shown in the Settings view.
    pub fn label(self) -> String {
        match self {
            LineHeightChoice::Compact => t!("settings.font.line_height_compact"),
            LineHeightChoice::Normal => t!("settings.font.line_height_normal"),
            LineHeightChoice::Relaxed => t!("settings.font.line_height_relaxed"),
        }
        .into_owned()
    }
}

/// What Ctrl+Enter does in the commit message, chosen in Settings, "Git". Stored in
/// `settings.toml` as `git_commit_action = "commit" | "commit_and_push"`, as in Postino.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitCommitAction {
    /// Commit only.
    #[default]
    Commit,
    /// Commit, then push.
    CommitAndPush,
}

impl GitCommitAction {
    fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "commit" => Some(GitCommitAction::Commit),
            "commit_and_push" => Some(GitCommitAction::CommitAndPush),
            _ => None,
        }
    }
}

/// How a pull joins the remote commits with the local ones, chosen in Settings, "Git" (#205).
/// Stored in `settings.toml` as `git_pull = "follow_config" | "merge" | "rebase"`, as in Postino.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitPull {
    /// Respect `pull.rebase` and `pull.ff` from git config, merge when unset.
    #[default]
    FollowConfig,
    /// Always merge.
    Merge,
    /// Always rebase.
    Rebase,
}

impl GitPull {
    fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "follow_config" => Some(GitPull::FollowConfig),
            "merge" => Some(GitPull::Merge),
            "rebase" => Some(GitPull::Rebase),
            _ => None,
        }
    }
}

/// What ted shows when it starts with no path, chosen in Settings, "Files". Stored in
/// `settings.toml` as `startup = "welcome" | "new_file"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Startup {
    /// The welcome screen with the recent folders and files.
    #[default]
    Welcome,
    /// An empty untitled document, ready to type.
    NewFile,
}

impl Startup {
    /// Every choice, in the order the Settings view lists them.
    pub const ALL: [Startup; 2] = [Startup::Welcome, Startup::NewFile];

    fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "welcome" => Some(Startup::Welcome),
            "new_file" => Some(Startup::NewFile),
            _ => None,
        }
    }

    /// The label shown in the Settings view.
    pub fn label(self) -> String {
        match self {
            Startup::Welcome => t!("settings.startup.welcome"),
            Startup::NewFile => t!("settings.startup.new_file"),
        }
        .into_owned()
    }
}

/// Writes an opacity with its two decimals: an `f32` turned into the file's `f64` would show as
/// 0.6200000047683716.
fn serialize_opacity<S: serde::Serializer>(value: &f32, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_f64((f64::from(*value) * 100.0).round() / 100.0)
}

/// User-configurable settings.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Settings {
    /// The UI language: automatic (the system's) or a fixed one.
    pub language: LanguageChoice,
    /// The theme mode: system, light or dark.
    pub theme: ThemeChoice,
    /// The color theme (#200): the colors of the window and of the code, from telaio. The
    /// `syntax_theme` key of earlier versions is ignored.
    #[serde(serialize_with = "serialize_color_theme")]
    pub color_theme: ColorTheme,
    /// Linux: whether ted rounds the corners of its window (#209). The other systems draw them.
    pub rounded_corners: bool,
    /// Whether the desktop shows behind the window (#212), experimental and off by default.
    pub transparency: bool,
    /// The opacity of the frame (title bar, explorer, tabs, status bar) with `transparency`.
    #[serde(serialize_with = "serialize_opacity")]
    pub frame_opacity: f32,
    /// The opacity of the editor with `transparency`.
    #[serde(serialize_with = "serialize_opacity")]
    pub editor_opacity: f32,
    /// Whether the desktop behind the window is blurred with `transparency`. The system draws the
    /// blur, so there is no strength to choose, and GNOME has none.
    pub background_blur: bool,
    /// The UI font family name.
    pub ui_font: String,
    /// The UI font size, in points, clamped to [`UI_FONT_SIZE_RANGE`].
    pub ui_font_size: f32,
    /// The editor font family name.
    pub mono_font: String,
    /// The editor font size, in points, clamped to [`MONO_FONT_SIZE_RANGE`].
    pub mono_font_size: f32,
    /// Whether the editor shows the line numbers.
    pub line_numbers: bool,
    /// Whether the editor highlights the line of the cursor.
    pub highlight_current_line: bool,
    /// Whether selecting a word marks its other occurrences (#133).
    pub highlight_occurrences: bool,
    /// The shape of the cursor (#195).
    pub cursor_shape: CursorShapeChoice,
    /// Whether the cursor blinks, off by default (#195).
    pub cursor_blink: bool,
    /// The height of a line of the editor (#208).
    pub line_height: LineHeightChoice,
    /// The color of those occurrences.
    pub occurrences_color: OccurrencesColor,
    /// Whether code wraps long lines into rows. Markdown and plain text always do; Alt+Z changes
    /// it for the open file.
    pub word_wrap: bool,
    /// Whether the editor draws the indent guides and the border of the gutter (#114, #115).
    pub indent_guides: bool,
    /// The column of the right margin line, 0 for none (#116).
    pub ruler: usize,
    /// What a Markdown file shows when it opens: the editor, the editor and the preview, or the
    /// preview.
    pub markdown_view: MarkdownView,
    /// Whether the preview follows the editor's scroll in the split view.
    pub markdown_sync_scroll: bool,
    /// Columns a tab advances to, and the width of one indentation level in spaces.
    pub tab_size: usize,
    /// Whether Tab inserts spaces in a file whose indentation is not detected (a new or flat
    /// file); a file indented with tabs or spaces keeps its own style.
    pub insert_spaces: bool,
    /// What ted shows when it starts without a path.
    pub startup: Startup,
    /// Whether the What's new tab opens once after an update (`state::whats_new`).
    pub show_whats_new: bool,
    /// Whether saving removes the spaces and tabs at the end of every line.
    pub trim_trailing_whitespace: bool,
    /// Whether saving ends the file with a line break.
    pub insert_final_newline: bool,
    /// Files bigger than this many MB are not parsed for highlighting and stay plain, so a huge
    /// generated file never costs a long parse nor the memory of its tree. Logs are highlighted
    /// at any size: they need no parse.
    pub highlight_max_size_mb: u32,
    /// Linux and the other freedesktop systems: whether the files ted opens by default show ted's
    /// document icon (`ted_workspace::sync_mime_icons`). Off by default: it changes the user's
    /// MIME database.
    pub document_icons: bool,
    /// What the explorer hides, in the gitignore syntax (`target`, `*.log`). `.gitignore` is
    /// honored too.
    pub explorer_exclude: Vec<String>,
    /// Whether the explorer selects the file of the active tab each time the tab changes (#181).
    /// Off by default: the explorer stays where it was.
    pub explorer_follow_active: bool,
    /// Opening a folder brings back its tabs, those of the current Git branch (#214).
    pub restore_tabs: bool,
    /// How much is written to the log file.
    pub log_level: LogLevel,
    /// The git executable to use, `None` to search the `PATH`. Absent from the file when
    /// auto-detecting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_executable: Option<PathBuf>,
    /// Whether the open repository is fetched every few minutes, so the status bar shows the
    /// commits to pull.
    pub git_fetch_automatically: bool,
    /// Whether discarding changes asks first.
    pub git_confirm_discard: bool,
    /// Whether Push and Commit and Push list the commits and ask before pushing (#140).
    pub git_confirm_push: bool,
    /// Whether the diff tab shows the two sides of the file side by side instead of in one
    /// column (#126).
    pub git_diff_side_by_side: bool,
    /// What Ctrl+Enter does in the commit message.
    pub git_commit_action: GitCommitAction,
    /// How Pull joins the remote commits with the local ones.
    pub git_pull: GitPull,
    /// Whether ted looks for a new version once, a few seconds after it starts (#99).
    pub check_updates: bool,
    /// The keys of the actions (#219), as the `[keymap]` table.
    pub keymap: Keymap,
    /// What each language changes of Editor (#84), as `[languages.*]` tables.
    pub languages: Languages,
    /// The external plugins (#246), as `[plugins.*]` tables.
    #[serde(skip_serializing_if = "PluginSettings::is_empty")]
    pub plugins: PluginSettings,
    /// The features that can be turned off (#170): last, as `[features.*]` tables.
    pub features: Features,
}

impl Settings {
    /// What the desktop shows through, `None` with `transparency` off.
    pub fn translucency(&self) -> Option<Translucency> {
        self.transparency.then_some(Translucency {
            chrome: self.frame_opacity,
            content: self.editor_opacity,
            blur: self.background_blur,
        })
    }

    /// [`Self::highlight_max_size_mb`] in bytes.
    pub fn highlight_max_bytes(&self) -> usize {
        self.highlight_max_size_mb as usize * 1024 * 1024
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: LanguageChoice::default(),
            theme: ThemeChoice::default(),
            color_theme: ColorTheme::BlueMoon,
            rounded_corners: true,
            transparency: false,
            frame_opacity: 0.62,
            editor_opacity: 0.84,
            background_blur: true,
            ui_font: "Geist".to_string(),
            ui_font_size: 13.0,
            mono_font: "Geist Mono".to_string(),
            mono_font_size: 12.5,
            line_numbers: true,
            highlight_current_line: true,
            highlight_occurrences: true,
            cursor_shape: CursorShapeChoice::default(),
            cursor_blink: false,
            line_height: LineHeightChoice::Normal,
            occurrences_color: OccurrencesColor::default(),
            word_wrap: false,
            indent_guides: true,
            ruler: 0,
            markdown_view: MarkdownView::default(),
            markdown_sync_scroll: true,
            tab_size: 4,
            insert_spaces: true,
            startup: Startup::default(),
            show_whats_new: true,
            trim_trailing_whitespace: true,
            insert_final_newline: true,
            highlight_max_size_mb: 4,
            document_icons: false,
            explorer_exclude: [".git", "target", "node_modules"]
                .map(String::from)
                .to_vec(),
            explorer_follow_active: false,
            restore_tabs: true,
            log_level: LogLevel::default(),
            git_executable: None,
            git_fetch_automatically: true,
            git_confirm_discard: true,
            git_confirm_push: true,
            git_diff_side_by_side: false,
            check_updates: true,
            keymap: Keymap::default(),
            languages: Languages::default(),
            plugins: PluginSettings::default(),
            features: Features::default(),
            git_commit_action: GitCommitAction::default(),
            git_pull: GitPull::default(),
        }
    }
}

/// Loads the settings from `<OS config dir>/ted/settings.toml`, or [`Settings::default`] if the
/// OS config directory is unknown, the file is missing, or its content is not valid TOML. After an
/// update from `last`, what was on by default stays on, and the file says so from then on.
pub fn load_settings(last: &LastSeen) -> Settings {
    if let (Some(base), Some(on)) = (config_dir(), defaults_before(last)) {
        write_defaults(&base, on);
    }
    match config_dir() {
        Some(base) => read_settings(&base),
        None => Settings::default(),
    }
}

/// Writes `settings` to `<OS config dir>/ted/settings.toml`. Failures are logged, not returned:
/// the change stays applied for this session.
pub fn save_settings(settings: &Settings) {
    if let Some(base) = config_dir() {
        write_settings(&base, settings);
    }
}

/// Writes `<base>/settings.toml`. Split out from [`save_settings`] for the tests.
fn write_settings(base: &Path, settings: &Settings) {
    if let Err(error) = fs::create_dir_all(base) {
        log::warn!("could not create {}: {error}", base.display());
        return;
    }
    let text = match toml::to_string_pretty(settings) {
        Ok(text) => text,
        Err(error) => {
            log::warn!("could not serialize the settings: {error}");
            return;
        }
    };
    let path = base.join(SETTINGS_FILE);
    if let Err(error) = fs::write(&path, text) {
        log::warn!("could not save {}: {error}", path.display());
    }
}

/// Writes in `<base>/settings.toml` the switches it does not say whose default has changed.
fn write_defaults(base: &Path, on: bool) {
    let path = base.join(SETTINGS_FILE);
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(_) => return,
    };
    if let Some(content) = say_defaults(&content, on)
        && let Err(error) = fs::create_dir_all(base).and_then(|()| fs::write(&path, content))
    {
        // Before the log is there.
        eprintln!("ted: could not save {}: {error}", path.display());
    }
}

/// The real path of the settings file, `None` when the OS config directory is unknown.
pub fn settings_path() -> Option<PathBuf> {
    config_dir().map(|base| base.join(SETTINGS_FILE))
}

/// Reads and parses `<base>/settings.toml`. Split out from [`load_settings`] so tests can point
/// `base` at a temporary directory.
fn read_settings(base: &Path) -> Settings {
    match fs::read_to_string(base.join(SETTINGS_FILE)) {
        Ok(content) => parse_settings(&content),
        Err(_) => Settings::default(),
    }
}

/// Every field is read and validated independently: a field of the wrong type or an out of range
/// number falls back to its own default instead of discarding the whole file, and a key this
/// version does not know about is ignored.
fn parse_settings(content: &str) -> Settings {
    let mut settings = Settings::default();
    let Ok(table) = content.parse::<toml::Table>() else {
        log::warn!("settings.toml is not valid TOML, using the defaults");
        return settings;
    };
    let text = |key: &str| table.get(key).and_then(toml::Value::as_str);
    if let Some(value) = text("language").and_then(LanguageChoice::parse) {
        settings.language = value;
    }
    if let Some(value) = text("theme").and_then(ThemeChoice::parse) {
        settings.theme = value;
    }
    if let Some(value) = text("color_theme").and_then(ColorTheme::parse) {
        settings.color_theme = value;
    }
    if let Some(value) = text("ui_font").filter(|name| !name.trim().is_empty()) {
        settings.ui_font = value.to_string();
    }
    if let Some(value) = text("mono_font").filter(|name| !name.trim().is_empty()) {
        settings.mono_font = value.to_string();
    }
    if let Some(value) = table.get("ui_font_size").and_then(as_f32) {
        settings.ui_font_size = value.clamp(*UI_FONT_SIZE_RANGE.start(), *UI_FONT_SIZE_RANGE.end());
    }
    if let Some(value) = table.get("mono_font_size").and_then(as_f32) {
        settings.mono_font_size =
            value.clamp(*MONO_FONT_SIZE_RANGE.start(), *MONO_FONT_SIZE_RANGE.end());
    }
    let flag = |key: &str| table.get(key).and_then(toml::Value::as_bool);
    if let Some(value) = flag("line_numbers") {
        settings.line_numbers = value;
    }
    if let Some(value) = flag("highlight_current_line") {
        settings.highlight_current_line = value;
    }
    if let Some(value) = flag("highlight_occurrences") {
        settings.highlight_occurrences = value;
    }
    if let Some(value) = text("occurrences_color").and_then(OccurrencesColor::parse) {
        settings.occurrences_color = value;
    }
    if let Some(value) = flag("word_wrap") {
        settings.word_wrap = value;
    }
    if let Some(value) = flag("indent_guides") {
        settings.indent_guides = value;
    }
    if let Some(value) = table.get("ruler").and_then(toml::Value::as_integer) {
        settings.ruler = value.clamp(0, 400) as usize;
    }
    if let Some(value) = text("cursor_shape").and_then(CursorShapeChoice::parse) {
        settings.cursor_shape = value;
    }
    if let Some(value) = flag("cursor_blink") {
        settings.cursor_blink = value;
    }
    if let Some(value) = text("line_height").and_then(LineHeightChoice::parse) {
        settings.line_height = value;
    }
    if let Some(value) = text("markdown_view").and_then(MarkdownView::parse) {
        settings.markdown_view = value;
    }
    if let Some(value) = flag("markdown_sync_scroll") {
        settings.markdown_sync_scroll = value;
    }
    if let Some(value) = table.get("tab_size").and_then(toml::Value::as_integer) {
        settings.tab_size = value.clamp(1, 16) as usize;
    }
    if let Some(value) = flag("insert_spaces") {
        settings.insert_spaces = value;
    }
    if let Some(value) = text("startup").and_then(Startup::parse) {
        settings.startup = value;
    }
    if let Some(value) = flag("show_whats_new") {
        settings.show_whats_new = value;
    }
    if let Some(value) = flag("document_icons") {
        settings.document_icons = value;
    }
    if let Some(value) = flag("rounded_corners") {
        settings.rounded_corners = value;
    }
    if let Some(value) = flag("transparency") {
        settings.transparency = value;
    }
    if let Some(value) = flag("background_blur") {
        settings.background_blur = value;
    }
    let opacity = |key: &str| {
        let value = table.get(key)?;
        let number = value
            .as_float()
            .or_else(|| value.as_integer().map(|whole| whole as f64))?;
        number.is_finite().then(|| round_opacity(number as f32))
    };
    if let Some(value) = opacity("frame_opacity") {
        settings.frame_opacity = value;
    }
    if let Some(value) = opacity("editor_opacity") {
        settings.editor_opacity = value;
    }
    if let Some(value) = flag("restore_tabs") {
        settings.restore_tabs = value;
    }
    if let Some(value) = flag("explorer_follow_active") {
        settings.explorer_follow_active = value;
    }
    if let Some(patterns) = table
        .get("explorer_exclude")
        .and_then(toml::Value::as_array)
    {
        settings.explorer_exclude = patterns
            .iter()
            .filter_map(toml::Value::as_str)
            .map(str::trim)
            .filter(|pattern| !pattern.is_empty())
            .map(String::from)
            .collect();
    }
    if let Some(value) = table
        .get("trim_trailing_whitespace")
        .and_then(toml::Value::as_bool)
    {
        settings.trim_trailing_whitespace = value;
    }
    if let Some(value) = table
        .get("insert_final_newline")
        .and_then(toml::Value::as_bool)
    {
        settings.insert_final_newline = value;
    }
    if let Some(value) = table
        .get("highlight_max_size_mb")
        .and_then(toml::Value::as_integer)
    {
        settings.highlight_max_size_mb = value.clamp(0, 1024) as u32;
    }
    if let Some(value) = text("log_level").and_then(LogLevel::parse) {
        settings.log_level = value;
    }
    settings.git_executable = text("git_executable")
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    if let Some(value) = flag("git_fetch_automatically") {
        settings.git_fetch_automatically = value;
    }
    if let Some(value) = flag("git_confirm_discard") {
        settings.git_confirm_discard = value;
    }
    if let Some(value) = flag("git_confirm_push") {
        settings.git_confirm_push = value;
    }
    if let Some(value) = flag("git_diff_side_by_side") {
        settings.git_diff_side_by_side = value;
    }
    if let Some(value) = text("git_commit_action").and_then(GitCommitAction::parse) {
        settings.git_commit_action = value;
    }
    if let Some(value) = text("git_pull").and_then(GitPull::parse) {
        settings.git_pull = value;
    }
    if let Some(value) = flag("check_updates") {
        settings.check_updates = value;
    }
    settings.keymap = Keymap::parse(&table);
    settings.languages = Languages::parse(&table);
    settings.plugins = PluginSettings::parse(&table);
    settings.features = Features::parse(&table);
    settings
}

/// A TOML number as `f32`, integer or float.
fn as_f32(value: &toml::Value) -> Option<f32> {
    match value {
        toml::Value::Float(number) => Some(*number as f32),
        toml::Value::Integer(number) => Some(*number as f32),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::state::features::Feature;
    use pretty_assertions::assert_eq;
    use ted_definition::DefinitionLanguage;

    #[test]
    fn the_color_theme_is_read_and_falls_back_to_blue_moon() {
        let parsed = |text| parse_settings(text).color_theme;
        assert_eq!(parsed(""), ColorTheme::BlueMoon);
        assert_eq!(parsed("color_theme = \"graphite\""), ColorTheme::Graphite);
        assert_eq!(parsed("color_theme = \"Indigo\""), ColorTheme::Indigo);
        assert_eq!(parsed("color_theme = \"neon\""), ColorTheme::BlueMoon);
        // The syntax theme of earlier versions no longer chooses anything.
        assert_eq!(parsed("syntax_theme = \"ted\""), ColorTheme::BlueMoon);
    }

    #[test]
    fn a_missing_file_gives_the_defaults() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(read_settings(dir.path()), Settings::default());
    }

    #[test]
    fn an_update_writes_what_was_on() {
        let dir = tempfile::tempdir().expect("temp dir");
        let base = dir.path().join("ted");
        write_defaults(&base, true);
        let settings = read_settings(&base);
        assert!(settings.features.enabled(Feature::GoToDefinition));
        assert!(settings.features.enabled(Feature::Format));
        write_defaults(&base, false);
        assert_eq!(read_settings(&base), settings);
    }

    #[test]
    fn the_window_is_round_and_opaque_by_default() {
        let settings = parse_settings("");
        assert!(settings.rounded_corners);
        assert_eq!(settings.translucency(), None);
    }

    #[test]
    fn transparency_reads_its_opacities_in_range() {
        let settings = parse_settings(
            "transparency = true\nframe_opacity = 0.1\neditor_opacity = 1\nbackground_blur = false",
        );
        assert_eq!(
            settings.translucency(),
            Some(Translucency {
                chrome: 0.3,
                content: 1.0,
                blur: false,
            })
        );
        assert_eq!(
            parse_settings("frame_opacity = \"thin\"").frame_opacity,
            0.62
        );
    }

    #[test]
    fn an_opacity_is_written_as_the_user_reads_it() {
        #[allow(clippy::expect_used)]
        let text = toml::to_string(&Settings::default()).expect("the settings are valid TOML");
        assert!(text.contains("frame_opacity = 0.62\n"));
        assert!(text.contains("editor_opacity = 0.84\n"));
    }

    #[test]
    fn line_height_defaults_to_normal_and_ignores_unknown_names() {
        assert_eq!(parse_settings("").line_height, LineHeightChoice::Normal);
        assert_eq!(
            parse_settings("line_height = \"Compact\"").line_height,
            LineHeightChoice::Compact
        );
        assert_eq!(
            parse_settings("line_height = \"tall\"").line_height,
            LineHeightChoice::Normal
        );
    }

    #[test]
    fn show_whats_new_defaults_to_on() {
        assert!(parse_settings("").show_whats_new);
        assert!(!parse_settings("show_whats_new = false").show_whats_new);
        assert!(parse_settings("show_whats_new = 1").show_whats_new);
    }

    #[test]
    fn startup_round_trips_and_defaults_to_welcome() {
        assert_eq!(parse_settings("").startup, Startup::Welcome);
        assert_eq!(
            parse_settings("startup = \"bogus\"").startup,
            Startup::Welcome
        );
        assert_eq!(
            parse_settings("startup = \"new_file\"").startup,
            Startup::NewFile
        );
        let dir = tempfile::tempdir().expect("temp dir");
        let settings = Settings {
            startup: Startup::NewFile,
            ..Settings::default()
        };
        write_settings(dir.path(), &settings);
        assert_eq!(read_settings(dir.path()), settings);
    }

    #[test]
    fn the_markdown_settings_round_trip() {
        assert_eq!(parse_settings("").markdown_view, MarkdownView::Split);
        assert!(parse_settings("").markdown_sync_scroll);
        assert_eq!(
            parse_settings("markdown_view = \"bogus\"").markdown_view,
            MarkdownView::Split
        );
        let dir = tempfile::tempdir().expect("temp dir");
        let settings = Settings {
            markdown_view: MarkdownView::Preview,
            markdown_sync_scroll: false,
            ..Settings::default()
        };
        write_settings(dir.path(), &settings);
        assert_eq!(read_settings(dir.path()), settings);
    }

    #[test]
    fn invalid_toml_gives_the_defaults() {
        assert_eq!(parse_settings("theme = "), Settings::default());
    }

    #[test]
    fn each_field_is_read_on_its_own() {
        let settings = parse_settings(
            "language = \"es\"\ntheme = \"DARK\"\nui_font_size = 14\nmono_font_size = \"big\"\n\
             log_level = \"debug\"\nunknown = 1\n",
        );
        assert_eq!(settings.language, LanguageChoice::Es);
        assert_eq!(settings.theme, ThemeChoice::Dark);
        assert_eq!(settings.ui_font_size, 14.0);
        assert_eq!(settings.mono_font_size, Settings::default().mono_font_size);
        assert_eq!(settings.log_level, LogLevel::Debug);
    }

    #[test]
    fn font_sizes_are_clamped() {
        let settings = parse_settings("ui_font_size = 40\nmono_font_size = 2.0\n");
        assert_eq!(settings.ui_font_size, 16.0);
        assert_eq!(settings.mono_font_size, 10.0);
    }

    #[test]
    fn the_highlight_size_limit_is_clamped() {
        assert_eq!(
            parse_settings("highlight_max_size_mb = 16").highlight_max_size_mb,
            16
        );
        assert_eq!(
            parse_settings("highlight_max_size_mb = -3").highlight_max_size_mb,
            0
        );
        assert_eq!(
            parse_settings("highlight_max_size_mb = \"big\"").highlight_max_size_mb,
            Settings::default().highlight_max_size_mb
        );
    }

    #[test]
    fn the_keymap_round_trips_and_skips_what_it_does_not_know() {
        let mut settings = Settings::default();
        settings.keymap.base = crate::state::keymap::BaseKeymap::Eclipse;
        settings.keymap.assign("find_usages", "alt-f7".into());
        settings.keymap.assign("push", String::new());
        settings.keymap.assign("open_file", "ctrl-k ctrl-o".into());
        let text = toml::to_string_pretty(&settings).expect("settings as TOML");
        assert!(text.contains("find_usages = \"Alt+F7\""), "{text}");
        assert!(text.contains("open_file = \"Ctrl+K Ctrl+O\""), "{text}");
        assert_eq!(parse_settings(&text), settings);
        let odd = "[keymap]\nbase = \"emacs\"\n[keymap.custom]\nfly = \"Ctrl+Y\"\npush = 3\n";
        assert_eq!(parse_settings(odd).keymap, Default::default());
    }

    #[test]
    fn saved_settings_read_back_the_same() {
        let dir = tempfile::tempdir().expect("temp dir");
        let settings = Settings {
            language: LanguageChoice::Es,
            theme: ThemeChoice::Light,
            mono_font_size: 14.5,
            line_numbers: false,
            highlight_current_line: false,
            highlight_occurrences: false,
            cursor_shape: CursorShapeChoice::Underline,
            cursor_blink: true,
            line_height: LineHeightChoice::Relaxed,
            occurrences_color: OccurrencesColor::Custom(0x12ab9f),
            features: {
                let mut features = Features::default();
                features.set(Feature::Minimap, false);
                features.set(Feature::Vim, true);
                features.definition.add(DefinitionLanguage::Rust);
                features
            },
            tab_size: 2,
            insert_spaces: false,
            trim_trailing_whitespace: false,
            document_icons: true,
            explorer_exclude: vec!["dist".to_string(), "*.log".to_string()],
            explorer_follow_active: true,
            restore_tabs: false,
            rounded_corners: false,
            transparency: true,
            frame_opacity: 0.5,
            editor_opacity: 0.9,
            background_blur: false,
            log_level: LogLevel::Debug,
            git_executable: Some(PathBuf::from("/opt/git/bin/git")),
            git_fetch_automatically: false,
            git_confirm_discard: false,
            git_confirm_push: false,
            git_diff_side_by_side: true,
            check_updates: false,
            git_commit_action: GitCommitAction::CommitAndPush,
            git_pull: GitPull::Rebase,
            ..Settings::default()
        };
        write_settings(dir.path(), &settings);
        assert_eq!(read_settings(dir.path()), settings);
        write_settings(dir.path(), &Settings::default());
        assert_eq!(read_settings(dir.path()), Settings::default());
    }

    #[test]
    fn editor_settings_are_validated() {
        let settings = parse_settings(
            "tab_size = 40\nline_numbers = \"no\"\nexplorer_exclude = [\" build \", \"\", 3]\n",
        );
        assert_eq!(settings.tab_size, 16);
        assert!(settings.line_numbers);
        assert_eq!(settings.explorer_exclude, vec!["build".to_string()]);
    }

    #[test]
    fn occurrences_color_reads_presets_and_hex() {
        let color = |text: &str| parse_settings(&format!("occurrences_color = \"{text}\""));
        assert_eq!(color("Amber").occurrences_color, OccurrencesColor::Amber);
        assert_eq!(
            color("#6366F1").occurrences_color,
            OccurrencesColor::Custom(0x6366f1)
        );
        assert_eq!(
            color("12ab9f").occurrences_color,
            OccurrencesColor::Custom(0x12ab9f)
        );
        for bad in ["#12345", "#12345g", "purple", ""] {
            assert_eq!(
                color(bad).occurrences_color,
                OccurrencesColor::Theme,
                "{bad}"
            );
        }
        assert_eq!(OccurrencesColor::Custom(0x0a0b0c).name(), "#0a0b0c");
        assert!(parse_settings("").highlight_occurrences);
    }

    #[test]
    fn the_theme_occurrences_color_is_the_theme_accent() {
        let color = |text: &str| parse_settings(&format!("occurrences_color = \"{text}\""));
        // The default of earlier versions follows the theme too.
        assert_eq!(color("indigo").occurrences_color, OccurrencesColor::Theme);
        assert_eq!(color("theme").occurrences_color, OccurrencesColor::Theme);
        assert_eq!(OccurrencesColor::Theme.name(), "theme");
        assert_eq!(
            OccurrencesColor::Theme.rgb(ColorTheme::BlueMoon),
            (0x005fb8, 0x4daafc)
        );
        assert_eq!(
            OccurrencesColor::Theme.rgb(ColorTheme::Indigo),
            (0x3f47c4, 0xa3a9ff)
        );
        assert_eq!(
            OccurrencesColor::Amber.rgb(ColorTheme::BlueMoon),
            OccurrencesColor::Amber.rgb(ColorTheme::Graphite)
        );
    }

    #[test]
    fn exclude_patterns_are_split_on_commas() {
        assert_eq!(
            parse_excludes(" .git, target ,, *.log ,"),
            vec![".git", "target", "*.log"]
        );
        assert!(parse_excludes("  ").is_empty());
    }

    #[test]
    fn unsupported_languages_fall_back_to_auto() {
        assert_eq!(
            parse_settings("language = \"it\"").language,
            LanguageChoice::Auto
        );
    }
}
