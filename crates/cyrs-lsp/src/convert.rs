//! Between this workspace's types and the protocol's.

use std::path::PathBuf;

use cyrs_lang_services::{CompletionItem, CompletionItemKind, SymbolKind, TokenKind};
use cyrs_syntax::{LineIndex, TextRange, TextSize, WideLineCol};
use lsp_types::{Position, Range, SemanticToken, SemanticTokenType, Uri};

pub(crate) fn offset(index: &LineIndex, position: Position) -> TextSize {
    index.offset(WideLineCol {
        line: position.line,
        col: position.character,
    })
}

pub(crate) fn bytes(index: &LineIndex, range: Range) -> TextRange {
    let (start, end) = (offset(index, range.start), offset(index, range.end));
    TextRange::new(start, end.max(start))
}

/// The path a URI stands for. A document that is not a file, such as one that
/// was never saved, gets its whole URI as its path.
pub(crate) fn path_of(uri: &Uri) -> PathBuf {
    file_path(uri.as_str()).unwrap_or_else(|| PathBuf::from(uri.as_str()))
}

fn file_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = percent_decode(rest.strip_prefix("localhost").unwrap_or(rest))?;
    // `/C:/dir`: a drive letter needs no slash before it.
    let drive = matches!(path.as_bytes(), [b'/', letter, b':', ..] if letter.is_ascii_alphabetic());
    Some(PathBuf::from(if drive { &path[1..] } else { &path }))
}

fn percent_decode(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut out = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let hex = part.get(..2)?;
        out.push(u8::from_str_radix(hex, 16).ok()?);
        out.extend_from_slice(&part.as_bytes()[2..]);
    }
    String::from_utf8(out).ok()
}

pub(crate) fn completion(item: CompletionItem) -> lsp_types::CompletionItem {
    use lsp_types::CompletionItemKind as Kind;
    let kind = match item.kind {
        CompletionItemKind::Label => Kind::CLASS,
        CompletionItemKind::RelationshipType => Kind::INTERFACE,
        CompletionItemKind::Parameter | CompletionItemKind::Variable => Kind::VARIABLE,
        CompletionItemKind::Property => Kind::PROPERTY,
        CompletionItemKind::Function => Kind::FUNCTION,
        _ => Kind::KEYWORD,
    };
    lsp_types::CompletionItem {
        label: item.label.to_string(),
        kind: Some(kind),
        detail: item.detail.map(|detail| detail.to_string()),
        ..Default::default()
    }
}

pub(crate) fn symbol_kind(kind: SymbolKind) -> lsp_types::SymbolKind {
    match kind {
        SymbolKind::Label => lsp_types::SymbolKind::CLASS,
        SymbolKind::RelationshipType => lsp_types::SymbolKind::INTERFACE,
        _ => lsp_types::SymbolKind::VARIABLE,
    }
}

/// The token types this server uses; a token names one by its position here.
pub(crate) const TOKEN_TYPES: [(TokenKind, SemanticTokenType); 11] = [
    (TokenKind::Keyword, SemanticTokenType::KEYWORD),
    (TokenKind::Operator, SemanticTokenType::OPERATOR),
    (TokenKind::String, SemanticTokenType::STRING),
    (TokenKind::Number, SemanticTokenType::NUMBER),
    (TokenKind::Comment, SemanticTokenType::COMMENT),
    (TokenKind::Variable, SemanticTokenType::VARIABLE),
    (TokenKind::Parameter, SemanticTokenType::PARAMETER),
    (TokenKind::Label, SemanticTokenType::CLASS),
    (TokenKind::RelationshipType, SemanticTokenType::INTERFACE),
    (TokenKind::Function, SemanticTokenType::FUNCTION),
    (TokenKind::Property, SemanticTokenType::PROPERTY),
];

/// Encodes tokens relative to each other, one per line that they are on.
pub(crate) fn semantic_tokens(
    text: &str,
    index: &LineIndex,
    tokens: Vec<(TextRange, TokenKind)>,
) -> Vec<SemanticToken> {
    let mut data = Vec::new();
    let mut last = WideLineCol { line: 0, col: 0 };
    for (range, kind) in tokens {
        let token_type = TOKEN_TYPES.iter().position(|(k, _)| *k == kind);
        let token_type = u32::try_from(token_type.unwrap_or_default()).unwrap_or_default();
        let mut start = usize::from(range.start());
        for line in text[range].split_inclusive('\n') {
            let end = start + line.trim_end_matches(['\n', '\r']).len();
            let (from, to) = (position(index, start), position(index, end));
            start += line.len();
            if from == to {
                continue;
            }
            let same_line = from.line == last.line;
            data.push(SemanticToken {
                delta_line: from.line - last.line,
                delta_start: from.col - if same_line { last.col } else { 0 },
                length: to.col - from.col,
                token_type,
                token_modifiers_bitset: 0,
            });
            last = from;
        }
    }
    data
}

fn position(index: &LineIndex, offset: usize) -> WideLineCol {
    index.wide_line_col(TextSize::try_from(offset).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use cyrs_lang_services::file_uri;

    use super::*;

    #[test]
    fn uris_and_paths() {
        for (path, uri) in [
            ("/tmp/a.cyp", "file:///tmp/a.cyp"),
            (
                "/tmp/my café/100%.cyp",
                "file:///tmp/my%20caf%C3%A9/100%25.cyp",
            ),
            ("C:/Users/a.cyp", "file:///C:/Users/a.cyp"),
        ] {
            assert_eq!(file_uri(Path::new(path)), uri);
            assert_eq!(path_of(&uri.parse().unwrap()), Path::new(path));
        }
        for (uri, path) in [
            ("file:///c%3A/a.cyp", "c:/a.cyp"),
            ("file://localhost/a.cyp", "/a.cyp"),
            ("untitled:Untitled-1", "untitled:Untitled-1"),
        ] {
            assert_eq!(path_of(&uri.parse().unwrap()), Path::new(path));
        }
    }

    #[test]
    fn tokens_are_relative_and_split_at_line_ends() {
        let text = "a /* x\r\n\né */ b";
        let range = |start: u32, end: u32| TextRange::new(start.into(), end.into());
        let tokens = vec![
            (range(0, 1), TokenKind::Variable),
            (range(2, 14), TokenKind::Comment),
            (range(15, 16), TokenKind::Variable),
        ];
        let data = semantic_tokens(text, &LineIndex::new(text), tokens);
        let data: Vec<_> = data
            .iter()
            .map(|t| (t.delta_line, t.delta_start, t.length, t.token_type))
            .collect();
        assert_eq!(
            data,
            [(0, 0, 1, 5), (0, 2, 4, 4), (2, 0, 4, 4), (0, 5, 1, 5)]
        );
    }
}
