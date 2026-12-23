//! Diagnostics for the Language Server Protocol (spec 0001 §10.3). Behind the
//! `lsp` feature.

use core::str::FromStr;

use cyrs_syntax::{LineIndex, TextRange, TextSize};
use lsp_types::{
    Diagnostic as LspDiagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, Location,
    NumberOrString, Position, Range, Uri,
};

use crate::{DiagCode, Diagnostic, Related, Severity};

/// Converts a diagnostic about the document `uri`, whose text `line_index`
/// indexes. Lints become `Information`: an editor should show them as advice,
/// not next to real warnings.
#[must_use]
pub fn to_lsp(diag: &Diagnostic, uri: &Uri, line_index: &LineIndex) -> LspDiagnostic {
    let severity = match diag.severity {
        Severity::Error => DiagnosticSeverity::ERROR,
        Severity::Warning if is_lint(diag.code) => DiagnosticSeverity::INFORMATION,
        Severity::Warning => DiagnosticSeverity::WARNING,
        Severity::Note => DiagnosticSeverity::INFORMATION,
        Severity::Help => DiagnosticSeverity::HINT,
    };
    LspDiagnostic {
        range: to_lsp_range(diag.primary.range, line_index),
        severity: Some(severity),
        code: Some(NumberOrString::String(diag.code.to_string())),
        source: Some("cypher".into()),
        message: compose_message(diag),
        related_information: related_vec(&diag.related, uri, line_index),
        ..LspDiagnostic::default()
    }
}

fn is_lint(code: DiagCode) -> bool {
    use DiagCode::{W6011, W6012, W6013, W6014, W6015, W6016};
    matches!(code, W6011 | W6012 | W6013 | W6014 | W6015 | W6016)
}

/// Converts a range of bytes to UTF-16 positions.
#[must_use]
pub fn to_lsp_range(range: TextRange, line_index: &LineIndex) -> Range {
    let position = |offset: TextSize| {
        let at = line_index.wide_line_col(offset);
        Position::new(at.line, at.col)
    };
    Range::new(position(range.start()), position(range.end()))
}

/// The LSP diagnostic `message` is a single string. If the Diagnostic has
/// secondary labels or notes, inline them as trailing lines — mirrors
/// what rust-analyzer / rustc do for terse LSP UI.
fn compose_message(d: &Diagnostic) -> String {
    let mut out = d.message.to_string();
    for label in &d.labels {
        if !label.caption.is_empty() {
            out.push_str("\n  = ");
            out.push_str(label.caption.as_str());
        }
    }
    for note in &d.notes {
        out.push_str("\n  note: ");
        out.push_str(note.as_str());
    }
    out
}

fn related_vec(
    related: &[Related],
    uri: &Uri,
    line_index: &LineIndex,
) -> Option<Vec<DiagnosticRelatedInformation>> {
    if related.is_empty() {
        return None;
    }
    Some(
        related
            .iter()
            .map(|r| {
                let target_uri = r
                    .file
                    .as_ref()
                    .and_then(|f| Uri::from_str(f.as_str()).ok())
                    .unwrap_or_else(|| uri.clone());
                DiagnosticRelatedInformation {
                    location: Location::new(target_uri, to_lsp_range(r.range, line_index)),
                    message: r.message.to_string(),
                }
            })
            .collect(),
    )
}
