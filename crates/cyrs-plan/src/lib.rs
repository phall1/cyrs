//! `cyrs-plan`: the logical plan of a Cypher or GQL program (spec 0001 §12).
//!
//! A plan is a graph of operators on rows. It is logical: no cost model, no
//! physical operators, no statistics. This crate says what each operator
//! means; an executor decides how to run it.
//!
//! ```
//! let parse = cyrs_syntax::parse("MATCH (n:Person) RETURN n.name");
//! let program = cyrs_hir::lower(&parse, Default::default());
//! let plan = cyrs_plan::plan(&program).unwrap();
//! assert_eq!(
//!     plan.to_string(),
//!     "NodeScan n :Person\nProject n.name AS `n.name`\nReturn `n.name`\n",
//! );
//! ```
//!
//! # Rows and variables
//!
//! A row maps variables to values. Each operator reads the rows of its
//! `input` and, unless its description says otherwise, keeps their variables
//! and adds its own. Variables are numbered across the whole plan and never
//! reused, so no operator hides another's variable.
//!
//! # Order and effects
//!
//! Operators that change the graph sit among the others in source order. An
//! operator runs after its input has run to completion, as far as anyone can
//! observe: a `MATCH` after a `CREATE` sees the new nodes, one before it does
//! not. An operator that is the input of two others runs once.
//!
//! # Nested plans
//!
//! Some operators and expressions hold a `body`: the last operator of
//! another chain, which begins with [`Op::Argument`]. It runs once per outer
//! row, and `Argument` is that row, so it can use the outer variables.
//!
//! # Honesty
//!
//! [`plan`] represents everything a program says or returns a
//! [`PlanError`]; it never drops a construct (spec 0005 §3).

#![forbid(unsafe_code)]

mod lower;
mod pretty;

pub use cyrs_hir::{
    BinaryOp, Catalog, CatalogObject, CatalogPath, Count, Degree, Direction, GraphTypeSource,
    LabelExpr, ListPredicateKind, Literal, NormalForm, ObjectRef, PathMode, PathRoot, PathSearch,
    Predicate, PropertyKey, RemoveItem, SessionReset, SetItem, SetOp, Temporal, TypeRef, UnaryOp,
    VarId, VarKind,
};
pub use lower::plan;

use cyrs_hir::TextRange;
use smol_str::SmolStr;

/// Version of the JSON form of [`Plan`]. It changes when an existing field
/// or operator changes its name or meaning.
pub const FORMAT_VERSION: u32 = 2;

/// Index into [`Statement::ops`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OpId(pub u32);

/// The plan of a program.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Plan {
    /// [`FORMAT_VERSION`]
    pub version: u32,
    /// Statements in order.
    pub statements: Vec<Statement>,
    /// Every variable, indexed by [`VarId`].
    pub vars: Vec<Var>,
}

/// A variable.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Var {
    /// Name in the source; empty if it has none.
    pub name: SmolStr,
    /// What it holds.
    pub kind: VarKind,
    /// How many of them.
    pub degree: Degree,
}

/// One statement.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Statement {
    /// Operators, each after the ones it uses.
    pub ops: Vec<Op>,
    /// What to run.
    pub action: Action,
    /// Names of the parameters it uses, sorted.
    pub params: Vec<SmolStr>,
}

/// See [`Statement`].
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum Action {
    /// Run an operator and return some of its variables.
    Query {
        /// The last operator.
        root: OpId,
        /// Result columns in order; empty if there is no result.
        columns: Vec<Column>,
    },
    /// `SESSION SET SCHEMA`
    SetSchema(ObjectRef<Expr>),
    /// `SESSION SET GRAPH`
    SetGraph(ObjectRef<Expr>),
    /// `SESSION SET TIME ZONE`
    SetTimeZone(SmolStr),
    /// `SESSION SET … $name = value`
    SetParameter {
        /// Parameter name.
        name: SmolStr,
        /// Keep an existing value.
        if_not_exists: bool,
        /// Its value.
        value: Expr,
    },
    /// `SESSION RESET`
    Reset(SessionReset),
    /// `SESSION CLOSE`
    Close,
    /// `START TRANSACTION`
    StartTransaction {
        /// Whether it may write, if stated.
        write: Option<bool>,
    },
    /// `COMMIT`
    Commit,
    /// `ROLLBACK`
    Rollback,
}

/// A result column.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Column {
    /// Its name.
    pub name: SmolStr,
    /// The variable that holds it.
    pub var: VarId,
}

