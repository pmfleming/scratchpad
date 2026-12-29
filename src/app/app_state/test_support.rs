//! Shared headless fixtures; callers own the temporary directory lifetime.
use super::ScratchpadApp;
use crate::app::domain::{BufferState, TabManager, WorkspaceTab};
use crate::app::fonts::{EditorFontPreset, EditorFontSelection, apply_editor_fonts};
use crate::app::services::file_service::FileService;
use crate::app::services::{session_store::SessionStore, settings_store::SettingsStore};
use crate::app::startup::StartupOptions;
use eframe::{App, egui};
use egui_kittest::Harness;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) fn test_app(root: &Path) -> ScratchpadApp {
    let mut app = ScratchpadApp::with_stores_and_startup(
        SessionStore::new(root.join("session")),
        SettingsStore::new(root.join("settings")),
        StartupOptions::default(),
    );
    app.set_session_persist_on_drop(false);
    app
}

/// A test app whose workspace is exactly `tabs`, with no tab-strip selection.
pub(crate) fn test_app_with_tabs(root: &Path, tabs: Vec<WorkspaceTab>) -> ScratchpadApp {
    let mut app = test_app(root);
    app.tab_manager = TabManager::for_test_tabs(tabs);
    super::workspace::clear_tab_selection(&mut app);
    app
}

/// An app partway through restoring `tabs`: those from `first_cold` on are
/// shells whose text is still only in the store, but for the active one, which
/// is the first or, when that is to be unloaded, the last.
pub(crate) fn partly_loaded_app(
    root: &Path,
    tabs: Vec<WorkspaceTab>,
    first_cold: usize,
) -> ScratchpadApp {
    let mut app = test_app(root);
    let store = app.state.persistence.session_store.clone();
    let active = if first_cold == 0 { tabs.len() - 1 } else { 0 };
    store.persist(&tabs, active, 16.0, false).unwrap();
    let mut shells = Vec::new();
    let on_tab = |index, tab, cold| {
        shells.push((index, tab, cold));
        true
    };
    store.load_streaming(|_, _| true, on_tab).unwrap();
    shells.sort_by_key(|(index, _, _)| *index);
    let (installed, cold): (Vec<_>, Vec<_>) =
        shells.into_iter().map(|(_, tab, cold)| (tab, cold)).unzip();
    app.tab_manager.set_tabs(installed, active);
    for (index, cold) in cold.into_iter().enumerate() {
        if let Some(cold) = cold {
            app.tab_manager.set_cold_session_tab(index, cold);
        }
        if index < first_cold {
            app.hydrate_tab_if_needed(index);
        }
    }
    let unloaded = tabs.len() - first_cold.max(1);
    assert_eq!(app.tab_manager.cold_session_tabs().len(), unloaded);
    app
}

/// One empty, pathless tab per name.
pub(crate) fn named_tabs(names: &[&str]) -> Vec<WorkspaceTab> {
    names
        .iter()
        .map(|name| WorkspaceTab::new(BufferState::new((*name).to_owned(), String::new(), None)))
        .collect()
}

/// Writes `text` to `root/name` and returns the file path.
pub(crate) fn write_file(root: &Path, name: &str, text: &str) -> PathBuf {
    let path = root.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

/// A clean buffer for an existing file, synchronized with its on-disk state.
pub(crate) fn disk_buffer(path: &Path, text: &str) -> BufferState {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let mut buffer = BufferState::new(name, text.into(), Some(path.to_path_buf()));
    buffer.sync_to_disk_state(FileService::read_disk_state(path).ok());
    buffer
}

/// Installs the standard editor fonts used by rendered UI tests.
pub(crate) fn apply_test_fonts(ctx: &egui::Context) {
    apply_editor_fonts(
        ctx,
        &EditorFontSelection::scratchpad(EditorFontPreset::Standard),
        4.0,
    )
    .unwrap();
}

/// egui's default fonts with monospace text drawn in the proportional
/// ones: the same font family and size, other glyphs.
pub(crate) fn monospace_as_proportional_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let proportional = fonts.families[&egui::FontFamily::Proportional].clone();
    fonts
        .families
        .insert(egui::FontFamily::Monospace, proportional);
    fonts
}

