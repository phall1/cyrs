//! Covering-set generator for the reference grammar.
//!
//! For every production, and for every way of expanding each of its
//! children, build the shortest program that contains it. The result is a
//! finite corpus in which every alternative of every rule appears in every
//! parent context, so "accepts all of it" is a meaningful claim.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use super::Reference;
use super::earley::{Bnf, Sym};

/// One generated program.
#[derive(Debug, Clone)]
pub struct Sentence {
    /// Source text, tokens separated by single spaces.
    pub text: String,
    /// Reference rule whose production the sentence targets.
    pub rule: String,
}

/// Generate the covering corpus, sorted by text and deduplicated.
#[must_use]
pub fn covering_corpus(reference: &Reference) -> Vec<Sentence> {
    let bnf = &reference.bnf;
    let planner = Planner::new(bnf);
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut emit = |symbols: Vec<u32>, rule: &str| {
        out.entry(render(bnf, &symbols))
            .or_insert_with(|| rule.to_owned());
    };
    for (p, production) in bnf.productions.iter().enumerate() {
        let rule = bnf.rule_name(production.lhs);
        let children = &production.rhs;
        emit(
            planner.in_context(production.lhs, planner.expand(children)),
            rule,
        );
        for (k, child) in children.iter().enumerate() {
            let Sym::N(n) = child else { continue };
            for &q in &bnf.by_lhs[*n as usize] {
                let mut body = planner.expand(&children[..k]);
                body.extend(planner.expand(&bnf.productions[q as usize].rhs));
                body.extend(planner.expand(&children[k + 1..]));
                emit(
                    planner.in_context(production.lhs, body),
                    bnf.rule_name(bnf.productions[p].lhs),
                );
            }
        }
    }
    out.into_iter()
        .map(|(text, rule)| Sentence { text, rule })
        .collect()
}

/// Derives sentences by choosing productions at random.
#[derive(Debug)]
pub struct Derivations<'g> {
    planner: Planner<'g>,
}

impl<'g> Derivations<'g> {
    /// Sentences of a grammar.
    #[must_use]
    pub fn new(reference: &'g Reference) -> Self {
        Self {
            planner: Planner::new(&reference.bnf),
        }
    }

    /// The sentence that a series of choices leads to. After the last choice
    /// it ends in the shortest way.
    #[must_use]
    pub fn derive(&self, choices: &[u8]) -> String {
        let bnf = self.planner.bnf;
        let mut choices = choices.iter();
        let mut tokens = Vec::new();
        let mut stack = vec![Sym::N(bnf.start)];
        while let Some(symbol) = stack.pop() {
            let nonterminal = match symbol {
                Sym::T(token) => {
                    tokens.push(token);
                    continue;
                }
                Sym::N(n) => n as usize,
            };
            let ways = &bnf.by_lhs[nonterminal];
            let chosen = match ways.len() {
                1 => ways[0],
                n => match choices.next() {
                    Some(choice) => ways[usize::from(*choice) % n],
                    None => self.planner.best[nonterminal],
                },
            };
            stack.extend(bnf.productions[chosen as usize].rhs.iter().rev());
        }
        render(bnf, &tokens)
    }
}

/// Shortest derivations and shortest embeddings.
#[derive(Debug)]
struct Planner<'g> {
    bnf: &'g Bnf,
    /// Cheapest production per nonterminal.
    best: Vec<u32>,
    /// Shortest way to reach a nonterminal: parent production and position.
    parent: Vec<Option<(u32, usize)>>,
}

impl<'g> Planner<'g> {
    fn new(bnf: &'g Bnf) -> Self {
        let (cost, best) = shortest_yields(bnf);
        let parent = shortest_contexts(bnf, &cost);
        Self { bnf, best, parent }
    }

    /// Minimal terminal string of a symbol sequence.
    fn expand(&self, symbols: &[Sym]) -> Vec<u32> {
        let mut out = Vec::new();
        let mut stack: Vec<Sym> = symbols.iter().rev().copied().collect();
        while let Some(sym) = stack.pop() {
            match sym {
                Sym::T(t) => out.push(t),
                Sym::N(n) => {
                    let p = &self.bnf.productions[self.best[n as usize] as usize];
                    stack.extend(p.rhs.iter().rev());
                }
            }
        }
        out
    }

