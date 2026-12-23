//! CST to HIR (spec 0001 §6).
//!
//! One pass that resolves names as it goes. Nothing the parser accepted is
//! dropped: a construct either has a place in the model or produces a
//! [`HirError`].

// Lowering names most of the model.
#![allow(clippy::wildcard_imports)]

mod catalog;
mod clause;
pub(crate) mod expr;
mod pattern;
mod project;

use std::collections::{HashMap, HashSet};

use cyrs_syntax::{Node, Parse, SyntaxKind as K, TextRange, Token};
use smol_str::SmolStr;

use crate::cst::{child, children, has, name_of, names};
use crate::model::*;

/// Lower a parsed file. The dialect decides how `a OR b XOR c` is grouped,
/// and nothing else.
#[must_use]
pub fn lower(parse: &Parse, dialect: DialectMode) -> Program {
    let mut cx = Cx {
        dialect,
        trivia: parse.trivia().to_vec(),
        ..Cx::default()
    };
    cx.out.incomplete = !parse.errors().is_empty();
    for node in parse.root().children() {
        if let Some(kind) = cx.item(&node) {
            cx.out.items.push(Item {
                kind,
                span: node.text_range(),
            });
        }
    }
    // Inside and outside a quantified path is one variable to the reader.
    for reference in &mut cx.out.refs {
        while let Some(outer) = cx.exported.get(&reference.var) {
            reference.var = *outer;
        }
    }
    cx.out.refs.sort_by_key(|r| r.span.start());
    cx.out
}

/// Whether an aggregate function may appear.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Aggregation {
    /// No: rows are not grouped here.
    #[default]
    No,
    /// Yes.
    Yes,
    /// No: this is the argument of one.
    Nested,
}

/// Names in scope: the last to come in, which leads to the others.
type Env = Option<BindingId>;

// Each of these is true or not whatever the others are.
#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
struct Cx {
    out: Program,
    dialect: DialectMode,
    /// Whitespace and comments.
    trivia: Vec<TextRange>,
    /// The names in scope.
    env: Env,
    /// Those of enclosing queries, which survive `WITH`.
    outer: Env,
    /// Every name that was ever in scope.
    names: HashSet<SmolStr>,
    /// Patterns may only use variables that exist already.
    closed_patterns: bool,
    /// The current query may end without a result, as in `EXISTS { … }`.
    result_optional: bool,
    /// The current query is part of an expression.
    read_only: bool,
    aggregation: Aggregation,
    /// The next expression is a `WHERE` condition or an operand of one.
    is_condition: bool,
    /// Variables of one repetition, and what they are outside.
    exported: HashMap<VarId, VarId>,
}

impl Cx {
    fn error(&mut self, kind: HirErrorKind, span: TextRange) {
        self.out.errors.push(HirError { kind, span });
    }

    fn new_var(&mut self, name: SmolStr, kind: VarKind, def: TextRange) -> VarId {
        let id = VarId(u32::try_from(self.out.vars.len()).expect("fewer variables than bytes"));
        self.out.vars.push(Var {
            name,
            kind,
            degree: Degree::One,
            def,
        });
        id
    }

    fn anonymous(&mut self, kind: VarKind, at: TextRange) -> VarId {
        self.new_var(SmolStr::default(), kind, at)
    }

    fn lookup(&self, name: &str) -> Option<VarId> {
        if !self.names.contains(name) {
            return None;
        }
        let mut visible = self.out.bindings_of(self.env);
        visible.find(|b| b.name == name).map(|b| b.var)
    }

    fn push(&mut self, name: SmolStr, var: VarId) {
        self.names.insert(name.clone());
        let id = u32::try_from(self.out.bindings.len()).expect("fewer names than bytes");
        let outer = self.env.replace(BindingId(id));
        self.out.bindings.push(Binding { name, var, outer });
    }

    /// What came into scope since `outer`, in order.
    fn since(&self, outer: Env) -> Vec<(SmolStr, VarId)> {
        let ids = std::iter::successors(self.env, |id| self.out.bindings[id.0 as usize].outer);
        let new = ids.take_while(|id| Some(*id) != outer);
        let mut new: Vec<_> = new
            .map(|id| &self.out.bindings[id.0 as usize])
            .map(|b| (b.name.clone(), b.var))
            .collect();
        new.reverse();
        new
    }

