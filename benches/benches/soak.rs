//! Fails if a long session keeps growing (spec 0001 §11.6). Runs for
//! `CY_SOAK_HOURS`, or else a minute.
//!
//! After the first quarter all caches are full. From then on the memory in
//! use may vary, but not end up more than 10% higher.

use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant};

use cyrs_agent::Session;
use cyrs_benches::file;
use cyrs_db::{Database, DialectMode};

fn main() {
    let hours = std::env::var("CY_SOAK_HOURS").map_or(1.0 / 60.0, |hours| {
        hours.parse().expect("CY_SOAK_HOURS is a number")
    });
    let total = Duration::from_secs_f64(hours * 3600.0);
    let start = Instant::now();
    let mut db = Database::new();
    let mut session = Session::new();
    let text = file(100);
    let mut samples = Vec::new();
    let mut n = 0_u64;
    while start.elapsed() < total {
        // An editor that opens, edits and closes files.
        let path = format!("{n}.cyp");
        let id = db.open_file(Path::new(&path), text.clone(), DialectMode::GqlAligned);
        for edit in 0..10 {
            db.update_file(id, format!("{text}RETURN {n}{edit}"))
                .expect("open");
            black_box(db.all_diagnostics(id).expect("open"));
            black_box(db.plan_of(id).expect("open").ok());
        }
        db.remove_file(id).expect("open");
        // An agent with ever new questions.
        black_box(session.respond(&format!(
            r#"{{"op": "check", "text": "RETURN {n} AS x{n}"}}"#
        )));
        n += 1;
        if start.elapsed() >= total * (samples.len() as u32 + 1) / 100 {
            let memory = memory_stats::memory_stats().expect("supported here");
            samples.push(memory.physical_mem as f64 / f64::from(1 << 20));
        }
    }
    let highest = |samples: &[f64]| samples.iter().copied().fold(0.0, f64::max);
    let before = highest(&samples[samples.len() / 4..samples.len() / 2]);
    let after = highest(&samples[samples.len() * 3 / 4..]);
    println!("{n} files in {hours:.2} h: {before:.1} MiB in use, then {after:.1} MiB");
    if after > before * 1.1 {
        eprintln!("it keeps growing");
        std::process::exit(1);
    }
}
