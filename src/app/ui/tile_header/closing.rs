//! How a pane's close control says what it closes: in the pane's header and
//! in the editor's context menu.
use crate::app::domain::{PaneClosing, ViewId, WorkspaceTab};
use crate::app::shortcut_keymap::ShortcutAction;
use crate::app::ui::line_icon::{CLOSE_PANE, CLOSE_PANE_AND_FILE, LineIcon, MenuIcon};

/// The close control of one pane.
pub(crate) struct ClosingLook {
    pub(crate) closing: PaneClosing,
    /// What goes and what stays, for the tooltip and for screen readers.
    pub(crate) description: String,
}

impl ClosingLook {
    pub(crate) fn of(tab: &WorkspaceTab, view_id: ViewId) -> Option<Self> {
        let closing = tab.pane_closing(view_id)?;
        let name = tab.buffer_for_view(view_id)?.display_name();
        let description = match closing {
            PaneClosing::Pane => format!("Close pane ({name} stays open in another pane)"),
            PaneClosing::PaneAndFile => format!("Close pane and {name}"),
            PaneClosing::File => format!("Close {name}"),
        };
        Some(Self {
            closing,
            description,
        })
    }

    /// The drawn icon; closing a file alone keeps the plain X.
    pub(crate) fn lines(&self) -> Option<&'static LineIcon> {
        match self.closing {
            PaneClosing::Pane => Some(&CLOSE_PANE),
            PaneClosing::PaneAndFile => Some(&CLOSE_PANE_AND_FILE),
            PaneClosing::File => None,
        }
    }

    pub(crate) fn menu_icon(&self) -> MenuIcon<'static> {
        self.lines()
            .map_or(MenuIcon::Glyph(egui_phosphor::X), MenuIcon::Lines)
    }

    pub(crate) fn shortcut(&self) -> ShortcutAction {
        match self.closing {
            PaneClosing::Pane | PaneClosing::PaneAndFile => ShortcutAction::CloseTile,
            PaneClosing::File => ShortcutAction::CloseTab,
        }
    }
}