    /// Have only these in scope, besides those of `outer`.
    fn rescope(&mut self, outer: Env, names: impl IntoIterator<Item = (SmolStr, VarId)>) {
        self.env = outer;
        for (name, var) in names {
            self.push(name, var);
        }
    }

    fn reference(&mut self, var: VarId, span: TextRange, is_def: bool) {
        self.out.refs.push(VarRef { span, var, is_def });
    }

    /// Bring a new variable into scope. The name must be free unless
    /// `may_shadow`.
    fn bind(&mut self, name: &Node<'_>, kind: VarKind, may_shadow: bool) -> VarId {
        let text = names(name).next().map(|t| name_of(&t)).unwrap_or_default();
        self.bind_text(text, kind, name.text_range(), may_shadow)
    }

    fn bind_text(
        &mut self,
        name: SmolStr,
        kind: VarKind,
        at: TextRange,
        may_shadow: bool,
    ) -> VarId {
        if !name.is_empty() && self.lookup(&name).is_some() {
            let problem = if may_shadow {
                HirErrorKind::Shadowed(name.clone())
            } else {
                HirErrorKind::AlreadyBound(name.clone())
            };
            self.error(problem, at);
        }
        let var = self.new_var(name.clone(), kind, at);
        self.reference(var, at, true);
        self.push(name, var);
        var
    }

    fn bind_child(&mut self, node: &Node<'_>, kind: VarKind, may_shadow: bool) -> VarId {
        match child(node, K::NAME) {
            Some(name) => self.bind(&name, kind, may_shadow),
            None => self.anonymous(kind, node.text_range()),
        }
    }

    /// Record what is visible in a region.
    fn scope(&mut self, span: TextRange) {
        self.out.scopes.push(Scope {
            span,
            innermost: self.env,
        });
    }

    /// The current names, for what is typed in `node` or after it.
    fn open_scope(&mut self, node: &Node<'_>) {
        let span = node.text_range();
        let after = self.trivia.partition_point(|t| t.end() <= span.end());
        let after = self.trivia.get(after);
        let after = after.filter(|trivia| trivia.start() <= span.end());
        self.scope(after.map_or(span, |trivia| span.cover(*trivia)));
    }

    /// Run `f` and forget the names it brought into scope.
    fn scoped<T>(&mut self, node: &Node<'_>, f: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.env;
        let out = f(self);
        self.scope(node.text_range());
        self.env = outer;
        out
    }

    fn with_aggregation<T>(&mut self, mode: Aggregation, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::replace(&mut self.aggregation, mode);
        let out = f(self);
        self.aggregation = saved;
        out
    }

    fn item(&mut self, node: &Node<'_>) -> Option<ItemKind> {
        Some(match node.kind() {
            K::STATEMENT => ItemKind::Query(Box::new(self.query(node))),
            K::SESSION_SET_STMT => ItemKind::Session(self.session_set(node)?),
            K::SESSION_RESET_STMT => ItemKind::Session(Session::Reset(session_reset(node))),
            K::SESSION_CLOSE_STMT => ItemKind::Session(Session::Close),
            K::START_TRANSACTION_STMT => ItemKind::StartTransaction {
                write: self.access_mode(node),
            },
            K::COMMIT_STMT => ItemKind::Commit,
            K::ROLLBACK_STMT => ItemKind::Rollback,
            _ => return None,
        })
    }

    fn access_mode(&mut self, node: &Node<'_>) -> Option<bool> {
        let (write, only) = (has(node, K::WRITE_KW), has(node, K::ONLY_KW));
        if write && only {
            self.error(
                HirErrorKind::Invalid("a transaction is either READ ONLY or READ WRITE"),
                node.text_range(),
            );
        }
        (write || only).then_some(write)
    }

    fn session_set(&mut self, node: &Node<'_>) -> Option<Session> {
        let variant = node.children().next()?;
        let parameter = crate::cst::tokens(&variant).find(|t| t.kind() == K::PARAM);
        if let Some(parameter) = parameter {
            let kind = match variant.kind() {
                K::SESSION_SET_GRAPH_VARIANT => VarKind::Graph,
                K::SESSION_SET_TABLE_VARIANT => VarKind::Table,
                _ => VarKind::Value,
            };
            return Some(Session::SetParameter {
                name: crate::cst::param_text(parameter.text()),
                kind,
                if_not_exists: has(&variant, K::EXISTS_KW),
                ty: self.type_child(&variant),
                value: self.initializer(&variant, kind == VarKind::Value),
            });
        }
        Some(match variant.kind() {
            K::SESSION_SET_SCHEMA_VARIANT => Session::SetSchema(self.object_child(&variant)),
            K::SESSION_SET_GRAPH_VARIANT => Session::SetGraph(self.object_child(&variant)),
            K::SESSION_SET_TIME_ZONE_VARIANT => {
                let zone = names(&variant).find(|t| t.kind() == K::STRING_LITERAL)?;
                Session::SetTimeZone(name_of(&zone))
            }
            _ => return None,
        })
    }

