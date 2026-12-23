//! The HIR data model.

use cyrs_syntax::{TextRange, TextSize};
use smol_str::SmolStr;

use crate::types::{GraphType, TypeRef};

/// The language a query is written in.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DialectMode {
    /// GQL (ISO/IEC 39075:2024) together with the openCypher syntax it does
    /// not have.
    #[default]
    GqlAligned,
    /// openCypher 9 only.
    OpenCypherV9,
}

/// Index into [`Program::vars`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct VarId(pub u32);

/// The column with this name, looking at position `at` first: columns mostly
/// correspond to others in order, and there may be thousands.
#[must_use]
pub fn column_named<'a>(columns: &'a [Column], name: &str, at: usize) -> Option<&'a Column> {
    let expected = columns.get(at).filter(|c| c.name == name);
    expected.or_else(|| columns.iter().find(|c| c.name == name))
}

/// A lowered source file.
#[derive(Debug, Clone, Default)]
pub struct Program {
    /// Statements in source order.
    pub items: Vec<Item>,
    /// Every variable in the file, including anonymous pattern elements.
    pub vars: Vec<Var>,
    /// Every definition and use of a variable, in source order.
    pub refs: Vec<VarRef>,
    /// What is in scope where; see [`Program::visible_at`].
    pub scopes: Vec<Scope>,
    /// Names in scopes, which share the ones they have in common.
    pub bindings: Vec<Binding>,
    /// Problems found while lowering.
    pub errors: Vec<HirError>,
    /// The source has syntax errors, so parts of it may be missing here.
    pub incomplete: bool,
}

/// A variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Var {
    /// Name as written, unquoted; empty for an anonymous element.
    pub name: SmolStr,
    /// What it is bound to.
    pub kind: VarKind,
    /// How many of them one row holds.
    pub degree: Degree,
    /// Where it was introduced.
    pub def: TextRange,
}

/// What a variable is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum VarKind {
    /// A node.
    Node,
    /// An edge (relationship).
    Edge,
    /// A path.
    Path,
    /// Any other value, or something not known until type inference.
    Value,
    /// A graph.
    Graph,
    /// A binding table.
    Table,
}

/// How many values a variable holds per row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Degree {
    /// Exactly one.
    #[default]
    One,
    /// One or null: bound under `?`.
    Optional,
    /// A GQL group variable: bound under a quantifier, and aggregated
    /// within the row by aggregate functions.
    Group,
    /// A Cypher variable-length relationship: an ordinary list value.
    List,
}

/// An occurrence of a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VarRef {
    /// Where.
    pub span: TextRange,
    /// Which.
    pub var: VarId,
    /// Whether this occurrence introduces it.
    pub is_def: bool,
}

/// Variables visible in a region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    /// The region.
    pub span: TextRange,
    /// The last name to come into scope.
    pub innermost: Option<BindingId>,
}

/// Index into [`Program::bindings`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BindingId(pub u32);

/// A name in scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// The name. It hides the same name further out.
    pub name: SmolStr,
    /// What it stands for.
    pub var: VarId,
    /// The name that came into scope before it.
    pub outer: Option<BindingId>,
}

/// A problem found while lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HirError {
    /// What.
    pub kind: HirErrorKind,
    /// Where.
    pub span: TextRange,
}

