//! `WITH`, `RETURN`, `SELECT`: projection, grouping, ordering.

use std::collections::HashSet;

use cyrs_syntax::{SyntaxKind as K, SyntaxNode, TextRange};
use smol_str::SmolStr;

use super::{Aggregation, Cx};
use crate::cst::{child, children, exprs, has, name_text, names, tokens};
use crate::model::*;
use crate::visit::{any_expr, for_each_child};

impl Cx {
    pub(super) fn projection(
        &mut self,
        node: &SyntaxNode,
        columns: &mut Vec<Column>,
    ) -> Projection {
        let kind = match node.kind() {
            K::WITH_CLAUSE => ProjectionKind::With,
            K::SELECT_CLAUSE => ProjectionKind::Select,
            _ => ProjectionKind::Return,
        };
        let distinct = has(node, K::DISTINCT_KW);
        let body = child(node, K::RETURN_BODY).unwrap_or_else(|| node.clone());
        let mut star = None;
        let items = child(&body, K::RETURN_ITEMS);
        let excluded = child(&body, K::RETURN_EXCLUDE);
        let items = self.with_aggregation(Aggregation::Yes, |cx| {
            let mut out = Vec::new();
            for item in items.iter().flat_map(|n| children(n, K::RETURN_ITEM)) {
                if has(&item, K::STAR) {
                    star = Some(item.text_range());
                    cx.expand_star(&item, kind, &mut out);
                } else {
                    out.push(cx.projection_item(&item, kind));
                }
            }
            out
        });
        let items = self.exclude(items, excluded.as_ref());
        self.check_columns(&items);

        let group_by = child(&body, K::GROUP_BY).map(|group| {
            exprs(&group)
                .map(|n| self.grouping_key(&n, &items))
                .collect::<Vec<_>>()
        });
        let grouped = items.iter().any(|item| has_aggregate(&item.expr));
        let having = child(&body, K::HAVING_CLAUSE);
        self.check_where_position(&body, kind);

        // `HAVING`, `WHERE` and `ORDER BY` see the input and the output.
        for item in &items {
            self.push(item.name.clone(), item.var);
        }
        let mut projection = Projection {
            kind,
            distinct,
            star,
            items,
            aggregates: group_by.is_some() || grouped,
            group_by,
            filter: None,
            page: Page::default(),
        };
        let filter = having
            .or_else(|| child(&body, K::WHERE_CLAUSE).filter(|_| kind == ProjectionKind::With));
        projection.filter = filter.map(|clause| {
            let mode = if projection.aggregates {
                Aggregation::Yes
            } else {
                Aggregation::No
            };
            self.with_aggregation(mode, |cx| cx.expr_child(&clause))
        });
        // An `ORDER BY` may introduce an aggregate only next to another.
        projection.page = self.with_aggregation(Aggregation::Yes, |cx| cx.page(&body));
        self.check_grouping(&mut projection);
        self.open_scope(node);

        // Only the output, and enclosing queries, remain visible.
        let output = projection.items.iter();
        self.rescope(self.outer, output.map(|item| (item.name.clone(), item.var)));
        if kind != ProjectionKind::With {
            let output = projection.items.iter();
            columns.extend(output.map(|item| Column {
                name: item.name.clone(),
                var: item.var,
            }));
        }
        projection
    }

    /// The `WHERE` of a `WITH` applies last, so it comes last.
    fn check_where_position(&mut self, body: &SyntaxNode, kind: ProjectionKind) {
        let last = body.children().last().map(|n| n.text_range());
        for clause in children(body, K::WHERE_CLAUSE) {
            if kind == ProjectionKind::With && last != Some(clause.text_range()) {
                let message = "WHERE comes last in WITH, after ORDER BY, SKIP and LIMIT";
                self.error(HirErrorKind::Misplaced(message), clause.text_range());
            }
        }
    }

    fn projection_item(&mut self, item: &SyntaxNode, kind: ProjectionKind) -> ProjectionItem {
        let expr = self.expr_child(item);
        let alias = has(item, K::AS_KW).then(|| names(item).last()).flatten();
        let passed_through = match expr.kind {
            ExprKind::Var(var) => Some((self.out.var(var).name.clone(), var)),
            _ => None,
        };
        let name = match (&alias, &passed_through) {
            (Some(alias), _) => name_text(alias),
            (None, Some((name, _))) => name.clone(),
            (None, None) => {
                if kind == ProjectionKind::With {
                    self.error(HirErrorKind::MissingAlias, expr.span);
                }
                SmolStr::new(item.text().to_string().trim())
            }
        };
        let at = alias.map_or(expr.span, |t| t.text_range());
        let var = match passed_through {
            Some((source, var)) if source == name => {
                if at != expr.span {
                    self.reference(var, at, false);
                }
                var
            }
            _ => {
                let var = self.new_var(name.clone(), self.kind_of(&expr), at);
                if at != expr.span {
                    self.reference(var, at, true);
                }
                var
            }
        };
        ProjectionItem {
            expr,
            name,
            var,
            span: item.text_range(),
        }
    }

