//! Searches the closed documents on a thread of its own, the latest closed
//! first, and reports what it finds as it goes.
use super::super::fragments::search_target_prefix;
use super::super::stop::{SearchStop, Searched};
use crate::app::domain::DocumentSnapshot;
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::buffer::title::{UNTITLED, tree_title};
use crate::app::services::repaint::{RepaintSignal, WakeSender};
use crate::app::services::search::{SearchOptions, SearchProgram};
use crate::app::services::session_store::SessionStore;
use crate::app::services::session_store::closed_documents::{ClosedDocument, OpenDocuments};
use std::io;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// Every search reads from disk, so it starts when typing pauses.
const PAUSE: Duration = Duration::from_millis(300);
const REPORT_EVERY: Duration = Duration::from_millis(100);
/// Documents restored in one call to the store, which saves wait for.
const BATCH: usize = 16;
/// Matches listed for one document; more are only mentioned.
pub(crate) const LISTED_PER_DOCUMENT: usize = 50;
/// Matches listed in all. The search ends there.
pub(crate) const LISTED_IN_ALL: usize = 2_000;
const CONTEXT_BEFORE: usize = 40;
const PREVIEW_CHARS: usize = 200;

pub(super) struct ClosedRequest {
    pub(super) generation: u64,
    pub(super) query: String,
    pub(super) options: SearchOptions,
    pub(super) store: SessionStore,
    pub(super) open: OpenDocuments,
}