/// See [`HirError`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HirErrorKind {
    /// No such variable in scope.
    Unresolved(SmolStr),
    /// A new binding hides a visible one. Only a style concern.
    Shadowed(SmolStr),
    /// `a OR b XOR c`: openCypher groups `b XOR c`, as we do, and GQL `a OR b`.
    /// Not an error.
    OrBeforeXor,
    /// The name is taken and cannot be bound again here.
    AlreadyBound(SmolStr),
    /// The name is bound to another kind of element.
    KindConflict {
        /// The variable.
        name: SmolStr,
        /// How it is bound.
        bound: VarKind,
        /// How it is used here.
        used: VarKind,
    },
    /// One edge variable twice in a match with distinct edges.
    RepeatedEdge(SmolStr),
    /// Two result columns with one name.
    DuplicateColumn(SmolStr),
    /// `WITH <expression>` without `AS`.
    MissingAlias,
    /// An edge type connects a node type that is not in the graph type.
    UnknownNodeType(SmolStr),
    /// `*` with nothing in scope.
    NothingToProject,
    /// Operands of a set operator with different columns.
    ColumnMismatch,
    /// `UNION` and `UNION ALL` in one query.
    MixedUnion,
    /// A clause that cannot appear at this point.
    Misplaced(&'static str),
    /// A query that neither returns nor modifies anything.
    NoResult,
    /// A numeric literal outside the representable range.
    NumberOutOfRange,
    /// An aggregate where rows are not grouped.
    MisplacedAggregate(SmolStr),
    /// An aggregate inside an aggregate.
    NestedAggregate(SmolStr),
    /// A value next to an aggregate that is not a grouping key.
    NotGrouped,
    /// A pattern that cannot be created or merged as written.
    NotCreatable(&'static str),
    /// A row count that is not a constant.
    NotConstant(&'static str),
    /// A negative row count.
    Negative(&'static str),
    /// Something the grammar accepts that has no meaning.
    Invalid(&'static str),
}

impl HirErrorKind {
    /// Whether the program means nothing because of it. Other findings are
    /// for the reader's attention.
    #[must_use]
    pub fn is_error(&self) -> bool {
        !matches!(self, Self::Shadowed(_) | Self::OrBeforeXor)
    }
}

/// A top-level statement.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// What it does.
    pub kind: ItemKind,
    /// Its source range.
    pub span: TextRange,
}

/// See [`Item`].
#[derive(Debug, Clone, PartialEq)]
pub enum ItemKind {
    /// A query, update or catalog statement.
    Query(Box<Query>),
    /// `SESSION …`
    Session(Session),
    /// `START TRANSACTION`, with whether each mode allows writes.
    StartTransaction {
        /// `READ WRITE` is `true`, `READ ONLY` is `false`; `None` if unstated.
        write: Option<bool>,
    },
    /// `COMMIT`
    Commit,
    /// `ROLLBACK`
    Rollback,
}

/// A session command (GQL §7).
#[derive(Debug, Clone, PartialEq)]
pub enum Session {
    /// `SET SCHEMA`
    SetSchema(ObjectRef),
    /// `SET GRAPH`
    SetGraph(ObjectRef),
    /// `SET TIME ZONE`
    SetTimeZone(SmolStr),
    /// `SET [GRAPH | TABLE | VALUE] $name = …`
    SetParameter {
        /// Parameter name without `$`.
        name: SmolStr,
        /// `GRAPH`, `TABLE` or `VALUE`.
        kind: VarKind,
        /// `IF NOT EXISTS`
        if_not_exists: bool,
        /// Declared type.
        ty: Option<TypeRef>,
        /// Its value.
        value: Initializer,
    },
    /// `RESET`
    Reset(SessionReset),
    /// `CLOSE`
    Close,
}

/// What `SESSION RESET` resets.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SessionReset {
    /// Characteristics and parameters.
    All,
    /// All parameters.
    Parameters,
    /// One parameter.
    Parameter(SmolStr),
    /// The session schema.
    Schema,
    /// The session graph.
    Graph,
    /// The time zone.
    TimeZone,
}

/// A procedure body (GQL §9.2).
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    /// `AT schema`
    pub at_schema: Option<ObjectRef>,
    /// Leading `GRAPH`, `TABLE` and `VALUE` definitions.
    pub definitions: Vec<Definition>,
    /// Statements chained by `NEXT`; the first has no `YIELD`.
    pub parts: Vec<QueryPart>,
    /// Its source range.
    pub span: TextRange,
}

impl Query {
    /// Result columns of the whole body.
    #[must_use]
    pub fn columns(&self) -> &[Column] {
        self.parts.last().map_or(&[], |p| &p.columns)
    }
}

/// `GRAPH g = …`, `TABLE t = …` or `VALUE v = …`
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    /// The variable.
    pub var: VarId,
    /// Declared type.
    pub ty: Option<TypeRef>,
    /// Its value.
    pub value: Initializer,
}

/// The value of a definition or session parameter.
#[derive(Debug, Clone, PartialEq)]
pub enum Initializer {
    /// A graph or table.
    Object(ObjectRef),
    /// A nested query.
    Query(Box<Query>),
    /// A value.
    Value(Expr),
}

/// One statement of a `NEXT` chain: linear queries joined by set operators.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryPart {
    /// `NEXT YIELD …`: renames the previous part's columns.
    pub yields: Option<Vec<YieldItem>>,
    /// The first operand.
    pub first: LinearQuery,
    /// Further operands, applied left to right.
    pub rest: Vec<(SetOp, LinearQuery)>,
    /// Result columns. With set operators these are fresh variables; operand
    /// columns match them by name.
    pub columns: Vec<Column>,
}

/// A set operator (GQL §14.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SetOp {
    /// `UNION ALL`, else `UNION [DISTINCT]`
    Union {
        /// Keep duplicates.
        all: bool,
    },
    /// `EXCEPT`
    Except {
        /// Subtract multiplicities.
        all: bool,
    },
    /// `INTERSECT`
    Intersect {
        /// Use minimum multiplicities.
        all: bool,
    },
    /// Right side only if the left is empty.
    Otherwise,
}

/// A result column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// Its name.
    pub name: SmolStr,
    /// The variable that holds it.
    pub var: VarId,
}

