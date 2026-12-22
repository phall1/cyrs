//! Executable reference model of ISO/IEC 39075:2024 (spec 0005 §5).
//!
//! The vendored `GQL.g4` is data, not documentation: this module reads it
//! and derives everything the conformance suite needs from it.
//!
//! - [`g4`] parses the ANTLR grammar into rules.
//! - [`lexer`] interprets the lexer rules (longest match, first rule wins).
//! - [`earley`] recognises a token stream and reports which grammar rules a
//!   parse used, so coverage is computed rather than claimed.
//! - [`generate`] derives sentences that reach every alternative of every
//!   rule in every parent context.
//!
//! No JVM and no ANTLR runtime are involved, and nothing here ships: the
//! crate is `publish = false`.

pub mod earley;
pub mod g4;
pub mod generate;
pub mod lexer;

use std::collections::BTreeSet;

/// The vendored reference grammar.
pub const GQL_G4: &str = include_str!("../../tck/opengql-grammar/GQL.g4");

/// Start rule of the reference grammar.
pub const START_RULE: &str = "gqlProgram";

/// A loaded reference grammar: lexer plus recogniser.
#[derive(Debug)]
pub struct Reference {
    /// Parsed `.g4` rules.
    pub grammar: g4::Grammar,
    lexer: lexer::Lexer,
    /// Plain BNF form used for recognition and generation.
    pub bnf: earley::Bnf,
}

impl Reference {
    /// Load the vendored GQL grammar.
    ///
    /// # Panics
    ///
    /// Panics if the vendored grammar is malformed, which is a repository
    /// bug rather than a runtime condition.
    #[must_use]
    pub fn gql() -> Self {
        let grammar = g4::Grammar::parse(GQL_G4).expect("vendored GQL.g4 parses");
        let lexer = lexer::Lexer::new(&grammar);
        let bnf = earley::Bnf::new(&grammar, START_RULE);
        Self {
            grammar,
            lexer,
            bnf,
        }
    }

    /// Whether the reference grammar accepts `src`.
    #[must_use]
    pub fn accepts(&self, src: &str) -> bool {
        self.lexer
            .tokenize(src)
            .is_some_and(|toks| self.bnf.recognise(&toks).accepted())
    }

    /// Parser rules used by the parses of `src`, or `None` when the
    /// reference grammar rejects it.
    #[must_use]
    pub fn rules_used(&self, src: &str) -> Option<BTreeSet<&str>> {
        let toks = self.lexer.tokenize(src)?;
        let chart = self.bnf.recognise(&toks);
        chart.accepted().then(|| chart.rules_used())
    }

    /// Token names of `src`, or `None` if it contains an unknown lexeme.
    #[must_use]
    pub fn tokenize(&self, src: &str) -> Option<Vec<String>> {
        self.lexer.tokenize(src)
    }
}
