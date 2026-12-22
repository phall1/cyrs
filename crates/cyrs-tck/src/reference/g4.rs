//! Reader for the subset of ANTLR 4 syntax the vendored grammar uses.

use std::collections::BTreeSet;

/// Right-hand side of a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// Reference to another rule or token, or the built-in `EOF`.
    Ref(String),
    /// Quoted literal (lexer rules only).
    Literal(String),
    /// `[...]` or `~[...]` character class, or `.` as an empty negated set.
    Class {
        /// `~` prefix.
        negated: bool,
        /// Body between the brackets, escapes undecoded.
        body: String,
    },
    /// Concatenation.
    Seq(Vec<Expr>),
    /// `|`.
    Alt(Vec<Expr>),
    /// `?`.
    Opt(Box<Expr>),
    /// `*`; `lazy` for `*?`.
    Star(Box<Expr>, bool),
    /// `+`.
    Plus(Box<Expr>),
}

/// One rule of the grammar.
#[derive(Debug, Clone)]
pub struct Rule {
    /// Rule name.
    pub name: String,
    /// `fragment` lexer rule.
    pub fragment: bool,
    /// Whether literals match case-insensitively.
    pub ignore_case: bool,
    /// `-> channel(HIDDEN)`.
    pub hidden: bool,
    /// 1-based line of the rule header.
    pub line_start: usize,
    /// 1-based line of the closing `;`.
    pub line_end: usize,
    /// Body.
    pub body: Expr,
}

impl Rule {
    /// Parser rules start with a lowercase letter.
    #[must_use]
    pub fn is_parser(&self) -> bool {
        self.name.starts_with(|c: char| c.is_ascii_lowercase())
    }

    /// Number of top-level alternatives.
    #[must_use]
    pub fn alternatives(&self) -> usize {
        match &self.body {
            Expr::Alt(alts) => alts.len(),
            _ => 1,
        }
    }

    /// Names referenced from the body.
    #[must_use]
    pub fn refs(&self) -> BTreeSet<&str> {
        fn walk<'a>(e: &'a Expr, out: &mut BTreeSet<&'a str>) {
            match e {
                Expr::Ref(n) => {
                    out.insert(n);
                }
                Expr::Seq(v) | Expr::Alt(v) => v.iter().for_each(|e| walk(e, out)),
                Expr::Opt(e) | Expr::Star(e, _) | Expr::Plus(e) => walk(e, out),
                Expr::Literal(_) | Expr::Class { .. } => {}
            }
        }
        let mut out = BTreeSet::new();
        walk(&self.body, &mut out);
        out
    }
}

/// A parsed grammar, rules in source order.
#[derive(Debug, Clone, Default)]
pub struct Grammar {
    /// All rules.
    pub rules: Vec<Rule>,
}

impl Grammar {
    /// Look a rule up by name.
    #[must_use]
    pub fn rule(&self, name: &str) -> Option<&Rule> {
        self.rules.iter().find(|r| r.name == name)
    }

    /// Parse `.g4` source.
    ///
    /// # Errors
    ///
    /// Returns a message with a line number on unsupported syntax.
    pub fn parse(src: &str) -> Result<Self, String> {
        let toks = tokenize(src)?;
        let mut p = Reader { toks, pos: 0 };
        let mut rules = Vec::new();
        let mut grammar_ignore_case = false;
        while let Some(tok) = p.peek().cloned() {
            match tok {
                Tok::Ident(w) if w == "grammar" => while p.next() != Some(Tok::Punct(';')) {},
                Tok::Ident(w) if w == "options" => {
                    grammar_ignore_case = p.options()?;
                }
                _ => rules.push(p.rule(grammar_ignore_case)?),
            }
        }
        Ok(Self { rules })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Ident(String),
    Quoted(String),
    Class(String),
    Label,
    Arrow,
    Punct(char),
}

fn tokenize(src: &str) -> Result<Vec<(Tok, usize)>, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line) = (0, 1);
    while let Some(&c) = chars.get(i) {
        let start = i;
        let next = chars.get(i + 1).copied();
        match c {
            _ if c.is_whitespace() => i += 1,
            '/' if next == Some('/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            _ if c.is_alphanumeric() || c == '_' => {
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                out.push((Tok::Ident(chars[start..i].iter().collect()), line));
            }
            '\'' | '[' => {
                let close = if c == '[' { ']' } else { '\'' };
                i += 1;
                while chars.get(i).is_some_and(|&c| c != close) {
                    i += 1 + usize::from(chars[i] == '\\');
                }
                let body: String = chars
                    .get(start + 1..i)
                    .ok_or_else(|| format!("line {line}: unterminated {c}"))?
                    .iter()
                    .collect();
                i += 1;
                out.push((
                    if c == '[' {
                        Tok::Class(body)
                    } else {
                        Tok::Quoted(unescape(&body))
                    },
                    line,
                ));
            }
            // `#altLabel`
            '#' => {
                i += 1;
                while i < chars.len() && chars[i].is_alphanumeric() {
                    i += 1;
                }
                out.push((Tok::Label, line));
            }
            '-' if next == Some('>') => {
                i += 2;
                out.push((Tok::Arrow, line));
            }
            _ => {
                i += 1;
                out.push((Tok::Punct(c), line));
            }
        }
        line += chars[start..i.min(chars.len())]
            .iter()
            .filter(|&&c| c == '\n')
            .count();
    }
    Ok(out)
}

