//! Incremental analysis of a set of Cypher and GQL files (spec 0001 §11).
//!
//! [`Database`] holds sources and answers questions about them, recomputing
//! only what an edit invalidated:
//!
//! ```text
//! source ── parse_cst ── program ─┬─ analysis ── all_diagnostics
//!                      schema ────┘
//!                         program ── plan_of
//! ```
//!
//! ```
//! use std::path::Path;
//! use cyrs_db::{Database, DialectMode};
//!
//! let mut db = Database::new();
//! let file = db.open_file(Path::new("q.cypher"), "MATCH (n) RETURN m".into(), DialectMode::default());
//! assert_eq!(db.all_diagnostics(file)?[0].message, "unresolved variable `m`");
//!
//! db.update_file(file, "MATCH (n) RETURN n".into())?;
//! assert!(db.all_diagnostics(file)?.is_empty());
//! println!("{}", db.plan_of(file)?.expect("a valid query has a plan"));
//! # Ok::<(), cyrs_db::UnknownFileId>(())
//! ```
//!
//! [`Database::snapshot`] gives a read-only view for another thread. Writing
//! to the database cancels queries that still run on a snapshot.
//!
//! `salsa` is an implementation detail: no crate above this one sees it.

#![forbid(unsafe_code)]

mod queries;

use std::fmt;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cyrs_diag::Diagnostic;
use cyrs_hir::Program;
use cyrs_plan::{Plan, PlanError};
use cyrs_schema::SchemaProvider;
use cyrs_syntax::{Parse, TextEdit};
use indexmap::IndexMap;
use salsa::Setter as _;

pub use cyrs_sema::{Analysis, DialectMode, SemaOptions, Type};

use queries::{Source, Storage, Workspace};

/// Names a file of one [`Database`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileId(pub u32);

impl fmt::Display for FileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FileId({})", self.0)
    }
}

/// The file was never opened, or has been removed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UnknownFileId(pub FileId);

impl fmt::Display for UnknownFileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown FileId: {}", self.0)
    }
}

impl std::error::Error for UnknownFileId {}

#[derive(Clone)]
struct FileRecord {
    source: Source,
    path: Arc<Path>,
}

/// A read-only view of a [`Database`] that can move to another thread.
#[derive(Clone)]
pub struct DatabaseSnapshot {
    storage: Storage,
    workspace: Workspace,
    files: Arc<IndexMap<FileId, FileRecord>>,
}

impl fmt::Debug for DatabaseSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = f.debug_struct("Database");
        out.field("num_files", &self.files.len())
            .finish_non_exhaustive()
    }
}

/// Every method fails with [`UnknownFileId`] for a file that is not open.
#[allow(clippy::missing_errors_doc)]
impl DatabaseSnapshot {
    fn record(&self, id: FileId) -> Result<&FileRecord, UnknownFileId> {
        self.files.get(&id).ok_or(UnknownFileId(id))
    }

    fn source(&self, id: FileId) -> Result<Source, UnknownFileId> {
        Ok(self.record(id)?.source)
    }

    /// The syntax tree and syntax errors.
    pub fn parse_cst(&self, id: FileId) -> Result<Arc<Parse>, UnknownFileId> {
        Ok(queries::parse(&self.storage, self.source(id)?))
    }

    /// The resolved program.
    pub fn program(&self, id: FileId) -> Result<Arc<Program>, UnknownFileId> {
        Ok(queries::program(&self.storage, self.source(id)?))
    }

    /// Diagnostics and types.
    pub fn analysis(&self, id: FileId) -> Result<Arc<Analysis>, UnknownFileId> {
        let source = self.source(id)?;
        Ok(queries::analysis(&self.storage, source, self.workspace))
    }

    /// Everything wrong with the file, in source order.
    pub fn all_diagnostics(&self, id: FileId) -> Result<Diagnostics, UnknownFileId> {
        self.analysis(id).map(Diagnostics)
    }

    /// The logical plan, or why there is none. A file without errors has one.
    pub fn plan_of(&self, id: FileId) -> Result<Result<Arc<Plan>, PlanError>, UnknownFileId> {
        Ok(queries::plan(&self.storage, self.source(id)?))
    }

    /// The source text.
    pub fn source_of(&self, id: FileId) -> Result<Arc<str>, UnknownFileId> {
        Ok(self.source(id)?.text(&self.storage))
    }

    /// The path the file was opened with.
    pub fn path_of(&self, id: FileId) -> Result<&Path, UnknownFileId> {
        self.record(id).map(|record| &*record.path)
    }