/// A sequence of clauses.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearQuery {
    /// In execution order.
    pub clauses: Vec<Clause>,
    /// Result columns; empty if it does not return.
    pub columns: Vec<Column>,
    /// Its source range.
    pub span: TextRange,
}

/// A clause.
#[derive(Debug, Clone, PartialEq)]
pub struct Clause {
    /// What it does.
    pub kind: ClauseKind,
    /// Its source range.
    pub span: TextRange,
}

/// See [`Clause`].
#[derive(Debug, Clone, PartialEq)]
pub enum ClauseKind {
    /// `MATCH` and `OPTIONAL MATCH`; the filter belongs to the pattern.
    Match {
        /// Keep the row when nothing matches.
        optional: bool,
        /// What to match.
        pattern: GraphPattern,
    },
    /// `OPTIONAL { MATCH … }`
    OptionalBlock(Vec<Clause>),
    /// `FILTER`, or a free-standing `WHERE`.
    Filter(Expr),
    /// `LET`
    Let(Vec<LetItem>),
    /// `FOR` and `UNWIND`
    For {
        /// Element variable.
        var: VarId,
        /// The list, or a table, whose rows are taken as records.
        list: Expr,
        /// `WITH ORDINALITY` (from 1) or `WITH OFFSET` (from 0).
        index: Option<(u8, VarId)>,
    },
    /// `WITH`, `RETURN` and `SELECT`
    Project(Box<Projection>),
    /// Free-standing `ORDER BY`, `OFFSET`, `LIMIT`.
    Page(Page),
    /// `CALL procedure`
    Call(ProcedureCall),
    /// `CALL { … }`, `FROM { … }` and a bare `{ … }`
    Subquery {
        /// Keep the row when there is no result.
        optional: bool,
        /// `CALL (a, b) { … }`: the outer variables it may use.
        imports: Option<Vec<VarId>>,
        /// The nested query.
        body: Box<Query>,
    },
    /// `USE graph`, and the graphs of `FROM`.
    Use(ObjectRef),
    /// `CREATE` and `INSERT`
    Create(Vec<PathPattern>),
    /// `MERGE`
    Merge {
        /// What must exist afterwards.
        pattern: PathPattern,
        /// `ON CREATE SET`
        on_create: Vec<SetItem>,
        /// `ON MATCH SET`
        on_match: Vec<SetItem>,
    },
    /// `SET`
    Set(Vec<SetItem>),
    /// `REMOVE`
    Remove(Vec<RemoveItem>),
    /// `DELETE`
    Delete {
        /// `DETACH`: also delete attached edges.
        detach: bool,
        /// What to delete.
        targets: Vec<Expr>,
    },
    /// `FINISH`
    Finish,
    /// `CREATE` or `DROP` of a schema, graph or graph type.
    Catalog(Catalog),
}

/// `x [typed] = value`
#[derive(Debug, Clone, PartialEq)]
pub struct LetItem {
    /// The variable.
    pub var: VarId,
    /// Declared type.
    pub ty: Option<TypeRef>,
    /// Its value.
    pub value: Expr,
}

/// Which clause a [`Projection`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectionKind {
    /// `WITH`
    With,
    /// `RETURN`
    Return,
    /// `SELECT`; its `FROM` and `WHERE` are separate clauses before it.
    Select,
}

/// `WITH`, `RETURN` or `SELECT`
#[derive(Debug, Clone, PartialEq)]
pub struct Projection {
    /// Which clause.
    pub kind: ProjectionKind,
    /// `DISTINCT`
    pub distinct: bool,
    /// Written with `*`; the items already include what it stands for.
    pub star: Option<TextRange>,
    /// Output columns.
    pub items: Vec<ProjectionItem>,
    /// `GROUP BY`; `Some(vec![])` for `GROUP BY ()`.
    pub group_by: Option<Vec<Expr>>,
    /// Whether rows are grouped, explicitly or by an aggregate.
    pub aggregates: bool,
    /// `HAVING`, which applies before `page`, or the `WHERE` of a `WITH`,
    /// which applies after it; sees both input and output.
    pub filter: Option<Expr>,
    /// Trailing `ORDER BY`, `OFFSET`, `LIMIT`; sees both input and output.
    pub page: Page,
}

/// An output column.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionItem {
    /// Its value.
    pub expr: Expr,
    /// Column name: the alias, or the expression's source text.
    pub name: SmolStr,
    /// The variable it becomes. Equals the input variable when that is
    /// passed through under its own name.
    pub var: VarId,
    /// Its source range.
    pub span: TextRange,
}

/// `ORDER BY`, `OFFSET`, `LIMIT`
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    /// Sort keys, most significant first.
    pub order_by: Vec<SortKey>,
    /// Rows to drop.
    pub offset: Option<Expr>,
    /// Rows to keep.
    pub limit: Option<Expr>,
}