/// An operator.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(tag = "op", rename_all = "snake_case")
)]
pub enum Op {
    /// The outer row of a nested plan; a single empty row at the top level.
    Argument,
    /// Every combination of an input row and a node.
    NodeScan {
        /// Source of rows.
        input: OpId,
        /// The node.
        var: VarId,
        /// Labels it must have.
        labels: Option<LabelExpr>,
    },
    /// Every edge at a node, with the node at its other end. A self-loop
    /// matches once.
    Expand {
        /// Source of rows.
        input: OpId,
        /// The node to start from.
        from: VarId,
        /// The edge.
        edge: VarId,
        /// The other node.
        to: VarId,
        /// `to` is in the input: only edges that lead there match.
        into: bool,
        /// Which edges, seen from `from`.
        direction: Direction,
        /// Labels the edge must have.
        labels: Option<LabelExpr>,
        /// Labels `to` must have.
        to_labels: Option<LabelExpr>,
    },
    /// A quantified path: run `body` `min` to `max` times in a row, each
    /// time from the node where the last one ended. Every way to do so gives
    /// a row; zero times gives a row where `to` is `from`.
    ///
    /// Without an upper bound this ends only because some
    /// [`Op::DistinctEdges`] or [`Op::SelectPaths`] above it limits what may
    /// repeat.
    Repeat {
        /// Source of rows.
        input: OpId,
        /// The node to start from.
        from: VarId,
        /// The node where the last repetition ended.
        to: VarId,
        /// `to` is in the input: only repetitions that lead there match.
        into: bool,
        /// One repetition.
        body: OpId,
        /// Its first node, given to `body`.
        start: VarId,
        /// Its last node, computed by `body`.
        end: VarId,
        /// At least.
        min: u64,
        /// At most.
        max: Option<u64>,
        /// The path of all repetitions together: the nodes and edges that
        /// `body` goes along, in order.
        path: VarId,
        /// `(inner, outer)`: `outer` is the list of `inner` over the
        /// repetitions, or under `?` its value or null.
        exports: Vec<(VarId, VarId)>,
        /// `outer` is a list even if `max` is one.
        lists: bool,
    },
    /// Path alternatives: the rows of every branch.
    Branch {
        /// Source of rows.
        input: OpId,
        /// Nested plans. A variable only some of them bind is null in the
        /// others.
        branches: Vec<OpId>,
        /// Give each match once even if several branches find it (`|`), not
        /// once per branch (`|+|`). Matches are the same if their paths and
        /// their variables with a name are.
        distinct: bool,
    },
    /// Keep rows where all these edges are different. A list of edges or a
    /// path stands for each edge in it.
    DistinctEdges {
        /// Source of rows.
        input: OpId,
        /// Edges, lists of edges, and paths.
        edges: Vec<VarId>,
    },
    /// Find paths, then select among them. The rows of `body` whose path
    /// satisfies `mode` are partitioned by the first and last node of the
    /// path, and `search` picks from each partition.
    SelectPaths {
        /// Source of rows.
        input: OpId,
        /// Finds the paths.
        body: OpId,
        /// The path, bound by `body`.
        path: VarId,
        /// Which to keep.
        search: PathSearch,
        /// What may repeat within a path.
        mode: PathMode,
    },
    /// Keep rows where the condition is true, not false or null.
    Filter {
        /// Source of rows.
        input: OpId,
        /// The condition.
        predicate: Expr,
    },
    /// Add variables. A value can use the ones before it.
    Extend {
        /// Source of rows.
        input: OpId,
        /// New variables and their values.
        items: Vec<(VarId, Expr)>,
    },
    /// Keep only these variables, besides those of outer rows.
    Project {
        /// Source of rows.
        input: OpId,
        /// Variables and their values, computed from the input.
        items: Vec<(VarId, Expr)>,
    },
    /// Group rows. Only the listed variables remain. Without keys there is
    /// exactly one group, even if there are no rows.
    Aggregate {
        /// Source of rows.
        input: OpId,
        /// Grouping keys. Nulls are equal here.
        keys: Vec<(VarId, Expr)>,
        /// Values computed per group.
        aggregates: Vec<(VarId, Aggregate)>,
    },
    /// Remove duplicate rows. Nulls are equal here.
    Distinct {
        /// Source of rows.
        input: OpId,
    },
    /// Order rows.
    Sort {
        /// Source of rows.
        input: OpId,
        /// Most significant first.
        keys: Vec<SortKey>,
    },
    /// Drop the first rows.
    Skip {
        /// Source of rows.
        input: OpId,
        /// How many; evaluated once.
        count: Expr,
    },
    /// Keep the first rows.
    Limit {
        /// Source of rows.
        input: OpId,
        /// How many; evaluated once.
        count: Expr,
    },
    /// One row per element of a list, or per row of a table, as a record. Null
    /// and what is empty give none.
    Unnest {
        /// Source of rows.
        input: OpId,
        /// The list or table.
        list: Expr,
        /// The element.
        var: VarId,
        /// Its position, counted from the given number.
        index: Option<(u8, VarId)>,
    },
    /// Combine two results (GQL §14.2). Only the listed variables remain.
    SetOp {
        /// The operator whose rows both operands start from.
        input: OpId,
        /// First operand.
        left: OpId,
        /// Second operand.
        right: OpId,
        /// How.
        kind: SetOp,
        /// Output, left and right variable of each column.
        columns: Vec<(VarId, VarId, VarId)>,
    },
    /// Run a nested plan per row and combine the outer row with its rows.
    Apply {
        /// Source of rows.
        input: OpId,
        /// The nested plan.
        body: OpId,
        /// What happens to the outer row.
        mode: ApplyMode,
        /// Variables taken from `body`.
        binds: Vec<VarId>,
    },
    /// Call a procedure per row.
    Call {
        /// Source of rows.
        input: OpId,
        /// Which.
        procedure: CatalogPath,
        /// Arguments; `None` to take them from the parameters.
        args: Option<Vec<Expr>>,
        /// Output columns and their variables; `None` for all of them.
        yields: Option<Vec<(SmolStr, VarId)>>,
        /// Keep the row, with nulls, if there is no output.
        optional: bool,
    },
    /// Operators after this one use another graph.
    UseGraph {
        /// Source of rows.
        input: OpId,
        /// Which.
        graph: ObjectRef<Expr>,
    },
    /// Operators after this one resolve names in another schema.
    UseSchema {
        /// Source of rows.
        input: OpId,
        /// Which.
        schema: ObjectRef<Expr>,
    },
    /// Create nodes and edges per row, in order.
    Create {
        /// Source of rows.
        input: OpId,
        /// What to create.
        elements: Vec<NewElement>,
    },
    /// Per row, run `body`; if it finds nothing, create `elements` instead.
    Merge {
        /// Source of rows.
        input: OpId,
        /// Looks for the pattern.
        body: OpId,
        /// Variables of the pattern.
        binds: Vec<VarId>,
        /// What to create.
        elements: Vec<NewElement>,
        /// Assignments after creating.
        on_create: Vec<SetItem<Expr>>,
        /// Assignments per match.
        on_match: Vec<SetItem<Expr>>,
    },
    /// Assign properties and labels per row, in order. Assigning null
    /// removes a property; a null target is skipped.
    Set {
        /// Source of rows.
        input: OpId,
        /// Assignments.
        items: Vec<SetItem<Expr>>,
    },
    /// Remove properties and labels per row. A null target is skipped.
    Remove {
        /// Source of rows.
        input: OpId,
        /// What to remove.
        items: Vec<RemoveItem<Expr>>,
    },
    /// Delete nodes, edges and paths. Null is skipped. Deleting a node that
    /// still has edges at the end of the statement is an error.
    Delete {
        /// Source of rows.
        input: OpId,
        /// What to delete.
        targets: Vec<Expr>,
        /// First delete the edges of deleted nodes.
        detach: bool,
    },
    /// Change the catalog.
    Catalog {
        /// Source of rows.
        input: OpId,
        /// How.
        command: Catalog<Expr>,
    },
    /// Discard all rows: `FINISH`.
    Finish {
        /// Source of rows.
        input: OpId,
    },
}

