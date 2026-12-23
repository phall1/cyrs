//! `cyrs-hir`: the resolved, desugared form of a Cypher or GQL file
//! (spec 0001 §6).
//!
//! [`lower`] turns a parsed file into a [`Program`]. It resolves every name,
//! records what is visible where, and removes syntactic sugar, so that later
//! passes see one way to say each thing: `UNWIND` is [`ClauseKind::For`],
//! `SELECT … FROM … WHERE` is a sequence of clauses, `a < b < c` is a
//! conjunction, and `<-[:A]-` and `<-/A/-` are the same edge.
//!
//! Lowering never fails. What cannot be represented becomes
//! [`ExprKind::Error`] with an entry in [`Program::errors`].
//!
//! ```
//! let parse = cyrs_syntax::parse("MATCH (n:Person) RETURN n.name AS name");
//! let program = cyrs_hir::lower(&parse, Default::default());
//! assert!(program.errors.is_empty());
//! let query = program.queries().next().unwrap();
//! assert_eq!(query.columns()[0].name, "name");
//! ```

#![forbid(unsafe_code)]

mod cst;
mod lower;
mod model;
mod types;
pub mod visit;

pub use cst::{is_name, name_text, param_text};
pub use lower::expr::is_aggregate;
pub use lower::lower;
pub use model::*;
pub use types::*;

pub use cyrs_syntax::{TextRange, TextSize};