    // --- Queries -----------------------------------------------------------

    /// A procedure body. Names it introduces do not escape, except through
    /// its columns.
    fn query(&mut self, node: &Node<'_>) -> Query {
        let saved = (self.env, self.outer);
        let at_schema = child(node, K::AT_SCHEMA_CLAUSE).map(|n| self.object_child(&n));
        let definitions = children(node, K::BINDING_DEF)
            .map(|n| self.definition(&n))
            .collect();
        self.outer = self.env;

        let mut parts = vec![self.query_part(node, None)];
        for next in children(node, K::NEXT_TAIL) {
            let previous = parts.last().map(|p| p.columns.clone()).unwrap_or_default();
            self.env = self.outer;
            let yields = child(&next, K::YIELD_SUBCLAUSE);
            let yields = yields.map(|y| self.yield_columns(&y, &previous));
            if yields.is_none() {
                let columns = previous.into_iter().map(|c| (c.name, c.var));
                self.rescope(self.outer, columns);
            }
            parts.push(self.query_part(&next, yields));
        }
        (self.env, self.outer) = saved;
        Query {
            at_schema,
            definitions,
            parts,
            span: node.text_range(),
        }
    }

    fn definition(&mut self, node: &Node<'_>) -> Definition {
        let kind = if has(node, K::GRAPH_KW) {
            VarKind::Graph
        } else if has(node, K::TABLE_KW) {
            VarKind::Table
        } else {
            VarKind::Value
        };
        let ty = self.type_child(node);
        let value = self.initializer(node, kind == VarKind::Value);
        let var = self.bind_child(node, kind, false);
        Definition { var, ty, value }
    }

    fn initializer(&mut self, node: &Node<'_>, is_value: bool) -> Initializer {
        if let Some(block) = child(node, K::PROCEDURE_BLOCK) {
            Initializer::Query(Box::new(self.block(&block)))
        } else if is_value {
            Initializer::Value(self.expr_child(node))
        } else {
            Initializer::Object(self.object_child(node))
        }
    }

    /// `'{' statement '}'`
    fn block(&mut self, node: &Node<'_>) -> Query {
        match child(node, K::STATEMENT) {
            Some(statement) => self.query(&statement),
            None => Query {
                at_schema: None,
                definitions: Vec::new(),
                parts: Vec::new(),
                span: node.text_range(),
            },
        }
    }

    /// Rename columns of the previous statement.
    fn yield_columns(&mut self, node: &Node<'_>, previous: &[Column]) -> Vec<YieldItem> {
        if has(node, K::STAR) {
            let columns = previous.iter().cloned();
            return columns
                .map(|c| {
                    self.push(c.name.clone(), c.var);
                    YieldItem {
                        name: c.name,
                        var: c.var,
                        span: node.text_range(),
                    }
                })
                .collect();
        }
        let items = children(node, K::YIELD_ITEM);
        items
            .map(|item| {
                let name = names(&item).next().map(|t| name_of(&t));
                let name = name.unwrap_or_default();
                let source = previous.iter().find(|c| c.name == name);
                let kind = source.map_or(VarKind::Value, |c| self.out.var(c.var).kind);
                if source.is_none() {
                    self.error(HirErrorKind::Unresolved(name.clone()), item.text_range());
                }
                self.yield_item(&item, kind)
            })
            .collect()
    }

    /// `name [AS alias]`; binds the alias.
    fn yield_item(&mut self, item: &Node<'_>, kind: VarKind) -> YieldItem {
        let source = names(item).next().map(|t| name_of(&t)).unwrap_or_default();
        let bound = names(item).last();
        let at = bound
            .as_ref()
            .map_or_else(|| item.text_range(), Token::text_range);
        let name = bound.map(|t| name_of(&t)).unwrap_or_default();
        YieldItem {
            name: source,
            var: self.bind_text(name, kind, at, false),
            span: item.text_range(),
        }
    }

