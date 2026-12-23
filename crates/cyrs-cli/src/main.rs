//! The `cypher` command (spec 0001 §16).
//!
//! It exits with 0 if all is well, 1 if there are errors in the input, 2 if it
//! was called wrongly and 3 if it could not do its work.

#![forbid(unsafe_code)]

mod scip_index;

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::{fs, io};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand, ValueEnum};
use cyrs_db::{Database, DialectMode, FileId};
use cyrs_diag::{Severity, render_text_stderr};
use cyrs_fmt::{FormatError, FormatOptions, format_with};
use cyrs_lang_services as services;
use cyrs_project::ProjectManifest;
use cyrs_schema::{InMemorySchema, file as schema_file};

/// Parses, checks, formats and plans Cypher and GQL queries.
#[derive(Parser)]
#[command(name = "cypher", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    #[command(flatten)]
    against: Against,
}

/// What a query is checked against. A file in a project has the project's
/// dialect and schema unless told otherwise.
#[derive(clap::Args)]
struct Against {
    /// The dialect; by default the project's, or GQL.
    #[arg(long, global = true, value_enum)]
    dialect: Option<Dialect>,
    /// A schema file to use in place of the project's.
    #[arg(long, global = true, value_name = "FILE")]
    schema: Option<PathBuf>,
}

#[derive(ValueEnum, Clone, Copy)]
enum Dialect {
    GqlAligned,
    OpenCypherV9,
}

/// Files are read from standard input if there are none, or `-`. A directory
/// stands for all files of the project it is in.
#[derive(Subcommand)]
enum Command {
    /// Print the syntax tree.
    Parse { file: Option<PathBuf> },
    /// Report what is wrong.
    Check {
        files: Vec<PathBuf>,
        /// Report bad style too.
        #[arg(long)]
        lints: bool,
    },
    /// Format, to standard output unless told otherwise.
    Fmt {
        files: Vec<PathBuf>,
        /// Only say which files are not formatted, and exit with 1 if any.
        #[arg(long, conflicts_with = "in_place")]
        check: bool,
        /// Rewrite the files.
        #[arg(short, long)]
        in_place: bool,
    },
    /// Print the plan as JSON.
    Plan { file: Option<PathBuf> },
    /// Print the plan in words.
    Explain { file: Option<PathBuf> },
    /// Work with schema files (spec 0002).
    #[command(subcommand)]
    Schema(SchemaCommand),
    /// Work with projects (spec 0003).
    #[command(subcommand)]
    Project(ProjectCommand),
    /// Write an index for code search.
    #[command(subcommand)]
    Index(IndexCommand),
}

#[derive(Subcommand)]
enum SchemaCommand {
    /// Load a schema and say what is in it.
    Load { path: PathBuf },
    /// Report what is wrong with a schema.
    Check { path: PathBuf },
    /// Compare two schemas as JSON, and exit with 1 if queries could break.
    Diff { old: PathBuf, new: PathBuf },
}

#[derive(Subcommand)]
enum ProjectCommand {
    /// Load a `cypher-project.toml` and say what is in it.
    Load { path: PathBuf },
}

#[derive(Subcommand)]
enum IndexCommand {
    /// Write a SCIP index of a project's names.
    Scip {
        /// A directory in the project.
        path: PathBuf,
        /// Where to; by default `index.scip` in that directory.
        #[arg(long)]
        output: Option<PathBuf>,
        /// Write to standard output.
        #[arg(long, conflicts_with = "output")]
        stdout: bool,
    },
}

/// Whether the input is free of errors.
type Clean = bool;

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        // Whoever was reading has seen enough, as in `cypher parse q | head`.
        Err(error) if is_broken_pipe(&error) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(3)
        }
    }
}

fn is_broken_pipe(error: &anyhow::Error) -> bool {
    let kind = error.downcast_ref::<io::Error>().map(io::Error::kind);
    kind == Some(io::ErrorKind::BrokenPipe)
}

