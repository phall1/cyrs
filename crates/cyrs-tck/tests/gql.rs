//! GQL conformance against the executable reference grammar (spec 0005 §5).
//!
//! The corpus is derived from the vendored `GQL.g4`: every alternative of
//! every parser rule, in every parent context. Nothing here is hand-picked,
//! so a gap cannot hide behind a missing scenario.

use std::collections::{BTreeMap, BTreeSet};

use cyrs_diag::Diagnostic;
use cyrs_fmt::FormatOptions;
use cyrs_hir::{ClauseKind, Expr, ExprKind, Initializer, visit};
use cyrs_sema::DialectMode;
use cyrs_tck::pipeline;
use cyrs_tck::reference::{
    Reference,
    generate::{Derivations, covering_corpus},
};

/// The generator and the recogniser must agree, or neither is evidence.
#[test]
fn reference_accepts_its_own_corpus() {
    let reference = Reference::gql();
    let corpus = covering_corpus(&reference);
    let rejected: Vec<_> = corpus
        .iter()
        .filter(|s| !reference.accepts(&s.text))
        .map(|s| format!("{}: {}", s.rule, s.text))
        .collect();
    println!("corpus: {} sentences", corpus.len());
    assert!(
        rejected.is_empty(),
        "{} rejected, first: {:#?}",
        rejected.len(),
        &rejected[..rejected.len().min(20)]
    );
}

/// Every production parses, and the rest of the pipeline takes the result:
/// a sentence either gets a plan or an error that says why not.
#[test]
fn every_production_is_accepted() {
    let reference = Reference::gql();
    let corpus = covering_corpus(&reference);
    let mut failures: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut planned = 0;
    for s in &corpus {
        let found = pipeline::run(&s.text, DialectMode::GqlAligned, None);
        let is_syntax = |d: &Diagnostic| (d.code as u16) < 1000;
        let unexplained = found.plan.is_none() && found.errors.is_empty();
        if found.errors.iter().any(is_syntax) || unexplained {
            failures.entry(&s.rule).or_default().push(&s.text);
        }
        planned += usize::from(found.plan.is_some());
    }
    let failed: usize = failures.values().map(Vec::len).sum();
    for (rule, texts) in &failures {
        println!("{rule} ({}): {}", texts.len(), texts[0]);
    }
    println!("{} sentences, {planned} with a plan", corpus.len());
    assert_eq!(failed, 0, "of {} sentences", corpus.len());
}

/// Sentences of any shape, not only the shortest: productions nested in each
/// other in ways that nobody would write down.
///
/// In a few millionths of all sentences a variable is called `TABLE`, `GRAPH`
/// or `VALUE` and comes right before a clause that could go on with it, which
/// the parser does. They are not among these.
#[test]
fn random_sentences_are_accepted() {
    let reference = Reference::gql();
    let derivations = Derivations::new(&reference);
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()[3]
    };
    let error = |choices: &[u8], deep: bool| {
        let text = derivations.derive(choices);
        let parse = cyrs_syntax::parse(&text);
        if let Some(error) = parse.errors().first() {
            let at = u32::from(error.offset);
            return Some(format!("{text}\n    {at}: {}", error.message));
        }
        if !deep {
            return None;
        }
        let found = pipeline::run(&text, DialectMode::GqlAligned, None);
        if found.plan.is_none() && found.errors.is_empty() {
            return Some(format!("{text}\n    neither a plan nor an error"));
        }
        pipeline::format_problem(&text, &FormatOptions::default())
    };
    let mut failures = BTreeSet::new();
    for n in 0..200_000 {
        let mut choices: Vec<u8> = (0..n / 7 % 200).map(|_| random()).collect();
        let deep = n % 20 == 0;
        if error(&choices, deep).is_none() {
            continue;
        }
        // Drop every choice that the failure does not need.
        let mut at = 0;
        while at < choices.len() {
            let mut fewer = choices.clone();
            fewer.remove(at);
            match error(&fewer, deep) {
                Some(_) => choices = fewer,
                None => at += 1,
            }
        }
        failures.extend(error(&choices, deep));
    }
    let list: Vec<_> = failures.iter().take(20).map(String::as_str).collect();
    let (count, list) = (failures.len(), list.join("\n"));
    assert_eq!(count, 0, "kinds of sentences rejected, such as:\n{list}");
}

/// The words that must be quoted as names are those of the grammar.
#[test]
fn reserved_words_agree_with_the_grammar() {
    let grammar = include_str!("../tck/opengql-grammar/GQL.g4");
    let words = |text: &'static str| -> BTreeSet<&str> {
        let not_word = |c: char| !c.is_ascii_alphanumeric() && c != '_';
        text.split(not_word).filter(|w| !w.is_empty()).collect()
    };
    let soft = grammar.split_once("\nnonReservedWords").expect("a rule").1;
    let soft = words(soft.split_once(';').expect("its end").0);
    // `WORD: 'WORD';`
    let keywords = grammar.lines().filter_map(|line| {
        let (name, text) = line.split_once(": '")?;
        (text.strip_suffix("';")? == name).then_some(name)
    });
    let (wrong, right): (Vec<_>, Vec<_>) =
        keywords.partition(|word| cyrs_syntax::is_gql_reserved(word) == soft.contains(word));
    assert_eq!(wrong, [""; 0]);
    assert!(right.len() >= 300, "only {} keywords found", right.len());
}

