//! Answers the requests on standard input, one a line, on standard output. See
//! the library for what they are.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};

fn main() -> io::Result<()> {
    let mut session = cyrs_agent::Session::new();
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        writeln!(out, "{}", session.respond(&line))?;
        out.flush()?;
        if session.is_shut_down() {
            break;
        }
    }
    Ok(())
}
