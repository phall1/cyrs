//! What an editor asks about a query, answered once for every front end
//! (spec 0001 §14, §15).
//!
//! The language server, the agent, the CLI and the language bindings are thin
//! adapters over the functions here. Each takes a [`DatabaseSnapshot`] (a
//! [`Database`](cyrs_db::Database) derefs to one), a file and, where it
//! matters, a byte offset; none knows about any wire format. A file that is
//! not open, or an offset past its end, gets an empty answer.
//!
//! Variables are resolved: two variables that share a name are different
//! symbols. Labels, relationship types and parameters are symbols of the whole
//! workspace.

#![forbid(unsafe_code)]

mod call;
mod complete;
mod hover;
mod rewrite;
mod symbol;
mod view;

pub use call::{Signature, SignatureHelp, signature_help};
pub use complete::{CompletionItem, CompletionItemKind, complete};
pub use hover::{Hover, hover};
pub use rewrite::{RewriteEdit, RewritePayload, rewrite};
pub use symbol::{
    Location, RenameError, Symbol, SymbolInfo, SymbolKind, definition, references, rename,
    symbol_at, symbols,
};
pub use view::{TokenKind, folding_ranges, highlight, type_hints};

use std::collections::BTreeMap;
use std::path::Path;

use cyrs_db::{DatabaseSnapshot, DialectMode, FileId, UnknownFileId};
use cyrs_diag::{Diagnostic, DiagnosticsSink, Severity};
use cyrs_project::{DialectDefault, LintLevel, ProjectManifest};
use cyrs_syntax::{SyntaxNode, SyntaxToken, TextRange, TextSize};

/// Everything wrong with a file, in source order.
///
/// Bad style is reported with `lints`, or if the project gives the rule a
/// level: `warn`, `deny`, which makes it an error, or `allow`, which silences
/// it.
///
/// # Errors
/// If the file is not open.
pub fn diagnostics(
    db: &DatabaseSnapshot,
    file: FileId,
    project: Option<&ProjectManifest>,
    lints: bool,
) -> Result<Vec<Diagnostic>, UnknownFileId> {
    let mut all = db.all_diagnostics(file)?.to_vec();
    let levels: BTreeMap<_, _> = project
        .iter()
        .flat_map(|project| &project.lint_levels)
        .filter_map(|(rule, level)| Some((cyrs_project::lint_rule_code(rule)?, *level)))
        .collect();
    if lints || !levels.is_empty() {
        let schema = db.schema();
        let options = cyrs_sema::LintOptions::default();
        let mut sink = DiagnosticsSink::new();
        cyrs_sema::run_lints(&*db.program(file)?, schema.as_deref(), &options, &mut sink);
        for mut lint in sink.into_sorted() {
            match levels.get(lint.code.to_string().as_str()) {
                Some(LintLevel::Deny) => lint.severity = Severity::Error,
                Some(LintLevel::Warn) => {}
                None if lints => {}
                Some(LintLevel::Allow) | None => continue,
            }
            all.push(lint);
        }
        all.sort_by_key(|d| (d.primary.range.start(), d.code));
    }
    Ok(all)
}

/// The `file:` URI of an absolute path.
#[must_use]
pub fn file_uri(path: &Path) -> String {
    use std::fmt::Write as _;

    let path = path.to_string_lossy();
    let path = path.strip_prefix(r"\\?\").unwrap_or(&path);
    let mut out = String::from("file://");
    if !path.starts_with('/') {
        out.push('/');
    }
    for byte in path.bytes() {
        match byte {
            b'\\' if cfg!(windows) => out.push('/'),
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b':' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte.into());
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// The dialect of a file: the project's for its members, else `default`.
#[must_use]
pub fn dialect_of(
    project: Option<&ProjectManifest>,
    path: &Path,
    default: DialectMode,
) -> DialectMode {
    match project.filter(|project| path.starts_with(&project.manifest_dir)) {
        None => default,
        Some(project) => match project.dialect_for(path) {
            DialectDefault::GqlAligned => DialectMode::GqlAligned,
            DialectDefault::OpenCypherV9 => DialectMode::OpenCypherV9,
        },
    }
}

/// The tokens touching `offset`, the one that starts there first.
fn tokens_at(root: &SyntaxNode, offset: TextSize) -> impl Iterator<Item = SyntaxToken> {
    let at = root
        .text_range()
        .contains_inclusive(offset)
        .then(|| root.token_at_offset(offset));
    let (left, right) = match at {
        Some(at) => (at.clone().left_biased(), at.right_biased()),
        None => (None, None),
    };
    let left = left.filter(|token| right.as_ref() != Some(token));
    right.into_iter().chain(left)
}

fn tokens_in(range: TextRange, root: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    root.descendants_with_tokens()
        .filter_map(cyrs_syntax::NodeOrToken::into_token)
        .filter(move |token| range.intersect(token.text_range()).is_some())
}

/// The nearest token before `token` that is not blank space or a comment.
fn previous(token: &SyntaxToken) -> Option<SyntaxToken> {
    std::iter::successors(token.prev_token(), SyntaxToken::prev_token)
        .find(|token| !token.kind().is_trivia())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_sets_lint_levels() {
        let found = |lints: &str, all: bool| {
            let manifest = format!("[project]\nname = 'p'\n[project.lint]\n{lints}");
            let project =
                cyrs_project::load_from_toml_str(&manifest, Some(Path::new("/none"))).unwrap();
            let mut db = cyrs_db::Database::new();
            let text = "MATCH (n:A), (m:B) RETURN n";
            let file = db.open_file(Path::new("q.cyp"), text.into(), DialectMode::GqlAligned);
            let found = diagnostics(&db, file, Some(&project), all).unwrap();
            let found = found.iter().map(|d| (d.code.to_string(), d.severity));
            found.collect::<Vec<_>>()
        };
        let unused = |severity| ("W6011".to_owned(), severity);
        assert_eq!(found("", false), []);
        assert!(found("", true).contains(&unused(Severity::Warning)));
        assert_eq!(
            found("unused-pattern-var = 'warn'", false),
            [unused(Severity::Warning)]
        );
        assert_eq!(
            found("unused-pattern-var = 'deny'", false),
            [unused(Severity::Error)]
        );
        let allowed = found("unused-pattern-var = 'allow'", true);
        assert!(allowed.iter().all(|(code, _)| code != "W6011"));
    }
}
