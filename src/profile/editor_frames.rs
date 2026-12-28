//! Real editor-path frame workloads: scrolling, typing, selection drag and pane
//! resize over prose, a large store-backed file, several views of one buffer
//! and many tabs.
//!
//! Each measured frame has the scope of
//! [`UiRenderFrameHarness::run_event_to_tessellation_scroll_frame`]: input
//! construction, app update, the editor widget (layout cache,
//! `build_editor_galley`, input processing, painting) and egui tessellation.
//! GPU work and present are outside it. Fixture setup, settling frames and
//! focusing the editor are outside timing.
use super::render::{
    PROFILE_SCREEN_SIZE, RenderPreparationSample, UiRenderFrameHarness, profile_app,
    store_backed_buffer_from_path, store_backed_profile_buffer,
};
use super::support::{
    duplicate_primary_view, install_navigation_workspace, install_profile_tab,
    repeat_line_to_target_size, unique_profile_session_root,
};
use super::{KB, MB, SEARCH_VIEW_DUPLICATES_PER_TAB};
use crate::ScratchpadApp;
use crate::app::app_state::workspace::zoom;
use crate::app::domain::markdown::TableCommand;
use crate::app::domain::{BufferState, WorkspaceTab};
use eframe::egui;
use std::path::Path;

/// The 120 Hz frame budget each frame is compared against.
pub const EDITOR_FRAME_BUDGET_MS: f64 = 8.33;
/// The tail budget the realistic frame probe applies to p99.
pub const EDITOR_FRAME_P99_BUDGET_MS: f64 = 12.0;
/// Frames run before measurement so caches and egui state are steady.
pub const EDITOR_FRAME_WARMUP_FRAMES: usize = 30;

const PROSE_BYTES: usize = 256 * KB;
const STORE_BYTES: usize = 64 * MB;
const MANY_TABS: usize = 10_000;
/// The measurement manifest's "all" workload: 10,000 targets of 16 KiB.
const MANY_TABS_BYTES_PER_TAB: usize = 16 * KB;
const SETTLE_FRAMES: usize = 3;
/// A point inside the first editor pane of every fixture, clear of the tab
/// strip, the line-number gutter, the first vertical split and the lines of
/// table columns, which take a click for themselves.
const FOCUS_POINT: egui::Pos2 = egui::pos2(350.0, 240.0);
const TYPING_SCRIPT: [TypingStep; 12] = [
    TypingStep::Text("h"),
    TypingStep::Text("e"),
    TypingStep::Text("l"),
    TypingStep::Text("l"),
    TypingStep::Text("o"),
    TypingStep::Key(egui::Key::Enter),
    TypingStep::Key(egui::Key::Backspace),
    TypingStep::Key(egui::Key::Backspace),
    TypingStep::Key(egui::Key::Backspace),
    TypingStep::Key(egui::Key::Backspace),
    TypingStep::Key(egui::Key::Backspace),
    TypingStep::Key(egui::Key::Backspace),
];
const DRAG_FRAMES: usize = 32;
const RESIZE_STEPS: usize = 21;
const RESIZE_STEP_PX: f32 = 20.0;
const ZOOM_STEP: f32 = 0.03;
const ZOOM_SCROLL_FRAMES: usize = 4;

/// Paragraph-length prose that wraps at any ordinary pane width.
const PROSE_PARAGRAPH: &str = "Plain-text notes are the oldest kind of document most people keep. \
A paragraph like this one runs on for several sentences, long enough that the editor wraps it \
across rows at any ordinary window width, and a blank line separates it from the next. Notes \
carry dates such as 2026-12-04, quoted phrases, paths like docs/notes.txt and the odd word in \
another script, such as café or 東京, the way real notes do.\nA short line follows.\n\n";

