//! Text edits (spec 0001 §11).
//!
//! There is no tree-level incremental reparse. Parsing is linear and fast
//! enough that splicing cost more than it saved; incrementality lives in
//! `cyrs-db`, which reuses results per file.

use text_size::{TextRange, TextSize};

/// A single-range text edit.
///
/// Shaped to mirror LSP `TextEdit` / rust-analyzer's `TextEdit`: a byte
/// range inside the *old* source text plus the UTF-8 replacement string.
///
/// # Construction
///
/// Use [`TextEdit::replace`] for a generic range replacement, or
/// [`TextEdit::insert`] for a zero-length insertion at a single offset.
///
/// # Coordinate space
///
/// The `range` is in **byte** offsets over the old source, not characters
/// and not LSP UTF-16 columns. Callers that start from LSP ranges must
/// translate first (see [`crate::LineIndex`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    /// Byte range (inside the old source) that is replaced.
    pub range: TextRange,
    /// UTF-8 replacement text. Empty string = deletion.
    pub replacement: String,
}

impl TextEdit {
    /// Build a replace-range edit.
    ///
    /// `range` is in **byte** offsets over the *old* source text. The
    /// replacement is owned to keep the edit value trivially movable.
    #[must_use]
    pub fn replace(range: TextRange, replacement: impl Into<String>) -> Self {
        Self {
            range,
            replacement: replacement.into(),
        }
    }

    /// Build a pure insertion at `offset`.
    #[must_use]
    pub fn insert(offset: TextSize, text: impl Into<String>) -> Self {
        Self {
            range: TextRange::empty(offset),
            replacement: text.into(),
        }
    }

    /// Apply this edit to `src`, returning the resulting text.
    ///
    /// Offsets that exceed `src.len()` are clamped to the end of the
    /// source (matching `String::replace_range`'s implicit behaviour).
    /// Both endpoints of `range` are rounded *down* to the previous
    /// UTF-8 char boundary if they fall in the middle of a multi-byte
    /// sequence; callers feeding ASCII-only Cypher never hit this path.
    #[must_use]
    pub fn apply(&self, src: &str) -> String {
        let floor = |offset: TextSize| {
            let mut i = usize::from(offset).min(src.len());
            while !src.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        let start = floor(self.range.start());
        let end = floor(self.range.end());
        [&src[..start], &self.replacement, &src[end..]].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::{TextEdit, TextRange, TextSize};

    fn range(start: u32, end: u32) -> TextRange {
        TextRange::new(TextSize::new(start), TextSize::new(end))
    }

    #[test]
    fn replaces_inserts_and_clamps() {
        let edit = TextEdit::replace(range(6, 9), "(m)");
        assert_eq!(edit.apply("MATCH (n)"), "MATCH (m)");
        assert_eq!(TextEdit::insert(TextSize::new(1), "x").apply("ab"), "axb");
        assert_eq!(TextEdit::replace(range(5, 50), "!").apply("ab"), "ab!");
        assert_eq!(TextEdit::insert(TextSize::new(1), "x").apply("é"), "xé");
    }
}