/// A sort key.
#[derive(Debug, Clone, PartialEq)]
pub struct SortKey {
    /// What to sort by.
    pub expr: Expr,
    /// `DESC`
    pub descending: bool,
    /// `NULLS FIRST` or `NULLS LAST`
    pub nulls_first: Option<bool>,
}

/// `CALL name(args) YIELD …`
#[derive(Debug, Clone, PartialEq)]
pub struct ProcedureCall {
    /// `OPTIONAL CALL`
    pub optional: bool,
    /// Which procedure.
    pub name: CatalogPath,
    /// Arguments; `None` when the parentheses are missing.
    pub args: Option<Vec<Expr>>,
    /// Outputs; `None` without `YIELD`, or for `YIELD *`.
    pub yields: Option<Vec<YieldItem>>,
}

/// `name [AS alias]`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YieldItem {
    /// The source column.
    pub name: SmolStr,
    /// The variable it becomes.
    pub var: VarId,
    /// Its source range.
    pub span: TextRange,
}

/// An assignment in `SET`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SetItem<E = Expr> {
    /// `target.key = value`
    Property {
        /// The element.
        target: E,
        /// The property.
        key: PropertyKey<E>,
        /// Its new value.
        value: E,
    },
    /// `target = map`, or `target += map` if `merge`.
    Map {
        /// The element.
        target: E,
        /// Its new properties.
        value: E,
        /// Keep properties that are not in the map.
        merge: bool,
    },
    /// `target:Label`
    Labels {
        /// The element.
        target: E,
        /// Labels to add.
        labels: Vec<SmolStr>,
    },
}

/// A property named statically or by an expression.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PropertyKey<E = Expr> {
    /// `.name`
    Name(SmolStr),
    /// `[expr]`
    Computed(E),
}

/// An item of `REMOVE`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum RemoveItem<E = Expr> {
    /// `target.key`
    Property {
        /// The element.
        target: E,
        /// The property.
        key: PropertyKey<E>,
    },
    /// `target:Label`
    Labels {
        /// The element.
        target: E,
        /// Labels to remove.
        labels: Vec<SmolStr>,
    },
}

/// A catalog statement (GQL §12).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Catalog<E = Expr> {
    /// `CREATE SCHEMA`
    CreateSchema {
        /// Its path.
        name: CatalogPath,
        /// `IF NOT EXISTS`
        if_not_exists: bool,
    },
    /// `CREATE GRAPH`
    CreateGraph {
        /// Its name.
        name: CatalogPath,
        /// `OR REPLACE`
        or_replace: bool,
        /// `IF NOT EXISTS`
        if_not_exists: bool,
        /// What it may contain.
        ty: GraphTypeSource<E>,
        /// `AS COPY OF`: initial contents.
        copy_of: Option<ObjectRef<E>>,
    },
    /// `CREATE GRAPH TYPE`
    CreateGraphType {
        /// Its name.
        name: CatalogPath,
        /// `OR REPLACE`
        or_replace: bool,
        /// `IF NOT EXISTS`
        if_not_exists: bool,
        /// Its definition.
        source: GraphTypeSource<E>,
    },
    /// `DROP`
    Drop {
        /// What kind of object.
        object: CatalogObject,
        /// Which one.
        name: CatalogPath,
        /// `IF EXISTS`
        if_exists: bool,
    },
}

/// What `DROP` drops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CatalogObject {
    /// A schema.
    Schema,
    /// A graph.
    Graph,
    /// A graph type.
    GraphType,
}

/// Where a graph type comes from.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum GraphTypeSource<E = Expr> {
    /// `ANY`: no restriction.
    Any,
    /// A named graph type, or a copy of one.
    Named(CatalogPath),
    /// The type of an existing graph.
    Like(ObjectRef<E>),
    /// Spelled out.
    Inline(GraphType),
}

/// A graph, table or schema.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ObjectRef<E = Expr> {
    /// By catalog path.
    Path(CatalogPath),
    /// A variable or an expression that yields one.
    Expr(Box<E>),
}

/// A path in the catalog (GQL §17).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CatalogPath {
    /// Where the path starts.
    pub root: PathRoot,
    /// Names between `/`.
    pub directories: Vec<SmolStr>,
    /// Object name, dotted if qualified.
    pub name: Vec<SmolStr>,
}

/// Start of a [`CatalogPath`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PathRoot {
    /// No prefix.
    #[default]
    Default,
    /// `/`
    Absolute,
    /// `..`, this many times.
    Up(u32),
    /// `.` or `CURRENT_SCHEMA`
    CurrentSchema,
    /// `HOME_SCHEMA`
    HomeSchema,
    /// `$$name`
    Parameter(SmolStr),
    /// `CURRENT_GRAPH`
    CurrentGraph,
    /// `HOME_GRAPH`
    HomeGraph,
}

// --- Patterns ------------------------------------------------------------

