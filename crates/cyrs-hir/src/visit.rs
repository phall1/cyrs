//! Walking expressions and patterns.

#[allow(clippy::wildcard_imports)]
use crate::model::*;

macro_rules! children {
    ($name:ident, $page:ident, $iter:ident $(, $m:tt)?) => {
        /// Call `f` on every direct sub-expression, including those in
        /// patterns, but not on nested queries.
        pub fn $name(expr: &$($m)? Expr, f: &mut dyn FnMut(&$($m)? Expr)) {
            match &$($m)? expr.kind {
                ExprKind::Error
                | ExprKind::Literal(_)
                | ExprKind::Var(_)
                | ExprKind::Param(_)
                | ExprKind::CaseOperand
                | ExprKind::ExistsQuery(_)
                | ExprKind::ValueQuery(_) => {}
                ExprKind::Prop(base, _) | ExprKind::Unary(_, base) | ExprKind::Cast(base, _) => {
                    f(base);
                }
                ExprKind::Index(a, b) | ExprKind::Binary(_, a, b) => {
                    f(a);
                    f(b);
                }
                ExprKind::Slice(base, from, to) => {
                    f(base);
                    for e in from.$iter() {
 f(e);
 }
                    for e in to.$iter() {
 f(e);
 }
                }
                ExprKind::List(items) | ExprKind::Path(items) => items.$iter().for_each(f),
                ExprKind::Map(entries) => entries.$iter().for_each(|(_, e)| f(e)),
                ExprKind::MapProjection(base, items) => {
                    f(base);
                    for item in items {
                        if let MapItem::Entry(_, value) = item {
                            f(value);
                        }
                    }
                }
                ExprKind::Call { args, .. } => args.$iter().for_each(f),
                ExprKind::Aggregate(aggregate) => aggregate.args.$iter().for_each(f),
                ExprKind::Is { operand, test, .. } => {
                    f(operand);
                    if let Predicate::SourceOf(e) | Predicate::DestinationOf(e) = test {
                        f(e);
                    }
                }
                ExprKind::Case {
                    operand,
                    arms,
                    otherwise,
                } => {
                    for e in operand.$iter() {
 f(e);
 }
                    for (condition, result) in arms {
                        f(condition);
                        f(result);
                    }
                    for e in otherwise.$iter() {
 f(e);
 }
                }
                ExprKind::ListComprehension {
                    list,
                    filter,
                    value,
                    ..
                } => {
                    f(list);
                    for e in filter.$iter() {
 f(e);
 }
                    for e in value.$iter() {
 f(e);
 }
                }
                ExprKind::ListPredicate { list, filter, .. } => {
                    f(list);
                    for e in filter.$iter() {
 f(e);
 }
                }
                ExprKind::PatternComprehension { pattern, value } => {
                    $page(pattern, f);
                    f(value);
                }
                ExprKind::Exists(pattern) => $page(pattern, f),
                ExprKind::Graph(object) => {
                    if let ObjectRef::Expr(e) = &$($m)? **object {
                        f(e);
                    }
                }
                ExprKind::Table(table) => match &$($m)? **table {
                    Initializer::Object(ObjectRef::Expr(e)) => f(e),
                    Initializer::Value(e) => f(e),
                    Initializer::Object(_) | Initializer::Query(_) => {}
                },
                ExprKind::Let(items, body) => {
                    for item in items.$iter() {
 f(&$($m)? item.value);
 }
                    f(body);
                }
            }
        }

        /// Call `f` on every expression directly in a pattern.
        pub fn $page(pattern: &$($m)? GraphPattern, f: &mut dyn FnMut(&$($m)? Expr)) {
            fn node(node: &$($m)? NodePattern, f: &mut dyn FnMut(&$($m)? Expr)) {
                node.props.$iter().for_each(|(_, e)| f(e));
                for e in node.filter.$iter() {
 f(e);
 }
            }
            fn term(path: &$($m)? PathTerm, f: &mut dyn FnMut(&$($m)? Expr)) {
                node(&$($m)? path.start, f);
                for (step, end) in &$($m)? path.steps {
                    match step {
                        PathStep::Edge(edge) => {
                            edge.props.$iter().for_each(|(_, e)| f(e));
                            for e in edge.filter.$iter() {
 f(e);
 }
                        }
                        PathStep::Same => {}
                        PathStep::Group(group) => {
                            term(&$($m)? group.term, f);
                            for e in group.filter.$iter() {
 f(e);
 }
                        }
                        PathStep::Union { terms, .. } => {
                            for t in terms.$iter() {
 term(t, f);
 }
                        }
                    }
                    node(end, f);
                }
            }
            pattern.paths.$iter().for_each(|p| term(&$($m)? p.term, f));
            for e in pattern.filter.$iter() {
 f(e);
 }
        }
    };
}

children!(for_each_child, for_each_pattern_expr, iter);
children!(for_each_child_mut, for_each_pattern_expr_mut, iter_mut, mut);

/// Whether `test` holds for an expression or anything below it, not looking
/// into nested queries.
pub fn any_expr(expr: &Expr, test: &mut dyn FnMut(&Expr) -> bool) -> bool {
    if test(expr) {
        return true;
    }
    let mut found = false;
    for_each_child(expr, &mut |child| found = found || any_expr(child, test));
    found
}