/// Fills egui's font atlas past the point where its next pass starts it
/// over.
pub(crate) fn fill_font_atlas(ctx: &egui::Context) {
    ctx.fonts_mut(|fonts| {
        for size in 40..400 {
            fonts.layout_no_wrap(
                "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".into(),
                egui::FontId::proportional(size as f32),
                egui::Color32::WHITE,
            );
            if fonts.font_atlas_fill_ratio() > 0.8 {
                return;
            }
        }
        panic!("the atlas did not fill enough to be started over");
    });
}

/// A kittest harness rendering `render` with standard fonts and ID-clash
/// warnings, already stepped past first-frame layout.
pub(crate) fn ui_harness<'a>(
    size: egui::Vec2,
    app: ScratchpadApp,
    render: impl FnMut(&mut egui::Ui, &mut ScratchpadApp) + 'a,
) -> Harness<'a, ScratchpadApp> {
    let mut harness = Harness::builder()
        .with_size(size)
        .with_context_setup(|ctx| {
            apply_test_fonts(ctx);
            ctx.options_mut(|o| o.warn_on_id_clash = true);
        })
        .build_ui_state(render, app);
    harness.run_steps(3);
    harness
}

pub(crate) fn logic(
    app: &mut ScratchpadApp,
    ctx: &egui::Context,
    input: &egui::RawInput,
) -> egui::LogicOutput {
    ctx.run_logic(input, |ctx| {
        App::logic(app, ctx, &mut eframe::Frame::_new_kittest());
    })
}

pub(crate) fn close_input() -> egui::RawInput {
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    input
}

pub(crate) fn wait_for_background_io(app: &mut ScratchpadApp) {
    assert!(
        app.wait_for_background_io_idle_timeout(Duration::from_secs(5)),
        "background work did not finish"
    );
}

/// The whole app UI at a desktop size, past first-frame layout.
pub(crate) fn app_ui_harness(app: ScratchpadApp) -> Harness<'static, ScratchpadApp> {
    ui_harness(egui::vec2(1200.0, 850.0), app, |ui, app| {
        App::ui(app, ui, &mut eframe::Frame::_new_kittest());
    })
}

/// Opens `buffer` in a second tab after the existing ones, keeping the first active.
pub(crate) fn add_tab(app: &mut ScratchpadApp, buffer: BufferState) {
    let mut tabs = app.tab_manager.tabs.as_slice().to_vec();
    tabs.push(crate::app::domain::WorkspaceTab::new(buffer));
    app.tab_manager.set_tabs(tabs, 0);
}

/// Runs `render` for a single headless frame with the standard test fonts and
/// returns the painted shapes, for paint code that needs no app state.
pub(crate) fn render_once(render: impl FnMut(&mut egui::Ui)) -> Vec<egui::epaint::ClippedShape> {
    let ctx = egui::Context::default();
    apply_test_fonts(&ctx);
    let mut output = ctx.run_ui(egui::RawInput::default(), render);
    output.textures_delta.clear();
    output.shapes
}

/// A small seeded generator, so a randomised test makes the same sequence
/// on every run.
pub(crate) struct Lcg(pub(crate) u64);

impl Lcg {
    /// The next value below `bound` (zero when `bound` is zero).
    pub(crate) fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

impl ScratchpadApp {
    pub(crate) fn open_search_and_replace(&mut self) {
        super::search_state::api::open_search_and_replace(self);
    }

    pub(crate) fn toggle_search(&mut self) {
        super::search_state::api::toggle_search(self);
    }

    pub(crate) fn set_search_replacement(&mut self, replacement: impl Into<String>) {
        super::search_state::api::set_search_replacement(self, replacement);
    }