/// About 0.6 KiB (28 lines) of Markdown: headings of several levels, wrapped prose, and a
/// fenced block holding a line that looks like a heading.
const MARKDOWN_BLOCK: &str = "# Notes for the week\n\nPlain-text notes are the oldest kind of document most people keep. \
A paragraph like this one runs on for several sentences, long enough that the editor wraps it \
across rows at any ordinary window width.\n\n## Decisions\n\nA short line follows, then code.\n\n\
```rust\nfn example() -> usize {\n    // # not a heading: inside the fence\n    42\n}\n```\n\n\
### Open points\n\n- an item with café and 東京\n- another item\n\n#### Small heading\n\n\
~~~\n# also inside a fence\n~~~\n\nClosing prose for this block of notes, again long enough to wrap \
once or twice in a normal pane.\n\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorFrameFixture {
    /// An in-memory prose file of wrapped paragraphs.
    Prose,
    /// A 64 MiB file opened through the production chunk-store read.
    StoreLarge,
    /// One prose buffer shown in five views of the same tab.
    SharedViews,
    /// 10,000 tabs of 16 KiB each; the active tab is one of them.
    ManyTabs,
    /// An in-memory Markdown file (headings, prose, fenced code) with
    /// Markdown on and its fence index built before measurement.
    MarkdownProse,
    /// A 64 MiB Markdown file opened through the chunk store, with Markdown
    /// on and its fence index built before measurement.
    MarkdownStore,
    /// [`Self::MarkdownProse`]'s text with Markdown off, for the overhead.
    MarkdownProseOff,
    /// [`Self::MarkdownStore`]'s text with Markdown off, for the overhead.
    MarkdownStoreOff,
    /// A Markdown document opening with a grid table at the caps, Markdown on.
    MarkdownTable(TableShape),
    /// [`Self::MarkdownTable`]'s text with Markdown off.
    MarkdownTableOff(TableShape),
    /// Thousands of small grid tables, every one already found by the
    /// table locator, Markdown on.
    ManyTables,
    /// 1,000 tabs with Markdown on and their fence indexes built, one of
    /// them active.
    IdleMarkdownTabs,
    /// Adjacent grid tables at the caps, store-backed, Markdown on.
    AdjacentTables,
    /// [`Self::Prose`] with the search panel open and its results listed.
    SearchResults,
    /// [`Self::SearchResults`] over a document of 20,000 pieces.
    SearchResultsFragmented,
    /// One line of 256 KiB in memory, word wrap off.
    OneLine,
    /// One line of 64 MiB opened through the chunk store, word wrap off.
    OneLineStore,
    /// [`Self::ManyTabs`] with ten tabs of every name.
    RepeatedNames,
}

impl EditorFrameFixture {
    /// The Markdown-off fixtures of the Phase 0 baseline.
    pub const ALL: [Self; 4] = [
        Self::Prose,
        Self::StoreLarge,
        Self::SharedViews,
        Self::ManyTabs,
    ];

    /// The fixtures over Markdown text: Markdown on, then the same texts with
    /// Markdown off.
    pub const MARKDOWN: [Self; 4] = [
        Self::MarkdownProse,
        Self::MarkdownStore,
        Self::MarkdownProseOff,
        Self::MarkdownStoreOff,
    ];

    /// The grid-table fixtures: Markdown on, then the same texts with
    /// Markdown off.
    pub const TABLES: [Self; 6] = [
        Self::MarkdownTable(TableShape::Rows40Cols8),
        Self::MarkdownTable(TableShape::Rows80Cols4),
        Self::MarkdownTable(TableShape::Rows100Cols3),
        Self::MarkdownTableOff(TableShape::Rows40Cols8),
        Self::MarkdownTableOff(TableShape::Rows80Cols4),
        Self::MarkdownTableOff(TableShape::Rows100Cols3),
    ];

    /// A table at the caps wider than the pane and not wrapped (the canvas
    /// widens), Markdown on and off.
    pub const WIDE_TABLE: [Self; 2] = [
        Self::MarkdownTable(TableShape::Wide40Cols8),
        Self::MarkdownTableOff(TableShape::Wide40Cols8),
    ];

    /// A table whose cells word wrap wraps, Markdown on and off.
    pub const WRAPPED_TABLE: [Self; 2] = [
        Self::MarkdownTable(TableShape::Wrapped40Cols6),
        Self::MarkdownTableOff(TableShape::Wrapped40Cols6),
    ];

