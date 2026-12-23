//! Lexer (spec 0001 §4.1).
//!
//! Hand-written over bytes, lossless and total: the tokens tile the input
//! and bad input yields an error next to a best-effort token. An
//! unterminated string is still a string, so the parser does not cascade.
//!
//! # Cypher and GQL share one token stream
//!
//! - Words reserved only in GQL are [`SyntaxKind::IDENT`] with
//!   [`LexToken::keyword`] set. The parser decides from position.
//! - GQL's compound edge tokens (`<-[`, `]->`, `/~>` …) are left as their
//!   parts, which is what Cypher expects; the parser reassembles them.
//! - `--` opens a comment in GQL but is an undirected edge in Cypher. It is
//!   an edge only between two node patterns, `)--(` or `)-->(`.

use text_size::{TextRange, TextSize};

use crate::SyntaxKind;
#[allow(clippy::enum_glob_use)]
use crate::SyntaxKind::*;
use crate::kind::{KeywordClass, keyword};
use crate::parser::{SyntaxError, syntax_codes as sc};

/// One lexed token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LexToken {
    /// Token kind.
    pub kind: SyntaxKind,
    /// The keyword this token is spelled like, else a copy of `kind`.
    pub keyword: SyntaxKind,
    /// Whether GQL reserves the word.
    pub gql_reserved: bool,
    /// Byte range in the source.
    pub range: TextRange,
}

/// Tokens plus lexical errors.
#[derive(Debug, Clone, Default)]
pub struct Lexed {
    /// Tokens, trivia included; they tile the source.
    pub tokens: Vec<LexToken>,
    /// Errors in source order.
    pub errors: Vec<SyntaxError>,
}

/// Tokenise `src`.
///
/// # Panics
///
/// Panics if `src` is 4 GiB or larger; offsets are 32-bit.
#[must_use]
pub fn lex(src: &str) -> Lexed {
    let mut lexer = Lexer {
        src,
        bytes: src.as_bytes(),
        pos: 0,
        start: 0,
        prev: EOF,
        out: Lexed {
            tokens: Vec::with_capacity(src.len() / 3 + 1),
            errors: Vec::new(),
        },
    };
    assert!(u32::try_from(src.len()).is_ok(), "source exceeds 4 GiB");
    while lexer.pos < lexer.bytes.len() {
        lexer.start = lexer.pos;
        let kind = lexer.next_kind();
        lexer.push(kind);
    }
    lexer.out
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    start: usize,
    /// Kind of the last non-trivia token.
    prev: SyntaxKind,
    out: Lexed,
}

fn offset(at: usize) -> TextSize {
    #[allow(clippy::cast_possible_truncation)] // checked once in `lex`
    TextSize::new(at as u32)
}

const fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

const fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

const fn is_number_suffix(b: u8) -> bool {
    matches!(b, b'm' | b'M' | b'f' | b'F' | b'd' | b'D')
}