/// What [`Op::Apply`] does with the outer row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum ApplyMode {
    /// One output row per row of the body.
    Inner,
    /// The same, but one row with nulls if the body has none.
    Optional,
    /// Exactly one output row; the body only has effects.
    Unit,
}

/// A node or edge to create.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum NewElement {
    /// A node.
    Node {
        /// Its variable.
        var: VarId,
        /// Its labels.
        labels: Vec<SmolStr>,
        /// Its properties; null means absent.
        props: Vec<(SmolStr, Expr)>,
    },
    /// An edge.
    Edge {
        /// Its variable.
        var: VarId,
        /// Its labels: exactly one, unless it comes from `INSERT`.
        labels: Vec<SmolStr>,
        /// Source node, or one end if undirected.
        from: VarId,
        /// Destination node, or the other end.
        to: VarId,
        /// Whether it has a direction.
        directed: bool,
        /// Its properties; null means absent.
        props: Vec<(SmolStr, Expr)>,
    },
}

/// A sort key.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SortKey {
    /// What to sort by.
    pub expr: Expr,
    /// Largest first.
    pub descending: bool,
    /// Nulls before everything else. If the source does not say, null counts
    /// as the largest value.
    pub nulls_first: bool,
}

/// An aggregate function.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Aggregate {
    /// Its name in lower case.
    pub name: SmolStr,
    /// Arguments; empty for `count(*)`. All but `count(*)` ignore nulls.
    pub args: Vec<Expr>,
    /// Ignore repeated values.
    pub distinct: bool,
}

