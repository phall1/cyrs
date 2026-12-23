#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub use cyrs_db as db;
pub use cyrs_diag as diag;
pub use cyrs_fmt as fmt;
pub use cyrs_hir as hir;
pub use cyrs_lang_services as services;
pub use cyrs_plan as plan;
pub use cyrs_project as project;
pub use cyrs_schema as schema;
pub use cyrs_sema as sema;
pub use cyrs_syntax as syntax;

mod analyze;

pub use analyze::{Analysis, AnalyzeOptions, analyze};
pub use cyrs_db::{Database, DialectMode, FileId};
pub use cyrs_diag::{DiagCode, Diagnostic, Severity};
pub use cyrs_fmt::format;
pub use cyrs_plan::Plan;
pub use cyrs_schema::SchemaProvider;
pub use cyrs_syntax::parse;

/// The examples in the guides are tested here, where all crates are at hand.
#[cfg(doctest)]
mod guides {
    #[doc = include_str!("../../../docs/integration-depth.md")]
    struct ChoosingALayer;
    #[doc = include_str!("../../../README.md")]
    struct Readme;
}