/// Decode ANTLR escapes in a literal or class body.
pub(crate) fn unescape(body: &str) -> String {
    let mut out = String::new();
    let mut it = body.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('f') => out.push('\u{c}'),
            Some('b') => out.push('\u{8}'),
            Some('u') => {
                let hex: String = it.by_ref().take(4).collect();
                let code = u32::from_str_radix(&hex, 16).unwrap_or(0xFFFD);
                out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

struct Reader {
    toks: Vec<(Tok, usize)>,
    pos: usize,
}

impl Reader {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|(t, _)| t)
    }

    fn next(&mut self) -> Option<Tok> {
        let tok = self.peek().cloned();
        self.pos += 1;
        tok
    }

    fn line(&self) -> usize {
        self.toks
            .get(self.pos)
            .or(self.toks.last())
            .map_or(0, |(_, l)| *l)
    }

    fn eat(&mut self, c: char) -> bool {
        let hit = self.peek() == Some(&Tok::Punct(c));
        self.pos += usize::from(hit);
        hit
    }

    fn expect(&mut self, c: char) -> Result<(), String> {
        if self.eat(c) {
            return Ok(());
        }
        Err(format!(
            "line {}: expected `{c}`, found {:?}",
            self.line(),
            self.peek()
        ))
    }

    /// `options { caseInsensitive = true; }` — returns the flag.
    fn options(&mut self) -> Result<bool, String> {
        self.next();
        self.expect('{')?;
        let mut on = false;
        while !self.eat('}') {
            on |= self.next() == Some(Tok::Ident("true".into()));
        }
        Ok(on)
    }

    fn rule(&mut self, mut ignore_case: bool) -> Result<Rule, String> {
        let line_start = self.line();
        let mut name = self.ident()?;
        let fragment = name == "fragment";
        if fragment {
            name = self.ident()?;
        }
        if self.peek() == Some(&Tok::Ident("options".into())) {
            ignore_case = self.options()?;
        }
        self.expect(':')?;
        let body = self.alternatives()?;
        let hidden = self.peek() == Some(&Tok::Arrow);
        while hidden && self.peek() != Some(&Tok::Punct(';')) {
            self.next();
        }
        let line_end = self.line();
        self.expect(';')?;
        Ok(Rule {
            name,
            fragment,
            ignore_case,
            hidden,
            line_start,
            line_end,
            body,
        })
    }

    fn ident(&mut self) -> Result<String, String> {
        let line = self.line();
        match self.next() {
            Some(Tok::Ident(s)) => Ok(s),
            other => Err(format!("line {line}: expected a name, found {other:?}")),
        }
    }

    fn alternatives(&mut self) -> Result<Expr, String> {
        let mut alts = vec![self.sequence()?];
        while self.eat('|') {
            alts.push(self.sequence()?);
        }
        Ok(if alts.len() == 1 {
            alts.remove(0)
        } else {
            Expr::Alt(alts)
        })
    }

    fn sequence(&mut self) -> Result<Expr, String> {
        let mut items = Vec::new();
        loop {
            match self.peek() {
                Some(Tok::Label) => {
                    self.next();
                }
                None | Some(Tok::Arrow | Tok::Punct('|' | ')' | ';')) => break,
                // `label = (...)` names a sub-expression.
                Some(Tok::Ident(_))
                    if matches!(self.toks.get(self.pos + 1), Some((Tok::Punct('='), _))) =>
                {
                    self.pos += 2;
                }
                _ => {
                    let atom = self.atom()?;
                    items.push(self.suffix(atom));
                }
            }
        }
        Ok(if items.len() == 1 {
            items.remove(0)
        } else {
            Expr::Seq(items)
        })
    }

    fn suffix(&mut self, atom: Expr) -> Expr {
        let atom = Box::new(atom);
        if self.eat('?') {
            Expr::Opt(atom)
        } else if self.eat('*') {
            let lazy = self.eat('?');
            Expr::Star(atom, lazy)
        } else if self.eat('+') {
            Expr::Plus(atom)
        } else {
            *atom
        }
    }

    fn atom(&mut self) -> Result<Expr, String> {
        let line = self.line();
        match self.next() {
            Some(Tok::Ident(n)) => Ok(Expr::Ref(n)),
            Some(Tok::Quoted(s)) => Ok(Expr::Literal(s)),
            Some(Tok::Class(body)) => Ok(Expr::Class {
                negated: false,
                body,
            }),
            Some(Tok::Punct('.')) => Ok(Expr::Class {
                negated: true,
                body: String::new(),
            }),
            Some(Tok::Punct('~')) => match self.next() {
                Some(Tok::Class(body)) => Ok(Expr::Class {
                    negated: true,
                    body,
                }),
                other => Err(format!("line {line}: unsupported `~` operand {other:?}")),
            },
            Some(Tok::Punct('(')) => {
                let inner = self.alternatives()?;
                self.expect(')')?;
                Ok(inner)
            }
            other => Err(format!("line {line}: unexpected {other:?}")),
        }
    }
}
