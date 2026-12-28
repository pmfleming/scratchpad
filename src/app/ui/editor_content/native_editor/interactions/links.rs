//! The pointer on a Markdown link: where it leads is shown beside the
//! pointer, and Ctrl+click opens it.
use super::super::{editing, hidden_rows};
use crate::app::domain::markdown::address;
use crate::app::domain::{BufferState, PartedLayout};
use crate::app::ui::editor_content::native_editor::TextEditOptions;
use crate::app::ui::editor_content::native_editor::layout::{CellHit, DisplayTextMap, hit_test};
use eframe::egui;

/// Chars of an address that are shown.
const SHOWN_CHARS: usize = 300;

pub(in crate::app::ui::editor_content::native_editor) struct LinkRequest<'a> {
    pub(in crate::app::ui::editor_content::native_editor) response: &'a egui::Response,
    pub(in crate::app::ui::editor_content::native_editor) galley: &'a egui::Galley,
    /// Where the galley is on screen.
    pub(in crate::app::ui::editor_content::native_editor) offset: egui::Pos2,
    pub(in crate::app::ui::editor_content::native_editor) options: TextEditOptions<'a>,
    pub(in crate::app::ui::editor_content::native_editor) char_offset_base: usize,
    pub(in crate::app::ui::editor_content::native_editor) display_map: Option<&'a DisplayTextMap>,
    pub(in crate::app::ui::editor_content::native_editor) tables: Option<&'a PartedLayout>,
}

/// What the pointer does in a frame.
struct Pointer {
    pos: egui::Pos2,
    /// Ctrl, and no other key.
    opens: bool,
    down: bool,
    /// The click that opens a link.
    clicked: bool,
}

/// Shows and opens the link under the pointer. Whether the button is about
/// the link and not about the text.
pub(in crate::app::ui::editor_content::native_editor) fn handle(
    ui: &egui::Ui,
    buffer: &mut BufferState,
    request: &LinkRequest<'_>,
) -> bool {
    let Some(markdown) = request.options.markdown else {
        return false;
    };
    let Some(pointer) = pointer(ui, request.response) else {
        return false;
    };
    let Some(index) = char_at(request, pointer.pos) else {
        return false;
    };
    let Ok(mut fences) = markdown.fences.try_borrow_mut() else {
        return false;
    };
    let Some(leads_to) = editing::link_address_at(buffer, &mut fences, index) else {
        return false;
    };
    let can_open = address(&leads_to).is_some();
    if !pointer.opens || !can_open {
        if !pointer.down {
            show(request.response, &leads_to, can_open);
        }
        return false;
    }
    ui.set_cursor_icon(egui::CursorIcon::PointingHand);
    if pointer.clicked {
        ui.open_url(egui::OpenUrl::new_tab(&leads_to));
    }
    true
}

/// `None` when no link is to be looked for: the pointer is elsewhere, or
/// moves, scrolls or selects.
fn pointer(ui: &egui::Ui, response: &egui::Response) -> Option<Pointer> {
    if !response.contains_pointer() {
        return None;
    }
    let clicked = response.clicked();
    ui.input(|input| {
        let down = input.pointer.primary_down();
        let release = input.events.iter().rev().find_map(|event| match event {
            egui::Event::PointerButton {
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers,
                ..
            } => Some(*modifiers),
            _ => None,
        });
        // The key may go up in the same frame as the button.
        let modifiers = release.unwrap_or(input.modifiers);
        let opens = modifiers.command && !modifiers.shift && !modifiers.alt;
        let rests = input.pointer.is_still() && input.smooth_scroll_delta() == egui::Vec2::ZERO;
        if !opens && (down || !rests) {
            return None;
        }
        let pos = if down {
            input.pointer.press_origin()
        } else {
            input.pointer.latest_pos()
        };
        Some(Pointer {
            pos: pos?,
            opens,
            down,
            clicked: release.is_some() && clicked,
        })
    })
}

/// The char of the document drawn at `pos`, if one is.
fn char_at(request: &LinkRequest<'_>, pos: egui::Pos2) -> Option<usize> {
    let galley = request.galley;
    let local = pos - request.offset;
    let cell = request
        .tables
        .and_then(|tables| hit_test(tables, galley, local));
    let cursor = cell.as_ref().map_or_else(
        || hidden_rows::cursor_at(galley, local, request.tables),
        CellHit::cursor,
    );
    // The nearest place between two chars: the pointer is on one of them.
    let place = galley.layout_from_cursor(cursor);
    let row = galley.rows.get(place.row)?;
    if !row.rect().y_range().contains(local.y) {
        return None;
    }
    let under = |column: usize| {
        let glyph = row.glyphs.get(column)?;
        let left = row.pos.x + glyph.pos.x;
        (left..left + glyph.advance_width)
            .contains(&local.x)
            .then_some(column)
    };
    let column = place.column.0;
    let on = under(column).or_else(|| under(column.checked_sub(1)?))?;
    let after = (cursor.index.0 + on).checked_sub(column)?;
    let map = request.display_map;
    Some(request.char_offset_base + map.map_or(after, |map| map.display_to_doc_cursor(after)))
}

fn show(response: &egui::Response, leads_to: &str, can_open: bool) {
    response.clone().on_hover_ui_at_pointer(|ui| {
        let cut = leads_to.char_indices().nth(SHOWN_CHARS);
        let shown = cut.map_or_else(
            || leads_to.to_owned(),
            |(end, _)| format!("{}…", &leads_to[..end]),
        );
        ui.label(shown);
        if can_open {
            ui.weak("Ctrl+click to open");
        }
    });
}