/// A graph pattern (GQL §16.4).
#[derive(Debug, Clone, PartialEq)]
pub struct GraphPattern {
    /// Whether edges may repeat; `None` means the default, which is distinct
    /// edges.
    pub mode: Option<MatchMode>,
    /// Joined on shared variables.
    pub paths: Vec<PathPattern>,
    /// `KEEP`: a prefix for every path without its own.
    pub keep: Option<PathPrefix>,
    /// `WHERE`
    pub filter: Option<Box<Expr>>,
    /// `YIELD`: the only variables visible afterwards.
    pub yields: Option<Vec<VarId>>,
}

/// Whether one edge may match twice in a graph pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MatchMode {
    /// `REPEATABLE ELEMENTS`
    RepeatableElements,
    /// `DIFFERENT EDGES`
    DifferentEdges,
}

/// A top-level path in a graph pattern.
#[derive(Debug, Clone, PartialEq)]
pub struct PathPattern {
    /// `p = …`
    pub var: Option<VarId>,
    /// Path mode and search prefix.
    pub prefix: PathPrefix,
    /// The path.
    pub term: PathTerm,
    /// Its source range.
    pub span: TextRange,
}

/// Path mode and search prefix (GQL §16.6).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PathPrefix {
    /// Which matches to keep.
    pub search: PathSearch,
    /// What may repeat inside a path.
    pub mode: Option<PathMode>,
}

impl PathPrefix {
    /// Whether it leaves finitely many paths of any graph.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.search != PathSearch::All || self.mode.is_some_and(|mode| mode != PathMode::Walk)
    }
}

/// Which matches to keep for each pair of end nodes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PathSearch {
    /// Every one.
    #[default]
    All,
    /// Any `n`.
    Any(Count),
    /// Any one of the shortest.
    AnyShortest,
    /// Every shortest one.
    AllShortest,
    /// The `n` shortest.
    Shortest(Count),
    /// Every path of the `n` shortest lengths.
    ShortestGroups(Count),
}

/// A path count.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Count {
    /// A literal.
    Number(u64),
    /// `$name`
    Parameter(SmolStr),
}

/// What may repeat inside one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PathMode {
    /// Anything.
    Walk,
    /// Nodes, not edges.
    Trail,
    /// Only the first and last node.
    Simple,
    /// Nothing.
    Acyclic,
}

/// A path that starts and ends in a node. Nodes the source leaves out are
/// anonymous.
#[derive(Debug, Clone, PartialEq)]
pub struct PathTerm {
    /// First node.
    pub start: NodePattern,
    /// How to continue, and where that leads.
    pub steps: Vec<(PathStep, NodePattern)>,
}

/// What connects two consecutive nodes of a [`PathTerm`].
#[derive(Debug, Clone, PartialEq)]
pub enum PathStep {
    /// An edge.
    Edge(EdgePattern),
    /// `(a)(b)`: both are the same node.
    Same,
    /// A parenthesised or quantified path whose ends are the outer nodes.
    Group(Box<PathGroup>),
    /// `|` or `|+|`
    Union {
        /// `|+|`: keep a match once per alternative.
        multiset: bool,
        /// The alternatives.
        terms: Vec<PathTerm>,
    },
}

/// `(p = mode path WHERE filter){min,max}`
#[derive(Debug, Clone, PartialEq)]
pub struct PathGroup {
    /// Subpath variable.
    pub var: Option<VarId>,
    /// Path mode inside the group.
    pub mode: Option<PathMode>,
    /// The path.
    pub term: PathTerm,
    /// `WHERE`, evaluated once per repetition.
    pub filter: Option<Expr>,
    /// Repetition.
    pub quantifier: Option<Quantifier>,
    /// Variables of one repetition, paired with what they are outside.
    pub exports: Vec<(VarId, VarId)>,
}

/// How often a group repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Quantifier {
    /// At least.
    pub min: u64,
    /// At most.
    pub max: Option<u64>,
}

/// `(var:labels {props} WHERE filter)`
#[derive(Debug, Clone, PartialEq)]
pub struct NodePattern {
    /// Its variable, possibly anonymous.
    pub var: VarId,
    /// Required labels.
    pub labels: Option<LabelExpr>,
    /// Required, or initial, property values.
    pub props: Vec<(SmolStr, Expr)>,
    /// `WHERE`
    pub filter: Option<Expr>,
    /// Its source range.
    pub span: TextRange,
}

/// `-[var:labels {props} WHERE filter]->`
#[derive(Debug, Clone, PartialEq)]
pub struct EdgePattern {
    /// Its variable, possibly anonymous.
    pub var: VarId,
    /// Required labels (relationship types).
    pub labels: Option<LabelExpr>,
    /// Required, or initial, property values.
    pub props: Vec<(SmolStr, Expr)>,
    /// `WHERE`
    pub filter: Option<Expr>,
    /// Allowed directions.
    pub direction: Direction,
    /// Its source range.
    pub span: TextRange,
}