impl Lexer<'_> {
    fn push(&mut self, kind: SyntaxKind) {
        let (kind, keyword, gql_reserved) = if kind == IDENT {
            self.classify_word()
        } else {
            (kind, kind, false)
        };
        if !kind.is_trivia() {
            self.prev = kind;
        }
        self.out.tokens.push(LexToken {
            kind,
            keyword,
            gql_reserved,
            range: TextRange::new(offset(self.start), offset(self.pos)),
        });
    }

    fn classify_word(&self) -> (SyntaxKind, SyntaxKind, bool) {
        match keyword(&self.src[self.start..self.pos]) {
            None => (IDENT, IDENT, false),
            Some((kw, KeywordClass::Reserved)) => (kw, kw, true),
            Some((kw, class)) => (IDENT, kw, class == KeywordClass::Gql),
        }
    }

    fn peek(&self, ahead: usize) -> u8 {
        self.bytes.get(self.pos + ahead).copied().unwrap_or(0)
    }

    fn eat(&mut self, b: u8) -> bool {
        let hit = self.peek(0) == b && self.pos < self.bytes.len();
        self.pos += usize::from(hit);
        hit
    }

    fn eat_while(&mut self, pred: impl Fn(u8) -> bool) {
        while self.bytes.get(self.pos).is_some_and(|&b| pred(b)) {
            self.pos += 1;
        }
    }

    fn error(&mut self, code: u16, at: usize, message: impl Into<String>) {
        self.out.errors.push(SyntaxError {
            code,
            message: message.into(),
            offset: offset(at),
        });
    }

    fn next_kind(&mut self) -> SyntaxKind {
        let b = self.bytes[self.pos];
        if is_ident_start(b) {
            if matches!(b, b'x' | b'X') && self.peek(1) == b'\'' {
                return self.byte_string();
            }
            return self.word();
        }
        if b.is_ascii_digit() || (b == b'.' && self.peek(1).is_ascii_digit()) {
            return self.number();
        }
        self.pos += 1;
        match b {
            b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C | 0x1C..=0x1F => self.whitespace(),
            b'\'' | b'"' | b'`' => self.quoted(b, true),
            b'@' if matches!(self.peek(0), b'\'' | b'"' | b'`') => {
                let quote = self.peek(0);
                self.pos += 1;
                self.quoted(quote, false)
            }
            b'$' => self.parameter(),
            b'/' if self.peek(0) == b'/' => self.line_comment(),
            b'/' if self.peek(0) == b'*' => self.block_comment(),
            b'-' if self.peek(0) == b'-' && !self.at_cypher_edge() => self.line_comment(),
            0x80.. => self.unicode(),
            _ => self.punctuation(b),
        }
    }

    fn punctuation(&mut self, b: u8) -> SyntaxKind {
        match b {
            b'(' => L_PAREN,
            b')' => R_PAREN,
            b'[' => L_BRACK,
            b']' => R_BRACK,
            b'{' => L_BRACE,
            b'}' => R_BRACE,
            b',' => COMMA,
            b';' => SEMI,
            b'*' => STAR,
            b'+' => PLUS,
            b'/' => SLASH,
            b'%' => PERCENT,
            b'^' => CARET,
            b'&' => AMP,
            b'~' => TILDE,
            b'?' => QUESTION,
            b':' if self.eat(b':') => DOUBLE_COLON,
            b':' => COLON,
            b'.' if self.eat(b'.') => DOT_DOT,
            b'.' => DOT,
            b'|' if self.eat(b'|') => CONCAT,
            b'|' if self.peek(0) == b'+' && self.peek(1) == b'|' => {
                self.pos += 2;
                MULTISET_ALT
            }
            b'|' => PIPE,
            b'-' if self.eat(b'>') => ARROW_R,
            b'-' => MINUS,
            // `a<-1` compares; what an arrow points from is in brackets.
            b'<' if self.peek(0) == b'-' && starts_operand(self.peek(1)) => LT,
            b'<' if self.eat(b'-') => ARROW_L,
            b'<' if self.eat(b'=') => LE,
            b'<' if self.eat(b'>') => NEQ,
            b'<' => LT,
            b'>' if self.eat(b'=') => GE,
            b'>' => GT,
            b'!' if self.eat(b'=') => BANG_EQ,
            b'!' => BANG,
            b'=' if self.eat(b'~') => REGEX_EQ,
            b'=' if self.eat(b'>') => FAT_ARROW,
            b'=' => EQ,
            _ => ERROR,
        }
    }

    /// Scan a word whose first character is already known to start one.
    fn word(&mut self) -> SyntaxKind {
        loop {
            self.eat_while(is_ident_byte);
            match self.src[self.pos..].chars().next() {
                Some(c) if !c.is_ascii() && c.is_alphanumeric() => self.pos += c.len_utf8(),
                _ => return IDENT,
            }
        }
    }

    fn unicode(&mut self) -> SyntaxKind {
        self.pos -= 1;
        let c = self.src[self.pos..]
            .chars()
            .next()
            .expect("pos is a char boundary before the end");
        self.pos += c.len_utf8();
        if c.is_alphabetic() || matches!(c, '\u{203f}' | '\u{2040}' | '\u{2054}') {
            self.word()
        } else if is_unicode_space(c) {
            self.whitespace()
        } else {
            ERROR
        }
    }

    fn whitespace(&mut self) -> SyntaxKind {
        loop {
            self.eat_while(|b| matches!(b, b' ' | b'\t'..=b'\r' | 0x1C..=0x1F));
            match self.src[self.pos..].chars().next() {
                Some(c) if !c.is_ascii() && is_unicode_space(c) => self.pos += c.len_utf8(),
                _ => return WHITESPACE,
            }
        }
    }

    fn line_comment(&mut self) -> SyntaxKind {
        self.eat_while(|b| b != b'\n' && b != b'\r');
        LINE_COMMENT
    }

    fn block_comment(&mut self) -> SyntaxKind {
        self.pos += 1;
        if let Some(end) = self.src[self.pos..].find("*/") {
            self.pos += end + 2;
        } else {
            self.pos = self.bytes.len();
            self.error(
                sc::UNCLOSED_BLOCK_COMMENT,
                self.start,
                "unterminated block comment",
            );
        }
        BLOCK_COMMENT
    }

    /// `--` starts a comment in GQL and is an edge in Cypher. After a node it
    /// is an edge if it points somewhere, a node or quantifier follows, or
    /// nothing does. `pos` is on the second dash.
    fn at_cypher_edge(&self) -> bool {
        let rest = &self.src[self.pos + 1..];
        self.prev == R_PAREN
            && (rest.starts_with('>')
                || rest.trim_start().starts_with(['(', '{'])
                || rest
                    .lines()
                    .next()
                    .is_none_or(|line| line.trim().is_empty()))
    }

    /// Scan past the closing quote; the opening one is consumed. A doubled
    /// quote stands for itself.
    fn quoted(&mut self, quote: u8, escapes: bool) -> SyntaxKind {
        let kind = if quote == b'`' {
            QUOTED_IDENT
        } else {
            STRING_LITERAL
        };
        // In Cypher a backslash has no meaning inside backticks.
        let escapes = escapes && quote != b'`';
        loop {
            match self.bytes.get(self.pos) {
                None => break,
                Some(&b) if b == quote => {
                    self.pos += 1;
                    if !self.eat(quote) {
                        return kind;
                    }
                }
                Some(b'\\') if escapes => self.escape(),
                Some(_) => self.pos += 1,
            }
        }
        // Unterminated: end at the line break so the next line still parses.
        let line = self.src[self.start..]
            .find(['\n', '\r'])
            .unwrap_or(self.bytes.len() - self.start);
        self.pos = self.start + line;
        self.out
            .errors
            .retain(|e| usize::from(e.offset) < self.start);
        let what = if quote == b'`' {
            "unterminated quoted identifier"
        } else {
            "unterminated string literal"
        };
        self.error(sc::UNCLOSED_STRING, self.start, what);
        kind
    }

    fn escape(&mut self) {
        let at = self.pos;
        self.pos += 1;
        let Some(c) = self.src[self.pos..].chars().next() else {
            return;
        };
        self.pos += c.len_utf8();
        let digits = match c {
            'n' | 't' | 'r' | 'b' | 'f' | '0' | '\\' | '\'' | '"' | '`' => return,
            'u' => 4,
            'U' => 6,
            _ => {
                self.error(
                    sc::INVALID_ESCAPE,
                    at,
                    format!("invalid escape sequence `\\{c}`"),
                );
                return;
            }
        };
        let hex = self.bytes[self.pos..]
            .iter()
            .take(digits)
            .take_while(|b| b.is_ascii_hexdigit())
            .count();
        self.pos += hex;
        if hex < digits {
            self.error(
                sc::INVALID_ESCAPE,
                at,
                format!("`\\{c}` needs {digits} hexadecimal digits"),
            );
        }
    }

    /// `X'0A ff'`.
    fn byte_string(&mut self) -> SyntaxKind {
        self.pos += 2;
        let body = self.pos;
        self.eat_while(|b| b != b'\'' && b != b'\n' && b != b'\r');
        let digits = self.bytes[body..self.pos].iter().filter(|b| **b != b' ');
        let valid = digits.clone().all(u8::is_ascii_hexdigit) && digits.count() % 2 == 0;
        if !self.eat(b'\'') {
            self.error(sc::UNCLOSED_STRING, self.start, "unterminated byte string");
        } else if !valid {
            self.error(
                sc::INVALID_NUMERIC_LITERAL,
                self.start,
                "a byte string holds pairs of hexadecimal digits",
            );
        }
        BYTE_STRING_LITERAL
    }

    /// `$name`, `$1`, `$"quoted"`, and GQL's substituted `$$name`.
    fn parameter(&mut self) -> SyntaxKind {
        let kind = if self.eat(b'$') { SUBST_PARAM } else { PARAM };
        let name = self.pos;
        match self.peek(0) {
            quote @ (b'"' | b'`') => {
                self.pos += 1;
                let _ = self.quoted(quote, true);
            }
            _ => {
                let _ = self.word();
            }
        }
        match (self.pos > name, kind) {
            (true, _) => kind,
            (false, PARAM) => DOLLAR,
            (false, _) => ERROR,
        }
    }

    fn number(&mut self) -> SyntaxKind {
        if self.bytes[self.pos] == b'0' {
            let is_digit: Option<fn(&u8) -> bool> = match self.peek(1) {
                b'x' | b'X' => Some(u8::is_ascii_hexdigit),
                b'o' | b'O' => Some(|b| (b'0'..=b'7').contains(b)),
                b'b' | b'B' => Some(|b| matches!(b, b'0' | b'1')),
                _ => None,
            };
            if let Some(is_digit) = is_digit {
                return self.radix_integer(is_digit);
            }
        }
        self.digits();
        let mut kind = INT_LITERAL;
        if self.at_fraction() {
            self.pos += 1;
            self.digits();
            kind = FLOAT_LITERAL;
        }
        if self.at_exponent() {
            self.pos += 2;
            self.digits();
            kind = FLOAT_LITERAL;
        }
        // GQL suffixes: M is exact, F and D are approximate.
        if is_number_suffix(self.peek(0)) && !is_ident_byte(self.peek(1)) {
            self.pos += 1;
            kind = FLOAT_LITERAL;
        }
        kind
    }

    fn digits(&mut self) {
        self.eat_while(|b| b.is_ascii_digit() || b == b'_');
        while self.pos > self.start && self.bytes[self.pos - 1] == b'_' {
            self.pos -= 1;
        }
    }

    /// A dot that belongs to the number: not `1..2`, not `1.name`.
    fn at_fraction(&self) -> bool {
        if self.peek(0) != b'.' || self.peek(1) == b'.' {
            return false;
        }
        // `1.e5` and `1.f` are numbers; `1.name` is a property access.
        let mut word = self.bytes[self.pos + 1..]
            .iter()
            .take_while(|b| is_ident_byte(**b));
        match word.next() {
            None => true,
            Some(b) if b.is_ascii_digit() => true,
            Some(b'e' | b'E') => match word.next() {
                None => matches!(self.peek(2), b'+' | b'-') && self.peek(3).is_ascii_digit(),
                Some(b) => b.is_ascii_digit(),
            },
            Some(b) => is_number_suffix(*b) && word.next().is_none(),
        }
    }

    fn at_exponent(&self) -> bool {
        let digit = match self.peek(1) {
            b'+' | b'-' => self.peek(2),
            b => b,
        };
        matches!(self.peek(0), b'e' | b'E') && digit.is_ascii_digit()
    }

    fn radix_integer(&mut self, is_digit: fn(&u8) -> bool) -> SyntaxKind {
        self.pos += 2;
        let body = self.pos;
        self.eat_while(is_ident_byte);
        let text = &self.bytes[body..self.pos];
        let valid = text.iter().any(is_digit)
            && text.iter().all(|b| is_digit(b) || *b == b'_')
            && text.last() != Some(&b'_');
        if !valid {
            let text = &self.src[self.start..self.pos];
            let message = format!("invalid numeric literal `{text}`");
            self.error(sc::INVALID_NUMERIC_LITERAL, self.start, message);
        }
        INT_LITERAL
    }
}

