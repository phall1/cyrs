//! Grammar rules (spec 0001 §4.2-4.4).
//!
//! One grammar covers openCypher v9 and ISO/IEC 39075:2024. Where the two
//! disagree about meaning, the parser builds a tree that keeps both
//! readings open and name resolution or a dialect gate settles it.
//!
//! - [`program`]: programs, sessions, transactions, procedures, blocks.
//! - [`catalog`]: catalog statements and object references.
//! - [`clause`]: query and data-modifying clauses.
//! - [`pattern`]: graph patterns.
//! - [`expression`] and [`types`]: values and value types.

// Rules name dozens of token kinds each.
#![allow(clippy::enum_glob_use)]

pub(crate) mod catalog;
pub(crate) mod clause;
pub(crate) mod expression;
pub(crate) mod pattern;
pub(crate) mod program;
pub(crate) mod types;

pub(crate) use program::source_file;
