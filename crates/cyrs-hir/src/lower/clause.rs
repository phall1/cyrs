//! Clauses.

use std::collections::BTreeSet;

use cyrs_syntax::{Node, SyntaxKind as K};

use super::catalog::catalog_path;
use super::expr::missing;
use super::{Aggregation, Cx};
use crate::cst::{child, children, exprs, has, is_name, name_of, names, tokens};
use crate::model::*;

impl Cx {
    /// Lower one clause, appending what it desugars to. Returns the result
    /// columns if it could end the query.
    pub(super) fn clause(&mut self, node: &Node<'_>, out: &mut Vec<Clause>) -> Vec<Column> {
        if self.read_only && is_write(node.kind()) {
            let message = "a query inside an expression cannot change the graph";
            self.error(HirErrorKind::Misplaced(message), node.text_range());
        }
        let mut columns = Vec::new();
        let kind = match node.kind() {
            K::MATCH_CLAUSE | K::OPTIONAL_MATCH_CLAUSE => ClauseKind::Match {
                optional: node.kind() == K::OPTIONAL_MATCH_CLAUSE,
                pattern: self.graph_pattern(node),
            },
            K::OPTIONAL_BLOCK => {
                let mut clauses = Vec::new();
                for clause in node.children() {
                    self.clause(&clause, &mut clauses);
                }
                ClauseKind::OptionalBlock(clauses)
            }
            K::WHERE_CLAUSE | K::FILTER_CLAUSE => ClauseKind::Filter(self.condition(node)),
            K::LET_CLAUSE => ClauseKind::Let(self.let_items(node)),
            K::FOR_CLAUSE | K::UNWIND_CLAUSE => self.for_clause(node),
            K::WITH_CLAUSE | K::RETURN_CLAUSE => {
                ClauseKind::Project(Box::new(self.projection(node, &mut columns)))
            }
            K::SELECT_CLAUSE => return self.select(node, out),
            K::PAGE_CLAUSE => ClauseKind::Page(self.page(node)),
            K::CALL_CLAUSE | K::OPTIONAL_CALL_CLAUSE => {
                ClauseKind::Call(self.procedure_call(node, &mut columns))
            }
            K::INLINE_CALL_CLAUSE => self.subquery(node, &mut columns),
            K::PROCEDURE_BLOCK => {
                let body = Box::new(self.block(node));
                self.export(body.columns(), &mut columns);
                ClauseKind::Subquery {
                    optional: false,
                    imports: None,
                    body,
                }
            }
            K::USE_CLAUSE => ClauseKind::Use(self.object_child(node)),
            K::CREATE_CLAUSE | K::INSERT_CLAUSE => ClauseKind::Create(self.create_pattern(node)),
            K::MERGE_CLAUSE => self.merge(node),
            K::SET_CLAUSE => ClauseKind::Set(self.set_items(node)),
            K::REMOVE_CLAUSE => ClauseKind::Remove(self.remove_items(node)),
            K::DELETE_CLAUSE => ClauseKind::Delete {
                detach: has(node, K::DETACH_KW),
                targets: exprs(node).map(|n| self.expr(&n)).collect(),
            },
            K::FINISH_CLAUSE => ClauseKind::Finish,
            _ => match self.catalog(node) {
                Some(catalog) => ClauseKind::Catalog(catalog),
                None => return columns,
            },
        };
        out.push(Clause {
            kind,
            span: node.text_range(),
        });
        // `CALL … YIELD … WHERE …`
        if matches!(node.kind(), K::CALL_CLAUSE | K::OPTIONAL_CALL_CLAUSE)
            && let Some(filter) = child(node, K::WHERE_CLAUSE)
        {
            out.push(Clause {
                kind: ClauseKind::Filter(self.condition(&filter)),
                span: filter.text_range(),
            });
        }
        columns
    }

    fn condition(&mut self, node: &Node<'_>) -> Expr {
        self.with_aggregation(Aggregation::No, |cx| {
            cx.conditional(true, |cx| cx.expr_child(node))
        })
    }

    /// The `WHERE` directly below a node.
    pub(super) fn where_child(&mut self, node: &Node<'_>) -> Option<Expr> {
        let clause = child(node, K::WHERE_CLAUSE)?;
        Some(self.condition(&clause))
    }

    /// Each item can use the ones before it.
    pub(super) fn let_items(&mut self, node: &Node<'_>) -> Vec<LetItem> {
        let nested = node.kind() == K::LET_EXPR;
        children(node, K::LET_ITEM)
            .map(|item| {
                let ty = self.type_child(&item);
                let value = self.expr_child(&item);
                let kind = self.kind_of(&value);
                let var = self.bind_child(&item, kind, nested);
                LetItem { var, ty, value }
            })
            .collect()
    }