    /// Wrap `body`, a yield of `nt`, into a full program.
    fn in_context(&self, mut nt: u32, mut body: Vec<u32>) -> Vec<u32> {
        while let Some((p, k)) = self.parent[nt as usize] {
            let production = &self.bnf.productions[p as usize];
            let mut wrapped = self.expand(&production.rhs[..k]);
            wrapped.append(&mut body);
            wrapped.extend(self.expand(&production.rhs[k + 1..]));
            body = wrapped;
            nt = production.lhs;
        }
        body
    }
}

const UNKNOWN: u32 = u32::MAX / 4;

fn shortest_yields(bnf: &Bnf) -> (Vec<u32>, Vec<u32>) {
    let n = bnf.nonterminals.len();
    let (mut cost, mut best) = (vec![UNKNOWN; n], vec![0; n]);
    let mut changed = true;
    while changed {
        changed = false;
        for (i, p) in bnf.productions.iter().enumerate() {
            let total = sequence_cost(&p.rhs, &cost);
            if total < cost[p.lhs as usize] {
                cost[p.lhs as usize] = total;
                best[p.lhs as usize] = u32::try_from(i).expect("grammar fits u32");
                changed = true;
            }
        }
    }
    (cost, best)
}

fn sequence_cost(rhs: &[Sym], cost: &[u32]) -> u32 {
    rhs.iter().fold(0, |sum, s| {
        let c = match s {
            Sym::T(_) => 1,
            Sym::N(n) => cost[*n as usize],
        };
        sum.saturating_add(c).min(UNKNOWN)
    })
}

/// Dijkstra from the start symbol; an edge weighs what its siblings cost.
fn shortest_contexts(bnf: &Bnf, cost: &[u32]) -> Vec<Option<(u32, usize)>> {
    let n = bnf.nonterminals.len();
    let (mut dist, mut parent) = (vec![UNKNOWN; n], vec![None; n]);
    let mut heap = BinaryHeap::from([Reverse((0, bnf.start))]);
    dist[bnf.start as usize] = 0;
    while let Some(Reverse((d, nt))) = heap.pop() {
        if d > dist[nt as usize] {
            continue;
        }
        for &p in &bnf.by_lhs[nt as usize] {
            let rhs = &bnf.productions[p as usize].rhs;
            let total = sequence_cost(rhs, cost);
            for (k, sym) in rhs.iter().enumerate() {
                let Sym::N(child) = *sym else { continue };
                let via = d + total - cost[child as usize];
                if via < dist[child as usize] {
                    dist[child as usize] = via;
                    parent[child as usize] = Some((p, k));
                    heap.push(Reverse((via, child)));
                }
            }
        }
    }
    parent
}

/// Names handed out to successive identifiers, so distinct positions in a
/// sentence stay distinguishable.
const NAMES: [&str; 8] = ["a", "b", "c", "d", "e1", "f", "g", "h"];

fn render(bnf: &Bnf, tokens: &[u32]) -> String {
    let mut names = NAMES.iter().cycle();
    let mut out = String::new();
    for &t in tokens {
        let token = bnf.terminals[t as usize].as_str();
        let text = match token {
            "REGULAR_IDENTIFIER" => names.next().expect("cycle never ends"),
            _ => sample(token),
        };
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(text);
    }
    out
}

