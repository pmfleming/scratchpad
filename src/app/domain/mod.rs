pub mod buffer;
pub(crate) mod markdown;
pub(crate) mod panes;
pub(crate) mod selection;
pub(crate) mod tab;
pub(crate) mod tab_manager;
pub(crate) mod tab_support;
pub(crate) mod view;
pub(crate) mod word_count;

pub use buffer::{
    AnchorBias, AnchorOwner, BufferFreshness, BufferId, BufferState, BufferViewStatus,
    DiskFileState, DocumentSnapshot, EncodingSource, LineEndingCounts, LineEndingStyle,
    PersistedHistoryEntry, PieceSource, RestoredBufferState, TextArtifactSummary, TextDocument,
    TextFormatMetadata, TextHistoryBudget, platform_default_line_ending,
};
pub(crate) use panes::{PaneBranch, SplitPath};
pub use panes::{PaneNode, SplitAxis, TileDirection};
pub use selection::{CharCursor, CursorRange};
pub use tab::WorkspaceTab;
pub(crate) use tab::{PaneClosing, TabAttentionState};
pub use tab_manager::TabManager;
pub(crate) use tab_manager::{
    DisplayTabSlot, FileHolder, OpenFileAliases, PathOwner, PendingAction, StreamedTabs,
    active_tab_after_close,
};
pub(crate) use view::{
    CaretAnimationState, CodeBandRows, FontsEpoch, LineNumberGalleys, MarkdownStyle,
    ParagraphGalleys, TallLine, ViewLook, WrappedRows, word_ends,
};
pub use view::{
    CursorRevealMode, EditorViewState, ImePreeditState, LayoutCacheKey, MarkdownLayoutKey,
    PartedLayout, SearchHighlightState, SearchReplacementPreview, SearchReplacementPreviewEntry,
    TableGeometry, ViewId,
};