    /// Tables far larger than the frame shows, Markdown on and off.
    pub const LARGE_TABLES: [Self; 8] = [
        Self::MarkdownTable(TableShape::Rows5000Cols4),
        Self::MarkdownTable(TableShape::Rows600Cols32),
        Self::MarkdownTable(TableShape::Rows50000Cols4),
        Self::MarkdownTable(TableShape::Rows2000Cols100),
        Self::MarkdownTableOff(TableShape::Rows5000Cols4),
        Self::MarkdownTableOff(TableShape::Rows600Cols32),
        Self::MarkdownTableOff(TableShape::Rows50000Cols4),
        Self::MarkdownTableOff(TableShape::Rows2000Cols100),
    ];

    /// A pipe block that is no table (plain source), Markdown on and off.
    pub const TABLE_OVER_CAP: [Self; 2] = [
        Self::MarkdownTable(TableShape::OverCap),
        Self::MarkdownTableOff(TableShape::OverCap),
    ];

    /// Whether the fixture switches Markdown on.
    #[must_use]
    pub fn markdown(self) -> bool {
        matches!(
            self,
            Self::MarkdownProse
                | Self::MarkdownStore
                | Self::MarkdownTable(_)
                | Self::ManyTables
                | Self::IdleMarkdownTabs
                | Self::AdjacentTables
        )
    }

    /// The Criterion parameter and report name for this fixture.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Prose => "prose",
            Self::StoreLarge => "store_64mib",
            Self::SharedViews => "shared_views_5",
            Self::ManyTabs => "tabs_10000",
            Self::MarkdownProse => "markdown_prose",
            Self::MarkdownStore => "markdown_store_64mib",
            Self::MarkdownProseOff => "markdown_prose_off",
            Self::MarkdownStoreOff => "markdown_store_64mib_off",
            Self::MarkdownTable(shape) => shape.id(true),
            Self::MarkdownTableOff(shape) => shape.id(false),
            Self::ManyTables => "many_tables_5000",
            Self::IdleMarkdownTabs => "idle_markdown_tabs_1000",
            Self::AdjacentTables => "adjacent_tables_40x8",
            Self::SearchResults => "search_results",
            Self::SearchResultsFragmented => "search_results_20000_pieces",
            Self::OneLine => "one_line_256kib",
            Self::OneLineStore => "one_line_64mib",
            Self::RepeatedNames => "tabs_10000_repeated_names",
        }
    }

    #[must_use]
    pub(crate) fn text_backing(self) -> &'static str {
        match self {
            Self::StoreLarge
            | Self::MarkdownStore
            | Self::MarkdownStoreOff
            | Self::OneLineStore
            | Self::AdjacentTables => "store",
            Self::Prose
            | Self::SharedViews
            | Self::ManyTabs
            | Self::MarkdownProse
            | Self::MarkdownProseOff
            | Self::MarkdownTable(_)
            | Self::MarkdownTableOff(_)
            | Self::ManyTables
            | Self::SearchResults
            | Self::SearchResultsFragmented
            | Self::OneLine
            | Self::RepeatedNames
            | Self::IdleMarkdownTabs => "owned",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorFrameInteraction {
    /// Wheel scrolling as in `run_event_to_tessellation_scroll_frame`, over the
    /// focused editor rather than the window centre.
    Scroll,
    /// Typed characters, Enter and Backspace; every frame edits the buffer.
    Typing,
    /// A primary-button drag that extends the selection every frame.
    SelectionDrag,
    /// The window narrows step by step, changing the wrap width every frame.
    Resize,
    /// The active view zooms in step by step, so the text is laid out at
    /// another size every frame.
    Zoom,
    /// No input: every frame is a layout-cache hit.
    Idle,
    /// First display: before each frame (untimed) every layout, width and
    /// locator cache is emptied and egui drops its cached galleys.
    Cold,
    /// Typing and Backspace in a table cell narrower than its column.
    TableTyping,
    /// Typing and Backspace at the end of a column's widest cell.
    TableTypingWidest,
    /// Tab, Shift+Tab, Enter and Up between table cells.
    TableNavigation,
    /// Tab in the last cell of a table one row short of a cap, then undo.
    TableAddRow,
    /// Sideways wheel scrolling over the editor, reversing every 8 frames.
    SidewaysScroll,
    /// A row or column command on a grid table, as the context menu applies
    /// it: the frame that applies it, or the frame that lays it out.
    TableCommand(TableCommand, CommandFrame),
    /// A caret jump into tables nothing has laid out yet, then frames with
    /// no input (`adjacent_tables`).
    TableJump,
    /// Ctrl+Home from far down the document, and the frame after it
    /// (`jump_up`).
    JumpUp,
    /// Ctrl+Z and Ctrl+Y in turn on one typed character (`undo_redo`).
    UndoRedo,
    /// No input, but the active tab has another name than in the frame
    /// before.
    Renamed,
}

impl EditorFrameInteraction {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 4] = [
        Self::Scroll,
        Self::Typing,
        Self::SelectionDrag,
        Self::Resize,
    ];

    /// Every row and column command, the frame that applies it and the frame
    /// that lays it out.
    pub const TABLE_COMMANDS: [Self; 12] = {
        let mut all = [Self::Idle; 12];
        let mut index = 0;
        while index < 12 {
            let frame = if index % 2 == 0 {
                CommandFrame::Apply
            } else {
                CommandFrame::Layout
            };
            all[index] = Self::TableCommand(TableCommand::ALL[index / 2], frame);
            index += 1;
        }
        all
    };

    /// Inserting a row below and a column to the right (see
    /// [`Self::TABLE_COMMANDS`]).
    pub const LARGE_TABLE_COMMANDS: [Self; 4] = {
        let all = Self::TABLE_COMMANDS;
        [all[2], all[3], all[6], all[7]]
    };

    /// The Criterion group and report name for this interaction.
    #[must_use]
    pub fn group(self) -> &'static str {
        match self {
            Self::Scroll => "editor_frame_scroll",
            Self::Typing => "editor_frame_typing",
            Self::SelectionDrag => "editor_frame_selection_drag",
            Self::Resize => "editor_frame_resize",
            Self::Zoom => "editor_frame_zoom",
            Self::Idle => "editor_frame_idle",
            Self::Cold => "editor_frame_cold",
            Self::TableTyping => "editor_frame_table_typing",
            Self::TableTypingWidest => "editor_frame_table_typing_widest",
            Self::TableNavigation => "editor_frame_table_navigation",
            Self::TableAddRow => "editor_frame_table_add_row",
            Self::SidewaysScroll => "editor_frame_sideways_scroll",
            Self::TableCommand(command, frame) => table_commands::group(command, frame),
            Self::TableJump => "editor_frame_table_jump",
            Self::JumpUp => "editor_frame_jump_up",
            Self::UndoRedo => "editor_frame_undo_redo",
            Self::Renamed => "editor_frame_renamed",
        }
    }
}

