//! Read-only labels for the controls; persisted operation summaries stay intact.
use super::style;
use crate::app::{
    domain::{
        BufferState,
        buffer::{HistoryPreview, PieceSource},
    },
    theme,
};
use eframe::egui;
use egui_phosphor as icons;

pub(super) struct Change {
    pub(crate) title: String,
    pub(crate) icon: &'static str,
    pub(crate) color: egui::Color32,
    pub(crate) edited_at: u64,
    whitespace: bool,
}

impl Change {
    pub(super) fn display_title(&self) -> &str {
        ["Insert ", "Delete ", "Paste ", "Cut ", "Replace with "]
            .iter()
            .find_map(|prefix| self.title.strip_prefix(prefix))
            .map_or(self.title.as_str(), |text| {
                text.strip_prefix('"')
                    .and_then(|text| text.strip_suffix('"'))
                    .unwrap_or(text)
            })
    }
    pub(super) fn paint_title(&self, ui: &egui::Ui, rect: egui::Rect, color: egui::Color32) {
        let title = self.display_title();
        if self.whitespace {
            let width = ui
                .painter()
                .layout_no_wrap(title.to_owned(), style::font(ui, 11.0), color)
                .size()
                .x
                + 12.0;
            let token = egui::Rect::from_center_size(
                egui::pos2(rect.left() + width.min(rect.width()) * 0.5, rect.center().y),
                egui::vec2(width.min(rect.width()).max(0.0), 18.0),
            );
            ui.painter().rect_filled(token, 0, theme::action_bg(ui));
            style::text(ui, token.shrink2(egui::vec2(6.0, 0.0)), title, 11.0, color);
        } else {
            style::text(ui, rect, title, 13.0, color);
        }
    }
}

pub(super) fn change(ui: &egui::Ui, buffer: &BufferState, id: u64) -> Change {
    let entries = buffer.document().history_entries();
    let entry = entries
        .binary_search_by_key(&id, |entry| entry.id)
        .ok()
        .map(|i| &entries[i]);
    let Some(entry) = entry else {
        return Change {
            title: "Empty document".into(),
            icon: icons::FILE,
            color: theme::text_muted(ui),
            edited_at: 0,
            whitespace: false,
        };
    };
    edit_change(
        ui,
        entry.source,
        &entry.summary,
        entry.edited_at,
        entry.label_preview(buffer.document().piece_tree()).as_ref(),
    )
}

pub(super) fn edit_change(
    ui: &egui::Ui,
    source: PieceSource,
    summary: &str,
    edited_at: u64,
    preview: Option<&HistoryPreview>,
) -> Change {
    let (icon, color) = badge(ui, source, summary);
    let whitespace_title = preview.and_then(|preview| {
        let token = whitespace(&preview.text)?;
        let verb = match source {
            PieceSource::Paste => "Paste",
            PieceSource::Cut => "Cut",
            _ if preview.inserted => "Insert",
            _ => "Delete",
        };
        Some(format!("{verb} {token}"))
    });
    Change {
        whitespace: whitespace_title.is_some(),
        title: whitespace_title.unwrap_or_else(|| summary.to_owned()),
        icon,
        color,
        edited_at,
    }
}

/// The icon and colour of a change, classified in order: initial contents,
/// then the edit's source, then the edit its summary names.
fn badge(ui: &egui::Ui, source: PieceSource, summary: &str) -> (&'static str, egui::Color32) {
    if summary == "Initial contents" {
        return (icons::FILE_TEXT, theme::text_muted(ui));
    }
    match source {
        PieceSource::Paste => (icons::CLIPBOARD_TEXT, theme::diff_add(ui)),
        PieceSource::Cut => (icons::SCISSORS, theme::diff_del(ui)),
        PieceSource::SearchReplace => (icons::MAGNIFYING_GLASS, theme::tab_selected_accent(ui)),
        PieceSource::External => (icons::ARROWS_CLOCKWISE, theme::tab_selected_accent(ui)),
        _ if summary.starts_with("Insert ") => (icons::PLUS, theme::diff_add(ui)),
        _ if summary.starts_with("Delete ") => (icons::MINUS, theme::diff_del(ui)),
        _ => (icons::SWAP, theme::tab_selected_accent(ui)),
    }
}

fn whitespace(text: &str) -> Option<String> {
    let (unit, count) = if !text.is_empty() && text.chars().all(|c| c == ' ') {
        ("space", text.len())
    } else if !text.is_empty() && text.chars().all(|c| c == '\t') {
        ("tab", text.len())
    } else if !text.is_empty() && text.replace("\r\n", "\n").chars().all(|c| c == '\n') {
        ("newline", text.bytes().filter(|&b| b == b'\n').count())
    } else {
        return None;
    };
    Some(if count == 1 {
        unit.into()
    } else {
        format!("{count} {unit}s")
    })
}

pub(super) fn age(seconds: u64) -> String {
    if seconds == 0 {
        return "Not edited".into();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    match now.saturating_sub(seconds) {
        0..60 => "Now".into(),
        n @ 60..3600 => format!("{}m ago", n / 60),
        n @ 3600..86400 => format!("{}h ago", n / 3600),
        n => format!("{}d ago", n / 86400),
    }
}

/// A moment as History shows it: the time today, the date before that.
pub(crate) fn clock(seconds: u64) -> String {
    if seconds == 0 {
        return String::new();
    }
    clock_at(seconds, chrono::Local::now())
}

pub(super) fn clock_at(seconds: u64, now: chrono::DateTime<chrono::Local>) -> String {
    use chrono::Datelike;
    chrono::DateTime::from_timestamp(seconds as i64, 0).map_or_else(String::new, |date| {
        let date = date.with_timezone(&chrono::Local);
        date.format(if date.date_naive() == now.date_naive() {
            "%H:%M"
        } else if date.year() == now.year() {
            "%b %-d"
        } else {
            "%b %-d %Y"
        })
        .to_string()
    })
}

pub(super) fn full_time(seconds: u64) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0).map_or_else(String::new, |date| {
        date.with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S %:z")
            .to_string()
    })
}

/// Repeated time labels appear on hover; the first row of a group always has one.
pub(super) fn show_time(seconds: u64, previous: Option<u64>, hovered: bool) -> bool {
    let time = clock(seconds);
    !time.is_empty() && (hovered || previous.is_none_or(|at| clock(at) != time))
}
