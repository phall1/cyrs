//! What each layer costs, for an ordinary query, a big file and an editor.

use std::hint::black_box;
use std::path::Path;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use cyrs_agent::Session;
use cyrs_benches::{QUERY, file, position};
use cyrs_db::{Database, DialectMode};
use cyrs_lang_services as services;
use cyrs_syntax::{TextEdit, TextSize, parse};

fn layers(c: &mut Criterion, name: &str, text: &str) {
    let mut group = c.benchmark_group(name);
    let parsed = parse(text);
    let program = cyrs_hir::lower(&parsed, DialectMode::default());
    group.bench_function("parse", |b| b.iter(|| parse(black_box(text))));
    group.bench_function("lower", |b| {
        b.iter(|| cyrs_hir::lower(black_box(&parsed), DialectMode::default()))
    });
    group.bench_function("sema", |b| {
        let options = cyrs_sema::SemaOptions::default();
        b.iter(|| cyrs_sema::analyse(&parsed, black_box(&program), None, &options));
    });
    group.bench_function("plan", |b| b.iter(|| cyrs_plan::plan(black_box(&program))));
    group.bench_function("format", |b| b.iter(|| cyrs_fmt::format(black_box(text))));
}

fn query(c: &mut Criterion) {
    layers(c, "query", QUERY);
}

fn big_file(c: &mut Criterion) {
    layers(c, "file_10k", &file(10_000));
}

/// One key pressed in a file of 1,000 lines.
fn editor(c: &mut Criterion) {
    let text = file(1_000);
    let mut db = Database::new();
    let id = db.open_file(Path::new("a.cyp"), text.clone(), DialectMode::GqlAligned);
    let (mut n, mut length) = (0, text.len());
    c.bench_function("editor/edit_and_check", |b| {
        b.iter(|| {
            let at = u32::try_from(position(n, length)).expect("small");
            db.edit_file(id, &TextEdit::insert(TextSize::new(at), " "))
                .expect("open");
            (n, length) = (n + 1, length + 1);
            db.all_diagnostics(id)
        });
    });
    let id = db.open_file(
        Path::new("b.cyp"),
        text.clone() + "MATCH (n) RETURN ",
        DialectMode::GqlAligned,
    );
    let end = TextSize::of(text.as_str()) + TextSize::from(17);
    c.bench_function("editor/complete", |b| {
        b.iter(|| services::complete(&db, id, end))
    });
}

/// `cypher check` of a project.
fn project(c: &mut Criterion) {
    let text = file(50);
    c.bench_function("project/check_100_files", |b| {
        b.iter(|| {
            let mut db = Database::new();
            for n in 0..100 {
                let path = format!("{n}.cyp");
                let id = db.open_file(Path::new(&path), text.clone(), DialectMode::GqlAligned);
                black_box(db.all_diagnostics(id)).expect("open");
            }
        });
    });
}

/// A different query each time, with the JSON around it.
fn agent(c: &mut Criterion) {
    let mut session = Session::new();
    let mut n = 0;
    c.bench_function("agent/check", |b| {
        b.iter(|| {
            n += 1;
            let text = format!("MATCH (n:Person) WHERE n.age > {n} RETURN n.name");
            session.respond(&format!(r#"{{"op": "check", "text": "{text}"}}"#))
        });
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default().measurement_time(Duration::from_secs(3)).sample_size(50);
    targets = query, big_file, editor, project, agent
}
criterion_main!(benches);