/// One fixture under one interaction, with its sizes.
#[derive(Clone, Copy, Debug)]
pub struct EditorFrameWorkload {
    pub fixture: EditorFrameFixture,
    pub(crate) interaction: EditorFrameInteraction,
    /// Bytes of the edited document (per tab for [`EditorFrameFixture::ManyTabs`]).
    pub(crate) document_bytes: usize,
    /// Open tabs; one except for [`EditorFrameFixture::ManyTabs`].
    pub(crate) tab_count: usize,
}

impl EditorFrameWorkload {
    /// The sizes the benchmarks and the recorded baseline use.
    #[must_use]
    pub fn standard(fixture: EditorFrameFixture, interaction: EditorFrameInteraction) -> Self {
        let (document_bytes, tab_count) = match fixture {
            EditorFrameFixture::Prose
            | EditorFrameFixture::SharedViews
            | EditorFrameFixture::MarkdownProse
            | EditorFrameFixture::MarkdownProseOff
            | EditorFrameFixture::MarkdownTable(_)
            | EditorFrameFixture::SearchResults
            | EditorFrameFixture::SearchResultsFragmented
            | EditorFrameFixture::OneLine
            | EditorFrameFixture::MarkdownTableOff(_) => (PROSE_BYTES, 1),
            EditorFrameFixture::StoreLarge
            | EditorFrameFixture::MarkdownStore
            | EditorFrameFixture::OneLineStore
            | EditorFrameFixture::MarkdownStoreOff => (STORE_BYTES, 1),
            EditorFrameFixture::ManyTabs | EditorFrameFixture::RepeatedNames => {
                (MANY_TABS_BYTES_PER_TAB, MANY_TABS)
            }
            EditorFrameFixture::ManyTables => (many_tables::document_bytes(), 1),
            EditorFrameFixture::AdjacentTables => (adjacent_tables::document_bytes(), 1),
            EditorFrameFixture::IdleMarkdownTabs => (
                idle_markdown_tabs::BYTES_PER_TAB,
                idle_markdown_tabs::IDLE_MARKDOWN_TABS,
            ),
        };
        Self {
            fixture,
            interaction,
            document_bytes,
            tab_count,
        }
    }

