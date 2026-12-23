//! LSP conversion tests (spec §10.3, §4.5).
//! Compiled only with `--features lsp`.

#![cfg(feature = "lsp")]
#![forbid(unsafe_code)]

use core::str::FromStr;

use cyrs_diag::{Applicability, DiagCode, Diagnostic, FixIt, Related, TextEdit, to_lsp};
use cyrs_syntax::{LineIndex, TextRange, TextSize};
use lsp_types::{DiagnosticSeverity, NumberOrString, Uri};

fn rng(a: u32, b: u32) -> TextRange {
    TextRange::new(TextSize::new(a), TextSize::new(b))
}

fn uri() -> Uri {
    Uri::from_str("file:///test.cypher").unwrap()
}

#[test]
fn single_line_error_position_utf8_ascii() {
    let src = "MATCH (n) RETURN n";
    let li = LineIndex::new(src);
    let d = Diagnostic::error(DiagCode::E0001, rng(10, 16), "x");
    let lsp = to_lsp(&d, &uri(), &li);

    assert_eq!(lsp.severity, Some(DiagnosticSeverity::ERROR));
    assert_eq!(lsp.code, Some(NumberOrString::String("E0001".into())));
    assert_eq!(lsp.source.as_deref(), Some("cypher"));
    assert_eq!(lsp.range.start.line, 0);
    assert_eq!(lsp.range.start.character, 10);
    assert_eq!(lsp.range.end.character, 16);
}

#[test]
fn utf16_conversion_at_lsp_boundary() {
    // 'é' is 2 bytes UTF-8 but 1 UTF-16 code unit.
    let src = "éh"; // bytes: [0xC3, 0xA9, 'h'] → 3 bytes, 2 chars
    let li = LineIndex::new(src);
    // Byte range 0..3 covers the whole string.
    let d = Diagnostic::error(DiagCode::E0001, rng(0, 3), "x");
    let lsp = to_lsp(&d, &uri(), &li);

    assert_eq!(lsp.range.start.character, 0);
    // End: 3 UTF-8 bytes → 2 UTF-16 code units.
    assert_eq!(lsp.range.end.character, 2, "UTF-16 at LSP boundary");
}

#[test]
fn severity_maps_correctly() {
    let src = "x";
    let li = LineIndex::new(src);
    let lint = Diagnostic::warning(DiagCode::W6011, rng(0, 1), "w");
    assert_eq!(
        to_lsp(&lint, &uri(), &li).severity,
        Some(DiagnosticSeverity::INFORMATION),
        "a lint is advice"
    );

    let mut d = Diagnostic::warning(DiagCode::E2010, rng(0, 1), "w");
    assert_eq!(
        to_lsp(&d, &uri(), &li).severity,
        Some(DiagnosticSeverity::WARNING)
    );

    d.severity = cyrs_diag::Severity::Note;
    assert_eq!(
        to_lsp(&d, &uri(), &li).severity,
        Some(DiagnosticSeverity::INFORMATION)
    );

    d.severity = cyrs_diag::Severity::Help;
    assert_eq!(
        to_lsp(&d, &uri(), &li).severity,
        Some(DiagnosticSeverity::HINT)
    );
}

#[test]
fn notes_inlined_in_message() {
    let src = "x";
    let li = LineIndex::new(src);
    let mut d = Diagnostic::error(DiagCode::E0001, rng(0, 1), "top-level");
    d.notes.push("consider X".into());
    d.notes.push("consider Y".into());
    let lsp = to_lsp(&d, &uri(), &li);
    assert!(lsp.message.contains("top-level"));
    assert!(lsp.message.contains("note: consider X"));
    assert!(lsp.message.contains("note: consider Y"));
}

#[test]
fn fix_it_is_not_in_diagnostic() {
    // Fix-its travel as CodeActions, not in the Diagnostic itself.
    let src = "x";
    let li = LineIndex::new(src);
    let mut d = Diagnostic::error(DiagCode::E0001, rng(0, 1), "x");
    d.fixes.push(FixIt {
        id: "id".into(),
        title: "title".into(),
        applicability: Applicability::MachineApplicable,
        edits: vec![TextEdit {
            range: rng(0, 1),
            replacement: "y".into(),
        }],
    });
    let lsp = to_lsp(&d, &uri(), &li);
    // Nothing from the fix-it should appear in the LSP Diagnostic.
    assert!(!lsp.message.contains("title"));
}

#[test]
fn an_editor_gets_labels_notes_and_related_places() {
    let index = LineIndex::new("MATCH (n)\nRETURN n");
    let mut diagnostic = Diagnostic::error(DiagCode::E0001, rng(0, 5), "wrong")
        .with_label(rng(7, 8), "because of this")
        .with_label(rng(7, 8), "")
        .with_note("try something else");
    let related = |file: Option<&str>| Related {
        range: rng(10, 16),
        message: "see here".into(),
        file: file.map(Into::into),
    };
    diagnostic.related = vec![related(None), related(Some("file:///other.cypher"))];

    let lsp = to_lsp(&diagnostic, &uri(), &index);
    assert_eq!(
        lsp.message,
        "wrong\n  = because of this\n  note: try something else"
    );
    let related = lsp.related_information.unwrap();
    assert_eq!(related[0].location.uri, uri());
    assert_eq!(related[1].location.uri.as_str(), "file:///other.cypher");
    assert_eq!(related[0].message, "see here");
    let start = related[0].location.range.start;
    assert_eq!((start.line, start.character), (1, 0));
}