    /// Every file, in the order they were opened.
    pub fn file_ids(&self) -> impl Iterator<Item = FileId> + '_ {
        self.files.keys().copied()
    }

    /// The schema that files are checked against.
    #[must_use]
    pub fn schema(&self) -> Option<Arc<dyn SchemaProvider>> {
        self.workspace.schema(&self.storage)
    }
}

/// The diagnostics of one file; a cheap handle to a shared list.
#[derive(Debug, Clone)]
pub struct Diagnostics(Arc<Analysis>);

impl Deref for Diagnostics {
    type Target = [Diagnostic];

    fn deref(&self) -> &[Diagnostic] {
        &self.0.diagnostics
    }
}

/// Sources, a schema, and everything derived from them.
///
/// Dereferences to [`DatabaseSnapshot`] for reading.
pub struct Database {
    view: DatabaseSnapshot,
    /// Inputs of removed files. `salsa` never frees an input, so an editor
    /// that opens and closes files all day would otherwise grow without bound.
    free: Vec<Source>,
    next_id: u32,
}

impl Deref for Database {
    type Target = DatabaseSnapshot;

    fn deref(&self) -> &DatabaseSnapshot {
        &self.view
    }
}

impl fmt::Debug for Database {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.view.fmt(f)
    }
}

impl Default for Database {
    fn default() -> Self {
        Self::new()
    }
}

impl Database {
    /// An empty database without a schema.
    #[must_use]
    pub fn new() -> Self {
        let storage = Storage::default();
        let workspace = Workspace::new(&storage, None);
        Database {
            view: DatabaseSnapshot {
                storage,
                workspace,
                files: Arc::default(),
            },
            free: Vec::new(),
            next_id: 0,
        }
    }

    /// Adds a file.
    pub fn open_file(&mut self, path: &Path, source: String, dialect: DialectMode) -> FileId {
        let options = SemaOptions {
            dialect,
            ..SemaOptions::default()
        };
        let storage = &mut self.view.storage;
        let source = match self.free.pop() {
            Some(input) => {
                input.set_text(storage).to(source.into());
                input.set_options(storage).to(Arc::new(options));
                input
            }
            None => Source::new(storage, source.into(), Arc::new(options)),
        };
        let id = FileId(self.next_id);
        self.next_id += 1;
        let path = PathBuf::from(path).into();
        Arc::make_mut(&mut self.view.files).insert(id, FileRecord { source, path });
        id
    }

    /// Replaces the text of a file.
    ///
    /// # Errors
    /// If `id` is not open.
    pub fn update_file(&mut self, id: FileId, new_source: String) -> Result<(), UnknownFileId> {
        let source = self.source(id)?;
        source
            .set_text(&mut self.view.storage)
            .to(new_source.into());
        Ok(())
    }

    /// Applies one edit to a file.
    ///
    /// # Errors
    /// If `id` is not open.
    pub fn edit_file(&mut self, id: FileId, edit: &TextEdit) -> Result<(), UnknownFileId> {
        let text = edit.apply(&self.source_of(id)?);
        self.update_file(id, text)
    }

    /// Replaces the options a file is checked with.
    ///
    /// # Errors
    /// If `id` is not open.
    pub fn set_options(&mut self, id: FileId, options: SemaOptions) -> Result<(), UnknownFileId> {
        let source = self.source(id)?;
        source
            .set_options(&mut self.view.storage)
            .to(Arc::new(options));
        Ok(())
    }

    /// Forgets a file. Its id is not used again.
    ///
    /// # Errors
    /// If `id` is not open.
    pub fn remove_file(&mut self, id: FileId) -> Result<(), UnknownFileId> {
        let files = Arc::make_mut(&mut self.view.files);
        let record = files.shift_remove(&id).ok_or(UnknownFileId(id))?;
        record.source.set_text(&mut self.view.storage).to("".into());
        self.free.push(record.source);
        Ok(())
    }

    /// Replaces the schema that files are checked against.
    pub fn set_schema(&mut self, schema: Option<Arc<dyn SchemaProvider>>) {
        let workspace = self.view.workspace;
        workspace.set_schema(&mut self.view.storage).to(schema);
    }

    /// A read-only view of the current state for another thread.
    #[must_use]
    pub fn snapshot(&self) -> DatabaseSnapshot {
        self.view.clone()
    }
}