fn run(cli: Cli) -> Result<Clean> {
    let against = &cli.against;
    match cli.command {
        Command::Parse { file } => {
            let queries = Queries::open(against, file.as_slice())?;
            let parse = queries.db.parse_cst(queries.only().id)?;
            print(format_args!("{:#?}", parse.syntax()))?;
            Ok(parse.errors().is_empty() || queries.check(false)?.is_clean())
        }
        Command::Check { files, lints } => {
            let queries = Queries::open(against, &files)?;
            let found = queries.check(lints)?;
            if files.iter().any(|file| file.is_dir()) {
                let project = queries.project.as_ref().map_or("", |project| &project.name);
                let (files, found) = (queries.files.len(), found.count);
                let files = counted(files, "file");
                let found = counted(found, "diagnostic");
                eprintln!("checked {files} in project '{project}': {found}");
            }
            Ok(found.is_clean())
        }
        Command::Fmt {
            files,
            check,
            in_place,
        } => fmt(&files, check, in_place),
        Command::Plan { file } => plan(against, file.as_slice(), |plan| {
            Ok(serde_json::to_string_pretty(plan)? + "\n")
        }),
        Command::Explain { file } => {
            plan(against, file.as_slice(), |plan| Ok(plan.to_string() + "\n"))
        }
        Command::Schema(command) => schema(&command),
        Command::Project(ProjectCommand::Load { path }) => project_load(&path),
        Command::Index(IndexCommand::Scip {
            path,
            output,
            stdout,
        }) => index_scip(against, path, output, stdout),
    }
}

/// `println!` panics if the reader has gone.
fn print(text: impl std::fmt::Display) -> io::Result<()> {
    write!(io::stdout().lock(), "{text}")
}

fn counted(count: usize, what: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {what}{s}")
}

/// Open files, and the project they are in.
struct Queries {
    db: Database,
    project: Option<ProjectManifest>,
    files: Vec<File>,
}

struct File {
    id: FileId,
    path: PathBuf,
    source: String,
}

/// What was reported.
struct Found {
    count: usize,
    errors: usize,
}

impl Found {
    fn is_clean(&self) -> bool {
        self.errors == 0
    }
}

impl Queries {
    fn open(against: &Against, paths: &[PathBuf]) -> Result<Self> {
        let first = paths.first().filter(|path| *path != Path::new("-"));
        let project = first.map(|path| project_of(path)).transpose()?.flatten();
        let schema = match (&against.schema, &project) {
            (Some(path), _) => Some(load_schema(path)?),
            (None, Some(project)) => project.schema.clone(),
            (None, None) => None,
        };
        let mut db = Database::new();
        if let Some(schema) = schema {
            db.set_schema(Some(Arc::new(schema)));
        }
        let mut files = Vec::new();
        for path in inputs(paths)? {
            let source = read(&path)?;
            let dialect = match against.dialect {
                Some(Dialect::GqlAligned) => DialectMode::GqlAligned,
                Some(Dialect::OpenCypherV9) => DialectMode::OpenCypherV9,
                None => {
                    let path = std::path::absolute(&path)?;
                    services::dialect_of(project.as_ref(), &path, DialectMode::default())
                }
            };
            let id = db.open_file(&path, source.clone(), dialect);
            files.push(File { id, path, source });
        }
        Ok(Self { db, project, files })
    }

    fn only(&self) -> &File {
        self.files.first().expect("no path means standard input")
    }

    /// Reports everything wrong on standard error.
    fn check(&self, lints: bool) -> Result<Found> {
        let mut found = Found {
            count: 0,
            errors: 0,
        };
        for File { id, path, source } in &self.files {
            let project = self.project.as_ref();
            for diagnostic in services::diagnostics(&self.db, *id, project, lints)? {
                found.count += 1;
                found.errors += usize::from(diagnostic.severity == Severity::Error);
                render_text_stderr(&name(path), source, &diagnostic)?;
            }
        }
        Ok(found)
    }
}

fn name(path: &Path) -> String {
    if path == Path::new("-") {
        return "<stdin>".to_owned();
    }
    path.display().to_string()
}

fn read(path: &Path) -> Result<String> {
    if path == Path::new("-") {
        let mut text = String::new();
        io::stdin()
            .read_to_string(&mut text)
            .context("reading standard input")?;
        return Ok(text);
    }
    fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}

/// The files that paths stand for.
fn inputs(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            let project = project_of(path)?;
            let Some(project) = project else {
                bail!(
                    "no cypher-project.toml found at or above {}",
                    path.display()
                );
            };
            files.extend(project.members);
        } else {
            files.push(path.clone());
        }
    }
    if paths.is_empty() {
        files.push("-".into());
    }
    Ok(files)
}

fn project_of(path: &Path) -> Result<Option<ProjectManifest>> {
    let Some(manifest) = cyrs_project::discover(path) else {
        return Ok(None);
    };
    let project = cyrs_project::load_from_toml_path(&manifest)
        .map_err(|error| anyhow!("loading {}: {error}", manifest.display()))?;
    Ok(Some(project))
}

