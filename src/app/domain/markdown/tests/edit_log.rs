//! Every text mutation of a document with Markdown on reaches its fence index
//! as a delta logged right after the edit, and the index then equals a scan
//! from scratch.
use super::support::{metrics_guard, reference_states, sample_markdown, scan, store_document};
use crate::app::domain::markdown::{DocumentFences, FenceCatchUp, FenceIndexStatus};
use crate::app::domain::{CursorRange, PieceSource, TextDocument};

/// Catches the index up, finishes any scan the edits asked for, and checks
/// it against a scan of the text from scratch. Returns what the catch-up
/// found.
fn catch_up_and_check(
    fences: &mut DocumentFences,
    document: &mut TextDocument,
    step: &str,
) -> FenceCatchUp {
    let outcome = fences.catch_up(document);
    if fences.index().needs_scan() {
        scan(fences.index_mut(), document, 4096);
    }
    assert_eq!(
        fences.index().status(),
        FenceIndexStatus::Complete,
        "{step}"
    );
    let text = document.try_extract_text().unwrap();
    let expected = reference_states(&text);
    let actual: Vec<_> = fences.index().states(0..expected.len()).collect();
    assert_eq!(actual, expected, "{step}");
    outcome
}

fn started(document: &mut TextDocument) -> DocumentFences {
    let mut fences = DocumentFences::start(document);
    scan(fences.index_mut(), document, 4096);
    assert_eq!(fences.index().status(), FenceIndexStatus::Complete);
    fences
}

fn line_start(document: &TextDocument, line: usize) -> usize {
    document.piece_tree().line_lookup(line).0
}

fn replace(document: &mut TextDocument, replacements: &[(std::ops::Range<usize>, String)]) {
    document
        .replace_char_ranges_with_undo(replacements, CursorRange::default(), CursorRange::default())
        .unwrap();
}

/// One of every kind of text mutation, each checked on its own. A kind the
/// log can describe must never come back as a reset: a reset here means the
/// mutation reached the text without being logged.
fn run_every_edit_kind(document: &mut TextDocument) {
    let mut fences = started(document);
    let mut expect = |document: &mut TextDocument, step: &str, outcome: FenceCatchUp| {
        assert_eq!(
            catch_up_and_check(&mut fences, document, step),
            outcome,
            "{step}"
        );
    };
    expect(document, "nothing changed", FenceCatchUp::Current);

    let prose = line_start(document, 1) + 4;
    document.insert_direct(prose, "x");
    expect(document, "typing", FenceCatchUp::Edited);
    document.insert_direct(line_start(document, 0), "```\n");
    expect(document, "typing a fence", FenceCatchUp::Edited);
    document.delete_char_range_direct(0..4);
    expect(document, "deleting a fence", FenceCatchUp::Edited);
    document.insert_direct(line_start(document, 3), "pasted\n```\n~~~\nlines\n");
    expect(document, "pasting lines", FenceCatchUp::Edited);

    let (a, b, c) = (
        line_start(document, 40),
        line_start(document, 20),
        line_start(document, 2),
    );
    replace(
        document,
        &[
            (a..a + 3, "~~~\n".into()),
            (b..b, "```\n".into()),
            (c..c + 1, String::new()),
        ],
    );
    expect(document, "multi-range edit", FenceCatchUp::Edited);
    document.undo_last_operation().unwrap();
    expect(document, "undo", FenceCatchUp::Edited);
    document.redo_last_operation().unwrap();
    expect(document, "redo", FenceCatchUp::Edited);
    replace(document, &[(0..0, "````\n".into())]);
    let first = document.history_route()[0];
    document.navigate_history(first).unwrap();
    expect(document, "history navigation", FenceCatchUp::Edited);
    let tip = document.history_tip();
    document.navigate_history(tip).unwrap();
    expect(document, "history navigation forward", FenceCatchUp::Edited);

    // Over 256 ranges: the bulk path, which records a rescan.
    let mut many: Vec<_> = (10..330)
        .map(|line| line_start(document, line))
        .map(|at| (at..at, "`".to_owned()))
        .collect();
    many.reverse();
    replace(document, &many);
    expect(document, "replace all (bulk)", FenceCatchUp::Edited);

    // An edit prepared on a copy and installed, as replace-all transactions
    // and background text preparation do.
    let mut copy = document.clone();
    copy.insert_direct(line_start(&copy, 5), "```\n");
    *document = copy;
    expect(document, "edited copy installed", FenceCatchUp::Edited);

    let loaded = TextDocument::new(sample_markdown(300, "\n"));
    document
        .replace_document_references(&loaded, PieceSource::External)
        .unwrap();
    expect(document, "external reload", FenceCatchUp::Edited);
    document.replace_text(sample_markdown(120, "\n"));
    expect(document, "replaced text", FenceCatchUp::Edited);

    // Many edits between two catch-ups overflow into one rescan.
    for at in (0..100).rev() {
        let start = line_start(document, at);
        document.insert_direct(start, "#");
    }
    expect(document, "many edits at once", FenceCatchUp::Edited);
}

#[test]
fn every_edit_kind_reaches_the_index_of_an_owned_document() {
    let _metrics = metrics_guard();
    let mut document = TextDocument::new(sample_markdown(400, "\n"));
    run_every_edit_kind(&mut document);
}