/// Which edges an edge pattern accepts, reading left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Direction {
    /// `<-[]-`
    Left,
    /// `-[]->`
    Right,
    /// `~[]~`
    Undirected,
    /// `<~[]~`
    LeftOrUndirected,
    /// `~[]~>`
    UndirectedOrRight,
    /// `<-[]->`
    LeftOrRight,
    /// `-[]-`
    Any,
}

/// A label expression (GQL §16.8).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum LabelExpr {
    /// One label.
    Name(SmolStr),
    /// `%`: any label at all.
    Any,
    /// `!`
    Not(Box<LabelExpr>),
    /// `&`
    And(Vec<LabelExpr>),
    /// `|`
    Or(Vec<LabelExpr>),
}

impl LabelExpr {
    /// The names it mentions, in source order.
    pub fn names(&self) -> impl Iterator<Item = &SmolStr> {
        let mut stack = vec![self];
        std::iter::from_fn(move || {
            while let Some(label) = stack.pop() {
                match label {
                    LabelExpr::Name(name) => return Some(name),
                    LabelExpr::Any => {}
                    LabelExpr::Not(inner) => stack.push(inner),
                    LabelExpr::And(parts) | LabelExpr::Or(parts) => {
                        stack.extend(parts.iter().rev());
                    }
                }
            }
            None
        })
    }

    /// The labels an element must have, if that is all it says.
    #[must_use]
    pub fn as_conjunction(&self) -> Option<Vec<&SmolStr>> {
        match self {
            LabelExpr::Name(name) => Some(vec![name]),
            LabelExpr::And(parts) => {
                let mut names = Vec::new();
                for part in parts {
                    names.extend(part.as_conjunction()?);
                }
                Some(names)
            }
            _ => None,
        }
    }
}

// --- Expressions -----------------------------------------------------------

/// An expression. Equality ignores source ranges.
#[derive(Debug, Clone)]
pub struct Expr {
    /// What it computes.
    pub kind: ExprKind,
    /// Its source range.
    pub span: TextRange,
}

impl PartialEq for Expr {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
    }
}

/// See [`Expr`].
#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    /// Lowering failed here; an error says why.
    Error,
    /// A constant.
    Literal(Literal),
    /// A variable.
    Var(VarId),
    /// `$name`
    Param(SmolStr),
    /// The operand of the enclosing `CASE`.
    CaseOperand,
    /// `base.key`
    Prop(Box<Expr>, SmolStr),
    /// `base[index]`
    Index(Box<Expr>, Box<Expr>),
    /// `base[from..to]`
    Slice(Box<Expr>, Option<Box<Expr>>, Option<Box<Expr>>),
    /// `[a, b]`
    List(Vec<Expr>),
    /// `{key: value}`, `RECORD {…}`
    Map(Vec<(SmolStr, Expr)>),
    /// `base {.a, .*, b: value}`
    MapProjection(Box<Expr>, Vec<MapItem>),
    /// `PATH [node, edge, node]`
    Path(Vec<Expr>),
    /// A function; names are kept as written, dotted if qualified.
    Call {
        /// Function name.
        name: SmolStr,
        /// Arguments.
        args: Vec<Expr>,
        /// `DISTINCT` on something that is not a known aggregate.
        distinct: bool,
    },
    /// An aggregate function.
    Aggregate(Box<Aggregate>),
    /// `lhs op rhs`
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    /// `op operand`
    Unary(UnaryOp, Box<Expr>),
    /// `operand IS [NOT] …`
    Is {
        /// What to test.
        operand: Box<Expr>,
        /// The test.
        test: Predicate,
        /// `NOT`
        negated: bool,
    },
    /// `CAST(e AS T)` and `e :: T`
    Cast(Box<Expr>, TypeRef),
    /// `CASE`. Every condition is a predicate; the forms that compare with
    /// the operand refer to it as [`ExprKind::CaseOperand`].
    Case {
        /// `CASE operand`
        operand: Option<Box<Expr>>,
        /// `WHEN … THEN …`
        arms: Vec<(Expr, Expr)>,
        /// `ELSE`
        otherwise: Option<Box<Expr>>,
    },
    /// `[x IN list WHERE filter | value]`
    ListComprehension {
        /// Element variable.
        var: VarId,
        /// The list.
        list: Box<Expr>,
        /// `WHERE`
        filter: Option<Box<Expr>>,
        /// What to collect; the element if `None`.
        value: Option<Box<Expr>>,
    },
    /// `[(a)-->(b) WHERE filter | value]`
    PatternComprehension {
        /// What to match; includes the filter.
        pattern: Box<GraphPattern>,
        /// What to collect.
        value: Box<Expr>,
    },
    /// `ALL(x IN list WHERE filter)` and friends
    ListPredicate {
        /// Which.
        kind: ListPredicateKind,
        /// Element variable.
        var: VarId,
        /// The list.
        list: Box<Expr>,
        /// `WHERE`
        filter: Option<Box<Expr>>,
    },
    /// `EXISTS { pattern }`, or a bare pattern used as a condition.
    Exists(Box<GraphPattern>),
    /// `EXISTS { query }`
    ExistsQuery(Box<Query>),
    /// `VALUE { query }`
    ValueQuery(Box<Query>),
    /// `GRAPH …`
    Graph(Box<ObjectRef>),
    /// `TABLE …`
    Table(Box<Initializer>),
    /// `LET … IN value END`
    Let(Vec<LetItem>, Box<Expr>),
}

