//! Fails if any layer takes more than linear time in the size of a query,
//! whatever the query is made of. A budget in milliseconds would depend on the
//! machine; the ratio between two sizes does not.

use std::time::{Duration, Instant};

use cyrs_hir::DialectMode;

/// Four times the input may take this many times as long. Linear is 4, and
/// quadratic 16; the rest is for caches and noise.
const LIMIT: f64 = 8.0;

/// Queries of about `n` parts.
fn shapes(n: usize) -> Vec<(&'static str, String)> {
    let chain = |start: &str, part: &str| format!("{start}{}", part.repeat(n));
    vec![
        ("statements", cyrs_benches::file(n)),
        (
            "clauses",
            "MATCH (a)-->(b) WHERE a.x = b.x ".repeat(n) + "RETURN 1",
        ),
        (
            "with",
            chain("WITH 1 AS x", " WITH x, 2 AS y") + " RETURN x",
        ),
        (
            "variables",
            (0..n).map(|i| format!("MATCH (v{i}) ")).collect::<String>() + "RETURN v0",
        ),
        (
            "star",
            (0..n).map(|i| format!("MATCH (v{i}) ")).collect::<String>() + "RETURN *",
        ),
        ("union", chain("RETURN 1 AS x", " UNION RETURN 1 AS x")),
        ("next", chain("RETURN 1 AS x", " NEXT RETURN x")),
        ("steps", chain("MATCH (a)", "-->()") + " RETURN a"),
        ("labels", chain("MATCH (a)", ", (:A|B&!C)") + " RETURN a"),
        ("list", chain("RETURN [1", ", 1") + "]"),
        (
            "map",
            (0..n)
                .map(|i| format!("k{i}: 1, "))
                .fold("RETURN {".to_owned(), |a, b| a + &b)
                + "z: 1}",
        ),
        (
            "columns",
            (0..n)
                .map(|i| format!("1 AS c{i}, "))
                .fold("RETURN ".to_owned(), |a, b| a + &b)
                + "2 AS z",
        ),
        ("sum", chain("RETURN [1", ", 1 + 2 + 3 + 4") + "]"),
        ("and", chain("RETURN true", " AND true")),
        ("case", chain("RETURN CASE", " WHEN true THEN 1") + " END"),
        ("comments", chain("RETURN 1", " /* c */ // d\n")),
        ("string", format!("RETURN '{}'", "\\n".repeat(n))),
        ("errors", "RETURN x ) ".repeat(n)),
    ]
}

/// The best of several runs, which is the least disturbed.
fn time<T>(work: impl Fn() -> T) -> Duration {
    let run = || {
        let start = Instant::now();
        std::hint::black_box(work());
        start.elapsed()
    };
    (0..7).map(|_| run()).min().expect("7 runs")
}

fn times(text: &str) -> [(&'static str, Duration); 5] {
    let parsed = cyrs_syntax::parse(text);
    assert!(
        parsed.errors().is_empty() || text.contains(" ) "),
        "a shape is invalid"
    );
    let program = cyrs_hir::lower(&parsed, DialectMode::default());
    let options = cyrs_sema::SemaOptions::default();
    [
        ("parse", time(|| cyrs_syntax::parse(text))),
        (
            "lower",
            time(|| cyrs_hir::lower(&parsed, DialectMode::default())),
        ),
        (
            "sema",
            time(|| cyrs_sema::analyse(&parsed, &program, None, &options)),
        ),
        ("plan", time(|| cyrs_plan::plan(&program))),
        ("format", time(|| cyrs_fmt::format(text))),
    ]
}

fn main() {
    let (small, large) = (1_500, 6_000);
    let mut failed = false;
    for ((name, a), (_, b)) in shapes(small).into_iter().zip(shapes(large)) {
        let mut row = format!("{name:<11}");
        for ((layer, a), (_, b)) in times(&a).into_iter().zip(times(&b)) {
            // Too short to say anything about.
            let ratio = b.as_secs_f64() / a.as_secs_f64().max(100e-6);
            let mark = if ratio > LIMIT { "!" } else { " " };
            failed |= ratio > LIMIT;
            row += &format!(
                "  {layer} {:>8.2} ms x{ratio:<4.1}{mark}",
                b.as_secs_f64() * 1e3
            );
        }
        println!("{row}");
    }
    if failed {
        eprintln!("some layer is slower than linear (over x{LIMIT} for 4 times the input)");
        std::process::exit(1);
    }
}