fn is_unicode_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{180e}'
}

/// Whether a byte starts a number, name, parameter or string.
fn starts_operand(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || !byte.is_ascii()
        || matches!(byte, b'_' | b'$' | b'.' | b'\'' | b'"' | b'`')
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn kinds(src: &str) -> Vec<SyntaxKind> {
        lex(src)
            .tokens
            .iter()
            .map(|t| t.kind)
            .filter(|k| !k.is_trivia())
            .collect()
    }

    fn codes(src: &str) -> Vec<u16> {
        lex(src).errors.iter().map(|e| e.code).collect()
    }

    #[test]
    fn reserved_words_are_keywords_and_gql_words_are_names() {
        assert_eq!(kinds("MaTcH matching"), [MATCH_KW, IDENT]);
        let filter = lex("filter").tokens[0];
        assert_eq!((filter.kind, filter.keyword), (IDENT, FILTER_KW));
        assert!(filter.gql_reserved);
        let node = lex("node").tokens[0];
        assert_eq!((node.keyword, node.gql_reserved), (NODE_KW, false));
    }

    #[test]
    fn numbers() {
        for int in ["42", "1_000", "0xFF", "0x_1f", "0o17", "0b10"] {
            assert_eq!(kinds(int), [INT_LITERAL], "{int}");
        }
        for float in [
            "3.14", "1.5e10", "2e-5", ".5", "1.", "1.e5", "1.f", "7M", "1.5f", "1e3d",
        ] {
            assert_eq!(kinds(float), [FLOAT_LITERAL], "{float}");
        }
        assert_eq!(kinds("1..2"), [INT_LITERAL, DOT_DOT, INT_LITERAL]);
        assert_eq!(kinds("1.x"), [INT_LITERAL, DOT, IDENT]);
        assert_eq!(codes("0xZZ 0b12 0x"), [6, 6, 6]);
    }

    #[test]
    fn strings_and_escapes() {
        for ok in [
            r"'a\nb'",
            r#""tab:\t \" \\""#,
            "'it''s'",
            r"@'C:\dir'",
            r"'\u00e9'",
        ] {
            assert_eq!(kinds(ok), [STRING_LITERAL], "{ok}");
            assert!(codes(ok).is_empty(), "{ok}");
        }
        assert_eq!(kinds("`weird``name`"), [QUOTED_IDENT]);
        assert_eq!(kinds("X'0A fF'"), [BYTE_STRING_LITERAL]);
        assert_eq!(codes(r"'\q'"), [46]);
        assert_eq!(codes(r"'\u12'"), [46]);
        assert_eq!(codes("X'0'"), [6]);
    }

    #[test]
    fn unterminated_string_ends_at_the_line_break() {
        assert_eq!(
            kinds("RETURN 'oops\nRETURN 1"),
            [RETURN_KW, STRING_LITERAL, RETURN_KW, INT_LITERAL]
        );
        assert_eq!(codes("RETURN 'oops\nRETURN 1"), [4]);
        assert_eq!(codes("/* open"), [5]);
    }

    #[test]
    fn parameters() {
        for (src, kind) in [
            ("$foo", PARAM),
            ("$0", PARAM),
            ("$`a b`", PARAM),
            ("$$graph", SUBST_PARAM),
            ("$", DOLLAR),
        ] {
            assert_eq!(kinds(src), [kind], "{src}");
        }
    }

    #[test]
    fn double_dash_is_an_edge_only_between_nodes() {
        assert_eq!(kinds("(a)--(b)").len(), 8);
        assert_eq!(kinds("(a) --> (b)").len(), 8);
        assert_eq!(kinds("RETURN 1 -- note"), [RETURN_KW, INT_LITERAL]);
        assert_eq!(
            kinds("RETURN (1) -- note"),
            [RETURN_KW, L_PAREN, INT_LITERAL, R_PAREN]
        );
    }

    #[test]
    fn compound_punctuation() {
        for (src, kind) in [
            ("<>", NEQ),
            ("!=", BANG_EQ),
            ("<=", LE),
            (">=", GE),
            ("->", ARROW_R),
            ("<-", ARROW_L),
            ("::", DOUBLE_COLON),
            ("..", DOT_DOT),
            ("=~", REGEX_EQ),
            ("=>", FAT_ARROW),
            ("||", CONCAT),
            ("|+|", MULTISET_ALT),
        ] {
            assert_eq!(kinds(src), [kind], "{src}");
        }
    }

    #[test]
    fn unicode_names_and_unknown_bytes() {
        assert_eq!(kinds("größe 名前"), [IDENT, IDENT]);
        assert_eq!(kinds("§"), [ERROR]);
    }

    proptest! {
        #[test]
        fn tokens_tile_the_input(src in "(?s).*") {
            let mut at = TextSize::new(0);
            for token in lex(&src).tokens {
                prop_assert_eq!(token.range.start(), at);
                prop_assert!(!token.range.is_empty());
                at = token.range.end();
            }
            prop_assert_eq!(usize::from(at), src.len());
        }
    }
}