const _: fn() = || {
    fn send<T: Send>() {}
    fn send_sync<T: Send + Sync>() {}
    send::<Database>();
    send::<DatabaseSnapshot>();
    send_sync::<Diagnostics>();
};

#[cfg(test)]
mod tests {
    use super::*;
    use cyrs_schema::InMemorySchema;

    fn open(source: &str) -> (Database, FileId) {
        let mut db = Database::new();
        let id = db.open_file(Path::new("a.cypher"), source.into(), DialectMode::default());
        (db, id)
    }

    fn messages(db: &Database, id: FileId) -> Vec<String> {
        let found = db.all_diagnostics(id).unwrap();
        found.iter().map(|d| d.message.to_string()).collect()
    }

    #[test]
    fn results_are_shared_until_the_text_changes() {
        let (mut db, id) = open("MATCH (n) RETURN n");
        let first = db.program(id).unwrap();
        assert!(Arc::ptr_eq(&first, &db.program(id).unwrap()));
        db.update_file(id, "RETURN 1".into()).unwrap();
        assert!(!Arc::ptr_eq(&first, &db.program(id).unwrap()));
        assert_eq!(db.parse_cst(id).unwrap().syntax().to_string(), "RETURN 1");
    }

    #[test]
    fn a_schema_change_rechecks_but_does_not_reparse() {
        let (mut db, id) = open("MATCH (n:Ghost) RETURN n");
        let parse = db.parse_cst(id).unwrap();
        assert!(messages(&db, id).is_empty());
        let schema = InMemorySchema::builder()
            .add_label("Person".into(), Vec::new())
            .build()
            .unwrap();
        db.set_schema(Some(Arc::new(schema)));
        assert_eq!(messages(&db, id), ["unknown label `:Ghost`"]);
        assert!(Arc::ptr_eq(&parse, &db.parse_cst(id).unwrap()));
        db.set_schema(None);
        assert!(messages(&db, id).is_empty());
    }

    #[test]
    fn options_apply_per_file() {
        let (mut db, a) = open("RETURN 1 NEXT RETURN 2 AS x");
        assert!(messages(&db, a).is_empty());
        let b = db.open_file(
            Path::new("b.cypher"),
            "RETURN 1 NEXT RETURN 2 AS x".into(),
            DialectMode::OpenCypherV9,
        );
        assert_eq!(messages(&db, b).len(), 1);
        let hints = vec![("p".into(), Type::String)];
        db.update_file(a, "RETURN $p - 1".into()).unwrap();
        assert!(messages(&db, a).is_empty());
        let options = SemaOptions {
            parameter_hints: hints,
            ..SemaOptions::default()
        };
        db.set_options(a, options).unwrap();
        assert_eq!(messages(&db, a).len(), 1);
    }

    #[test]
    fn removed_files_are_unknown_and_their_input_is_reused() {
        let (mut db, a) = open("RETURN 1");
        let input = db.record(a).unwrap().source;
        db.remove_file(a).unwrap();
        assert_eq!(db.source_of(a), Err(UnknownFileId(a)));
        assert_eq!(db.remove_file(a), Err(UnknownFileId(a)));
        let b = db.open_file(Path::new("b"), "RETURN 2".into(), DialectMode::default());
        assert_ne!(a, b);
        assert!(input == db.record(b).unwrap().source);
        assert_eq!(&*db.source_of(b).unwrap(), "RETURN 2");
    }

    #[test]
    fn a_snapshot_reads_from_another_thread() {
        let (db, id) = open("RETURN 1 AS x");
        let snapshot = db.snapshot();
        let read = move || snapshot.plan_of(id).unwrap().unwrap().to_string();
        let plan = std::thread::spawn(read).join().unwrap();
        assert_eq!(plan, db.plan_of(id).unwrap().unwrap().to_string());
    }

    #[test]
    fn no_plan_means_a_diagnostic() {
        for source in [
            "MATCH (n",
            "RETURN x",
            "MATCH (a)-[e WHERE e.x > b.y]->*(b) RETURN a",
        ] {
            let (db, id) = open(source);
            assert!(db.plan_of(id).unwrap().is_err(), "{source}");
            assert!(!messages(&db, id).is_empty(), "{source}");
        }
    }

    #[test]
    fn syntax_and_semantic_errors_come_in_source_order() {
        let (db, id) = open("RETURN x, 1 +");
        let found = db.all_diagnostics(id).unwrap();
        let starts = found.iter().map(|d| d.primary.range.start());
        assert!(found.len() >= 2 && starts.is_sorted(), "{found:#?}");
    }
}