fn load_schema(path: &Path) -> Result<InMemorySchema> {
    // The error says what its source says, so do not make it a context.
    schema_file::load_from_toml_path(path)
        .map_err(|error| anyhow!("loading {}: {error}", path.display()))
}

fn fmt(paths: &[PathBuf], check: bool, in_place: bool) -> Result<Clean> {
    let options = FormatOptions::default();
    let mut clean = true;
    for path in inputs(paths)? {
        let source = read(&path)?;
        let formatted = match format_with(&source, &options) {
            Ok(formatted) => formatted,
            Err(FormatError::Syntax(error)) => {
                eprintln!("{}: {error}", name(&path));
                clean = false;
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if check {
            if formatted != source {
                eprintln!("{}: needs formatting", name(&path));
                clean = false;
            }
        } else if in_place && path != Path::new("-") {
            if formatted != source {
                fs::write(&path, formatted)
                    .with_context(|| format!("writing {}", path.display()))?;
            }
        } else {
            print(formatted)?;
        }
    }
    Ok(clean)
}

fn plan(
    against: &Against,
    file: &[PathBuf],
    show: impl Fn(&cyrs_plan::Plan) -> Result<String>,
) -> Result<Clean> {
    let queries = Queries::open(against, file)?;
    if !queries.check(false)?.is_clean() {
        return Ok(false);
    }
    let File { id, path, .. } = queries.only();
    match queries.db.plan_of(*id)? {
        Ok(plan) => print(show(&plan)?)?,
        Err(error) => {
            eprintln!("{}: {error}", name(path));
            return Ok(false);
        }
    }
    Ok(true)
}

fn schema(command: &SchemaCommand) -> Result<Clean> {
    let path = match command {
        SchemaCommand::Diff { old, new } => {
            let diff = cyrs_schema::diff::diff(&load_schema(old)?, &load_schema(new)?);
            print(serde_json::to_string_pretty(&diff)? + "\n")?;
            return Ok(!diff.has_breaking());
        }
        SchemaCommand::Load { path } | SchemaCommand::Check { path } => path,
    };
    let schema = match load_schema(path) {
        Ok(schema) => schema,
        Err(error) => {
            eprintln!("error: {error:#}");
            return Ok(false);
        }
    };
    let (labels, types) = (schema.label_count(), schema.rel_type_count());
    let parameters = schema.parameter_count();
    let summary = format!("{labels} labels, {types} rel_types, {parameters} parameters");
    if let SchemaCommand::Load { .. } = command {
        print(format_args!("loaded schema: {summary}\n"))?;
        return Ok(true);
    }
    let found = cyrs_schema::lint::lint(&schema);
    for lint in &found {
        eprintln!("{lint}");
    }
    let issues = found.len();
    print(format_args!(
        "checked schema: {summary}; {issues} issue(s)\n"
    ))?;
    let is_error = |lint: &cyrs_schema::lint::SchemaLint| {
        lint.severity == cyrs_schema::lint::LintSeverity::Error
    };
    Ok(!found.iter().any(is_error))
}

fn project_load(path: &Path) -> Result<Clean> {
    let project = match cyrs_project::load_from_toml_path(path) {
        Ok(project) => project,
        Err(error) => {
            eprintln!("error: {error}");
            return Ok(false);
        }
    };
    let mut out = String::new();
    let (name, members) = (&project.name, project.members.len());
    let dialect = project.dialect.default;
    write!(
        out,
        "loaded project '{name}': {members} members, dialect={dialect:?}, "
    )?;
    match &project.schema {
        Some(schema) => write!(out, "schema: {} labels", schema.label_count())?,
        None => write!(out, "schema: none")?,
    }
    writeln!(out, ", lint rules: {}", project.lint_levels.len())?;
    print(out)?;
    Ok(true)
}

fn index_scip(
    against: &Against,
    path: PathBuf,
    output: Option<PathBuf>,
    stdout: bool,
) -> Result<Clean> {
    let output = output.unwrap_or_else(|| path.join("index.scip"));
    let queries = Queries::open(against, &[path])?;
    let index = scip_index::index(&queries)?;
    let bytes = scip_index::encode(&index)?;
    let target = if stdout {
        io::stdout().write_all(&bytes)?;
        "standard output".to_owned()
    } else {
        fs::write(&output, bytes).with_context(|| format!("writing {}", output.display()))?;
        output.display().to_string()
    };
    let documents = counted(index.documents.len(), "document");
    eprintln!("scip: wrote {documents} to {target}");
    Ok(true)
}
