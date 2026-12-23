//! The `salsa` inputs and queries behind [`Database`](crate::Database).

// `salsa` generates undocumented public items.
#![allow(missing_docs, unreachable_pub)]

use std::sync::Arc;

use cyrs_hir::Program;
use cyrs_plan::{Plan, PlanError};
use cyrs_schema::SchemaProvider;
use cyrs_sema::{Analysis, SemaOptions};
use cyrs_syntax::Parse;

#[salsa::db]
#[derive(Clone, Default)]
pub struct Storage {
    storage: salsa::Storage<Self>,
}

#[salsa::db]
impl salsa::Database for Storage {}

#[salsa::input]
pub struct Source {
    #[returns(clone)]
    pub text: Arc<str>,
    #[returns(clone)]
    pub options: Arc<SemaOptions>,
}

#[salsa::input]
pub struct Workspace {
    #[returns(clone)]
    pub schema: Option<Arc<dyn SchemaProvider>>,
}

// A result is recomputed when it has fallen out of the cache, so the capacity
// bounds memory and never correctness.

#[salsa::tracked(no_eq, lru = 256, returns(clone))]
pub fn parse(db: &dyn salsa::Database, source: Source) -> Arc<Parse> {
    Arc::new(cyrs_syntax::parse(&source.text(db)))
}

#[salsa::tracked(no_eq, lru = 256, returns(clone))]
pub fn program(db: &dyn salsa::Database, source: Source) -> Arc<Program> {
    Arc::new(cyrs_hir::lower(
        &parse(db, source),
        source.options(db).dialect,
    ))
}

#[salsa::tracked(no_eq, lru = 256, returns(clone))]
pub fn plan(db: &dyn salsa::Database, source: Source) -> Result<Arc<Plan>, PlanError> {
    cyrs_plan::plan(&program(db, source)).map(Arc::new)
}

#[salsa::tracked(no_eq, lru = 256, returns(clone))]
pub fn analysis(db: &dyn salsa::Database, source: Source, workspace: Workspace) -> Arc<Analysis> {
    let mut analysis = cyrs_sema::analyse(
        &parse(db, source),
        &program(db, source),
        workspace.schema(db).as_deref(),
        &source.options(db),
    );
    if let Err(error) = plan(db, source) {
        analysis.no_plan(error.span, error.message);
    }
    Arc::new(analysis)
}