/// What a sentence means, without where it says so.
fn meaning(text: &str) -> String {
    let program = cyrs_hir::lower(&cyrs_syntax::parse(text));
    let errors: Vec<_> = program.errors.iter().map(|error| &error.kind).collect();
    let vars = program.vars.iter().map(|var| (&var.name, var.kind));
    let all = format!(
        "{:?} {errors:?} {:?}",
        program.items,
        vars.collect::<Vec<_>>()
    );
    let mut parts = all.split("span: ");
    let mut out = parts.next().unwrap_or_default().to_owned();
    out.extend(parts.map(|part| part.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.')));
    out
}

/// Two sentences that differ in a word mean different things, except for the
/// synonyms and the words without effect in `synonyms.txt`. Whatever lowering
/// ignores shows up there; `BLESS=1` writes it.
#[test]
fn every_word_matters() {
    let corpus = covering_corpus(&Reference::gql());
    let sentences: BTreeMap<Vec<&str>, String> = corpus
        .iter()
        .map(|s| (s.text.split(' ').collect(), meaning(&s.text)))
        .collect();
    let mut found = BTreeMap::new();
    let mut same_but_for_one: BTreeMap<Vec<&str>, Vec<(&str, &str)>> = BTreeMap::new();
    for (words, meaning) in &sentences {
        for at in 0..words.len() {
            for end in at + 1..=words.len().min(at + 4) {
                let fewer = [&words[..at], &words[end..]].concat();
                if sentences.get(&fewer) == Some(meaning) {
                    let key = format!("({})", words[at..end].join(" "));
                    found.entry(key).or_insert_with(|| words.join(" "));
                }
            }
            let mut hole = words.clone();
            hole[at] = "_";
            let others = same_but_for_one.entry(hole).or_default();
            for (other, _) in others.iter().filter(|(_, m)| m == meaning) {
                let key = format!("{other} = {}", words[at]);
                found.entry(key).or_insert_with(|| words.join(" "));
            }
            others.push((words[at], meaning));
        }
    }
    let lines = found.iter().map(|(key, text)| format!("{key:24} {text}\n"));
    let found: String = lines.collect();
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/synonyms.txt");
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(file, &found).expect("writable");
    }
    let known = std::fs::read_to_string(file).unwrap_or_default();
    let known: BTreeSet<_> = known.lines().collect();
    let new: Vec<_> = found.lines().filter(|line| !known.contains(line)).collect();
    assert!(new.is_empty(), "these mean the same: {new:#?}");
}

/// How often `text`, the debug output of something, mentions an expression.
fn expressions(text: &str) -> usize {
    let starts_word = |at: usize| !text[..at].ends_with(|c: char| c.is_alphanumeric());
    text.match_indices("Expr { kind:")
        .filter(|&(at, _)| starts_word(at))
        .count()
}

/// The walkers skip nothing: what is below an expression or a clause is itself,
/// what they visit, and nested queries, which they leave to the caller.
#[test]
fn walkers_reach_every_expression() {
    fn check(expr: &Expr, text: &str) {
        let nested = match &expr.kind {
            ExprKind::ExistsQuery(q) | ExprKind::ValueQuery(q) => format!("{q:?}"),
            ExprKind::Table(t) => match &**t {
                Initializer::Query(q) => format!("{q:?}"),
                _ => String::new(),
            },
            _ => String::new(),
        };
        let mut reached = 1 + expressions(&nested);
        visit::for_each_child(expr, &mut |child| {
            reached += expressions(&format!("{child:?}"));
            check(child, text);
        });
        assert_eq!(
            reached,
            expressions(&format!("{expr:?}")),
            "{text}\n{expr:#?}"
        );
    }

    for sentence in covering_corpus(&Reference::gql()) {
        let program = cyrs_hir::lower(&cyrs_syntax::parse(&sentence.text));
        let clauses = program
            .queries()
            .flat_map(|query| &query.parts)
            .flat_map(|part| std::iter::once(&part.first).chain(part.rest.iter().map(|(_, q)| q)))
            .flat_map(|query| &query.clauses);
        for clause in clauses {
            if matches!(
                clause.kind,
                ClauseKind::Subquery { .. } | ClauseKind::OptionalBlock(_)
            ) {
                continue;
            }
            let mut reached = 0;
            visit::for_each_clause_expr(clause, &mut |expr| {
                reached += expressions(&format!("{expr:?}"));
                check(expr, &sentence.text);
            });
            let all = expressions(&format!("{clause:?}"));
            assert_eq!(reached, all, "{}\n{clause:#?}", sentence.text);
        }
    }
}
