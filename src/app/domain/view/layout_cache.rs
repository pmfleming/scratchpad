#[path = "code_band_rows.rs"]
mod code_band_rows;
use super::SearchHighlightState;
use super::fonts_epoch::FontsEpoch;
use super::line_number_galleys::LineNumberGalleys;
use super::markdown_style::MarkdownStyle;
use super::paragraph_galleys::ParagraphGalleys;
use super::parted_layout::PartedLayout;
use crate::app::domain::buffer::TextPin;
use crate::app::domain::markdown::FenceLayoutKey;
pub(crate) use code_band_rows::CodeBandRows;
use eframe::egui;
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LayoutCacheKey {
    pub(crate) revision: u64,
    pub(crate) char_range: Range<usize>,
    pub(crate) font_family: egui::FontFamily,
    pub(crate) font_size_bits: u32,
    pub(crate) wrap_width_bits: u32,
    pub(crate) word_wrap: bool,
    pub(crate) show_control_chars: bool,
    pub(crate) right_to_left_reading_order: bool,
    pub(crate) text_color: egui::Color32,
    pub(crate) dark_mode: bool,
    pub(crate) selection_highlight: Option<Range<usize>>,
    pub(crate) search_highlights: SearchHighlightState,
    pub(crate) replacement_preview_signature: u64,
    /// `None` with Markdown off (and for slices Markdown does not colour).
    pub(crate) markdown: Option<MarkdownLayoutKey>,
}

/// What a Markdown layout of a slice depends on besides its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MarkdownLayoutKey {
    pub(crate) style: MarkdownStyle,
    /// What the fence states of the slice's lines depend on, so scan progress
    /// elsewhere in the document keeps the entry.
    pub(crate) fences: FenceLayoutKey,
    /// The same for every line a grid table in the slice could reach.
    pub(crate) table_fences: FenceLayoutKey,
    /// Grid columns are aligned for one scale.
    pub(crate) pixels_per_point_bits: u32,
    /// The table budget's relief generation: a slice laid out while the
    /// budget left no room for its grid tables shows them as plain source;
    /// it is laid out again once memory is freed, and not before.
    pub(crate) table_relief: u64,
    /// Lookups of its grid tables that went on without text that was not in
    /// memory yet: a slice laid out by one is laid out again.
    pub(crate) table_retries: u64,
    /// How the document's tables are shown (`TableViews::generation`).
    pub(crate) table_views: u64,
    /// The pane's width while tables may be wrapped to it, else 0.
    pub(crate) table_pane_bits: u32,
}