    fn query_part(&mut self, node: &Node<'_>, yields: Option<Vec<YieldItem>>) -> QueryPart {
        let base = self.env;
        let first = self.linear_query(node);
        let mut rest = Vec::new();
        for tail in children(node, K::UNION_TAIL) {
            self.env = base;
            let op = set_operator(&tail);
            rest.push((op, self.linear_query(&tail)));
        }
        let columns = self.combined_columns(&first, &rest);
        QueryPart {
            yields,
            first,
            rest,
            columns,
        }
    }

    /// Check that operands of set operators agree, and name the result.
    fn combined_columns(
        &mut self,
        first: &LinearQuery,
        rest: &[(SetOp, LinearQuery)],
    ) -> Vec<Column> {
        if rest.is_empty() {
            return first.columns.clone();
        }
        let sorted = |query: &LinearQuery| {
            let mut names: Vec<_> = query.columns.iter().map(|c| c.name.clone()).collect();
            names.sort_unstable();
            names
        };
        let expected = sorted(first);
        let mut union = None;
        for (op, query) in rest {
            if sorted(query) != expected {
                self.error(HirErrorKind::ColumnMismatch, query.span);
            }
            if let SetOp::Union { all } = op
                && *union.get_or_insert(*all) != *all
            {
                self.error(HirErrorKind::MixedUnion, query.span);
            }
        }
        first
            .columns
            .iter()
            .map(|c| {
                let (kind, def) = (self.out.var(c.var).kind, self.out.var(c.var).def);
                Column {
                    name: c.name.clone(),
                    var: self.new_var(c.name.clone(), kind, def),
                }
            })
            .collect()
    }

    fn linear_query(&mut self, node: &Node<'_>) -> LinearQuery {
        let mut query = LinearQuery {
            clauses: Vec::new(),
            columns: Vec::new(),
            span: node.text_range(),
        };
        let mut finished = false;
        for clause in node.children().filter(|n| is_clause(n.kind())) {
            if finished {
                self.error(
                    HirErrorKind::Misplaced("no clause can follow the result of a query"),
                    clause.text_range(),
                );
            }
            finished |= matches!(
                clause.kind(),
                K::RETURN_CLAUSE | K::SELECT_CLAUSE | K::FINISH_CLAUSE
            );
            let result = self.clause(&clause, &mut query.clauses);
            self.open_scope(&clause);
            query.columns = result;
        }
        if let Some(last) = query.clauses.last()
            && !self.result_optional
            && !concludes(last)
        {
            self.error(HirErrorKind::NoResult, last.span);
        }
        query
    }
}

fn is_clause(kind: K) -> bool {
    !matches!(
        kind,
        K::UNION_TAIL
            | K::NEXT_TAIL
            | K::AT_SCHEMA_CLAUSE
            | K::BINDING_DEF
            | K::YIELD_SUBCLAUSE
            | K::ERROR
    )
}

/// Whether a query may end with this clause.
fn concludes(clause: &Clause) -> bool {
    match &clause.kind {
        ClauseKind::Match { .. }
        | ClauseKind::OptionalBlock(_)
        | ClauseKind::Filter(_)
        | ClauseKind::Let(_)
        | ClauseKind::For { .. }
        | ClauseKind::Page(_)
        | ClauseKind::Use(_) => false,
        ClauseKind::Project(projection) => projection.kind != ProjectionKind::With,
        _ => true,
    }
}

fn set_operator(node: &Node<'_>) -> SetOp {
    let all = has(node, K::ALL_KW);
    if has(node, K::EXCEPT_KW) {
        SetOp::Except { all }
    } else if has(node, K::INTERSECT_KW) {
        SetOp::Intersect { all }
    } else if has(node, K::OTHERWISE_KW) {
        SetOp::Otherwise
    } else {
        SetOp::Union { all }
    }
}

fn session_reset(node: &Node<'_>) -> SessionReset {
    let target = crate::cst::tokens(node).skip(2).find_map(|t| {
        Some(match t.kind() {
            K::PARAMETERS_KW => SessionReset::Parameters,
            K::SCHEMA_KW => SessionReset::Schema,
            K::GRAPH_KW => SessionReset::Graph,
            K::TIME_KW => SessionReset::TimeZone,
            K::PARAM => SessionReset::Parameter(crate::cst::param_text(t.text())),
            _ => return None,
        })
    });
    target.unwrap_or(SessionReset::All)
}