    /// Replace `*` by the visible variables of this query.
    fn expand_star(
        &mut self,
        item: &SyntaxNode,
        kind: ProjectionKind,
        out: &mut Vec<ProjectionItem>,
    ) {
        let at = item.text_range();
        let mut names = HashSet::new();
        let mut visible = self.since(self.outer);
        visible.reverse();
        // A later binding hides an earlier one.
        visible.retain(|(name, _)| names.insert(name.clone()));
        let items = visible.into_iter().rev().map(|(name, var)| ProjectionItem {
            expr: Expr {
                kind: ExprKind::Var(var),
                span: at,
            },
            name,
            var,
            span: at,
        });
        let items: Vec<_> = items.collect();
        if items.is_empty() && kind != ProjectionKind::With {
            self.error(HirErrorKind::NothingToProject, at);
        }
        out.extend(items);
    }

    fn exclude(
        &mut self,
        mut items: Vec<ProjectionItem>,
        clause: Option<&SyntaxNode>,
    ) -> Vec<ProjectionItem> {
        for name in clause.iter().flat_map(|c| children(c, K::NAME)) {
            let Some(token) = names(&name).next() else {
                continue;
            };
            let text = name_text(&token);
            let position = items.iter().position(|item| item.name == text);
            match position {
                Some(i) => {
                    let removed = items.remove(i);
                    self.reference(removed.var, token.text_range(), false);
                }
                None => self.error(HirErrorKind::Unresolved(text), token.text_range()),
            }
        }
        items
    }

    fn check_columns(&mut self, items: &[ProjectionItem]) {
        if items.len() < 2 {
            return;
        }
        let mut names = HashSet::new();
        for item in items {
            if !names.insert(&item.name) {
                self.error(HirErrorKind::DuplicateColumn(item.name.clone()), item.span);
            }
        }
    }

    pub(super) fn page(&mut self, node: &SyntaxNode) -> Page {
        let mut page = Page::default();
        for item in child(node, K::ORDER_BY)
            .iter()
            .flat_map(|n| children(n, K::ORDER_ITEM))
        {
            let nulls = child(&item, K::NULL_ORDERING);
            page.order_by.push(SortKey {
                expr: self.expr_child(&item),
                descending: tokens(&item)
                    .any(|t| matches!(t.kind(), K::DESC_KW | K::DESCENDING_KW)),
                nulls_first: nulls.map(|n| has(&n, K::FIRST_KW)),
            });
        }
        let offset = child(node, K::SKIP_SUBCLAUSE);
        page.offset = offset.map(|n| self.row_count(&n, "OFFSET"));
        let limit = child(node, K::LIMIT_SUBCLAUSE);
        page.limit = limit.map(|n| self.row_count(&n, "LIMIT"));
        page
    }

    /// `SKIP` and `LIMIT` are evaluated once, before any row.
    fn row_count(&mut self, node: &SyntaxNode, clause: &'static str) -> Expr {
        let count = self.with_aggregation(Aggregation::No, |cx| cx.expr_child(node));
        if any_expr(&count, &mut |e| matches!(e.kind, ExprKind::Var(_))) {
            self.error(HirErrorKind::NotConstant(clause), count.span);
        } else if matches!(count.kind, ExprKind::Literal(Literal::Int(n)) if n < 0) {
            self.error(HirErrorKind::Negative(clause), count.span);
        }
        count
    }

    /// A grouping key: an expression over the input, or the name of a column
    /// that is one (`RETURN n.city AS city, count(*) GROUP BY city`).
    fn grouping_key(&mut self, node: &SyntaxNode, items: &[ProjectionItem]) -> Expr {
        let name = names(node).next().filter(|_| node.kind() == K::VAR_EXPR);
        let name = name
            .map(|t| name_text(&t))
            .filter(|name| self.lookup(name).is_none());
        let is_column =
            |i: &&ProjectionItem| Some(&i.name) == name.as_ref() && !has_aggregate(&i.expr);
        match items.iter().find(is_column) {
            Some(item) => {
                self.reference(item.var, node.text_range(), false);
                Expr {
                    span: node.text_range(),
                    ..item.expr.clone()
                }
            }
            None => self.expr(node),
        }
    }