#[test]
fn every_edit_kind_reaches_the_index_of_a_crlf_document() {
    let _metrics = metrics_guard();
    let mut document = TextDocument::new(sample_markdown(400, "\r\n"));
    run_every_edit_kind(&mut document);
}

#[test]
fn every_edit_kind_reaches_the_index_of_a_store_bound_document() {
    let _metrics = metrics_guard();
    let mut stored = store_document(&sample_markdown(400, "\n"));
    run_every_edit_kind(&mut stored.document);
}

#[test]
fn a_change_that_skips_the_log_resets_the_index_instead_of_corrupting_it() {
    let _metrics = metrics_guard();
    let mut document = TextDocument::new(sample_markdown(200, "\n"));
    let mut fences = started(&mut document);
    // Straight into the piece tree, as a future edit path might.
    document
        .piece_tree_mut()
        .insert_with_source(0, "```\n", PieceSource::Edit);
    assert_eq!(
        catch_up_and_check(&mut fences, &mut document, "unlogged edit"),
        FenceCatchUp::Reset
    );
}

/// A logged edit after an unlogged change must not hide the change: every
/// kind of logged mutation finds the tree is not the one the log last saw.
#[test]
fn a_logged_edit_after_a_change_that_skipped_the_log_still_resets() {
    type Logged = fn(&mut TextDocument);
    let _metrics = metrics_guard();
    let logged: [(&str, Logged); 4] = [
        ("insertion at the end", |document| {
            document.insert_direct(document.piece_tree().len_chars(), "x");
        }),
        ("deletion at the end", |document| {
            let end = document.piece_tree().len_chars();
            document.delete_char_range_direct(end - 1..end);
        }),
        ("replacement", |document| {
            let end = document.piece_tree().len_chars();
            replace(document, &[(end - 1..end, "y".into())]);
        }),
        ("bulk replacement", |document| {
            let end = document.piece_tree().len_chars();
            let many: Vec<_> = (0..300)
                .map(|step| (end - 2 * step - 1..end - 2 * step - 1, "`".to_owned()))
                .collect();
            replace(document, &many);
        }),
    ];
    for (what, edit) in logged {
        let mut document = TextDocument::new(sample_markdown(200, "\n"));
        let mut fences = started(&mut document);
        document
            .piece_tree_mut()
            .insert_with_source(0, "```\n", PieceSource::Edit);
        edit(&mut document);
        assert_eq!(
            catch_up_and_check(&mut fences, &mut document, what),
            FenceCatchUp::Reset,
            "{what}"
        );
    }
}

#[test]
fn a_document_without_markdown_logs_nothing() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let mut document = TextDocument::new(sample_markdown(50, "\n"));
    let before = crate::app::capacity_metrics::capacity_metrics_snapshot();
    document.insert_direct(0, "```\n");
    document.delete_char_range_direct(0..4);
    assert!(!document.has_fence_edit_log());
    let after = crate::app::capacity_metrics::capacity_metrics_snapshot();
    assert!(after.markdown_work_since(&before).is_empty());

    let mut fences = DocumentFences::start(&mut document);
    assert!(document.has_fence_edit_log());
    document.stop_fence_edit_log();
    assert!(!document.has_fence_edit_log());
    assert_eq!(fences.catch_up(&mut document), FenceCatchUp::Reset);
}

/// An operation of up to 256 edits that keep the line count (a grid table's
/// column command edits every row) reaches the index edit by edit, with no
/// rescan, and so does its undo; more than 32 edits that change the line
/// count still overflow into a rescan from the first one.
#[test]
fn many_edits_that_keep_the_line_count_need_no_rescan() {
    let _metrics = metrics_guard();
    let mut document = TextDocument::new(sample_markdown(400, "\n"));
    let mut fences = started(&mut document);
    let lines = document.piece_tree().metrics().newlines;
    // Line ends of lines that are not fence lines (a closing fence with text
    // after it would no longer close).
    let text = document.try_extract_text().unwrap();
    let ends: Vec<usize> = text
        .split_inclusive('\n')
        .scan(0, |start, line| {
            *start += line.chars().count();
            Some((*start - 1, line))
        })
        .filter(|(_, line)| !line.starts_with("```") && !line.starts_with("~~~"))
        .map(|(end, _)| end)
        .take(200)
        .collect();
    assert_eq!(ends.len(), 200);
    let mut row_edits: Vec<_> = ends.iter().map(|&at| (at..at, " |".to_owned())).collect();
    row_edits.reverse();
    replace(&mut document, &row_edits);
    fences.catch_up(&mut document);
    assert!(!fences.index().needs_scan(), "applied edit by edit");
    catch_up_and_check(&mut fences, &mut document, "200 edits in lines");
    document.undo_last_operation().unwrap();
    fences.catch_up(&mut document);
    assert!(!fences.index().needs_scan(), "undo applied edit by edit");
    catch_up_and_check(&mut fences, &mut document, "their undo");

    let mut breaks: Vec<_> = (lines - 40..lines)
        .map(|line| line_start(&document, line))
        .map(|at| (at..at, "\n".to_owned()))
        .collect();
    breaks.reverse();
    replace(&mut document, &breaks);
    fences.catch_up(&mut document);
    assert!(fences.index().needs_scan(), "40 line breaks overflow");
    catch_up_and_check(&mut fences, &mut document, "40 line breaks");
}