/// A constant.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Literal {
    /// `NULL`, and `UNKNOWN`
    Null,
    /// `TRUE`, `FALSE`
    Bool(bool),
    /// An integer.
    Int(i64),
    /// An approximate number.
    Float(f64),
    /// An exact number (`1.50M`): sign, digits, point and exponent.
    Decimal(SmolStr),
    /// A string, unescaped.
    String(SmolStr),
    /// `X'…'`
    Bytes(Vec<u8>),
    /// `DATE '…'` and friends; the text is not interpreted.
    Temporal(Temporal, SmolStr),
}

/// A kind of temporal literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Temporal {
    /// `DATE`
    Date,
    /// `TIME`
    Time,
    /// `DATETIME`, `TIMESTAMP`
    DateTime,
    /// `DURATION`
    Duration,
}

/// An item of a map projection.
#[derive(Debug, Clone, PartialEq)]
pub enum MapItem {
    /// `.*`
    AllProperties,
    /// `.key`, `key: value` and `variable`
    Entry(SmolStr, Expr),
}

/// An aggregate call.
#[derive(Debug, Clone, PartialEq)]
pub struct Aggregate {
    /// Function name in lower case.
    pub name: SmolStr,
    /// Arguments; empty for `count(*)`.
    pub args: Vec<Expr>,
    /// `DISTINCT`
    pub distinct: bool,
    /// Ranges over a group variable within one row, not over rows.
    pub within_row: bool,
}

/// The test of an `IS` expression.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Predicate<E = Expr> {
    /// `NULL`
    Null,
    /// `TRUE`, `FALSE`; `None` for `UNKNOWN`
    Truth(Option<bool>),
    /// `TYPED T`
    Typed(TypeRef),
    /// `[NFC] NORMALIZED`
    Normalized(NormalForm),
    /// `DIRECTED`
    Directed,
    /// `LABELED L`, `:L`
    Labeled(LabelExpr),
    /// `SOURCE OF e`
    SourceOf(Box<E>),
    /// `DESTINATION OF e`
    DestinationOf(Box<E>),
}

/// A Unicode normal form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[allow(missing_docs)]
pub enum NormalForm {
    #[default]
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
}

/// A binary operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[allow(missing_docs)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Xor,
    In,
    StartsWith,
    EndsWith,
    Contains,
    Matches,
}

/// A prefix operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[allow(missing_docs)]
pub enum UnaryOp {
    Not,
    Neg,
    Pos,
}

/// Which list predicate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[allow(missing_docs)]
pub enum ListPredicateKind {
    Any,
    All,
    None,
    Single,
}

// --- The same shapes over another expression type --------------------------

impl<E> ObjectRef<E> {
    /// Convert the expressions inside.
    pub fn map<F>(&self, f: &mut dyn FnMut(&E) -> F) -> ObjectRef<F> {
        match self {
            ObjectRef::Path(path) => ObjectRef::Path(path.clone()),
            ObjectRef::Expr(e) => ObjectRef::Expr(Box::new(f(e))),
        }
    }
}

impl<E> PropertyKey<E> {
    /// Convert the expressions inside.
    pub fn map<F>(&self, f: &mut dyn FnMut(&E) -> F) -> PropertyKey<F> {
        match self {
            PropertyKey::Name(name) => PropertyKey::Name(name.clone()),
            PropertyKey::Computed(e) => PropertyKey::Computed(f(e)),
        }
    }
}

impl<E> SetItem<E> {
    /// Convert the expressions inside.
    pub fn map<F>(&self, f: &mut dyn FnMut(&E) -> F) -> SetItem<F> {
        match self {
            SetItem::Property { target, key, value } => SetItem::Property {
                target: f(target),
                key: key.map(f),
                value: f(value),
            },
            SetItem::Map {
                target,
                value,
                merge,
            } => SetItem::Map {
                target: f(target),
                value: f(value),
                merge: *merge,
            },
            SetItem::Labels { target, labels } => SetItem::Labels {
                target: f(target),
                labels: labels.clone(),
            },
        }
    }
}

