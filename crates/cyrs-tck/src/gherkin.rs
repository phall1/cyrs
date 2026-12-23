//! Reader for the part of Gherkin that the openCypher TCK uses.

use std::path::{Path, PathBuf};

/// One query of the TCK and what must become of it.
#[derive(Debug, Clone)]
pub struct Case {
    /// Feature file and scenario, unique per scenario outline row.
    pub id: String,
    /// The query.
    pub query: String,
    /// What the TCK says about it.
    pub expected: Expected,
    /// Procedures it may call.
    pub procedures: Vec<Procedure>,
}

/// The verdict of the TCK on a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expected {
    /// It runs.
    Valid,
    /// It fails when it runs; analysis may find that out sooner.
    FailsAtRuntime,
    /// It must be rejected before it runs, for this reason.
    Invalid(String),
}

/// A procedure that a scenario may call.
#[derive(Debug, Clone)]
pub struct Procedure {
    /// `test.my.proc(in :: INTEGER?) :: (out :: STRING?)`
    pub signature: String,
    /// Arguments and results: a header, then the rows.
    pub table: Table,
}

/// Cells by row.
pub type Table = Vec<Vec<String>>;

/// Queries that run one after the other on one graph.
#[derive(Debug, Clone, Default)]
pub struct Scenario {
    /// Feature file and scenario, unique per scenario outline row.
    pub id: String,
    /// Name of the graph to start with, if not empty.
    pub graph: Option<String>,
    /// Names and values of parameters.
    pub parameters: Table,
    /// Procedures it may call.
    pub procedures: Vec<Procedure>,
    /// The queries.
    pub steps: Vec<Step>,
}

/// A query of a [`Scenario`].
#[derive(Debug, Clone)]
pub struct Step {
    /// The query.
    pub query: String,
    /// What the TCK says about it.
    pub expected: Expected,
    /// The result, if stated: a header, then the rows.
    pub result: Option<Table>,
    /// Whether the rows come in this order.
    pub in_order: bool,
    /// Whether lists may be in another order.
    pub any_list_order: bool,
    /// Changes to the graph, if stated: `+nodes`, `2`.
    pub side_effects: Option<Table>,
}

/// Every query below `root`, in a stable order.
///
/// # Errors
/// If a file cannot be read.
pub fn load(root: &Path) -> std::io::Result<Vec<Case>> {
    let mut cases = Vec::new();
    for scenario in scenarios(root)? {
        let several = scenario.steps.len() > 1;
        for (i, step) in scenario.steps.into_iter().enumerate() {
            let part = if several {
                format!(".{}", i + 1)
            } else {
                String::new()
            };
            cases.push(Case {
                id: format!("{}{part}", scenario.id),
                query: step.query,
                expected: step.expected,
                procedures: scenario.procedures.clone(),
            });
        }
    }
    Ok(cases)
}

/// Every scenario below `root`, in a stable order.
///
/// # Errors
/// If a file cannot be read.
pub fn scenarios(root: &Path) -> std::io::Result<Vec<Scenario>> {
    let mut files = Vec::new();
    collect(root, &mut files)?;
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let name = file.strip_prefix(root).unwrap_or(&file).with_extension("");
        let text = std::fs::read_to_string(&file)?;
        // With the same name on every system.
        let name: Vec<_> = name.iter().map(|part| part.to_string_lossy()).collect();
        outlines(&name.join("/"), &text, &mut out);
    }
    Ok(out)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "feature") {
            out.push(path);
        }
    }
    Ok(())
}

/// Splits a file into scenarios, one per row of examples.
fn outlines(file: &str, text: &str, out: &mut Vec<Scenario>) {
    let mut parts = text.split("\n  Scenario");
    let background = parts.next().and_then(|t| t.split_once("Background:"));
    let background = background.map_or("", |(_, steps)| steps);
    for part in parts {
        let (title, body) = part.split_once('\n').unwrap_or((part, ""));
        let body = format!("{background}\n{body}");
        let number = title.split_once('[').and_then(|(_, t)| t.split_once(']'));
        let id = format!("{file}[{}]", number.map_or(title.trim(), |(n, _)| n));
        let Some((body, examples)) = body.split_once("Examples:") else {
            out.push(scenario(id, &body));
            continue;
        };
        let rows: Table = examples.lines().filter_map(cells).collect();
        let Some((header, rows)) = rows.split_first() else {
            continue;
        };
        for (r, row) in rows.iter().enumerate() {
            let mut filled = body.to_owned();
            for (name, value) in header.iter().zip(row) {
                filled = filled.replace(&format!("<{name}>"), value);
            }
            out.push(scenario(format!("{id}#{}", r + 1), &filled));
        }
    }
}

fn scenario(id: String, body: &str) -> Scenario {
    let mut out = Scenario {
        id,
        ..Scenario::default()
    };
    let mut block: Option<Vec<&str>> = None;
    // Where the rows of a table go.
    let mut table = Table::new();
    let mut heading = "";
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed == "\"\"\"" {
            match block.take() {
                Some(lines) => out.steps.push(Step {
                    query: lines.join("\n"),
                    expected: Expected::Valid,
                    result: None,
                    in_order: false,
                    any_list_order: false,
                    side_effects: None,
                }),
                None => block = Some(Vec::new()),
            }
        } else if let Some(lines) = &mut block {
            lines.push(line);
        } else if let Some(row) = cells(line) {
            table.push(row);
        } else if !trimmed.is_empty() && !trimmed.starts_with('#') {
            step(&mut out, heading, std::mem::take(&mut table));
            heading = trimmed;
        }
    }
    step(&mut out, heading, table);
    out
}

/// Takes in a step that is not a query.
fn step(out: &mut Scenario, heading: &str, table: Table) {
    if let Some((_, signature)) = heading.split_once("there exists a procedure ") {
        let signature = signature.trim_end_matches(':').trim_end().to_owned();
        out.procedures.push(Procedure { signature, table });
    } else if heading.contains("parameters are") {
        out.parameters = table;
    } else if let Some(graph) = heading.strip_prefix("Given the ") {
        out.graph = Some(graph.trim_end_matches(" graph").to_owned());
    } else if let Some(last) = out.steps.last_mut() {
        outcome(last, heading, table);
    }
}

/// Takes in what the TCK says about a query.
fn outcome(last: &mut Step, heading: &str, table: Table) {
    if let Some((_, error)) = heading.split_once("raised at compile time: ") {
        last.expected = Expected::Invalid(error.to_owned());
    } else if heading.contains("raised at") {
        last.expected = Expected::FailsAtRuntime;
    } else if heading.contains("the result should be") {
        last.in_order = heading.contains("in order");
        last.any_list_order = heading.contains("ignoring element order");
        last.result = Some(table);
    } else if heading.contains("side effects") {
        last.side_effects = Some(table);
    }
}

/// The cells of a row, in which `\|`, `\n` and `\\` are escapes.
fn cells(line: &str) -> Option<Vec<String>> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut chars = line.trim().strip_prefix('|')?.chars();
    while let Some(c) = chars.next() {
        match c {
            '|' => cells.push(std::mem::take(&mut cell).trim().to_owned()),
            '\\' => match chars.next() {
                Some('n') => cell.push('\n'),
                Some(c @ ('|' | '\\')) => cell.push(c),
                other => {
                    cell.push('\\');
                    cell.extend(other);
                }
            },
            c => cell.push(c),
        }
    }
    Some(cells)
}