    // --- Grouping ---------------------------------------------------------------------

    /// After grouping, only keys, aggregates and output columns have a
    /// value. Rewrites repeated output expressions to the column.
    fn check_grouping(&mut self, projection: &mut Projection) {
        if !projection.aggregates && !projection.distinct {
            for key in &projection.page.order_by {
                if has_aggregate(&key.expr) {
                    self.error(
                        HirErrorKind::Misplaced(
                            "ORDER BY can only use aggregates that the query returns",
                        ),
                        key.expr.span,
                    );
                }
            }
            return;
        }
        let items = &projection.items;
        let mut problems = Vec::new();
        if projection.aggregates {
            let keys: Vec<&Expr> = match &projection.group_by {
                Some(keys) => keys.iter().collect(),
                None => items
                    .iter()
                    .map(|item| &item.expr)
                    .filter(|e| is_simple(e))
                    .collect(),
            };
            for item in items {
                if projection.group_by.is_some() || has_aggregate(&item.expr) {
                    ungrouped(
                        &self.out.vars,
                        item.expr.span,
                        &item.expr,
                        &keys,
                        &[],
                        &mut problems,
                    );
                }
            }
        }
        for span in problems.drain(..) {
            self.error(HirErrorKind::NotGrouped, span);
        }

        let explicit = projection.group_by.is_some();
        // After DISTINCT not even the keys are left.
        let keys = projection.group_by.clone().filter(|_| !projection.distinct);
        let keys: Vec<Expr> = keys.unwrap_or_default();
        let trailing = projection
            .filter
            .iter_mut()
            .map(|filter| (filter, true))
            .chain(
                projection
                    .page
                    .order_by
                    .iter_mut()
                    .map(|key| (&mut key.expr, explicit)),
            );
        for (expr, may_aggregate) in trailing {
            use_columns(expr, &projection.items, true);
            let keys: Vec<&Expr> = keys.iter().collect();
            let items = &projection.items;
            ungrouped(&self.out.vars, expr.span, expr, &keys, items, &mut problems);
            if !may_aggregate && has_aggregate(expr) {
                self.out.errors.push(HirError {
                    kind: HirErrorKind::Misplaced(
                        "ORDER BY can only use aggregates that the query returns",
                    ),
                    span: expr.span,
                });
            }
        }
        for span in problems {
            let hidden = self.out.refs.iter().rev().find(|r| r.span == span);
            let name = hidden.map(|r| self.out.var(r.var).name.clone());
            self.error(HirErrorKind::Unresolved(name.unwrap_or_default()), span);
        }
    }
}

/// Whether an expression aggregates over rows.
pub(crate) fn has_aggregate(expr: &Expr) -> bool {
    any_expr(
        expr,
        &mut |e| matches!(&e.kind, ExprKind::Aggregate(a) if !a.within_row),
    )
}

/// Collect variables that are neither inside an aggregate nor part of a
/// grouping key or output column. Variables defined within `root`, such as
/// those of comprehensions, need no grouping.
fn ungrouped(
    vars: &[Var],
    root: TextRange,
    expr: &Expr,
    keys: &[&Expr],
    items: &[ProjectionItem],
    out: &mut Vec<TextRange>,
) {
    if keys.contains(&expr) {
        return;
    }
    match &expr.kind {
        ExprKind::Aggregate(a) if !a.within_row => {}
        ExprKind::Var(var) => {
            let is_local = root.contains_range(vars[var.0 as usize].def);
            if !is_local && !items.iter().any(|item| item.var == *var) {
                out.push(expr.span);
            }
        }
        _ => for_each_child(expr, &mut |child| {
            ungrouped(vars, root, child, keys, items, out);
        }),
    }
}

/// A variable or a property of one. Only these are recognised as grouping
/// keys inside a larger expression.
fn is_simple(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Var(_) => true,
        ExprKind::Prop(base, _) => is_simple(base),
        _ => false,
    }
}

/// Replace an expression that repeats an output column by that column. Below
/// the root this applies to grouping keys and aggregates only.
fn use_columns(expr: &mut Expr, items: &[ProjectionItem], root: bool) {
    let eligible = root || is_simple(expr) || matches!(expr.kind, ExprKind::Aggregate(_));
    if eligible && let Some(item) = items.iter().find(|item| item.expr == *expr) {
        expr.kind = ExprKind::Var(item.var);
        return;
    }
    crate::visit::for_each_child_mut(expr, &mut |child| use_columns(child, items, false));
}
