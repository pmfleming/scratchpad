use super::{SettingsUi, egui, widgets::record_settings_control_box};
use std::sync::Arc;

#[cfg(test)]
mod tests;

// Match individual controls as well as category keywords. Keep aliases next to
// the visible label so searches such as "font size" identify Size, not Font.
const SETTINGS: &[(&str, &str, &str)] = &[
    ("appearance", "Use appearance from", "system OS scratchpad"),
    ("appearance", "Font", "typeface family"),
    ("appearance", "Size", "font size points pt"),
    (
        "appearance",
        "Colors",
        "colours theme palette light dark custom system",
    ),
    ("appearance", "Text", "text colour color foreground"),
    ("appearance", "Background", "background colour color"),
    (
        "appearance",
        "Search highlight",
        "search highlight colour color",
    ),
    (
        "search",
        "Search result limit",
        "search matches memory budget recommended unlimited",
    ),
    (
        "search",
        "Search file names",
        "search includes file names tab names match find files by name",
    ),
    ("editors", "Word wrap", "wrapping lines"),
    (
        "editors",
        "Show unsaved changes",
        "changed lines edits since save modified marks strip diff disk",
    ),
    (
        "editors",
        "Show word count",
        "words number status bar selection characters",
    ),
    ("editors", "Editor padding", "gutter margins"),
    ("editors", "Indent with", "indentation spaces tabs"),
    ("editors", "Indent width", "indentation spaces columns"),
    ("editors", "Show tabs", "tab characters guides tablines"),
    ("workspace", "Tabs", "tab position top bottom left right"),
    (
        "workspace",
        "New tab button",
        "plus new tab button position start end left right top bottom hidden invisible",
    ),
    ("workspace", "Auto-hide tabs", "automatic hiding"),
    ("workspace", "Hide after", "auto hide tabs delay seconds"),
    ("workspace", "Status bar", "status bar visibility"),
    ("workspace", "Open files in", "opening new current tab"),
    (
        "workspace",
        "Place new files",
        "place new tabs placement start end before after active tab",
    ),
    ("workspace", "Show recent files", "recent files"),
    (
        "history",
        "Memory per file",
        "undo RAM per file budget limits MiB",
    ),
    (
        "history",
        "Memory across all files",
        "undo RAM aggregate total budget limits MiB",
    ),
    (
        "history",
        "Memory while not saving",
        "session saving fails failure unsaved RAM automatic limit MiB",
    ),
    ("application", "On launch", "startup continue session fresh"),
    (
        "application",
        "Settings file",
        "TOML configuration loaded startup open file",
    ),
    (
        "application",
        "Reset all settings",
        "restore preferences defaults",
    ),
];

#[derive(Clone, Default)]
pub(super) struct Search {
    terms: Vec<String>,
    matches: Vec<usize>,
    /// The search field's left and right edges; a highlight spans them.
    field: Option<egui::Rangef>,
}

impl Search {
    pub(super) fn new(query: &str) -> Self {
        let terms: Vec<_> = query
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|term| !term.is_empty())
            .map(str::to_lowercase)
            .collect();
        let mut matches = Vec::new();
        let mut exact_short_matches = Vec::new();
        for (index, (category, label, aliases)) in SETTINGS.iter().enumerate() {
            let text = format!("{category} {label} {aliases}").to_lowercase();
            if terms.iter().all(|term| text.contains(term)) {
                matches.push(index);
                if terms.iter().all(|term| {
                    term.chars().count() != 2
                        || text
                            .split(|ch: char| !ch.is_alphanumeric())
                            .any(|word| word == term)
                }) {
                    exact_short_matches.push(index);
                }
            }
        }
        // Prefer meaningful short words like OS or pt over substrings in
        // unrelated labels, while still allowing incremental partial searches.
        if !exact_short_matches.is_empty() {
            matches = exact_short_matches;
        }
        Self {
            terms,
            matches,
            field: None,
        }
    }

    /// This search under a field spanning `field` horizontally.
    pub(super) fn under(self, field: egui::Rangef) -> Self {
        Self {
            field: Some(field),
            ..self
        }
    }

    pub(super) fn matches_category(&self, category: &str, keywords: &str) -> bool {
        let keywords = keywords.to_lowercase();
        self.matches
            .iter()
            .any(|&index| SETTINGS[index].0 == category)
            || self.terms.iter().all(|term| keywords.contains(term))
    }

    fn highlights(&self, label: &str) -> bool {
        self.terms.iter().any(|term| term.chars().count() >= 2)
            && self.matches.len() * 2 < SETTINGS.len()
            && self.matches.iter().any(|&index| SETTINGS[index].1 == label)
    }

    /// The horizontal span of `label`'s highlight, if it is highlighted.
    fn highlight_span(&self, label: &str) -> Option<egui::Rangef> {
        self.field.filter(|_| self.highlights(label))
    }

    pub(super) fn install(self, ui: &egui::Ui) {
        ui.data_mut(|data| data.insert_temp(installed_id(), Arc::new(self)));
    }
}

fn installed_id() -> egui::Id {
    egui::Id::unique("settings.search.matches")
}

fn installed(ui: &egui::Ui) -> Option<Arc<Search>> {
    ui.data(|data| data.get_temp::<Arc<Search>>(installed_id()))
}

pub(super) fn is_highlighted(ui: &egui::Ui, label: &str) -> bool {
    installed(ui).is_some_and(|search| search.highlights(label))
}

/// Renders a row and, when it matches, paints a highlight behind it as wide
/// as the search field: the field spans the page column, a row only the
/// inside of its card.
pub(super) fn highlight_row(ui: &mut egui::Ui, label: &str, render: impl FnOnce(&mut egui::Ui)) {
    let span = installed(ui).and_then(|search| search.highlight_span(label));
    let marker = span.map(|span| (span, ui.painter().add(egui::Shape::Noop)));
    let top = ui.cursor().top();
    render(ui);
    if let Some((span, marker)) = marker {
        let bottom = ui.min_rect().bottom().max(ui.cursor().top());
        let rect = egui::Rect::from_x_y_ranges(span, top..=bottom);
        ui.painter().set(
            marker,
            egui::epaint::RectShape::new(
                rect,
                6.0,
                SettingsUi::card_bg(ui).lerp_to_gamma(SettingsUi::accent(ui), 0.15),
                egui::Stroke::new(1.0, SettingsUi::accent(ui)),
                egui::StrokeKind::Inside,
            ),
        );
        record_settings_control_box(format!("search_match.{label}"), rect);
    }
}