impl<E> RemoveItem<E> {
    /// Convert the expressions inside.
    pub fn map<F>(&self, f: &mut dyn FnMut(&E) -> F) -> RemoveItem<F> {
        match self {
            RemoveItem::Property { target, key } => RemoveItem::Property {
                target: f(target),
                key: key.map(f),
            },
            RemoveItem::Labels { target, labels } => RemoveItem::Labels {
                target: f(target),
                labels: labels.clone(),
            },
        }
    }
}

impl<E> Predicate<E> {
    /// Convert the expressions inside.
    pub fn map<F>(&self, f: &mut dyn FnMut(&E) -> F) -> Predicate<F> {
        match self {
            Predicate::Null => Predicate::Null,
            Predicate::Truth(value) => Predicate::Truth(*value),
            Predicate::Typed(ty) => Predicate::Typed(ty.clone()),
            Predicate::Normalized(form) => Predicate::Normalized(*form),
            Predicate::Directed => Predicate::Directed,
            Predicate::Labeled(labels) => Predicate::Labeled(labels.clone()),
            Predicate::SourceOf(e) => Predicate::SourceOf(Box::new(f(e))),
            Predicate::DestinationOf(e) => Predicate::DestinationOf(Box::new(f(e))),
        }
    }
}

impl<E> GraphTypeSource<E> {
    /// Convert the expressions inside.
    pub fn map<F>(&self, f: &mut dyn FnMut(&E) -> F) -> GraphTypeSource<F> {
        match self {
            GraphTypeSource::Any => GraphTypeSource::Any,
            GraphTypeSource::Named(path) => GraphTypeSource::Named(path.clone()),
            GraphTypeSource::Like(graph) => GraphTypeSource::Like(graph.map(f)),
            GraphTypeSource::Inline(ty) => GraphTypeSource::Inline(ty.clone()),
        }
    }
}

impl<E> Catalog<E> {
    /// Convert the expressions inside.
    pub fn map<F>(&self, f: &mut dyn FnMut(&E) -> F) -> Catalog<F> {
        match self {
            Catalog::CreateSchema {
                name,
                if_not_exists,
            } => Catalog::CreateSchema {
                name: name.clone(),
                if_not_exists: *if_not_exists,
            },
            Catalog::CreateGraph {
                name,
                or_replace,
                if_not_exists,
                ty,
                copy_of,
            } => Catalog::CreateGraph {
                name: name.clone(),
                or_replace: *or_replace,
                if_not_exists: *if_not_exists,
                ty: ty.map(f),
                copy_of: copy_of.as_ref().map(|graph| graph.map(f)),
            },
            Catalog::CreateGraphType {
                name,
                or_replace,
                if_not_exists,
                source,
            } => Catalog::CreateGraphType {
                name: name.clone(),
                or_replace: *or_replace,
                if_not_exists: *if_not_exists,
                source: source.map(f),
            },
            Catalog::Drop {
                object,
                name,
                if_exists,
            } => Catalog::Drop {
                object: *object,
                name: name.clone(),
                if_exists: *if_exists,
            },
        }
    }
}

// --- Queries over the model ----------------------------------------------------

impl Program {
    /// A variable by id.
    ///
    /// # Panics
    /// If the id belongs to another program.
    #[must_use]
    pub fn var(&self, id: VarId) -> &Var {
        &self.vars[id.0 as usize]
    }

    /// The occurrence at `offset`, if there is one.
    #[must_use]
    pub fn ref_at(&self, offset: TextSize) -> Option<VarRef> {
        let after = self.refs.partition_point(|r| r.span.start() <= offset);
        self.refs[..after]
            .iter()
            .rev()
            .take_while(|r| r.span.end() >= offset)
            .next()
            .copied()
    }

    /// Every occurrence of a variable, in source order.
    pub fn refs_to(&self, var: VarId) -> impl Iterator<Item = &VarRef> {
        self.refs.iter().filter(move |r| r.var == var)
    }

    /// Names visible at `offset`, innermost first.
    pub fn visible_at(&self, offset: TextSize) -> impl Iterator<Item = &Binding> {
        let around = self
            .scopes
            .iter()
            .filter(move |s| s.span.contains_inclusive(offset));
        self.bindings_of(
            around
                .min_by_key(|s| s.span.len())
                .and_then(|s| s.innermost),
        )
    }

    /// The names of a scope, innermost first.
    pub fn bindings_of(&self, innermost: Option<BindingId>) -> impl Iterator<Item = &Binding> {
        let get = |id: BindingId| &self.bindings[id.0 as usize];
        std::iter::successors(innermost.map(get), move |binding| binding.outer.map(get))
    }

    /// The top-level queries.
    pub fn queries(&self) -> impl Iterator<Item = &Query> {
        self.items.iter().filter_map(|item| match &item.kind {
            ItemKind::Query(query) => Some(&**query),
            _ => None,
        })
    }
}