/// Representative text for a token.
fn sample(token: &str) -> &str {
    match token {
        "BOOLEAN_LITERAL" => "TRUE",
        "SINGLE_QUOTED_CHARACTER_SEQUENCE" => "'s'",
        "DOUBLE_QUOTED_CHARACTER_SEQUENCE" => "\"q\"",
        "ACCENT_QUOTED_CHARACTER_SEQUENCE" => "`k`",
        "BYTE_STRING_LITERAL" => "X'0A'",
        "UNSIGNED_DECIMAL_IN_SCIENTIFIC_NOTATION_WITH_EXACT_NUMBER_SUFFIX" => "1.5e3M",
        "UNSIGNED_DECIMAL_IN_SCIENTIFIC_NOTATION_WITHOUT_SUFFIX" => "1.5e3",
        "UNSIGNED_DECIMAL_IN_SCIENTIFIC_NOTATION_WITH_APPROXIMATE_NUMBER_SUFFIX" => "1.5e3d",
        "UNSIGNED_DECIMAL_IN_COMMON_NOTATION_WITH_EXACT_NUMBER_SUFFIX" => "1.5M",
        "UNSIGNED_DECIMAL_IN_COMMON_NOTATION_WITHOUT_SUFFIX" => "1.5",
        "UNSIGNED_DECIMAL_IN_COMMON_NOTATION_WITH_APPROXIMATE_NUMBER_SUFFIX" => "1.5f",
        "UNSIGNED_DECIMAL_INTEGER_WITH_EXACT_NUMBER_SUFFIX" => "7M",
        "UNSIGNED_DECIMAL_INTEGER_WITH_APPROXIMATE_NUMBER_SUFFIX" => "7d",
        "UNSIGNED_DECIMAL_INTEGER" => "7",
        "UNSIGNED_HEXADECIMAL_INTEGER" => "0xFF",
        "UNSIGNED_OCTAL_INTEGER" => "0o17",
        "UNSIGNED_BINARY_INTEGER" => "0b11",
        "SUBSTITUTED_PARAMETER_REFERENCE" => "$$ref",
        "GENERAL_PARAMETER_REFERENCE" => "$p",
        "SKIP_RESERVED_WORD" => "SKIP",
        "NULL_KW" => "NULL",
        "LOG_KW" => "LOG",
        "INFINITY_KW" => "INFINITY",
        "IMPLIES" => "IMPLIES",
        other => punctuation(other).unwrap_or(other),
    }
}

fn punctuation(token: &str) -> Option<&'static str> {
    Some(match token {
        "MULTISET_ALTERNATION_OPERATOR" => "|+|",
        "BRACKET_RIGHT_ARROW" => "]->",
        "BRACKET_TILDE_RIGHT_ARROW" => "]~>",
        "CONCATENATION_OPERATOR" => "||",
        "DOUBLE_COLON" => "::",
        "DOUBLE_PERIOD" => "..",
        "GREATER_THAN_OR_EQUALS_OPERATOR" => ">=",
        "LEFT_ARROW" => "<-",
        "LEFT_ARROW_TILDE" => "<~",
        "LEFT_ARROW_BRACKET" => "<-[",
        "LEFT_ARROW_TILDE_BRACKET" => "<~[",
        "LEFT_MINUS_RIGHT" => "<->",
        "LEFT_MINUS_SLASH" => "<-/",
        "LEFT_TILDE_SLASH" => "<~/",
        "LESS_THAN_OR_EQUALS_OPERATOR" => "<=",
        "MINUS_LEFT_BRACKET" => "-[",
        "MINUS_SLASH" => "-/",
        "NOT_EQUALS_OPERATOR" => "<>",
        "RIGHT_ARROW" => "->",
        "RIGHT_BRACKET_MINUS" => "]-",
        "RIGHT_BRACKET_TILDE" => "]~",
        "RIGHT_DOUBLE_ARROW" => "=>",
        "SLASH_MINUS" => "/-",
        "SLASH_MINUS_RIGHT" => "/->",
        "SLASH_TILDE" => "/~",
        "SLASH_TILDE_RIGHT" => "/~>",
        "TILDE_LEFT_BRACKET" => "~[",
        "TILDE_RIGHT_ARROW" => "~>",
        "TILDE_SLASH" => "~/",
        "AMPERSAND" => "&",
        "ASTERISK" => "*",
        "COLON" => ":",
        "COMMA" => ",",
        "EQUALS_OPERATOR" => "=",
        "EXCLAMATION_MARK" => "!",
        "RIGHT_ANGLE_BRACKET" => ">",
        "LEFT_BRACE" => "{",
        "LEFT_BRACKET" => "[",
        "LEFT_PAREN" => "(",
        "LEFT_ANGLE_BRACKET" => "<",
        "MINUS_SIGN" => "-",
        "PERCENT" => "%",
        "PERIOD" => ".",
        "PLUS_SIGN" => "+",
        "QUESTION_MARK" => "?",
        "RIGHT_BRACE" => "}",
        "RIGHT_BRACKET" => "]",
        "RIGHT_PAREN" => ")",
        "SOLIDUS" => "/",
        "TILDE" => "~",
        "VERTICAL_BAR" => "|",
        _ => return None,
    })
}