    #[must_use]
    pub(crate) fn search_active_match_index(&self) -> Option<usize> {
        self.state.search_state.active_match_index()
    }
}

/// Closes tab `index` as the tab strip does and waits for its archive.
pub(crate) fn close_tab(app: &mut ScratchpadApp, index: usize) {
    crate::app::app_state::workspace_controller::perform_close_tab_no_persist(app, index);
    wait_for_background_io(app);
}

/// Closes the view `view` as its close button does and waits for its archive.
pub(crate) fn close_view(app: &mut ScratchpadApp, view: crate::app::domain::ViewId) {
    crate::app::commands::perform_close_view(app, view);
    wait_for_background_io(app);
}

/// A tab holding `first`, split vertically into a second view of a new
/// document holding `second` (the active view); the second view's id.
pub(crate) fn split_tab(
    first: BufferState,
    second: BufferState,
) -> (crate::app::domain::WorkspaceTab, crate::app::domain::ViewId) {
    let mut tab = crate::app::domain::WorkspaceTab::new(first);
    let view = tab
        .open_buffer_as_split(second, crate::app::domain::SplitAxis::Vertical, true, 0.5)
        .unwrap();
    (tab, view)
}

/// An untitled buffer named `name` holding `text`.
pub(crate) fn note(name: &str, text: &str) -> BufferState {
    BufferState::new(name.into(), text.into(), None)
}

/// What one frame painted, captured once with nested shape lists opened:
/// each text run and rectangle with its clip rectangle, and each circle.
pub(crate) struct Painted {
    pub(crate) texts: Vec<(egui::Rect, egui::epaint::TextShape)>,
    pub(crate) rects: Vec<(egui::Rect, egui::epaint::RectShape)>,
    pub(crate) circles: Vec<egui::epaint::CircleShape>,
}

impl Painted {
    pub(crate) fn of(shapes: &[egui::epaint::ClippedShape]) -> Self {
        fn visit(shape: &egui::Shape, clip: egui::Rect, painted: &mut Painted) {
            match shape {
                egui::Shape::Text(text) => painted.texts.push((clip, text.clone())),
                egui::Shape::Rect(rect) => painted.rects.push((clip, rect.clone())),
                egui::Shape::Circle(circle) => painted.circles.push(*circle),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        visit(shape, clip, painted);
                    }
                }
                _ => {}
            }
        }
        let mut painted = Self {
            texts: Vec::new(),
            rects: Vec::new(),
            circles: Vec::new(),
        };
        for clipped in shapes {
            visit(&clipped.shape, clipped.clip_rect, &mut painted);
        }
        painted
    }

    /// The first text run whose text starts with `prefix`.
    pub(crate) fn text(&self, prefix: &str) -> Option<&egui::epaint::TextShape> {
        let mut texts = self.texts.iter().map(|(_, text)| text);
        texts.find(|text| text.galley.text().starts_with(prefix))
    }

    /// Whether a rectangle satisfying `matches` was painted.
    pub(crate) fn any_rect(&self, matches: impl Fn(&egui::epaint::RectShape) -> bool) -> bool {
        self.rects.iter().any(|(_, rect)| matches(rect))
    }
}

/// The test fonts and dark or light visuals on `ctx`.
pub(crate) fn apply_test_theme(ctx: &egui::Context, dark: bool) {
    apply_test_fonts(ctx);
    ctx.set_visuals(if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    });
}

/// A buffer of the file at `path`, read and observed as opening it does.
pub(crate) fn loaded_buffer(path: &Path) -> BufferState {
    FileService::build_buffer_from_file_content(
        path,
        FileService::read_file(path).unwrap(),
        Some(FileService::read_disk_state(path).unwrap()),
    )
}

/// The active tab's active buffer.
pub(crate) fn buffer(app: &ScratchpadApp) -> &BufferState {
    app.tab_manager.active_tab().unwrap().active_buffer()
}

/// The active tab's active buffer, mutably.
pub(crate) fn buffer_mut(app: &mut ScratchpadApp) -> &mut BufferState {
    app.tab_manager
        .active_tab_mut()
        .unwrap()
        .active_buffer_mut()
}

/// The names of the workspace tabs' first buffers, in tab order.
pub(crate) fn tab_names(app: &ScratchpadApp) -> Vec<String> {
    app.tab_manager
        .tabs
        .as_slice()
        .iter()
        .map(|tab| tab.buffers.buffer.name.clone())
        .collect()
}