/// An expression.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum Expr {
    /// A constant.
    Literal(Literal),
    /// A variable.
    Var(VarId),
    /// A parameter.
    Param(SmolStr),
    /// The operand of the enclosing [`Expr::Case`].
    CaseOperand,
    /// A property or field; null if absent.
    Prop(Box<Expr>, SmolStr),
    /// A list element by position, from 0 or from the end if negative, or a
    /// property by name; null if absent.
    Index(Box<Expr>, Box<Expr>),
    /// Elements from a position up to but not including another.
    Slice(Box<Expr>, Option<Box<Expr>>, Option<Box<Expr>>),
    /// A list.
    List(Vec<Expr>),
    /// A record; later fields win.
    Map(Vec<Field>),
    /// A path from nodes, edges and paths in order. Consecutive equal nodes
    /// count once.
    Path(Vec<Expr>),
    /// A function.
    Call {
        /// Its name as written, dotted if qualified.
        name: SmolStr,
        /// Arguments.
        args: Vec<Expr>,
        /// `DISTINCT` in front of the arguments.
        distinct: bool,
    },
    /// An aggregate over the elements of a group variable, within one row.
    Aggregate(Box<Aggregate>),
    /// An infix operator.
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    /// A prefix operator.
    Unary(UnaryOp, Box<Expr>),
    /// `operand IS [NOT] …`
    Is {
        /// What to test.
        operand: Box<Expr>,
        /// The test.
        test: Box<Predicate<Expr>>,
        /// Whether to negate it.
        negated: bool,
    },
    /// Conversion.
    Cast(Box<Expr>, TypeRef),
    /// A value declared to have a type; anything else is an error.
    Typed(Box<Expr>, TypeRef),
    /// The result of the first arm whose condition is true.
    Case {
        /// Evaluated once, for [`Expr::CaseOperand`].
        operand: Option<Box<Expr>>,
        /// Conditions and results.
        arms: Vec<(Expr, Expr)>,
        /// If no condition is true; null if missing.
        otherwise: Option<Box<Expr>>,
    },
    /// A list computed from a list.
    ListComprehension {
        /// The element.
        var: VarId,
        /// The list.
        list: Box<Expr>,
        /// Which elements to use.
        filter: Option<Box<Expr>>,
        /// What to collect; the element if missing.
        value: Option<Box<Expr>>,
    },
    /// A condition on the elements of a list, in three-valued logic.
    ListPredicate {
        /// How many elements must satisfy it.
        kind: ListPredicateKind,
        /// The element.
        var: VarId,
        /// The list.
        list: Box<Expr>,
        /// The condition; the element itself if missing.
        filter: Option<Box<Expr>>,
    },
    /// `value` with some variables defined first.
    Let(Vec<(VarId, Expr)>, Box<Expr>),
    /// Whether a nested plan has a row.
    Exists(OpId),
    /// A variable from the only row of a nested plan; null without a row, an
    /// error with several.
    Scalar(OpId, VarId),
    /// The values of an expression over the rows of a nested plan.
    Collect(OpId, Box<Expr>),
    /// The rows of a nested plan as a table.
    TableQuery(OpId, Vec<Column>),
    /// A graph.
    Graph(Box<ObjectRef<Expr>>),
    /// A table.
    Table(Box<ObjectRef<Expr>>),
}

/// A field of [`Expr::Map`].
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum Field {
    /// One field.
    Entry(SmolStr, Expr),
    /// All properties of a value.
    All(Expr),
}

/// Why a program has no plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanError {
    /// Where.
    pub span: TextRange,
    /// Why.
    pub message: &'static str,
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for PlanError {}

impl Statement {
    /// An operator by id.
    ///
    /// # Panics
    /// If the id belongs to another statement.
    #[must_use]
    pub fn op(&self, id: OpId) -> &Op {
        &self.ops[id.0 as usize]
    }

    /// Whether running it can change the graph or the catalog.
    #[must_use]
    pub fn writes(&self) -> bool {
        self.ops.iter().any(|op| {
            matches!(
                op,
                Op::Create { .. }
                    | Op::Merge { .. }
                    | Op::Set { .. }
                    | Op::Remove { .. }
                    | Op::Delete { .. }
                    | Op::Catalog { .. }
            )
        })
    }
}

