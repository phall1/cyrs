//! Applying the fixes that diagnostics suggest.

use std::collections::BTreeSet;

use cyrs_db::{DatabaseSnapshot, FileId};
use cyrs_diag::Applicability;
use cyrs_syntax::TextRange;

/// An edit that [`rewrite`] applied.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RewriteEdit {
    /// The fix it belongs to.
    pub fix_id: String,
    /// The bytes of the original text it replaced.
    pub range: TextRange,
    /// What it put there.
    pub replacement: String,
}

/// What [`rewrite`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RewritePayload {
    /// The edits applied, last in the text first.
    pub applied_edits: Vec<RewriteEdit>,
    /// The text after them.
    pub resulting_text: String,
    /// The requested ids that no diagnostic suggests.
    pub unknown_fix_ids: Vec<String>,
}

/// Applies the fixes named by `fix_ids`, of errors and lints alike, to a
/// file's text.
///
/// Fixes with placeholders are known but not applied: someone has to fill
/// them in. Of two edits that overlap, only the later in the text is applied.
#[must_use]
pub fn rewrite(db: &DatabaseSnapshot, file: FileId, fix_ids: &[String]) -> RewritePayload {
    let mut text = db
        .source_of(file)
        .map_or_else(|_| String::new(), |s| s.to_string());
    let requested: BTreeSet<&str> = fix_ids.iter().map(String::as_str).collect();
    let mut known = BTreeSet::new();
    let mut edits = Vec::new();
    let diagnostics = crate::diagnostics(db, file, None, true).unwrap_or_default();
    let fixes = diagnostics.iter().flat_map(|d| &d.fixes);
    for fix in fixes.filter(|fix| requested.contains(fix.id.as_str())) {
        known.insert(fix.id.to_string());
        if fix.applicability != Applicability::HasPlaceholders {
            edits.extend(fix.edits.iter().map(|edit| RewriteEdit {
                fix_id: fix.id.to_string(),
                range: edit.range,
                replacement: edit.replacement.to_string(),
            }));
        }
    }
    edits.sort_by_key(|edit| std::cmp::Reverse((edit.range.start(), edit.range.end())));
    let mut untouched = text.len();
    edits.retain(|edit| {
        let range = std::ops::Range::<usize>::from(edit.range);
        let fits = range.end <= untouched;
        if fits {
            untouched = range.start;
            text.replace_range(range, &edit.replacement);
        }
        fits
    });
    let unknown = fix_ids.iter().filter(|id| !known.contains(*id));
    RewritePayload {
        applied_edits: edits,
        resulting_text: text,
        unknown_fix_ids: unknown.cloned().collect(),
    }
}