/// Call `f` on the expressions directly in a clause, not on nested clauses.
pub fn for_each_clause_expr(clause: &Clause, f: &mut dyn FnMut(&Expr)) {
    let object = |object: &ObjectRef, f: &mut dyn FnMut(&Expr)| {
        if let ObjectRef::Expr(e) = object {
            f(e);
        }
    };
    let type_source = |source: &GraphTypeSource, f: &mut dyn FnMut(&Expr)| {
        if let GraphTypeSource::Like(graph) = source {
            object(graph, f);
        }
    };
    match &clause.kind {
        ClauseKind::Match { pattern, .. } => for_each_pattern_expr(pattern, f),
        ClauseKind::Filter(e) => f(e),
        ClauseKind::Let(items) => items.iter().for_each(|item| f(&item.value)),
        ClauseKind::For { list, .. } => f(list),
        ClauseKind::Project(p) => {
            p.items.iter().for_each(|item| f(&item.expr));
            p.group_by.iter().flatten().for_each(&mut *f);
            p.filter.iter().for_each(&mut *f);
            for_each_page_expr(&p.page, f);
        }
        ClauseKind::Page(page) => for_each_page_expr(page, f),
        ClauseKind::Call(call) => call.args.iter().flatten().for_each(f),
        ClauseKind::Use(graph) => object(graph, f),
        ClauseKind::Create(paths) => paths.iter().for_each(|p| for_each_path_expr(p, f)),
        ClauseKind::Merge {
            pattern,
            on_create,
            on_match,
        } => {
            for_each_path_expr(pattern, f);
            on_create
                .iter()
                .chain(on_match)
                .for_each(|i| set_item(i, f));
        }
        ClauseKind::Set(items) => items.iter().for_each(|i| set_item(i, f)),
        ClauseKind::Remove(items) => {
            for item in items {
                match item {
                    RemoveItem::Property { target, key } => {
                        f(target);
                        computed_key(key, f);
                    }
                    RemoveItem::Labels { target, .. } => f(target),
                }
            }
        }
        ClauseKind::Delete { targets, .. } => targets.iter().for_each(f),
        ClauseKind::Catalog(Catalog::CreateGraph { ty, copy_of, .. }) => {
            type_source(ty, f);
            if let Some(graph) = copy_of {
                object(graph, f);
            }
        }
        ClauseKind::Catalog(Catalog::CreateGraphType { source, .. }) => type_source(source, f),
        ClauseKind::Catalog(_)
        | ClauseKind::OptionalBlock(_)
        | ClauseKind::Subquery { .. }
        | ClauseKind::Finish => {}
    }
}

fn for_each_page_expr(page: &Page, f: &mut dyn FnMut(&Expr)) {
    page.order_by.iter().for_each(|key| f(&key.expr));
    page.offset.iter().chain(&page.limit).for_each(f);
}

fn computed_key(key: &PropertyKey, f: &mut dyn FnMut(&Expr)) {
    if let PropertyKey::Computed(e) = key {
        f(e);
    }
}

fn set_item(item: &SetItem, f: &mut dyn FnMut(&Expr)) {
    match item {
        SetItem::Property { target, key, value } => {
            f(target);
            computed_key(key, f);
            f(value);
        }
        SetItem::Map { target, value, .. } => {
            f(target);
            f(value);
        }
        SetItem::Labels { target, .. } => f(target),
    }
}

fn for_each_path_expr(path: &PathPattern, f: &mut dyn FnMut(&Expr)) {
    for element in path.term.elements() {
        element.props().iter().for_each(|(_, e)| f(e));
        element.filter().into_iter().for_each(&mut *f);
    }
}

/// A node or edge in a path.
#[derive(Debug, Clone, Copy)]
pub enum Element<'a> {
    /// A node.
    Node(&'a NodePattern),
    /// An edge.
    Edge(&'a EdgePattern),
}

impl<'a> Element<'a> {
    /// Its variable.
    #[must_use]
    pub fn var(self) -> VarId {
        match self {
            Element::Node(n) => n.var,
            Element::Edge(e) => e.var,
        }
    }

    /// Its label expression.
    #[must_use]
    pub fn labels(self) -> Option<&'a LabelExpr> {
        match self {
            Element::Node(n) => n.labels.as_ref(),
            Element::Edge(e) => e.labels.as_ref(),
        }
    }

    /// Its inline properties.
    #[must_use]
    pub fn props(self) -> &'a [(smol_str::SmolStr, Expr)] {
        match self {
            Element::Node(n) => &n.props,
            Element::Edge(e) => &e.props,
        }
    }

    /// Its `WHERE`.
    #[must_use]
    pub fn filter(self) -> Option<&'a Expr> {
        match self {
            Element::Node(n) => n.filter.as_ref(),
            Element::Edge(e) => e.filter.as_ref(),
        }
    }

    /// Its source range.
    #[must_use]
    pub fn span(self) -> cyrs_syntax::TextRange {
        match self {
            Element::Node(n) => n.span,
            Element::Edge(e) => e.span,
        }
    }
}

impl PathTerm {
    /// Every node and edge in the path, including those in groups and
    /// alternatives, in source order.
    #[must_use]
    pub fn elements(&self) -> Vec<Element<'_>> {
        fn walk<'a>(term: &'a PathTerm, out: &mut Vec<Element<'a>>) {
            out.push(Element::Node(&term.start));
            for (step, end) in &term.steps {
                match step {
                    PathStep::Edge(edge) => out.push(Element::Edge(edge)),
                    PathStep::Same => {}
                    PathStep::Group(group) => walk(&group.term, out),
                    PathStep::Union { terms, .. } => terms.iter().for_each(|t| walk(t, out)),
                }
                out.push(Element::Node(end));
            }
        }
        let mut out = Vec::new();
        walk(self, &mut out);
        out
    }
}