    fn for_clause(&mut self, node: &Node<'_>) -> ClauseKind {
        let list = self.expr_child(node);
        let mut bound = children(node, K::NAME);
        let var = match bound.next() {
            Some(name) => self.bind(&name, VarKind::Value, false),
            None => self.anonymous(VarKind::Value, node.text_range()),
        };
        let index = bound.next().map(|name| {
            let first = u8::from(has(node, K::ORDINALITY_KW));
            (first, self.bind(&name, VarKind::Value, false))
        });
        ClauseKind::For { var, list, index }
    }

    fn procedure_call(&mut self, node: &Node<'_>, columns: &mut Vec<Column>) -> ProcedureCall {
        let name = child(node, K::PROCEDURE_NAME).map(|n| catalog_path(&n));
        let args = has(node, K::L_PAREN).then(|| exprs(node).map(|n| self.expr(&n)).collect());
        let yields = child(node, K::YIELD_SUBCLAUSE).filter(|y| !has(y, K::STAR));
        let yields = yields.map(|y| {
            children(&y, K::YIELD_ITEM)
                .map(|item| self.yield_item(&item, VarKind::Value))
                .collect::<Vec<_>>()
        });
        if args.is_none() && yields.is_some() {
            let message = "CALL … YIELD needs an argument list, even if it is empty";
            self.error(HirErrorKind::Invalid(message), node.text_range());
        }
        for item in yields.iter().flatten() {
            columns.push(Column {
                name: self.out.var(item.var).name.clone(),
                var: item.var,
            });
        }
        ProcedureCall {
            optional: node.kind() == K::OPTIONAL_CALL_CLAUSE,
            name: name.unwrap_or_default(),
            args,
            yields,
        }
    }

    fn subquery(&mut self, node: &Node<'_>, columns: &mut Vec<Column>) -> ClauseKind {
        let imports = child(node, K::SCOPE_CLAUSE).map(|scope| {
            let mut vars = Vec::new();
            for name in children(&scope, K::NAME) {
                vars.extend(self.resolve_name(&name));
            }
            vars
        });
        let saved = self.env;
        if let Some(imports) = &imports {
            let imports: BTreeSet<_> = imports.iter().collect();
            let mut names = self.since(None);
            names.retain(|(_, var)| imports.contains(var));
            self.rescope(None, names);
        }
        let body = match child(node, K::PROCEDURE_BLOCK) {
            Some(block) => self.block(&block),
            None => self.block(node),
        };
        self.env = saved;
        self.export(body.columns(), columns);
        ClauseKind::Subquery {
            optional: has(node, K::OPTIONAL_KW),
            imports,
            body: Box::new(body),
        }
    }

    /// Bring the columns of a nested query into scope.
    fn export(&mut self, result: &[Column], columns: &mut Vec<Column>) {
        for column in result {
            match self.lookup(&column.name) {
                // Returned unchanged: still the same variable.
                Some(outer) if outer == column.var => {}
                Some(_) => {
                    let def = self.out.var(column.var).def;
                    self.error(HirErrorKind::AlreadyBound(column.name.clone()), def);
                }
                None => self.push(column.name.clone(), column.var),
            }
            columns.push(column.clone());
        }
    }

    fn resolve_name(&mut self, node: &Node<'_>) -> Option<VarId> {
        let token = names(node).next()?;
        let name = name_of(&token);
        let var = self.lookup(&name);
        match var {
            Some(var) => self.reference(var, token.text_range(), false),
            None => self.error(HirErrorKind::Unresolved(name), token.text_range()),
        }
        var
    }

    // --- Writing ---------------------------------------------------------------

    fn merge(&mut self, node: &Node<'_>) -> ClauseKind {
        let pattern = self.merge_pattern(node);
        let (mut on_create, mut on_match) = (Vec::new(), Vec::new());
        for action in children(node, K::MERGE_ACTION) {
            let items = child(&action, K::SET_CLAUSE).map(|set| self.set_items(&set));
            let items = items.unwrap_or_default();
            if has(&action, K::CREATE_KW) {
                on_create.extend(items);
            } else {
                on_match.extend(items);
            }
        }
        ClauseKind::Merge {
            pattern,
            on_create,
            on_match,
        }
    }

    fn set_items(&mut self, node: &Node<'_>) -> Vec<SetItem> {
        let items = children(node, K::SET_ITEM);
        items.filter_map(|item| self.set_item(&item)).collect()
    }