/// A match in a closed document.
#[derive(Clone, Debug)]
pub(crate) struct ClosedHit {
    pub(crate) document: Arc<ClosedDocument>,
    /// The match in the document's text, in characters.
    pub(crate) range: Range<usize>,
    /// The start of the matched text, to know it again when it is opened.
    pub(crate) matched: String,
    pub(crate) line_number: usize,
    /// Part of the line around the match, and the match in it, in bytes.
    pub(crate) preview: String,
    pub(crate) shown: Range<usize>,
    /// Whether the document has matches after this one that are not listed.
    pub(crate) more_follow: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ClosedReport {
    pub(super) generation: u64,
    /// Found since the last report.
    pub(super) hits: Vec<ClosedHit>,
    pub(super) searched: usize,
    pub(super) documents: usize,
    pub(super) with_matches: usize,
    pub(super) unreadable: usize,
    pub(super) end: Option<ClosedEnd>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ClosedEnd {
    Complete,
    /// `LISTED_IN_ALL` matches were found before the last document.
    LimitReached,
    InvalidQuery(String),
    Failed(String),
}

pub(super) struct ClosedWorker {
    pub(super) requests: Sender<ClosedRequest>,
    pub(super) reports: Receiver<ClosedReport>,
}

impl ClosedWorker {
    pub(super) fn spawn(latest: Arc<AtomicU64>, repaint: RepaintSignal) -> Self {
        let (requests, incoming) = channel::<ClosedRequest>();
        let (outgoing, reports) = channel();
        let outgoing = WakeSender::new(outgoing, repaint);
        std::thread::spawn(move || {
            while let Some(request) = next_request(&incoming) {
                let mut emit = |report| outgoing.send(report).is_ok();
                if !run(&request, &latest, &mut emit) {
                    return;
                }
            }
        });
        Self { requests, reports }
    }
}

/// The last request of a burst, once none has followed it for `PAUSE`.
fn next_request(incoming: &Receiver<ClosedRequest>) -> Option<ClosedRequest> {
    let mut request = incoming.recv().ok()?;
    loop {
        match incoming.recv_timeout(PAUSE) {
            Ok(newer) => request = newer,
            Err(RecvTimeoutError::Timeout) => return Some(request),
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

/// Searches for `request` and reports through `emit`, which says whether
/// anyone still listens; returns that.
pub(super) fn run(
    request: &ClosedRequest,
    latest: &AtomicU64,
    emit: &mut dyn FnMut(ClosedReport) -> bool,
) -> bool {
    let mut search = Search {
        request,
        latest,
        report: ClosedReport {
            generation: request.generation,
            ..Default::default()
        },
        listed: 0,
        reported_at: Instant::now(),
        emit,
    };
    let end = match SearchProgram::compile(&request.query, request.options) {
        Ok(program) => search.documents(&program),
        Err(error) => Ok(ClosedEnd::InvalidQuery(error.message().to_owned())),
    };
    match end {
        Ok(end) => search.finish(end),
        Err(SearchStop::Failed(cause)) => search.finish(ClosedEnd::Failed(cause)),
        // A newer query, or nobody to report to: the next request tells.
        Err(SearchStop::Cancelled | SearchStop::LimitReached) => true,
    }
}

struct Search<'a> {
    request: &'a ClosedRequest,
    latest: &'a AtomicU64,
    report: ClosedReport,
    listed: usize,
    reported_at: Instant,
    emit: &'a mut dyn FnMut(ClosedReport) -> bool,
}

impl Search<'_> {
    fn documents(&mut self, program: &SearchProgram) -> Searched<ClosedEnd> {
        let store = &self.request.store;
        let documents = store.closed_documents(self.request.open.clone())?;
        self.report.documents = documents.len();
        let documents: Vec<_> = documents.into_iter().map(Arc::new).collect();
        for batch in documents.chunks(BATCH) {
            self.check_current()?;
            let ids = batch.iter().map(|document| document.id.clone()).collect();
            for (document, text) in batch.iter().zip(store.closed_texts(ids)?) {
                self.document(document, text, program)?;
                if self.listed >= LISTED_IN_ALL {
                    return Ok(ClosedEnd::LimitReached);
                }
                self.report_progress()?;
            }
        }
        Ok(ClosedEnd::Complete)
    }

    /// Adds the matches in one document. Text that cannot be read is counted
    /// and does not end the search; what was found in it before that stays out.
    fn document(
        &mut self,
        document: &Arc<ClosedDocument>,
        text: io::Result<Option<PieceTreeLite>>,
        program: &SearchProgram,
    ) -> Searched<()> {
        self.report.searched += 1;
        let hits = match text {
            // Forgotten while the search ran.
            Ok(None) => return Ok(()),
            Ok(Some(tree)) => self.hits(document, tree, program),
            Err(cause) => Err(cause.into()),
        };
        match hits {
            Ok(hits) => {
                self.report.with_matches += usize::from(!hits.is_empty());
                self.listed += hits.len();
                self.report.hits.extend(hits);
                Ok(())
            }
            Err(SearchStop::Failed(_)) => {
                self.report.unreadable += 1;
                Ok(())
            }
            Err(stop) => Err(stop),
        }
    }

    fn hits(
        &self,
        document: &Arc<ClosedDocument>,
        tree: PieceTreeLite,
        program: &SearchProgram,
    ) -> Searched<Vec<ClosedHit>> {
        let snapshot = DocumentSnapshot::from_shared(Arc::new(tree));
        let hits = self.hits_in(document, &snapshot, program);
        // Kept until here, because its matches are read again for the list.
        snapshot.piece_tree().forget_scanned_text();
        hits
    }

    fn hits_in(
        &self,
        document: &Arc<ClosedDocument>,
        snapshot: &DocumentSnapshot,
        program: &SearchProgram,
    ) -> Searched<Vec<ClosedHit>> {
        let room = LISTED_PER_DOCUMENT.min(LISTED_IN_ALL - self.listed);
        // One more than is listed, to know whether there are more.
        let mut ranges = search_target_prefix(
            snapshot,
            None,
            program,
            self.request.generation,
            self.latest,
            room + 1,
        )?;
        if ranges.is_empty() {
            return Ok(Vec::new());
        }
        let more = ranges.len() > room;
        ranges.truncate(room);
        let tree = snapshot.piece_tree();
        let document = named_by_its_text(document, tree)?;
        let last = ranges.len().saturating_sub(1);
        let hits = ranges.into_iter().enumerate().map(|(index, range)| {
            let mut hit = hit_at(tree, &document, range)?;
            hit.more_follow = more && index == last;
            Ok(hit)
        });
        hits.collect()
    }

    fn check_current(&self) -> Searched<()> {
        if self.latest.load(Ordering::Relaxed) == self.request.generation {
            Ok(())
        } else {
            Err(SearchStop::Cancelled)
        }
    }

    /// Reports the first matches at once, then what was added now and then.
    fn report_progress(&mut self) -> Searched<()> {
        let first = self.listed > 0 && self.listed == self.report.hits.len();
        if !first && self.reported_at.elapsed() < REPORT_EVERY {
            return Ok(());
        }
        self.reported_at = Instant::now();
        let hits = std::mem::take(&mut self.report.hits);
        let report = ClosedReport {
            hits,
            ..self.report.clone()
        };
        if (self.emit)(report) {
            Ok(())
        } else {
            Err(SearchStop::Cancelled)
        }
    }

    fn finish(&mut self, end: ClosedEnd) -> bool {
        let mut report = std::mem::take(&mut self.report);
        report.end = Some(end);
        (self.emit)(report)
    }
}

/// `document` under its first line, when it was stored without a name.
fn named_by_its_text(
    document: &Arc<ClosedDocument>,
    tree: &PieceTreeLite,
) -> io::Result<Arc<ClosedDocument>> {
    if document.path.is_some() || document.name != UNTITLED {
        return Ok(Arc::clone(document));
    }
    let name = tree_title(tree)?;
    Ok(Arc::new(ClosedDocument {
        name,
        ..ClosedDocument::clone(document)
    }))
}

fn hit_at(
    tree: &PieceTreeLite,
    document: &Arc<ClosedDocument>,
    range: Range<usize>,
) -> io::Result<ClosedHit> {
    let line = tree.try_line_index_at_offset(range.start)?;
    let info = tree.try_line_info(line)?;
    let line_end = (info.start_char + info.char_len).max(range.start);
    let start = info
        .start_char
        .max(range.start.saturating_sub(CONTEXT_BEFORE))
        .min(range.start);
    let before = one_line(&read(tree, start..range.start)?);
    let before = if start == info.start_char {
        before.trim_start()
    } else {
        &before
    };
    let hit_end = range.end.min(line_end).min(range.start + PREVIEW_CHARS);
    let hit = one_line(&read(tree, range.start..hit_end)?);
    let after = read(tree, hit_end..line_end.min(hit_end + PREVIEW_CHARS))?;
    let after = one_line(after.trim_end());
    let mark = if start > info.start_char { "…" } else { "" };
    let shown_start = mark.len() + before.len();
    Ok(ClosedHit {
        document: Arc::clone(document),
        matched: read(
            tree,
            range.start..range.end.min(range.start + PREVIEW_CHARS),
        )?,
        line_number: line + 1,
        shown: shown_start..shown_start + hit.len(),
        preview: format!("{mark}{before}{hit}{after}"),
        range,
        more_follow: false,
    })
}

/// Text read for the search alone: it does not push the text of the open
/// documents out of memory.
pub(super) fn read(tree: &PieceTreeLite, range: Range<usize>) -> io::Result<String> {
    let mut text = String::new();
    for span in tree.try_spans_for_range(range) {
        text.push_str(&span?.text);
    }
    Ok(text)
}

fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}