    #[must_use]
    pub fn scenario_id(&self) -> String {
        format!("{}/{}", self.interaction.group(), self.fixture.id())
    }

    #[must_use]
    pub(crate) fn view_count(&self) -> usize {
        match self.fixture {
            EditorFrameFixture::SharedViews => 1 + SEARCH_VIEW_DUPLICATES_PER_TAB,
            _ => 1,
        }
    }

    #[must_use]
    pub fn measurement_contract(&self) -> serde_json::Value {
        let mut contract = super::fixtures::contract(
            self.fixture.text_backing(),
            true,
            "ScratchpadApp::logic/ui/native_editor/tessellation",
        );
        contract["document_bytes"] = serde_json::json!(self.document_bytes);
        contract["tab_count"] = serde_json::json!(self.tab_count);
        contract["view_count"] = serde_json::json!(self.view_count());
        contract["markdown"] = serde_json::json!(self.fixture.markdown());
        contract
    }
}

#[derive(Clone, Copy)]
enum TypingStep {
    Text(&'static str),
    Key(egui::Key),
}

/// Drives one [`EditorFrameWorkload`] through the real editor path.
pub struct EditorFrameHarness {
    frames: UiRenderFrameHarness,
    interaction: EditorFrameInteraction,
    editor_rect: egui::Rect,
    step: usize,
}

impl EditorFrameHarness {
    /// Build the fixture, settle the first frames and focus the editor with a
    /// click; every interaction then targets the focused editor. None of this
    /// is timed.
    #[must_use]
    pub fn new(workload: EditorFrameWorkload) -> Self {
        let session_root = unique_profile_session_root("editor-frames");
        let mut app = profile_app(&session_root);
        install_fixture(&mut app, &session_root, &workload);
        let mut harness = Self::from_app(app, session_root, workload.interaction);
        if workload.fixture.markdown() {
            harness.wait_for_fence_index();
        }
        if let EditorFrameFixture::MarkdownTable(shape)
        | EditorFrameFixture::MarkdownTableOff(shape) = workload.fixture
        {
            if let EditorFrameInteraction::TableCommand(command, _) = workload.interaction {
                table_commands::prepare(&mut harness.frames, command);
            } else if table_input::is_table_input(workload.interaction) {
                table_input::place_caret(harness.app_mut(), shape, workload.interaction);
            } else {
                tables::place_caret_below(harness.app_mut(), shape);
            }
            harness.warm_up(SETTLE_FRAMES);
        }
        if workload.interaction == EditorFrameInteraction::UndoRedo {
            undo_redo::prepare(&mut harness.frames);
        }
        harness.settle_fixture(workload.fixture);
        if workload.interaction == EditorFrameInteraction::Zoom {
            harness.scroll_down();
        }
        harness
    }

    /// Scrolls off the top of the document, where zooming has text above the
    /// view to keep it in place for.
    fn scroll_down(&mut self) {
        let pointer = self.editor_rect.center();
        for _ in 0..ZOOM_SCROLL_FRAMES {
            let input = self.frames.wheel_input_at(pointer, -96.0);
            self.frames.run_untimed_frame(input);
        }
        self.warm_up(SETTLE_FRAMES);
    }