    fn set_item(&mut self, item: &Node<'_>) -> Option<SetItem> {
        let mut parts = exprs(item);
        let target = parts.next()?;
        if let Some(labels) = child(item, K::LABEL_EXPR) {
            return Some(SetItem::Labels {
                target: self.expr(&target),
                labels: label_names(&labels),
            });
        }
        let value = parts.next();
        let lower_value = |cx: &mut Self| match &value {
            Some(value) => cx.expr(value),
            None => missing(item),
        };
        if let Some((target, key)) = self.property_target(&target) {
            let value = lower_value(self);
            return Some(SetItem::Property { target, key, value });
        }
        Some(SetItem::Map {
            target: self.expr(&target),
            value: lower_value(self),
            merge: has(item, K::PLUS),
        })
    }

    fn remove_items(&mut self, node: &Node<'_>) -> Vec<RemoveItem> {
        let mut out = Vec::new();
        for item in children(node, K::REMOVE_ITEM) {
            let Some(target) = exprs(&item).next() else {
                continue;
            };
            if let Some(labels) = child(&item, K::LABEL_EXPR) {
                out.push(RemoveItem::Labels {
                    target: self.expr(&target),
                    labels: label_names(&labels),
                });
            } else if let Some((target, key)) = self.property_target(&target) {
                out.push(RemoveItem::Property { target, key });
            } else {
                self.error(
                    HirErrorKind::Invalid("REMOVE takes a property or a label"),
                    item.text_range(),
                );
            }
        }
        out
    }

    /// Split `a.b.key` or `a[key]` into element and property.
    fn property_target(&mut self, node: &Node<'_>) -> Option<(Expr, PropertyKey)> {
        match node.kind() {
            K::PROP_ACCESS_EXPR => {
                let key = names(node).last().map(|t| name_of(&t))?;
                Some((self.expr_child(node), PropertyKey::Name(key)))
            }
            K::SUBSCRIPT_EXPR => {
                let mut parts = exprs(node);
                let base = parts.next()?;
                let key = parts.next()?;
                Some((self.expr(&base), PropertyKey::Computed(self.expr(&key))))
            }
            _ => None,
        }
    }

    // --- SELECT ---------------------------------------------------------------------

    /// `SELECT … FROM … WHERE …` runs its parts in the order `FROM`,
    /// `WHERE`, `SELECT`, so it lowers to those clauses.
    fn select(&mut self, node: &Node<'_>, out: &mut Vec<Clause>) -> Vec<Column> {
        let body = child(node, K::RETURN_BODY);
        let source = body.as_ref().and_then(|b| child(b, K::SELECT_SOURCE));
        for part in source.iter().flat_map(Node::children) {
            let at = part.text_range();
            match part.kind() {
                K::MATCH_CLAUSE
                | K::OPTIONAL_MATCH_CLAUSE
                | K::OPTIONAL_BLOCK
                | K::PROCEDURE_BLOCK => {
                    self.clause(&part, out);
                }
                _ => {
                    let graph = self.object(&part);
                    out.push(Clause {
                        kind: ClauseKind::Use(graph),
                        span: at,
                    });
                }
            }
        }
        if let Some(filter) = body.as_ref().and_then(|b| child(b, K::WHERE_CLAUSE)) {
            out.push(Clause {
                kind: ClauseKind::Filter(self.condition(&filter)),
                span: filter.text_range(),
            });
        }
        let mut columns = Vec::new();
        let projection = self.projection(node, &mut columns);
        out.push(Clause {
            kind: ClauseKind::Project(Box::new(projection)),
            span: node.text_range(),
        });
        columns
    }
}

fn is_write(kind: K) -> bool {
    matches!(
        kind,
        K::CREATE_CLAUSE
            | K::INSERT_CLAUSE
            | K::MERGE_CLAUSE
            | K::SET_CLAUSE
            | K::REMOVE_CLAUSE
            | K::DELETE_CLAUSE
            | K::CATALOG_CREATE_SCHEMA_STMT
            | K::CATALOG_CREATE_GRAPH_STMT
            | K::CATALOG_CREATE_GRAPH_TYPE_STMT
            | K::CATALOG_DROP_STMT
    )
}

/// Labels of `:A:B`, `IS A&B`.
pub(super) fn label_names(node: &Node<'_>) -> Vec<smol_str::SmolStr> {
    tokens(node)
        .skip(1)
        .filter(|t| is_name(t.kind()))
        .map(|t| name_of(&t))
        .collect()
}