/// Checks the magnifying glass a search field paints at its start, among
/// the shapes `painted`: inside `field` and within 16 points of its start,
/// in a colour at least 3:1 on `background`, centred on the first line of
/// the text `shown` in the field (its hint or query), whose first glyph is
/// at or after the icon's right edge.
pub(crate) fn assert_search_icon(
    painted: &Painted,
    field: egui::Rect,
    shown: &str,
    background: egui::Color32,
    context: &str,
) {
    let found = |wanted: &str| {
        let mut texts = painted.texts.iter().map(|(_, text)| text);
        texts
            .find(|text| {
                text.galley.text().starts_with(wanted)
                    && field.intersects(text.visual_bounding_rect())
            })
            .unwrap_or_else(|| panic!("{context}: no {wanted:?} painted in the field"))
    };
    let (icon, text) = (found(egui_phosphor::MAGNIFYING_GLASS), found(shown));
    let rect = icon.visual_bounding_rect();
    let row = &text.galley.rows[0];
    let first_glyph = row.glyphs.first().map_or(0.0, |glyph| glyph.pos.x);
    let first_line = row.rect().translate(text.pos.to_vec2());
    assert!(
        field.contains_rect(rect),
        "{context}: {rect:?} in {field:?}"
    );
    assert!(rect.left() - field.left() < 16.0, "{context}: at the start");
    assert!(
        rect.right() <= first_line.left() + first_glyph,
        "{context}: {rect:?} before the text's first glyph"
    );
    assert!(
        (rect.center().y - first_line.center().y).abs() <= 1.5,
        "{context}: {rect:?} centred on the first line {first_line:?}"
    );
    let color = icon.galley.job.sections[0].format.color;
    let contrast = crate::app::color_contrast::contrast_ratio(color, background);
    assert!(contrast >= 3.0, "{context}: contrast {contrast}");
}

/// Each text of `texts` (what is typed, and what the field then shows) at
/// 100% and 150%, dark and light: the looks a search field is checked in.
pub(crate) fn field_looks<'a>(
    texts: &'a [(&'static str, &'static str)],
) -> impl Iterator<Item = (f32, bool, &'static str, &'static str)> + 'a {
    let looks = [(1.0, true), (1.0, false), (1.5, true), (1.5, false)];
    looks.into_iter().flat_map(move |(scale, dark)| {
        texts
            .iter()
            .map(move |&(typed, shown)| (scale, dark, typed, shown))
    })
}

/// One look at a search field: the case its rect is recorded under, what
/// failure messages call it, its rect, the text it shows (hint or query),
/// the background behind it, and the frame's shapes.
pub(crate) struct FieldShot<K> {
    pub(crate) case: K,
    pub(crate) context: String,
    pub(crate) field: egui::Rect,
    pub(crate) shown: &'static str,
    pub(crate) background: egui::Color32,
    pub(crate) painted: Painted,
}

impl<K> FieldShot<K> {
    /// The last frame of `harness`, checking that the magnifying glass
    /// gives assistive technology nothing new: no node is named by it.
    pub(crate) fn of<S>(
        harness: &Harness<'_, S>,
        case: K,
        context: String,
        field: egui::Rect,
        shown: &'static str,
        background: egui::Color32,
    ) -> Self {
        use egui_kittest::kittest::Queryable as _;
        let named = harness.query_by_label_contains(egui_phosphor::MAGNIFYING_GLASS);
        assert!(named.is_none(), "{context}: the icon has no name");
        let painted = Painted::of(&harness.output().shapes);
        Self {
            case,
            context,
            field,
            shown,
            background,
            painted,
        }
    }
}

/// Checks every shot: its field has the rect recorded for its case (min x,
/// min y, width, height) before it had a magnifying glass, and its icon
/// passes [`assert_search_icon`].
pub(crate) fn assert_search_field_shots<K: PartialEq + std::fmt::Debug>(
    shots: &[FieldShot<K>],
    recorded: &[(K, [f32; 4])],
) {
    for shot in shots {
        let expected = recorded.iter().find(|(case, _)| *case == shot.case);
        let expected = expected.map(|(_, [x, y, width, height])| {
            egui::Rect::from_min_size(egui::pos2(*x, *y), egui::vec2(*width, *height))
        });
        assert_eq!(
            Some(shot.field),
            expected,
            "{}: {:?}",
            shot.context,
            shot.case
        );
        let (painted, field) = (&shot.painted, shot.field);
        assert_search_icon(painted, field, shot.shown, shot.background, &shot.context);
    }
}