    /// What a fixture needs done in the running app before it is measured.
    fn settle_fixture(&mut self, fixture: EditorFrameFixture) {
        match fixture {
            EditorFrameFixture::IdleMarkdownTabs => idle_markdown_tabs::wait_until_indexed(self),
            EditorFrameFixture::ManyTables => many_tables::prepare(self.app_mut()),
            EditorFrameFixture::AdjacentTables => adjacent_tables::place_caret(self.app_mut()),
            EditorFrameFixture::SearchResults | EditorFrameFixture::SearchResultsFragmented => {
                listed_search::list_results(self);
            }
            _ => return,
        }
        self.warm_up(SETTLE_FRAMES);
    }

    /// Runs untimed frames until the active document's fence index is
    /// complete (every fixture's index fits the memory budget). The first
    /// frame that draws a Markdown document starts the index.
    fn wait_for_fence_index(&mut self) {
        let started = std::time::Instant::now();
        loop {
            let app = self.frames.app();
            let status = app
                .tab_manager
                .active_tab()
                .map(|tab| tab.active_buffer().id)
                .and_then(|id| app.markdown_fence_index(id))
                .map(crate::app::domain::markdown::FenceIndex::status);
            match status {
                Some(crate::app::domain::markdown::FenceIndexStatus::Complete) => return,
                Some(
                    stopped @ (crate::app::domain::markdown::FenceIndexStatus::OverBudget
                    | crate::app::domain::markdown::FenceIndexStatus::ReadFailed),
                ) => {
                    panic!("the fence index stopped: {stopped:?}")
                }
                _ => {}
            }
            assert!(
                started.elapsed() < std::time::Duration::from_secs(120),
                "the fence index did not complete"
            );
            let input = self.frames.timed_input(PROFILE_SCREEN_SIZE);
            self.frames.run_untimed_frame(input);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// The same setup over an app whose workspace is already installed. The
    /// harness owns `session_root` and removes it on drop.
    pub(super) fn from_app(
        app: ScratchpadApp,
        session_root: std::path::PathBuf,
        interaction: EditorFrameInteraction,
    ) -> Self {
        let mut frames = UiRenderFrameHarness::from_app(app, session_root);
        for _ in 0..SETTLE_FRAMES {
            frames.run_untimed_frame(frames.timed_input(PROFILE_SCREEN_SIZE));
        }
        let editor_rect = focus_editor(&mut frames);
        Self {
            frames,
            interaction,
            editor_rect,
            step: 0,
        }
    }

    /// Switch the interaction later frames perform.
    pub(super) fn set_interaction(&mut self, interaction: EditorFrameInteraction) {
        self.interaction = interaction;
    }

    /// Run frames that are not measured, so caches and egui state are steady.
    pub fn warm_up(&mut self, frames: usize) {
        for _ in 0..frames {
            let _ = self.run_frame();
        }
    }

    /// Run and time one frame of this workload's interaction.
    pub fn run_frame(&mut self) -> RenderPreparationSample {
        let step = self.step;
        self.step += 1;
        match self.interaction {
            EditorFrameInteraction::Scroll => {
                let pointer = self.editor_rect.center();
                self.frames
                    .run_event_to_tessellation_frame(|frames| frames.scroll_input_at(pointer))
            }
            EditorFrameInteraction::Typing => self
                .frames
                .run_event_to_tessellation_frame(|frames| typing_input(frames, step)),
            EditorFrameInteraction::SelectionDrag => {
                let rect = self.editor_rect;
                self.frames
                    .run_event_to_tessellation_frame(|frames| drag_input(frames, rect, step))
            }
            EditorFrameInteraction::Resize => self
                .frames
                .run_event_to_tessellation_frame(|frames| resize_input(frames, step)),
            EditorFrameInteraction::Zoom => {
                zoom_step(self.frames.app_mut(), step);
                self.frames.run_event_to_tessellation_frame(|frames| {
                    frames.timed_input(PROFILE_SCREEN_SIZE)
                })
            }
            EditorFrameInteraction::Idle => self
                .frames
                .run_event_to_tessellation_frame(|frames| frames.timed_input(PROFILE_SCREEN_SIZE)),
            EditorFrameInteraction::SidewaysScroll => {
                let pointer = self.editor_rect.center();
                self.frames.run_event_to_tessellation_frame(|frames| {
                    tables::sideways_input(frames, pointer, step)
                })
            }
            EditorFrameInteraction::Cold => {
                tables::make_cold(&mut self.frames);
                self.frames.run_event_to_tessellation_frame(|frames| {
                    frames.timed_input(PROFILE_SCREEN_SIZE)
                })
            }
            EditorFrameInteraction::TableCommand(command, measured) => {
                table_commands::frame(&mut self.frames, command, measured, step)
            }
            EditorFrameInteraction::TableJump => {
                adjacent_tables::jump_frame(&mut self.frames, step)
            }
            EditorFrameInteraction::JumpUp => jump_up::frame(&mut self.frames, step),
            EditorFrameInteraction::Renamed => tab_names::renamed_frame(self, step),
            EditorFrameInteraction::UndoRedo => self
                .frames
                .run_event_to_tessellation_frame(|frames| undo_redo::input(frames, step)),
            interaction => self.frames.run_event_to_tessellation_frame(|frames| {
                table_input::input(frames, interaction, step)
            }),
        }
    }

    /// The app under test, for checks on what the frames did.
    #[must_use]
    pub(crate) fn app(&self) -> &ScratchpadApp {
        self.frames.app()
    }

    pub(super) fn app_mut(&mut self) -> &mut ScratchpadApp {
        self.frames.app_mut()
    }
}

fn install_fixture(app: &mut ScratchpadApp, session_root: &Path, workload: &EditorFrameWorkload) {
    let bytes = workload.document_bytes;
    match workload.fixture {
        EditorFrameFixture::Prose | EditorFrameFixture::SearchResults => {
            install_profile_tab(app, WorkspaceTab::new(prose_buffer(bytes)), |_| ());
        }
        EditorFrameFixture::StoreLarge => {
            let buffer = store_backed_profile_buffer(app, session_root, bytes);
            install_profile_tab(app, WorkspaceTab::new(buffer), |_| ());
        }
        EditorFrameFixture::SharedViews => {
            let mut tab = WorkspaceTab::new(prose_buffer(bytes));
            let primary_view_id = tab.layout.active_view_id;
            duplicate_primary_view(&mut tab, primary_view_id, 0);
            install_profile_tab(app, tab, |_| ());
        }
        EditorFrameFixture::ManyTabs => {
            install_navigation_workspace(app, workload.tab_count, 1, bytes);
        }
        EditorFrameFixture::MarkdownProse | EditorFrameFixture::MarkdownProseOff => {
            let mut buffer = BufferState::new(
                "editor_frames_markdown.md".to_owned(),
                repeat_line_to_target_size(MARKDOWN_BLOCK, bytes),
                None,
            );
            buffer.markdown = workload.fixture.markdown();
            install_profile_tab(app, WorkspaceTab::new(buffer), |_| ());
        }
        EditorFrameFixture::MarkdownStore | EditorFrameFixture::MarkdownStoreOff => {
            let path = session_root.join("frame-fixture.md");
            std::fs::create_dir_all(session_root).unwrap();
            std::fs::write(&path, repeat_line_to_target_size(MARKDOWN_BLOCK, bytes)).unwrap();
            let mut buffer = store_backed_buffer_from_path(app, &path);
            buffer.markdown = workload.fixture.markdown();
            install_profile_tab(app, WorkspaceTab::new(buffer), |_| ());
        }
        EditorFrameFixture::MarkdownTable(shape) | EditorFrameFixture::MarkdownTableOff(shape) => {
            tables::install(app, shape, workload.fixture.markdown(), bytes);
        }
        EditorFrameFixture::ManyTables => many_tables::install(app),
        EditorFrameFixture::IdleMarkdownTabs => idle_markdown_tabs::install(app),
        EditorFrameFixture::AdjacentTables => adjacent_tables::install(app, session_root),
        EditorFrameFixture::SearchResultsFragmented => {
            listed_search::install_fragmented(app, bytes);
        }
        EditorFrameFixture::OneLine | EditorFrameFixture::OneLineStore => {
            one_line::install(app, session_root, bytes);
        }
        EditorFrameFixture::RepeatedNames => {
            tab_names::install_repeated_names(app, workload.tab_count, bytes);
        }
    }
}

fn prose_buffer(bytes: usize) -> BufferState {
    BufferState::new(
        "editor_frames_prose.txt".to_owned(),
        repeat_line_to_target_size(PROSE_PARAGRAPH, bytes),
        None,
    )
}

/// Click the editor at [`FOCUS_POINT`] and return the visible part of the
/// focused editor. Its full rect spans the whole document's height.
fn focus_editor(frames: &mut UiRenderFrameHarness) -> egui::Rect {
    for pressed in [true, false] {
        let mut input = frames.timed_input(PROFILE_SCREEN_SIZE);
        input.events.push(egui::Event::PointerMoved(FOCUS_POINT));
        input.events.push(egui::Event::PointerButton {
            pos: FOCUS_POINT,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        frames.run_untimed_frame(input);
    }
    let ctx = frames.ctx();
    let focused = ctx
        .memory(|memory| memory.focused())
        .expect("clicking the editor focuses it");
    ctx.read_response(focused)
        .expect("the focused editor has a response")
        .interact_rect
}

fn typing_input(frames: &UiRenderFrameHarness, step: usize) -> egui::RawInput {
    let mut input = frames.timed_input(PROFILE_SCREEN_SIZE);
    input
        .events
        .push(match TYPING_SCRIPT[step % TYPING_SCRIPT.len()] {
            TypingStep::Text(text) => egui::Event::Text(text.to_owned()),
            TypingStep::Key(key) => egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        });
    input
}

/// Press near the editor's top-left, drag towards its centre over
/// [`DRAG_FRAMES`] frames, release, and repeat. The selection changes every
/// frame and the pointer never leaves the editor, so nothing auto-scrolls.
fn drag_input(frames: &UiRenderFrameHarness, editor: egui::Rect, step: usize) -> egui::RawInput {
    let phase = step % DRAG_FRAMES;
    let start = editor.min + egui::vec2(editor.width() * 0.15, editor.height() * 0.15);
    let end = editor.min + egui::vec2(editor.width() * 0.6, editor.height() * 0.6);
    let pos = start + (end - start) * (phase as f32 / (DRAG_FRAMES - 1) as f32);
    let mut input = frames.timed_input(PROFILE_SCREEN_SIZE);
    input.events.push(egui::Event::PointerMoved(pos));
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    if phase == 0 {
        input.events.push(button(true));
    } else if phase == DRAG_FRAMES - 1 {
        input.events.push(button(false));
    }
    input
}

/// Zooms the active view in by [`ZOOM_STEP`] each frame, as Ctrl and the wheel
/// do, then back to 100 %. As with the widths of [`resize_input`], every
/// frame lays the visible text out at another size.
fn zoom_step(app: &mut ScratchpadApp, step: usize) {
    let factor = 1.0 + (step % RESIZE_STEPS) as f32 * ZOOM_STEP;
    zoom::active_view(app, zoom::ZoomChange::Factor(factor));
}

/// Narrow the window by [`RESIZE_STEP_PX`] each frame, then jump back. There
/// are more distinct widths than layout-cache entries, so every frame lays
/// the visible slice out again at a new wrap width.
fn resize_input(frames: &UiRenderFrameHarness, step: usize) -> egui::RawInput {
    let narrowed = (step % RESIZE_STEPS) as f32 * RESIZE_STEP_PX;
    frames.timed_input(egui::vec2(
        PROFILE_SCREEN_SIZE.x - narrowed,
        PROFILE_SCREEN_SIZE.y,
    ))
}

mod adjacent_tables;
mod idle_markdown_tabs;
mod jump_up;
mod latency;
mod listed_search;
mod many_tables;
mod one_line;
mod tab_names;
mod table_commands;
mod table_input;
mod tables;
mod undo_redo;
pub use latency::{FrameLatencySummary, assert_no_markdown_work};
pub use table_commands::CommandFrame;
pub use tables::{TableShape, table_document};

#[cfg(test)]
mod canvas_support;
#[cfg(test)]
mod canvas_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod wide_table_tests;
