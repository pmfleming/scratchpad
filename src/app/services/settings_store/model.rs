use super::RecentlyClosedFile;
use super::SaveFolderMode;
use crate::app::color_contrast::parse_hex_color;
use crate::app::domain::TextHistoryBudget;
use crate::app::fonts::{EditorFontPreset, EditorFontSource};
use crate::app::platform::PlatformProfile;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub(crate) const DEFAULT_FONT_SIZE: f32 = 14.0;
pub(crate) const DEFAULT_WORD_WRAP: bool = true;
pub(crate) const DEFAULT_EDITOR_GUTTER: u8 = 0;
pub(crate) const DEFAULT_EDITOR_TAB_WIDTH: u8 = 4;
pub(crate) const DEFAULT_EDITOR_TEXT_COLOR: &str = "#ffffff";
pub(crate) const DEFAULT_EDITOR_BACKGROUND_COLOR: &str = "#15181d";
pub(crate) const DEFAULT_EDITOR_TEXT_HIGHLIGHT_COLOR: &str = "#fff36d";
pub(crate) const DEFAULT_EDITOR_TEXT_HIGHLIGHT_TEXT_COLOR: &str = "#0b0f3d";
pub(crate) const LEGACY_EDITOR_TEXT_HIGHLIGHT_TEXT_COLOR: &str = "#000000";
pub(crate) const LIGHT_EDITOR_TEXT_COLOR: &str = "#000000";
pub(crate) const LIGHT_EDITOR_BACKGROUND_COLOR: &str = "#ffffff";
/// Markdown heading colour of the Dark preset (and the default).
pub(crate) const DEFAULT_EDITOR_HEADING_COLOR: &str = "#689ae8";
/// Markdown heading colour of the Light preset.
pub(crate) const LIGHT_EDITOR_HEADING_COLOR: &str = "#4376cd";
pub(crate) const DEFAULT_TAB_LIST_WIDTH: f32 = 184.0;
pub(crate) const DEFAULT_AUTO_HIDE_TAB_LIST: bool = false;
pub(crate) const DEFAULT_TAB_LIST_AUTO_HIDE_DELAY_SECONDS: f32 = 3.0;
pub(crate) const DEFAULT_RECENT_FILES_ENABLED: bool = true;
pub(crate) const DEFAULT_STATUS_BAR_VISIBLE: bool = true;
pub const DEFAULT_WINDOW_INNER_SIZE: [f32; 2] = [960.0, 640.0];
pub const MIN_WINDOW_INNER_SIZE: [f32; 2] = [400.0, 300.0];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileOpenDisposition {
    #[default]
    NewTab,
    CurrentTab,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NewTabPlacement {
    Start,
    #[default]
    End,
    BeforeSelection,
    AfterSelection,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupSessionBehavior {
    #[default]
    ContinuePreviousSession,
    StartFreshSession,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AppThemeMode {
    /// Stock light or dark palette, following the desktop's color scheme live.
    #[default]
    #[serde(alias = "system")]
    Auto,
    Light,
    Dark,
    /// The stored text, background and highlight colors.
    Custom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EditorAppearanceSource {
    #[default]
    App,
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndentationStyle {
    Spaces,
    #[default]
    TabCharacter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabDisplayMode {
    #[default]
    Hidden,
    Character,
    Tablines,
}

impl TabDisplayMode {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 3] = [Self::Hidden, Self::Character, Self::Tablines];
}

impl<'de> Deserialize<'de> for TabDisplayMode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct TabDisplayVisitor;

        impl serde::de::Visitor<'_> for TabDisplayVisitor {
            type Value = TabDisplayMode;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a tab display mode or legacy boolean")
            }

            fn visit_bool<E>(self, visible: bool) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(if visible {
                    TabDisplayMode::Character
                } else {
                    TabDisplayMode::Hidden
                })
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                match value {
                    "hidden" => Ok(TabDisplayMode::Hidden),
                    "character" => Ok(TabDisplayMode::Character),
                    "tablines" => Ok(TabDisplayMode::Tablines),
                    _ => Err(E::unknown_variant(
                        value,
                        &["hidden", "character", "tablines"],
                    )),
                }
            }
        }

        deserializer.deserialize_any(TabDisplayVisitor)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabListPosition {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

impl TabListPosition {
    /// The sides in the order they are offered, with their labels.
    pub(crate) const CHOICES: [(Self, &'static str); 4] = [
        (Self::Top, "Top"),
        (Self::Bottom, "Bottom"),
        (Self::Left, "Left"),
        (Self::Right, "Right"),
    ];

    #[must_use]
    pub(crate) fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TabOrderMode {
    #[default]
    Custom,
    FileName,
    FileSize,
    FileAge,
    RecentEdit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TabOrderDirection {
    #[default]
    Ascending,
    Descending,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    #[serde(skip)]
    pub position: Option<[f32; 2]>,
    #[serde(skip)]
    pub inner_size: Option<[f32; 2]>,
    #[serde(default)]
    pub maximized: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditorSettings {
    #[serde(default, skip_serializing)]
    pub(crate) search_result_limit: SearchResultLimit,
    #[serde(default)]
    pub(crate) appearance_source: EditorAppearanceSource,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    #[serde(default = "default_word_wrap")]
    pub word_wrap: bool,
    #[serde(default = "super::unsaved_changes::default_show_unsaved_changes")]
    pub(crate) show_unsaved_changes: bool,
    #[serde(default)]
    pub(crate) show_word_count: bool,
    #[serde(default = "default_editor_gutter")]
    pub(crate) editor_gutter: u8,
    #[serde(default = "default_editor_tab_width")]
    pub(crate) editor_tab_width: u8,
    #[serde(default)]
    pub indentation_style: IndentationStyle,
    #[serde(default, alias = "show_tab_characters")]
    pub tab_display: TabDisplayMode,
    #[serde(default)]
    pub editor_font: EditorFontPreset,
    #[serde(default)]
    pub(crate) font_source: EditorFontSource,
    #[serde(default)]
    pub(crate) os_font_family: String,
    #[serde(default)]
    pub(crate) theme_mode: AppThemeMode,
    #[serde(default = "default_editor_text_color")]
    pub(crate) editor_text_color: String,
    #[serde(default = "default_editor_background_color")]
    pub(crate) editor_background_color: String,
    #[serde(default = "default_editor_text_highlight_color")]
    pub(crate) editor_text_highlight_color: String,
    #[serde(default = "default_editor_text_highlight_text_color")]
    pub(crate) editor_text_highlight_text_color: String,
    /// Markdown headings. Settings files written before it existed get the
    /// Dark preset colour; presets resolve their own.
    #[serde(default = "default_editor_heading_color")]
    pub editor_heading_color: String,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            search_result_limit: SearchResultLimit::default(),
            appearance_source: EditorAppearanceSource::default(),
            font_size: default_font_size(),
            word_wrap: default_word_wrap(),
            show_unsaved_changes: super::unsaved_changes::default_show_unsaved_changes(),
            show_word_count: false,
            editor_gutter: default_editor_gutter(),
            editor_tab_width: default_editor_tab_width(),
            indentation_style: IndentationStyle::default(),
            tab_display: TabDisplayMode::default(),
            editor_font: EditorFontPreset::default(),
            font_source: EditorFontSource::default(),
            os_font_family: String::new(),
            theme_mode: AppThemeMode::default(),
            editor_text_color: default_editor_text_color(),
            editor_background_color: default_editor_background_color(),
            editor_text_highlight_color: default_editor_text_highlight_color(),
            editor_text_highlight_text_color: default_editor_text_highlight_text_color(),
            editor_heading_color: default_editor_heading_color(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceSettings {
    #[serde(default)]
    pub tab_list_position: TabListPosition,
    #[serde(default)]
    pub(crate) tab_order_mode: TabOrderMode,
    #[serde(default)]
    pub(crate) tab_order_direction: TabOrderDirection,
    #[serde(skip)]
    pub custom_tab_order: Vec<u64>,
    #[serde(default)]
    pub file_open_disposition: FileOpenDisposition,
    #[serde(default)]
    pub(crate) new_tab_placement: NewTabPlacement,
    #[serde(default)]
    pub(crate) new_tab_button: super::NewTabButton,
    #[serde(default)]
    pub startup_session_behavior: StartupSessionBehavior,
    #[serde(default = "default_tab_list_width")]
    pub(crate) tab_list_width: f32,
    #[serde(default = "default_auto_hide_tab_list")]
    pub(crate) auto_hide_tab_list: bool,
    #[serde(default = "default_tab_list_auto_hide_delay_seconds")]
    pub(crate) tab_list_auto_hide_delay_seconds: f32,
    #[serde(default = "default_recent_files_enabled")]
    pub(crate) recent_files_enabled: bool,
    #[serde(default)]
    pub(crate) save_folder_mode: SaveFolderMode,
    /// `None` means the OS Documents folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) save_folder: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_save_folder: Option<PathBuf>,
    #[serde(default)]
    pub(crate) recently_closed_files: Vec<RecentlyClosedFile>,
}

impl Default for WorkspaceSettings {
    fn default() -> Self {
        Self {
            tab_list_position: TabListPosition::default(),
            tab_order_mode: TabOrderMode::default(),
            tab_order_direction: TabOrderDirection::default(),
            custom_tab_order: Vec::new(),
            file_open_disposition: FileOpenDisposition::default(),
            new_tab_placement: NewTabPlacement::default(),
            new_tab_button: super::NewTabButton::default(),
            startup_session_behavior: StartupSessionBehavior::default(),
            tab_list_width: default_tab_list_width(),
            auto_hide_tab_list: default_auto_hide_tab_list(),
            tab_list_auto_hide_delay_seconds: default_tab_list_auto_hide_delay_seconds(),
            recent_files_enabled: default_recent_files_enabled(),
            save_folder_mode: SaveFolderMode::default(),
            save_folder: None,
            last_save_folder: None,
            recently_closed_files: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiSettings {
    #[serde(default = "default_status_bar_visible")]
    pub(crate) status_bar_visible: bool,
    #[serde(default)]
    pub window_state: WindowState,
    #[serde(default = "default_settings_tab_open")]
    pub(crate) settings_tab_open: bool,
    #[serde(default)]
    pub(crate) settings_tab_index: Option<usize>,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            status_bar_visible: default_status_bar_visible(),
            window_state: WindowState::default(),
            settings_tab_open: default_settings_tab_open(),
            settings_tab_index: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HistorySettings {
    #[serde(default)]
    pub(crate) failure_ram: crate::app::services::chunk_store::FailureRamBudget,
    #[serde(default, flatten)]
    pub(crate) budget: TextHistoryBudget,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlatformSettings {
    #[serde(default)]
    pub profile: PlatformProfile,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShortcutSettings {
    #[serde(default, flatten)]
    pub bindings: BTreeMap<String, String>,
}

impl ShortcutSettings {
    #[must_use]
    pub fn binding(&self, action_key: &str) -> Option<&str> {
        self.bindings.get(action_key).map(String::as_str)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub editor: EditorSettings,
    #[serde(default)]
    pub search: SearchSettings,
    #[serde(default)]
    pub workspace: WorkspaceSettings,
    #[serde(default)]
    pub ui: UiSettings,
    #[serde(default)]
    pub history: HistorySettings,
    #[serde(default)]
    pub platform: PlatformSettings,
    #[serde(default)]
    pub shortcuts: ShortcutSettings,
}

pub(crate) fn color_from_hex(hex: &str, fallback: egui::Color32) -> egui::Color32 {
    parse_hex_color(hex).unwrap_or(fallback)
}

pub(crate) fn color_to_hex(color: egui::Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
}

pub(crate) const fn default_font_size() -> f32 {
    DEFAULT_FONT_SIZE
}

pub(crate) const fn default_word_wrap() -> bool {
    DEFAULT_WORD_WRAP
}

pub(crate) const fn default_editor_gutter() -> u8 {
    DEFAULT_EDITOR_GUTTER
}

pub(crate) const fn default_editor_tab_width() -> u8 {
    DEFAULT_EDITOR_TAB_WIDTH
}

pub(crate) fn default_editor_text_color() -> String {
    DEFAULT_EDITOR_TEXT_COLOR.to_owned()
}

pub(crate) fn default_editor_background_color() -> String {
    DEFAULT_EDITOR_BACKGROUND_COLOR.to_owned()
}

pub(crate) fn default_editor_text_highlight_color() -> String {
    DEFAULT_EDITOR_TEXT_HIGHLIGHT_COLOR.to_owned()
}

pub(crate) fn default_editor_heading_color() -> String {
    DEFAULT_EDITOR_HEADING_COLOR.to_owned()
}

pub(crate) fn default_editor_text_highlight_text_color() -> String {
    color_to_hex(crate::app::color_contrast::optimal_text_color(
        color_from_hex(
            DEFAULT_EDITOR_TEXT_HIGHLIGHT_COLOR,
            egui::Color32::from_rgb(255, 243, 109),
        ),
    ))
}

pub(crate) const fn default_tab_list_width() -> f32 {
    DEFAULT_TAB_LIST_WIDTH
}

pub(crate) const fn default_auto_hide_tab_list() -> bool {
    DEFAULT_AUTO_HIDE_TAB_LIST
}

pub(crate) const fn default_tab_list_auto_hide_delay_seconds() -> f32 {
    DEFAULT_TAB_LIST_AUTO_HIDE_DELAY_SECONDS
}

pub(crate) const fn default_recent_files_enabled() -> bool {
    DEFAULT_RECENT_FILES_ENABLED
}

pub(crate) const fn default_status_bar_visible() -> bool {
    DEFAULT_STATUS_BAR_VISIBLE
}

pub(crate) const fn default_settings_tab_open() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_EDITOR_TEXT_HIGHLIGHT_TEXT_COLOR, default_editor_text_highlight_text_color,
    };

    #[test]
    fn highlight_text_default_matches_generated_contrast_color() {
        assert_eq!(
            default_editor_text_highlight_text_color(),
            DEFAULT_EDITOR_TEXT_HIGHLIGHT_TEXT_COLOR
        );
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SearchLimitValue", into = "SearchLimitValue")]
pub(crate) enum SearchResultLimit {
    #[default]
    Recommended,
    Unlimited,
    Matches(usize),
}

// Continue accepting the original string choices; finite limits are now numbers.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum SearchLimitValue {
    Matches(usize),
    Choice(SearchLimitChoice),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SearchLimitChoice {
    Recommended,
    Unlimited,
}

impl From<SearchLimitValue> for SearchResultLimit {
    fn from(value: SearchLimitValue) -> Self {
        match value {
            SearchLimitValue::Matches(value) => Self::from_matches(value),
            SearchLimitValue::Choice(SearchLimitChoice::Recommended) => Self::Recommended,
            SearchLimitValue::Choice(SearchLimitChoice::Unlimited) => Self::Unlimited,
        }
    }
}

impl From<SearchResultLimit> for SearchLimitValue {
    fn from(value: SearchResultLimit) -> Self {
        match value {
            SearchResultLimit::Unlimited => Self::Choice(SearchLimitChoice::Unlimited),
            value => Self::Matches(value.max_matches()),
        }
    }
}

impl SearchResultLimit {
    pub(crate) const MIN_MATCHES: usize = 50_000;
    pub(crate) const RECOMMENDED_MATCHES: usize = 100_000;

    #[must_use]
    pub(crate) fn from_matches(matches: usize) -> Self {
        match matches.max(Self::MIN_MATCHES) {
            Self::RECOMMENDED_MATCHES => Self::Recommended,
            value => Self::Matches(value),
        }
    }

    #[must_use]
    pub(crate) fn max_matches(self) -> usize {
        match self {
            Self::Recommended => Self::RECOMMENDED_MATCHES,
            Self::Unlimited => usize::MAX,
            Self::Matches(value) => value.max(Self::MIN_MATCHES),
        }
    }
}

#[cfg(test)]
mod search_limit_tests {
    use super::{AppSettings, SearchResultLimit};
    #[test]
    fn search_limit_defaults_and_persistence_preserve_the_user_choice() {
        let defaults: AppSettings = toml::from_str("").unwrap();
        assert_eq!(defaults.search.result_limit, SearchResultLimit::Recommended);
        for limit in [
            SearchResultLimit::Recommended,
            SearchResultLimit::Unlimited,
            SearchResultLimit::from_matches(50_000),
            SearchResultLimit::from_matches(300_000),
            SearchResultLimit::from_matches(10_000_000),
        ] {
            let mut settings = AppSettings::default();
            settings.search.result_limit = limit;
            let text = toml::to_string(&settings).unwrap();
            let restored: AppSettings = toml::from_str(&text).unwrap();
            assert_eq!(restored.search.result_limit, limit);
        }
        assert_eq!(SearchResultLimit::Unlimited.max_matches(), usize::MAX);
        for (value, expected) in [
            ("\"recommended\"", SearchResultLimit::Recommended),
            ("\"unlimited\"", SearchResultLimit::Unlimited),
            ("100000", SearchResultLimit::Recommended),
            ("1", SearchResultLimit::from_matches(50_000)),
        ] {
            let restored: AppSettings =
                toml::from_str(&format!("[editor]\nsearch_result_limit = {value}")).unwrap();
            assert_eq!(restored.editor.search_result_limit, expected);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DefaultSearchScope {
    #[default]
    LastUsed,
    File,
    Tab,
    AllTabs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum ReviewThreshold {
    Count(usize),
    Unlimited(UnlimitedThreshold),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UnlimitedThreshold {
    Unlimited,
}
impl ReviewThreshold {
    pub(crate) const UNLIMITED: Self = Self::Unlimited(UnlimitedThreshold::Unlimited);
    #[must_use]
    pub(crate) fn exceeded(self, count: usize) -> bool {
        matches!(self, Self::Count(limit) if count > limit)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchSettings {
    pub(crate) default_scope: DefaultSearchScope,
    pub(crate) preserve_case: bool,
    pub(crate) recent_searches: usize,
    pub(crate) result_limit: SearchResultLimit,
    pub(crate) review_files_above: ReviewThreshold,
    pub(crate) review_matches_above: ReviewThreshold,
    pub(crate) include_file_names: bool,
}
impl Default for SearchSettings {
    fn default() -> Self {
        Self {
            default_scope: DefaultSearchScope::LastUsed,
            preserve_case: false,
            recent_searches: 20,
            result_limit: SearchResultLimit::Recommended,
            review_files_above: ReviewThreshold::Count(1),
            review_matches_above: ReviewThreshold::Count(100),
            include_file_names: false,
        }
    }
}

impl SearchSettings {
    /// Whether Tab and All tabs searches also match file names: always when
    /// one of them is the default scope, otherwise as the setting says.
    pub(crate) fn searches_file_names(&self) -> bool {
        self.include_file_names || self.default_scope.forces_file_names()
    }
}

impl DefaultSearchScope {
    /// Tab and All tabs as the default scope keep file name search on.
    pub(crate) fn forces_file_names(self) -> bool {
        matches!(self, Self::Tab | Self::AllTabs)
    }
}