/// A six-character unwrapped proportional slice of revision 0, Markdown
/// off: the key of a cache seeded by hand in tests.
#[cfg(test)]
impl LayoutCacheKey {
    pub(crate) fn sample() -> Self {
        Self {
            revision: 0,
            char_range: 0..6,
            font_family: egui::FontFamily::Proportional,
            font_size_bits: 14.0_f32.to_bits(),
            wrap_width_bits: f32::INFINITY.to_bits(),
            word_wrap: false,
            show_control_chars: false,
            right_to_left_reading_order: false,
            text_color: egui::Color32::WHITE,
            dark_mode: true,
            selection_highlight: None,
            search_highlights: SearchHighlightState::default(),
            replacement_preview_signature: 0,
            markdown: None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct LayoutCacheEntry {
    pub(crate) key: LayoutCacheKey,
    pub(crate) galley: Arc<egui::Galley>,
    pub(crate) input_bytes: usize,
    /// The parts of a galley joined from parts (a slice with grid tables).
    pub(crate) parts: Option<Arc<PartedLayout>>,
    /// Laid out or re-validated with the fonts the cache noted last.
    current: bool,
}

/// A cached galley not yet made current, and its parts if it was joined
/// from parts.
pub(crate) type StaleGalley<'a> = (&'a Arc<egui::Galley>, Option<&'a PartedLayout>);

/// A view's recent layouts. A galley is laid out once and reused on every
/// frame that asks for its key, until egui's fonts change (`FontsEpoch`);
/// it is then re-validated once, on its next hit. A miss lays the slice out
/// reusing the paragraphs of the view's last layout (`ParagraphGalleys`).
///
/// Every view holds one inline, and views are moved by value when a view is
/// split and when tabs are reordered: what only a drawn view needs sits
/// behind `drawn`.
#[derive(Default)]
pub struct LayoutCache {
    entries: VecDeque<LayoutCacheEntry>,
    /// Made by the view's first layout: a view not drawn yet (a new split, a
    /// tab not shown) carries none of it.
    drawn: Option<Box<Drawn>>,
}

/// What a view keeps of its last layouts and paints for its next ones.
#[derive(Default)]
struct Drawn {
    /// The fonts the cached galleys were laid out or re-validated with.
    fonts: FontsEpoch,
    paragraphs: ParagraphGalleys,
    /// Where the band under fenced code lies on the galley last painted.
    code_band: CodeBandRows,
    /// The gutter's line numbers as last laid out.
    line_numbers: LineNumberGalleys,
    /// What there is of the text that the next layout waits for.
    awaited_text: TextPin,
    /// With Markdown on: the document lines in view (a layout holds some
    /// above and below them, too).
    visible_lines: std::ops::Range<usize>,
}

/// A copy (the view split) shares the galleys and the fonts they were laid
/// out with; what the view kept of its own layouts and paints starts over in
/// the copy when it first draws.
impl Clone for LayoutCache {
    fn clone(&self) -> Self {
        Self {
            entries: self.entries.clone(),
            drawn: self.drawn.as_ref().map(|drawn| {
                Box::new(Drawn {
                    fonts: drawn.fonts.clone(),
                    ..Drawn::default()
                })
            }),
        }
    }
}

impl LayoutCache {
    const MAX_ENTRIES: usize = 8;
    const MAX_BYTES: usize = 4 * 1024 * 1024;

    pub(crate) fn latest_wrap_width(&self) -> Option<f32> {
        self.entries
            .back()
            .map(|entry| f32::from_bits(entry.key.wrap_width_bits))
    }

    /// Records egui's current fonts (`FontsEpoch::current`) once per frame,
    /// before any lookup: if they changed, each galley is re-validated on its
    /// next hit.
    pub(crate) fn note_fonts(&mut self, fonts: Arc<egui::Galley>) {
        let drawn = self.drawn.get_or_insert_with(Box::default);
        if drawn.fonts.advance(fonts) {
            drawn.paragraphs.clear();
            for entry in &mut self.entries {
                entry.current = false;
            }
        }
    }

    fn drawn(&mut self) -> &mut Drawn {
        self.drawn.get_or_insert_with(Box::default)
    }

    fn forget_paragraphs(&mut self) {
        if let Some(drawn) = &mut self.drawn {
            drawn.paragraphs.clear();
        }
    }

    /// What a miss lays its slice out with (laid out with the current fonts).
    pub(crate) fn paragraphs(&mut self) -> &mut ParagraphGalleys {
        &mut self.drawn().paragraphs
    }

    /// Where the band under fenced code lies on the galley last painted.
    pub(crate) fn code_band(&mut self) -> &mut CodeBandRows {
        &mut self.drawn().code_band
    }

    /// The document lines in view when the view was last laid out with
    /// Markdown on; none before that.
    pub(crate) fn visible_lines(&self) -> std::ops::Range<usize> {
        let drawn = self.drawn.as_ref();
        drawn.map_or(0..0, |drawn| drawn.visible_lines.clone())
    }

    pub(crate) fn note_visible_lines(&mut self, lines: std::ops::Range<usize>) {
        self.drawn().visible_lines = lines;
    }

    /// The gutter's line numbers as last laid out.
    pub(crate) fn line_numbers(&mut self) -> &mut LineNumberGalleys {
        &mut self.drawn().line_numbers
    }

    /// Takes what [`Self::await_text`] kept.
    pub(crate) fn take_awaited_text(&mut self) -> TextPin {
        self.drawn.as_mut().map_or_else(TextPin::default, |drawn| {
            std::mem::take(&mut drawn.awaited_text)
        })
    }

    /// Keeps in memory what there is of a text until the rest is there, too.
    pub(crate) fn await_text(&mut self, text: TextPin) {
        self.drawn().awaited_text = text;
    }

    /// Whether `key` is cached; marks its entry used most recently.
    pub(crate) fn touch(&mut self, key: &LayoutCacheKey) -> bool {
        let Some(index) = self.entries.iter().position(|entry| &entry.key == key) else {
            return false;
        };
        if let Some(entry) = self.entries.remove(index) {
            self.entries.push_front(entry);
        }
        true
    }

    /// The cached galley and, for a galley joined from parts, its parts. A
    /// galley not laid out with the current fonts is first replaced by what
    /// `revalidate` makes of it; `None` from `revalidate` is a miss.
    pub(crate) fn get_with_parts(
        &mut self,
        key: &LayoutCacheKey,
        revalidate: impl FnOnce(StaleGalley<'_>) -> Option<Arc<egui::Galley>>,
    ) -> Option<(Arc<egui::Galley>, Option<Arc<PartedLayout>>)> {
        let index = self.entries.iter().position(|entry| &entry.key == key)?;
        let mut entry = self.entries.remove(index)?;
        if !entry.current
            && let Some(galley) = revalidate((&entry.galley, entry.parts.as_deref()))
        {
            entry.galley = galley;
            entry.current = true;
        }
        let found = entry
            .current
            .then(|| (Arc::clone(&entry.galley), entry.parts.clone()));
        self.entries.push_front(entry);
        found
    }

    #[cfg(test)]
    pub(crate) fn insert(
        &mut self,
        key: LayoutCacheKey,
        galley: Arc<egui::Galley>,
        input_bytes: usize,
    ) {
        self.insert_with_parts(key, galley, input_bytes, None);
    }

    pub(crate) fn insert_with_parts(
        &mut self,
        key: LayoutCacheKey,
        galley: Arc<egui::Galley>,
        input_bytes: usize,
        parts: Option<Arc<PartedLayout>>,
    ) {
        if let Some(index) = self.entries.iter().position(|entry| entry.key == key)
            && let Some(existing) = self.entries.remove(index)
        {
            crate::app::memory_budget::record_free(
                crate::app::memory_budget::BudgetCategory::Layout,
                existing.input_bytes,
            );
        }
        crate::app::memory_budget::record_alloc(
            crate::app::memory_budget::BudgetCategory::Layout,
            input_bytes,
        );
        self.entries.push_front(LayoutCacheEntry {
            key,
            galley,
            input_bytes,
            parts,
            current: true,
        });
        self.evict_over_budget();
    }

    pub(crate) fn retain_revision(&mut self, revision: u64) {
        let mut freed = 0usize;
        self.entries.retain(|entry| {
            if entry.key.revision == revision {
                true
            } else {
                freed = freed.saturating_add(entry.input_bytes);
                false
            }
        });
        if freed > 0 {
            crate::app::memory_budget::record_free(
                crate::app::memory_budget::BudgetCategory::Layout,
                freed,
            );
        }
    }

    pub(crate) fn clear(&mut self) {
        let freed = self.bytes();
        self.entries.clear();
        self.forget_paragraphs();
        if freed > 0 {
            crate::app::memory_budget::record_free(
                crate::app::memory_budget::BudgetCategory::Layout,
                freed,
            );
        }
    }

    /// The text laid out into the cached galleys, as charged to the layout
    /// budget.
    fn bytes(&self) -> usize {
        self.entries.iter().map(|entry| entry.input_bytes).sum()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The galley used or built most recently.
    #[cfg(test)]
    pub(crate) fn newest(&self) -> Option<&Arc<egui::Galley>> {
        self.entries.front().map(|entry| &entry.galley)
    }

    /// The galley of the slice starting at document char `start` that was
    /// used or built most recently.
    #[cfg(test)]
    pub(crate) fn newest_at(&self, start: usize) -> Option<&Arc<egui::Galley>> {
        self.entries
            .iter()
            .find(|entry| entry.key.char_range.start == start)
            .map(|entry| &entry.galley)
    }

    /// The wrap width of the galley used or built most recently.
    #[cfg(test)]
    pub(crate) fn newest_wrap_width(&self) -> Option<f32> {
        self.entries
            .front()
            .map(|entry| f32::from_bits(entry.key.wrap_width_bits))
    }

    /// The parts of the galley used or built most recently.
    #[cfg(test)]
    pub(crate) fn newest_parts(&self) -> Option<&Arc<PartedLayout>> {
        self.entries.front().and_then(|entry| entry.parts.as_ref())
    }

    fn evict_over_budget(&mut self) {
        let mut freed = 0usize;
        let global_pressure = || {
            crate::app::memory_budget::over_budget(
                crate::app::memory_budget::BudgetCategory::Layout,
            )
        };
        while self.entries.len() > Self::MAX_ENTRIES
            || self.bytes() > Self::MAX_BYTES
            || (global_pressure() && self.entries.len() > 1)
        {
            let Some(entry) = self.entries.pop_back() else {
                break;
            };
            freed = freed.saturating_add(entry.input_bytes);
        }
        if freed > 0 {
            crate::app::memory_budget::record_free(
                crate::app::memory_budget::BudgetCategory::Layout,
                freed,
            );
        }
    }
}

// Note: LayoutCache stays Clone (so EditorViewState can be cloned for tests
// and snapshotting). We deliberately do not implement Drop because it would
// conflict with Clone; budget accounting is recorded on eviction paths
// (`evict_over_budget`, `retain_revision`, replacing entries in `insert`).
// Stale accounting on rare full-cache drop is acceptable for a soft signal.