impl Op {
    /// The operators whose rows it reads, not counting nested plans.
    #[must_use]
    pub fn inputs(&self) -> [Option<OpId>; 2] {
        match self {
            Op::Argument => [None, None],
            Op::SetOp { left, right, .. } => [Some(*left), Some(*right)],
            Op::NodeScan { input, .. }
            | Op::Expand { input, .. }
            | Op::Repeat { input, .. }
            | Op::Branch { input, .. }
            | Op::DistinctEdges { input, .. }
            | Op::SelectPaths { input, .. }
            | Op::Filter { input, .. }
            | Op::Extend { input, .. }
            | Op::Project { input, .. }
            | Op::Aggregate { input, .. }
            | Op::Distinct { input }
            | Op::Sort { input, .. }
            | Op::Skip { input, .. }
            | Op::Limit { input, .. }
            | Op::Unnest { input, .. }
            | Op::Apply { input, .. }
            | Op::Call { input, .. }
            | Op::UseGraph { input, .. }
            | Op::UseSchema { input, .. }
            | Op::Create { input, .. }
            | Op::Merge { input, .. }
            | Op::Set { input, .. }
            | Op::Remove { input, .. }
            | Op::Delete { input, .. }
            | Op::Catalog { input, .. }
            | Op::Finish { input } => [Some(*input), None],
        }
    }

    /// Nested plans it runs directly, not counting those in expressions.
    #[must_use]
    pub fn bodies(&self) -> &[OpId] {
        match self {
            Op::Repeat { body, .. }
            | Op::SelectPaths { body, .. }
            | Op::Apply { body, .. }
            | Op::Merge { body, .. } => std::slice::from_ref(body),
            Op::Branch { branches, .. } => branches,
            _ => &[],
        }
    }
}

macro_rules! expr_children {
    ($name:ident, $iter:ident $(, $m:tt)?) => {
        /// Call `f` on every direct sub-expression. Nested plans are not
        /// entered; their expressions are in [`Statement::ops`].
        pub fn $name(&$($m)? self, f: &mut dyn FnMut(&$($m)? Expr)) {
            match self {
                Expr::Literal(_)
                | Expr::Var(_)
                | Expr::Param(_)
                | Expr::CaseOperand
                | Expr::Exists(_)
                | Expr::Scalar(..)
                | Expr::TableQuery(..) => {}
                Expr::Prop(e, _)
                | Expr::Unary(_, e)
                | Expr::Cast(e, _)
                | Expr::Typed(e, _)
                | Expr::Collect(_, e) => f(e),
                Expr::Index(a, b) | Expr::Binary(_, a, b) => {
                    f(a);
                    f(b);
                }
                Expr::Slice(base, from, to) => {
                    f(base);
                    from.$iter().chain(to).for_each(|e| f(e));
                }
                Expr::List(items) | Expr::Path(items) => items.$iter().for_each(f),
                Expr::Map(fields) => {
                    for field in fields {
                        let (Field::Entry(_, e) | Field::All(e)) = field;
                        f(e);
                    }
                }
                Expr::Call { args, .. } => args.$iter().for_each(f),
                Expr::Aggregate(aggregate) => aggregate.args.$iter().for_each(f),
                Expr::Is { operand, test, .. } => {
                    f(operand);
                    if let Predicate::SourceOf(e) | Predicate::DestinationOf(e) = &$($m)? **test {
                        f(e);
                    }
                }
                Expr::Case {
                    operand,
                    arms,
                    otherwise,
                } => {
                    for e in operand.$iter() {
 f(e);
 }
                    for (condition, value) in arms {
                        f(condition);
                        f(value);
                    }
                    for e in otherwise.$iter() {
 f(e);
 }
                }
                Expr::ListComprehension {
                    list,
                    filter,
                    value,
                    ..
                } => {
                    f(list);
                    for e in filter.$iter().chain(value) {
 f(e);
 }
                }
                Expr::ListPredicate { list, filter, .. } => {
                    f(list);
                    for e in filter.$iter() {
 f(e);
 }
                }
                Expr::Let(items, value) => {
                    for (_, e) in items.$iter() {
 f(e);
 }
                    f(value);
                }
                Expr::Graph(object) | Expr::Table(object) => {
                    if let ObjectRef::Expr(e) = &$($m)? **object {
                        f(e);
                    }
                }
            }
        }
    };
}

impl Expr {
    expr_children!(for_each_child, iter);
    expr_children!(for_each_child_mut, iter_mut, mut);
}
