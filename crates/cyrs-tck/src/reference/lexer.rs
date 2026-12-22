//! Interpreter for the lexer half of the reference grammar.
//!
//! ANTLR semantics: the longest match wins, and the first rule wins a tie.
//! Rules that are a single literal (every keyword and punctuation mark) go
//! through a table; the rest are matched structurally.

use std::collections::{BTreeSet, HashMap};

use super::g4::{Expr, Grammar, unescape};

#[derive(Debug)]
struct LexRule {
    name: String,
    ignore_case: bool,
    fragment: bool,
    hidden: bool,
    body: Expr,
}

/// Compiled reference lexer.
#[derive(Debug)]
pub struct Lexer {
    rules: Vec<LexRule>,
    by_name: HashMap<String, usize>,
    /// Uppercased literal to rule index.
    literals: HashMap<String, usize>,
    /// Non-literal, non-fragment rules.
    structural: Vec<usize>,
    longest_punct: usize,
}

impl Lexer {
    /// Build from a parsed grammar.
    #[must_use]
    pub fn new(grammar: &Grammar) -> Self {
        let rules: Vec<LexRule> = grammar
            .rules
            .iter()
            .filter(|r| !r.is_parser())
            .map(|r| LexRule {
                name: r.name.clone(),
                ignore_case: r.ignore_case,
                fragment: r.fragment,
                hidden: r.hidden,
                body: r.body.clone(),
            })
            .collect();
        let by_name = rules
            .iter()
            .enumerate()
            .map(|(i, r)| (r.name.clone(), i))
            .collect();
        let mut literals = HashMap::new();
        let mut structural = Vec::new();
        let mut longest_punct = 0;
        for (i, r) in rules.iter().enumerate().filter(|(_, r)| !r.fragment) {
            if let Expr::Literal(text) = &r.body {
                if !is_word(text) {
                    longest_punct = longest_punct.max(text.chars().count());
                }
                literals.entry(text.to_uppercase()).or_insert(i);
            } else {
                structural.push(i);
            }
        }
        Self {
            rules,
            by_name,
            literals,
            structural,
            longest_punct,
        }
    }

    /// Token names with hidden-channel tokens removed; `None` on a lexeme no
    /// rule matches.
    #[must_use]
    pub fn tokenize(&self, src: &str) -> Option<Vec<String>> {
        let chars: Vec<char> = src.chars().collect();
        let mut pos = 0;
        let mut out = Vec::new();
        while pos < chars.len() {
            let (end, rule) = self.longest_match(&chars, pos)?;
            if !self.rules[rule].hidden {
                out.push(self.rules[rule].name.clone());
            }
            pos = end;
        }
        Some(out)
    }

    fn longest_match(&self, chars: &[char], pos: usize) -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize)> = None;
        let mut offer = |end: usize, rule: usize| {
            let better = best.is_none_or(|(e, r)| end > e || (end == e && rule < r));
            if end > pos && better {
                best = Some((end, rule));
            }
        };
        if let Some((end, rule)) = self.literal_at(chars, pos) {
            offer(end, rule);
        }
        for &i in &self.structural {
            let ends = self.ends(&self.rules[i].body, self.rules[i].ignore_case, chars, pos);
            if let Some(&end) = ends.last() {
                offer(end, i);
            }
        }
        best
    }

    fn literal_at(&self, chars: &[char], pos: usize) -> Option<(usize, usize)> {
        let word = chars[pos..]
            .iter()
            .take_while(|c| c.is_alphanumeric() || **c == '_')
            .count();
        if word > 0 {
            let text: String = chars[pos..pos + word].iter().collect();
            return self
                .literals
                .get(&text.to_uppercase())
                .map(|&r| (pos + word, r));
        }
        (1..=self.longest_punct.min(chars.len() - pos))
            .rev()
            .find_map(|n| {
                let text: String = chars[pos..pos + n].iter().collect();
                self.literals.get(&text).map(|&r| (pos + n, r))
            })
    }

    /// Every position a match of `e` starting at `pos` can end at.
    fn ends(&self, e: &Expr, ci: bool, chars: &[char], pos: usize) -> BTreeSet<usize> {
        match e {
            Expr::Literal(text) => {
                let hit = text.chars().enumerate().all(|(i, want)| {
                    chars
                        .get(pos + i)
                        .is_some_and(|&got| same_char(got, want, ci))
                });
                hit.then(|| pos + text.chars().count())
                    .into_iter()
                    .collect()
            }
            Expr::Class { negated, body } => chars
                .get(pos)
                .filter(|&&c| class_contains(body, c, ci) != *negated)
                .map(|_| pos + 1)
                .into_iter()
                .collect(),
            Expr::Ref(name) => {
                let rule = &self.rules[self.by_name[name]];
                self.ends(&rule.body, rule.ignore_case, chars, pos)
            }
            Expr::Seq(items) => items.iter().fold(BTreeSet::from([pos]), |starts, item| {
                starts
                    .iter()
                    .flat_map(|&s| self.ends(item, ci, chars, s))
                    .collect()
            }),
            Expr::Alt(alts) => alts
                .iter()
                .flat_map(|a| self.ends(a, ci, chars, pos))
                .collect(),
            Expr::Opt(inner) => {
                let mut out = self.ends(inner, ci, chars, pos);
                out.insert(pos);
                out
            }
            Expr::Star(inner, lazy) => {
                if *lazy {
                    // `.*?` only appears in `/* ... */`; stop at the first close.
                    let close = (pos..chars.len())
                        .find(|&i| chars[i] == '*' && chars.get(i + 1) == Some(&'/'));
                    return close.into_iter().collect();
                }
                self.repeat(inner, ci, chars, BTreeSet::from([pos]))
            }
            Expr::Plus(inner) => {
                let first = self.ends(inner, ci, chars, pos);
                self.repeat(inner, ci, chars, first)
            }
        }
    }

    fn repeat(
        &self,
        inner: &Expr,
        ci: bool,
        chars: &[char],
        mut out: BTreeSet<usize>,
    ) -> BTreeSet<usize> {
        let mut frontier: Vec<usize> = out.iter().copied().collect();
        while let Some(s) = frontier.pop() {
            for end in self.ends(inner, ci, chars, s) {
                if out.insert(end) {
                    frontier.push(end);
                }
            }
        }
        out
    }
}

fn is_word(text: &str) -> bool {
    text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn same_char(got: char, want: char, ci: bool) -> bool {
    got == want || (ci && got.eq_ignore_ascii_case(&want))
}

fn class_contains(body: &str, c: char, ci: bool) -> bool {
    match body {
        r"\p{ID_Start}" => c.is_alphabetic(),
        r"\p{ID_Continue}" => c.is_alphanumeric() || c == '_',
        r"\p{Pc}" => matches!(c, '_' | '\u{203f}' | '\u{2040}' | '\u{2054}'),
        r"\p{Sc}" => c == '$',
        _ => {
            let set: Vec<char> = unescape(body).chars().collect();
            if let [lo, '-', hi, rest @ ..] = set.as_slice() {
                let one = |lo: char, hi: char| {
                    (lo..=hi).contains(&c) || (ci && (lo..=hi).contains(&c.to_ascii_lowercase()))
                };
                return one(*lo, *hi) || matches!(rest, [lo, '-', hi] if one(*lo, *hi));
            }
            set.contains(&c)
        }
    }
}
