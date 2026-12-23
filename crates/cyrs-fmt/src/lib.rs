//! `cyrs-fmt`: the formatter (spec 0001 §13).
//!
//! It takes the tokens and comments of the syntax tree and decides only what
//! goes between them, and how keywords are spelled. So the result
//!
//! - means the same: it parses to the same tree;
//! - keeps every comment, and one of several blank lines between clauses;
//! - does not change when it is formatted again.
//!
//! A clause starts a line. Anything longer than the width is broken, from the
//! outside in: lists after their commas, conditions before `AND` and `OR`,
//! subqueries between their clauses.
//!
//! Text between the comments `// cypher-fmt: off` and `// cypher-fmt: on` is
//! left alone.

#![forbid(unsafe_code)]

mod layout;
mod print;

use cyrs_syntax::SyntaxError;

/// How to format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatOptions {
    /// The width to stay within where possible, in characters.
    pub width: usize,
    /// How keywords are spelled.
    pub keyword_casing: KeywordCasing,
    /// What a level of indentation is.
    pub indent: Indent,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            width: 100,
            keyword_casing: KeywordCasing::Upper,
            indent: Indent::Spaces(2),
        }
    }
}

/// How keywords are spelled. Names keep their spelling, even those that are
/// also keywords.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeywordCasing {
    /// `MATCH`.
    Upper,
    /// `match`.
    Lower,
    /// As written.
    Preserve,
}

/// What a level of indentation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indent {
    /// This many spaces.
    Spaces(usize),
    /// A tab, which counts as four characters.
    Tabs,
}

/// Why a text was not formatted.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// It has this syntax error, and maybe more.
    Syntax(SyntaxError),
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let FormatError::Syntax(error) = self;
        write!(
            f,
            "syntax error at offset {}: {}",
            u32::from(error.offset),
            error.message
        )
    }
}

impl std::error::Error for FormatError {}

/// Formats a text.
///
/// # Errors
/// If it does not parse. What is wrong with it might be a missing bracket, and
/// then its layout is all that says where.
pub fn format_with(src: &str, options: &FormatOptions) -> Result<String, FormatError> {
    let parse = cyrs_syntax::parse(src);
    if let Some(error) = parse.errors().first() {
        return Err(FormatError::Syntax(error.clone()));
    }
    let document = layout::layout(src, &parse.syntax(), options.keyword_casing);
    Ok(print::print(&document, options))
}

/// Formats a text with the default options, or returns it as it is if it does
/// not parse.
#[must_use]
pub fn format(src: &str) -> String {
    format_with(src, &FormatOptions::default()).unwrap_or_else(|_| src.to_owned())
}
