//! Expressions.

use cyrs_syntax::{Node, SyntaxKind as K, TextRange, Token};
use smol_str::{SmolStr, ToSmolStr, format_smolstr};

use super::pattern::label_expr;
use super::{Aggregation, Cx};
use crate::cst::{
    bytes, child, children, exprs, float, has, integer, name_of, names, param_text, tokens, unquote,
};
use crate::model::*;
use crate::visit::any_expr;

/// Functions that combine many rows into one value.
#[must_use]
pub fn is_aggregate(name: &str) -> bool {
    const AGGREGATES: [&str; 15] = [
        "avg",
        "collect",
        "collect_list",
        "count",
        "max",
        "min",
        "percentile_cont",
        "percentile_disc",
        "percentilecont",
        "percentiledisc",
        "stddev_pop",
        "stddev_samp",
        "stdev",
        "stdevp",
        "sum",
    ];
    AGGREGATES
        .iter()
        .any(|known| known.eq_ignore_ascii_case(name))
}

fn boxed(expr: Expr) -> Box<Expr> {
    Box::new(expr)
}

fn binary(op: BinaryOp, lhs: Expr, rhs: Expr) -> ExprKind {
    ExprKind::Binary(op, boxed(lhs), boxed(rhs))
}

/// `parts` joined by an associative operator, as a tree of minimal height.
fn balanced(op: BinaryOp, parts: &mut impl Iterator<Item = Expr>, count: usize) -> Expr {
    if count == 1 {
        return parts.next().expect("`count` parts are left");
    }
    let left = count.div_ceil(2);
    let lhs = balanced(op, parts, left);
    let rhs = balanced(op, parts, count - left);
    Expr {
        span: lhs.span.cover(rhs.span),
        kind: binary(op, lhs, rhs),
    }
}

/// The operator of an `AND`, `OR` or `XOR`.
fn logic(node: &Node<'_>) -> Option<BinaryOp> {
    let is_logic = |op: &BinaryOp| matches!(op, BinaryOp::And | BinaryOp::Or | BinaryOp::Xor);
    let node = Some(node).filter(|n| n.kind() == K::BINARY_EXPR)?;
    operator(node).filter(is_logic)
}

fn string(text: impl Into<SmolStr>) -> ExprKind {
    ExprKind::Literal(Literal::String(text.into()))
}

impl Cx {
    /// Runs `f` for a `WHERE` condition, or for something else.
    pub(super) fn conditional<T>(&mut self, yes: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::replace(&mut self.is_condition, yes);
        let value = f(self);
        self.is_condition = saved;
        value
    }

    /// The first expression below a node.
    pub(super) fn expr_child(&mut self, node: &Node<'_>) -> Expr {
        match exprs(node).next() {
            Some(expr) => self.expr(&expr),
            None => missing(node),
        }
    }

    fn optional(&mut self, node: Option<Node<'_>>, parent: &Node<'_>) -> Expr {
        match node {
            Some(node) => self.expr(&node),
            None => missing(parent),
        }
    }

    /// What a variable defined as `expr` is bound to.
    pub(super) fn kind_of(&self, expr: &Expr) -> VarKind {
        match &expr.kind {
            ExprKind::Var(var) => {
                let var = self.out.var(*var);
                match var.degree {
                    Degree::One | Degree::Optional => var.kind,
                    Degree::Group | Degree::List => VarKind::Value,
                }
            }
            ExprKind::Path(_) => VarKind::Path,
            ExprKind::Graph(_) => VarKind::Graph,
            ExprKind::Table(_) => VarKind::Table,
            _ => VarKind::Value,
        }
    }

    /// An expression that extends no other to the right.
    fn innermost(&mut self, node: &Node<'_>) -> Expr {
        self.is_condition &= match node.kind() {
            K::PAREN_EXPR | K::PATTERN_PREDICATE => true,
            K::UNARY_EXPR => has(node, K::NOT_KW),
            _ => false,
        };
        // Parentheses only group; the inner expression keeps its own span.
        if node.kind() == K::PAREN_EXPR {
            return self.expr_child(node);
        }
        Expr {
            kind: self.expr_kind(node),
            span: node.text_range(),
        }
    }

    pub(super) fn expr(&mut self, node: &Node<'_>) -> Expr {
        // Chains such as `a + b + c` and `a.b.c` nest to the left and can be
        // long, so walk down them without recursion.
        let mut chain = Vec::new();
        let mut innermost = *node;
        while let Some(operand) = self.left_operand(&innermost) {
            chain.push(std::mem::replace(&mut innermost, operand));
        }
        // The operands of these are conditions if the whole is one.
        let is_condition = std::mem::take(&mut self.is_condition);
        let logical = chain.iter().take_while(|n| logic(n).is_some()).count();
        let logical = if is_condition { logical } else { 0 };
        let mut value = self.conditional(is_condition && logical == chain.len(), |cx| {
            cx.innermost(&innermost)
        });
        while let Some(node) = chain.pop() {
            let is_condition = chain.len() < logical;
            let Some(op) = logic(&node) else {
                let span = node.text_range();
                let kind = self.with_operand(&node, value);
                value = Expr { kind, span };
                continue;
            };
            let mut parts = vec![value];
            let mut add = |node: &Node<'_>| {
                self.conditional(is_condition, |cx| cx.logic_operand(op, node, &mut parts))
            };
            let mut regrouped = add(&node);
            while regrouped.is_empty()
                && let Some(node) = chain.pop_if(|node| logic(node) == Some(op))
            {
                regrouped = add(&node);
            }
            let count = parts.len();
            value = balanced(op, &mut parts.into_iter(), count);
            if !regrouped.is_empty() {
                let count = regrouped.len() + 1;
                let mut parts = std::iter::once(value).chain(regrouped);
                value = balanced(BinaryOp::Xor, &mut parts, count);
            }
        }
        value
    }

    /// Adds the right operand of `node`, an `op`, to `parts`.
    ///
    /// The tree has `a OR (b XOR c)`, as openCypher says. In GQL `OR` and
    /// `XOR` are equals, so it is `(a OR b) XOR c`: then this adds `b` and
    /// returns `c`, and whatever else there is an `XOR` in front of.
    fn logic_operand(&mut self, op: BinaryOp, node: &Node<'_>, parts: &mut Vec<Expr>) -> Vec<Expr> {
        let is_xor = |node: &Node<'_>| logic(node) == Some(BinaryOp::Xor);
        let mut first = exprs(node).nth(1);
        let mut chain = Vec::new();
        if op == BinaryOp::Or && self.dialect == DialectMode::GqlAligned {
            while let Some(xor) = first.take_if(|n| is_xor(n)) {
                first = exprs(&xor).next();
                chain.push(xor);
            }
        }
        if !chain.is_empty() {
            self.error(HirErrorKind::OrBeforeXor, node.text_range());
        }
        parts.push(self.optional(first, node));
        let rest = chain.iter().rev();
        rest.map(|xor| self.right_operand(xor)).collect()
    }

    /// The operand that `node` extends to the right.
    fn left_operand<'t>(&self, node: &Node<'t>) -> Option<Node<'t>> {
        let extends = matches!(
            node.kind(),
            K::PROP_ACCESS_EXPR
                | K::INDEX_EXPR
                | K::SUBSCRIPT_EXPR
                | K::BINARY_EXPR
                | K::REGEX_MATCH_EXPR
                | K::IN_EXPR
                | K::STRING_OP_EXPR
                | K::IS_NULL_EXPR
                | K::TRUTH_VALUE_PREDICATE
                | K::IS_TYPED_EXPR
                | K::NORMALIZED_PREDICATE
                | K::DIRECTED_PREDICATE
                | K::LABEL_PREDICATE
                | K::ENDPOINT_PREDICATE
                | K::TYPE_CAST_EXPR
        );
        let operand = exprs(node).next().filter(|_| extends)?;
        let is_constructor =
            node.kind() == K::INDEX_EXPR && self.is_free_word(&operand, &["LIST", "ARRAY", "PATH"]);
        (!is_constructor).then_some(operand)
    }

    fn right_operand(&mut self, node: &Node<'_>) -> Expr {
        let operand = exprs(node).nth(1);
        self.optional(operand, node)
    }

    /// The value of a node whose [`Self::left_operand`] is `operand`.
    fn with_operand(&mut self, node: &Node<'_>, operand: Expr) -> ExprKind {
        match node.kind() {
            K::PROP_ACCESS_EXPR => match names(node).last() {
                Some(key) => ExprKind::Prop(boxed(operand), name_of(&key)),
                None => ExprKind::Error,
            },
            K::INDEX_EXPR | K::SUBSCRIPT_EXPR => {
                ExprKind::Index(boxed(operand), boxed(self.right_operand(node)))
            }
            K::BINARY_EXPR | K::REGEX_MATCH_EXPR | K::IN_EXPR | K::STRING_OP_EXPR => {
                self.binary(node, operand)
            }
            K::TYPE_CAST_EXPR => match self.type_child(node) {
                Some(ty) => ExprKind::Cast(boxed(operand), ty),
                None => ExprKind::Error,
            },
            _ => self.predicate(node, operand),
        }
    }

    fn expr_kind(&mut self, node: &Node<'_>) -> ExprKind {
        match node.kind() {
            K::LITERAL_EXPR => self.literal(node, false),
            K::TYPED_TEMPORAL_LITERAL => temporal(node),
            K::PARAM_EXPR => tokens(node)
                .next()
                .map_or(ExprKind::Error, |t| ExprKind::Param(param_text(t.text()))),
            K::VAR_EXPR => self.variable(node),
            K::INDEX_EXPR => self.constructor(node),
            K::SLICE_EXPR => self.slice(node),
            K::LIST_LITERAL => ExprKind::List(self.all(node)),
            K::PATH_CONSTRUCTOR => {
                let elements = self.all(node);
                if elements.len().is_multiple_of(2) {
                    let message = "a path is a node, or nodes with an edge between each two";
                    self.error(HirErrorKind::Invalid(message), node.text_range());
                }
                ExprKind::Path(elements)
            }
            K::MAP_LITERAL => ExprKind::Map(self.map_entries(node)),
            K::MAP_PROJECTION => self.map_projection(node),
            K::FUNCTION_CALL => self.call(node),
            K::UNARY_EXPR => self.unary(node),
            K::CAST_EXPR => {
                let operand = self.expr_child(node);
                match self.type_child(node) {
                    Some(ty) => ExprKind::Cast(boxed(operand), ty),
                    None => ExprKind::Error,
                }
            }
            K::CASE_EXPR => self.case(node),
            K::LIST_COMPREHENSION => self.list_comprehension(node),
            K::LIST_PREDICATE_EXPR => self.list_predicate(node),
            K::PATTERN_COMPREHENSION => self.pattern_comprehension(node),
            K::PATTERN_PREDICATE => self.pattern_value(node),
            K::EXISTS_SUBQUERY_EXPR => {
                let query = child(node, K::STATEMENT).map(|n| self.nested_query(&n, false));
                query.map_or(ExprKind::Error, |q| ExprKind::ExistsQuery(Box::new(q)))
            }
            K::VALUE_QUERY_EXPR => child(node, K::PROCEDURE_BLOCK)
                .map_or(ExprKind::Error, |block| self.value_query(&block)),
            K::GRAPH_EXPR => {
                let object = match child(node, K::PROCEDURE_BLOCK) {
                    Some(block) => ObjectRef::Expr(boxed(Expr {
                        kind: self.value_query(&block),
                        span: block.text_range(),
                    })),
                    None => self.object_child(node),
                };
                ExprKind::Graph(Box::new(object))
            }
            K::TABLE_EXPR => ExprKind::Table(Box::new(match child(node, K::PROCEDURE_BLOCK) {
                Some(block) => Initializer::Query(Box::new(self.nested_block(&block))),
                None => Initializer::Object(self.object_child(node)),
            })),
            K::LET_EXPR => self.scoped(node, |cx| {
                let items = cx.let_items(node);
                ExprKind::Let(items, boxed(cx.expr_child(node)))
            }),
            _ => ExprKind::Error,
        }
    }

    fn all(&mut self, node: &Node<'_>) -> Vec<Expr> {
        exprs(node).map(|n| self.expr(&n)).collect()
    }

    // --- Atoms -----------------------------------------------------------------

    fn literal(&mut self, node: &Node<'_>, negative: bool) -> ExprKind {
        let Some(token) = tokens(node).next() else {
            return ExprKind::Error;
        };
        let text = token.text();
        let literal = match token.kind() {
            K::NULL_KW => Some(Literal::Null),
            K::TRUE_KW => Some(Literal::Bool(true)),
            K::FALSE_KW => Some(Literal::Bool(false)),
            K::STRING_LITERAL => Some(Literal::String(unquote(text))),
            K::BYTE_STRING_LITERAL => Some(Literal::Bytes(bytes(text))),
            K::INT_LITERAL => {
                let value = integer(text).map(i128::from);
                let value = value.map(|n| if negative { -n } else { n });
                value.and_then(|n| i64::try_from(n).ok()).map(Literal::Int)
            }
            K::FLOAT_LITERAL if text.ends_with(['m', 'M']) => {
                let sign = if negative { "-" } else { "" };
                let digits = text[..text.len() - 1].replace('_', "");
                Some(Literal::Decimal(format_smolstr!("{sign}{digits}")))
            }
            K::FLOAT_LITERAL => float(text).map(|n| Literal::Float(if negative { -n } else { n })),
            _ => return ExprKind::Error,
        };
        if let Some(literal) = literal {
            return ExprKind::Literal(literal);
        }
        self.error(HirErrorKind::NumberOutOfRange, token.text_range());
        ExprKind::Error
    }

    /// A variable, or a GQL keyword the parser could not tell from one.
    fn variable(&mut self, node: &Node<'_>) -> ExprKind {
        let Some(token) = names(node).next() else {
            return ExprKind::Error;
        };
        let name = name_of(&token);
        if let Some(var) = self.lookup(&name) {
            self.reference(var, token.text_range(), false);
            return ExprKind::Var(var);
        }
        if let Some(value) = keyword_value(&token) {
            return value;
        }
        self.error(HirErrorKind::Unresolved(name), token.text_range());
        ExprKind::Error
    }

    /// Whether a node is the bare word `word` and not a variable.
    fn is_free_word(&self, node: &Node<'_>, words: &[&str]) -> bool {
        node.kind() == K::VAR_EXPR
            && names(node).next().is_some_and(|t| {
                t.kind() != K::QUOTED_IDENT
                    && words.iter().any(|w| w.eq_ignore_ascii_case(t.text()))
                    && self.lookup(t.text()).is_none()
            })
    }

    /// `LIST [x]` or `PATH [n]`: with a single element it looks like an index.
    fn constructor(&mut self, node: &Node<'_>) -> ExprKind {
        let is_path = exprs(node)
            .next()
            .is_some_and(|word| self.is_free_word(&word, &["PATH"]));
        let element = vec![self.right_operand(node)];
        if is_path {
            ExprKind::Path(element)
        } else {
            ExprKind::List(element)
        }
    }

    fn slice(&mut self, node: &Node<'_>) -> ExprKind {
        let dots = tokens(node).find(|t| t.kind() == K::DOT_DOT);
        let dots = dots.map_or(node.text_range().end(), |t| t.text_range().start());
        let base = self.expr_child(node);
        let (mut from, mut to) = (None, None);
        for bound in exprs(node).skip(1) {
            let is_from = bound.text_range().start() < dots;
            let bound = Some(boxed(self.expr(&bound)));
            if is_from {
                from = bound;
            } else {
                to = bound;
            }
        }
        ExprKind::Slice(boxed(base), from, to)
    }

    /// `n {.a, b: 1}`, or `RECORD {a: 1}`.
    fn map_projection(&mut self, node: &Node<'_>) -> ExprKind {
        let base = exprs(node).next();
        let record = base
            .as_ref()
            .is_some_and(|b| self.is_free_word(b, &["RECORD"]));
        let base = if record {
            None
        } else {
            Some(self.optional(base, node))
        };
        let items = children(node, K::MAP_PROJECTION_ITEM);
        let items: Vec<_> = items
            .filter_map(|item| self.map_item(&item, base.as_ref()))
            .collect();
        if let Some(base) = base {
            return ExprKind::MapProjection(boxed(base), items);
        }
        let mut entries = Vec::new();
        for item in items {
            match item {
                MapItem::Entry(key, value) => entries.push((key, value)),
                MapItem::AllProperties => self.error(
                    HirErrorKind::Invalid("a record needs `name: value` fields"),
                    node.text_range(),
                ),
            }
        }
        ExprKind::Map(entries)
    }

    fn map_item(&mut self, item: &Node<'_>, base: Option<&Expr>) -> Option<MapItem> {
        if has(item, K::STAR) {
            return Some(MapItem::AllProperties);
        }
        let key = names(item).next()?;
        let name = name_of(&key);
        let at = item.text_range();
        let value = if has(item, K::DOT) {
            let base = base.cloned().unwrap_or_else(|| missing(item));
            Expr {
                kind: ExprKind::Prop(boxed(base), name.clone()),
                span: at,
            }
        } else {
            self.expr_child(item)
        };
        Some(MapItem::Entry(name, value))
    }

    // --- Calls -------------------------------------------------------------------

    fn call(&mut self, node: &Node<'_>) -> ExprKind {
        let name = exprs(node).next().map(|n| dotted_name(&n));
        let name = name.unwrap_or_default();
        let distinct = has(node, K::DISTINCT_KW);
        let list = child(node, K::ARG_LIST);
        if !is_aggregate(&name) {
            let mut args = match &list {
                Some(list) if name.eq_ignore_ascii_case("trim") => self.trim_arguments(list),
                Some(list) if name.eq_ignore_ascii_case("normalize") => {
                    self.normalize_arguments(list)
                }
                Some(list) => self.all(list),
                None => Vec::new(),
            };
            if let Some(unit) = child(node, K::DURATION_QUALIFIER) {
                let words: Vec<_> = tokens(&unit).map(|t| t.text().to_uppercase()).collect();
                args.push(Expr {
                    kind: string(words.join(" ")),
                    span: unit.text_range(),
                });
            }
            return ExprKind::Call {
                name,
                args,
                distinct,
            };
        }

        let args = self.with_aggregation(Aggregation::Nested, |cx| match &list {
            Some(list) => cx.all(list),
            None => Vec::new(),
        });
        let random = |e: &Expr| matches!(&e.kind, ExprKind::Call { name, .. } if name.eq_ignore_ascii_case("rand"));
        if args.iter().any(|arg| any_expr(arg, &mut |e| random(e))) {
            let message = "an aggregate over random values has no defined result";
            self.error(HirErrorKind::Invalid(message), node.text_range());
        }
        let vars = &self.out.vars;
        let within_row = args.iter().any(|arg| {
            any_expr(arg, &mut |e| {
                matches!(e.kind, ExprKind::Var(v) if vars[v.0 as usize].degree == Degree::Group)
            })
        });
        if !within_row {
            match self.aggregation {
                Aggregation::Yes => {}
                Aggregation::No => {
                    self.error(
                        HirErrorKind::MisplacedAggregate(name.clone()),
                        node.text_range(),
                    );
                }
                Aggregation::Nested => {
                    self.error(
                        HirErrorKind::NestedAggregate(name.clone()),
                        node.text_range(),
                    );
                }
            }
        }
        ExprKind::Aggregate(Box::new(Aggregate {
            name: name.to_lowercase().into(),
            args,
            distinct,
            within_row,
        }))
    }

    /// `TRIM(side? characters? FROM source)` as `trim(source, characters,
    /// side)` with the defaults filled in; anything else unchanged.
    fn trim_arguments(&mut self, list: &Node<'_>) -> Vec<Expr> {
        let from = tokens(list).find(|t| t.kind() == K::FROM_KW);
        let mut args = self.all(list);
        let Some(from) = from else { return args };
        let at = list.text_range();
        let side = tokens(list)
            .find(|t| matches!(t.kind(), K::LEADING_KW | K::TRAILING_KW | K::BOTH_KW))
            .map_or_else(|| "BOTH".into(), |t| t.text().to_uppercase());
        let source = args.pop().unwrap_or_else(|| missing(list));
        let characters = args
            .pop()
            .filter(|c| c.span.end() <= from.text_range().start());
        let characters = characters.unwrap_or(Expr {
            kind: string(" "),
            span: at,
        });
        let side = Expr {
            kind: string(side),
            span: at,
        };
        vec![source, characters, side]
    }

    /// `NORMALIZE(text, NFC)` as `normalize(text, 'NFC')`.
    fn normalize_arguments(&mut self, list: &Node<'_>) -> Vec<Expr> {
        let mut nodes: Vec<_> = exprs(list).collect();
        let form = nodes.pop_if(|n| self.is_free_word(n, &["NFC", "NFD", "NFKC", "NFKD"]));
        let mut args: Vec<_> = nodes.iter().map(|n| self.expr(n)).collect();
        args.extend(form.map(|form| Expr {
            kind: string(form.text().to_uppercase()),
            span: form.text_range(),
        }));
        args
    }

    // --- Operators ----------------------------------------------------------------

    fn unary(&mut self, node: &Node<'_>) -> ExprKind {
        let op = match tokens(node).next().map(|t| t.kind()) {
            Some(K::NOT_KW) => UnaryOp::Not,
            Some(K::MINUS) => UnaryOp::Neg,
            _ => UnaryOp::Pos,
        };
        let operand = exprs(node).next();
        // `-9223372036854775808` is in range although its digits are not.
        if op == UnaryOp::Neg
            && let Some(literal) = &operand
            && literal.kind() == K::LITERAL_EXPR
            && (has(literal, K::INT_LITERAL) || has(literal, K::FLOAT_LITERAL))
        {
            return self.literal(literal, true);
        }
        ExprKind::Unary(op, boxed(self.optional(operand, node)))
    }

    fn binary(&mut self, node: &Node<'_>, lhs: Expr) -> ExprKind {
        let rhs = self.right_operand(node);
        let Some(op) = operator(node) else {
            return ExprKind::Error;
        };
        if !is_comparison(op) {
            return binary(op, lhs, rhs);
        }
        // Cypher chains comparisons: `a < b < c` is `a < b AND b < c`.
        let chained = exprs(node)
            .next()
            .is_some_and(|n| n.kind() == K::BINARY_EXPR && operator(&n).is_some_and(is_comparison));
        let middle = match &lhs.kind {
            _ if !chained => None,
            ExprKind::Binary(BinaryOp::And, _, last) => comparison_rhs(last),
            _ => comparison_rhs(&lhs),
        };
        match middle {
            Some(middle) => {
                let last = Expr {
                    span: middle.span.cover(rhs.span),
                    kind: binary(op, middle, rhs),
                };
                binary(BinaryOp::And, lhs, last)
            }
            None => binary(op, lhs, rhs),
        }
    }

    /// The part of an `IS` predicate after its operand.
    fn predicate(&mut self, node: &Node<'_>, operand: Expr) -> ExprKind {
        let test = match node.kind() {
            K::IS_NULL_EXPR => Some(Predicate::Null),
            K::TRUTH_VALUE_PREDICATE => Some(Predicate::Truth(if has(node, K::TRUE_KW) {
                Some(true)
            } else if has(node, K::FALSE_KW) {
                Some(false)
            } else {
                None
            })),
            K::IS_TYPED_EXPR => self.type_child(node).map(Predicate::Typed),
            K::NORMALIZED_PREDICATE => {
                let form = tokens(node).find_map(|t| match t.kind() {
                    K::NFD_KW => Some(NormalForm::Nfd),
                    K::NFKC_KW => Some(NormalForm::Nfkc),
                    K::NFKD_KW => Some(NormalForm::Nfkd),
                    _ => None,
                });
                Some(Predicate::Normalized(form.unwrap_or_default()))
            }
            K::DIRECTED_PREDICATE => Some(Predicate::Directed),
            K::LABEL_PREDICATE => child(node, K::LABEL_EXPR)
                .and_then(|labels| label_expr(&labels))
                .map(Predicate::Labeled),
            K::ENDPOINT_PREDICATE => {
                let edge = exprs(node).last();
                let edge = boxed(self.optional(edge, node));
                Some(if has(node, K::SOURCE_KW) {
                    Predicate::SourceOf(edge)
                } else {
                    Predicate::DestinationOf(edge)
                })
            }
            _ => None,
        };
        test.map_or(ExprKind::Error, |test| ExprKind::Is {
            operand: boxed(operand),
            test,
            negated: has(node, K::NOT_KW),
        })
    }

    // --- CASE ------------------------------------------------------------------------

    fn case(&mut self, node: &Node<'_>) -> ExprKind {
        let operand = exprs(node).next().map(|n| boxed(self.expr(&n)));
        let arms = children(node, K::CASE_WHEN_ARM)
            .map(|arm| self.case_arm(&arm, operand.is_some()))
            .collect();
        let otherwise = child(node, K::CASE_ELSE_ARM).map(|arm| boxed(self.expr_child(&arm)));
        ExprKind::Case {
            operand,
            arms,
            otherwise,
        }
    }

    /// `WHEN a, b THEN c`
    fn case_arm(&mut self, arm: &Node<'_>, has_operand: bool) -> (Expr, Expr) {
        let then = tokens(arm).find(|t| t.kind() == K::THEN_KW);
        let then = then.map_or(arm.text_range().end(), |t| t.text_range().start());
        let (mut condition, mut result): (Option<Expr>, _) = (None, None);
        for part in exprs(arm) {
            if part.text_range().start() >= then {
                result = Some(self.expr(&part));
                continue;
            }
            let is_condition = condition.is_none() && part.kind() != K::WHEN_OPERAND;
            let test = self.conditional(is_condition, |cx| cx.when_operand(&part, has_operand));
            condition = Some(match condition {
                None => test,
                Some(earlier) => Expr {
                    span: earlier.span.cover(test.span),
                    kind: binary(BinaryOp::Or, earlier, test),
                },
            });
        }
        (
            condition.unwrap_or_else(|| missing(arm)),
            result.unwrap_or_else(|| missing(arm)),
        )
    }

    fn when_operand(&mut self, node: &Node<'_>, has_operand: bool) -> Expr {
        let at = node.text_range();
        let operand = Expr {
            kind: ExprKind::CaseOperand,
            span: at,
        };
        if node.kind() != K::WHEN_OPERAND {
            let value = self.expr(node);
            if !has_operand {
                return value;
            }
            return Expr {
                kind: binary(BinaryOp::Eq, operand, value),
                span: at,
            };
        }
        if !has_operand {
            self.error(
                HirErrorKind::Invalid("this condition needs an operand after CASE"),
                at,
            );
        }
        let Some(test) = node.children().next() else {
            return missing(node);
        };
        let kind = if test.kind() == K::BINARY_EXPR {
            let rhs = self.expr_child(&test);
            operator(&test).map_or(ExprKind::Error, |op| binary(op, operand, rhs))
        } else {
            self.predicate(&test, operand)
        };
        Expr { kind, span: at }
    }

    // --- Comprehensions ------------------------------------------------------------------

    /// `WHERE` and result of a comprehension: tokens tell which is which.
    fn list_comprehension(&mut self, node: &Node<'_>) -> ExprKind {
        let list = self.expr_child(node);
        let pipe = tokens(node).find(|t| t.kind() == K::PIPE);
        let pipe = pipe.map_or(node.text_range().end(), |t| t.text_range().start());
        self.element_scope(node, |cx, var| {
            let (mut filter, mut value) = (None, None);
            for part in exprs(node).skip(1) {
                let is_filter = part.text_range().start() < pipe;
                let part = cx.conditional(is_filter, |cx| cx.expr(&part));
                let part = Some(boxed(part));
                if is_filter {
                    filter = part;
                } else {
                    value = part;
                }
            }
            ExprKind::ListComprehension {
                var,
                list: boxed(list),
                filter,
                value,
            }
        })
    }

    fn list_predicate(&mut self, node: &Node<'_>) -> ExprKind {
        let kind = match tokens(node).next().map(|t| t.kind()) {
            Some(K::ALL_KW) => ListPredicateKind::All,
            Some(K::NONE_KW) => ListPredicateKind::None,
            Some(K::SINGLE_KW) => ListPredicateKind::Single,
            _ => ListPredicateKind::Any,
        };
        let list = self.expr_child(node);
        self.element_scope(node, |cx, var| ExprKind::ListPredicate {
            kind,
            var,
            list: boxed(list),
            filter: exprs(node)
                .nth(1)
                .map(|n| boxed(cx.conditional(true, |cx| cx.expr(&n)))),
        })
    }

    /// Bind the element variable of a comprehension while running `f`.
    fn element_scope(
        &mut self,
        node: &Node<'_>,
        f: impl FnOnce(&mut Self, VarId) -> ExprKind,
    ) -> ExprKind {
        self.with_aggregation(Aggregation::No, |cx| {
            cx.scoped(node, |cx| {
                let var = cx.bind_child(node, VarKind::Value, true);
                f(cx, var)
            })
        })
    }

    fn pattern_comprehension(&mut self, node: &Node<'_>) -> ExprKind {
        self.with_aggregation(Aggregation::No, |cx| {
            cx.scoped(node, |cx| {
                let closed = std::mem::take(&mut cx.closed_patterns);
                let pattern = Box::new(cx.graph_pattern(node));
                let value = boxed(cx.expr_child(node));
                cx.closed_patterns = closed;
                ExprKind::PatternComprehension { pattern, value }
            })
        })
    }

    /// `EXISTS { pattern }`, a bare pattern, or a `shortestPath` call.
    fn pattern_value(&mut self, node: &Node<'_>) -> ExprKind {
        let is_condition = std::mem::take(&mut self.is_condition);
        let bare = !has(node, K::EXISTS_KW);
        let function = child(node, K::PATTERN)
            .and_then(|pattern| child(&pattern, K::SHORTEST_PATH_PATTERN))
            .filter(|_| bare);
        if bare && function.is_none() && !is_condition {
            self.error(
                HirErrorKind::Invalid("a pattern is a condition, not a value; use EXISTS { … }"),
                node.text_range(),
            );
        }
        let pattern = self.with_aggregation(Aggregation::No, |cx| {
            cx.scoped(node, |cx| {
                let closed = std::mem::replace(&mut cx.closed_patterns, bare);
                let pattern = cx.graph_pattern(node);
                cx.closed_patterns = closed;
                pattern
            })
        });
        let Some(function) = function else {
            return ExprKind::Exists(Box::new(pattern));
        };
        self.shortest_path_value(pattern, has(&function, K::ALLSHORTESTPATHS_KW), node)
    }

    /// `shortestPath(p)` is the first of `[path = p | path]`, or null;
    /// `allShortestPaths(p)` is all of them.
    fn shortest_path_value(
        &mut self,
        mut pattern: GraphPattern,
        all: bool,
        node: &Node<'_>,
    ) -> ExprKind {
        let at = node.text_range();
        let var = self.anonymous(VarKind::Path, at);
        if let Some(path) = pattern.paths.first_mut() {
            path.var = Some(var);
        }
        let paths = ExprKind::PatternComprehension {
            pattern: Box::new(pattern),
            value: boxed(Expr {
                kind: ExprKind::Var(var),
                span: at,
            }),
        };
        if all {
            return paths;
        }
        let first = Expr {
            kind: ExprKind::Literal(Literal::Int(0)),
            span: at,
        };
        let paths = Expr {
            kind: paths,
            span: at,
        };
        ExprKind::Index(boxed(paths), boxed(first))
    }

    // --- Nested queries ----------------------------------------------------------------------

    fn nested_query(&mut self, statement: &Node<'_>, needs_result: bool) -> Query {
        let closed = std::mem::take(&mut self.closed_patterns);
        let saved = std::mem::replace(&mut self.result_optional, !needs_result);
        let read_only = std::mem::replace(&mut self.read_only, true);
        let query = self.with_aggregation(Aggregation::No, |cx| cx.query(statement));
        self.closed_patterns = closed;
        self.result_optional = saved;
        self.read_only = read_only;
        query
    }

    fn nested_block(&mut self, block: &Node<'_>) -> Query {
        match child(block, K::STATEMENT) {
            Some(statement) => self.nested_query(&statement, true),
            None => self.block(block),
        }
    }

    fn value_query(&mut self, block: &Node<'_>) -> ExprKind {
        let errors = self.out.errors.len();
        let query = self.nested_block(block);
        // A query that is wrong already may lack columns for that reason.
        if query.columns().len() != 1 && self.out.errors.len() == errors {
            self.error(
                HirErrorKind::Invalid("a value query returns a single column"),
                block.text_range(),
            );
        }
        ExprKind::ValueQuery(Box::new(query))
    }
}

/// `ns.name` of a call.
fn dotted_name(node: &Node<'_>) -> SmolStr {
    let own = names(node).last().map(|t| name_of(&t)).unwrap_or_default();
    match exprs(node).next() {
        Some(prefix) => format_smolstr!("{}.{own}", dotted_name(&prefix)),
        None => own,
    }
}

fn temporal(node: &Node<'_>) -> ExprKind {
    let mut parts = tokens(node);
    let kind = match parts.next().map(|t| t.kind()) {
        Some(K::DATE_KW) => Temporal::Date,
        Some(K::TIME_KW) => Temporal::Time,
        Some(K::DURATION_KW) => Temporal::Duration,
        _ => Temporal::DateTime,
    };
    let text = parts.next().map(|t| unquote(t.text())).unwrap_or_default();
    ExprKind::Literal(Literal::Temporal(kind, text))
}

/// GQL words that are values on their own.
fn keyword_value(token: &Token<'_>) -> Option<ExprKind> {
    if token.kind() == K::QUOTED_IDENT {
        return None;
    }
    let word = token.text().to_ascii_uppercase();
    Some(match word.as_str() {
        "UNKNOWN" => ExprKind::Literal(Literal::Null),
        "CURRENT_DATE" | "CURRENT_TIME" | "CURRENT_TIMESTAMP" | "LOCAL_TIME"
        | "LOCAL_TIMESTAMP" | "SESSION_USER" => ExprKind::Call {
            name: word.to_ascii_lowercase().to_smolstr(),
            args: Vec::new(),
            distinct: false,
        },
        "CURRENT_GRAPH" | "CURRENT_PROPERTY_GRAPH" | "HOME_GRAPH" | "HOME_PROPERTY_GRAPH" => {
            let root = if word.starts_with("HOME") {
                PathRoot::HomeGraph
            } else {
                PathRoot::CurrentGraph
            };
            ExprKind::Graph(Box::new(ObjectRef::Path(CatalogPath {
                root,
                directories: Vec::new(),
                name: Vec::new(),
            })))
        }
        _ => return None,
    })
}

fn is_comparison(op: BinaryOp) -> bool {
    use BinaryOp::{Eq, Ge, Gt, Le, Lt, Ne};
    matches!(op, Eq | Ne | Lt | Le | Gt | Ge)
}

fn comparison_rhs(expr: &Expr) -> Option<Expr> {
    match &expr.kind {
        ExprKind::Binary(op, _, rhs) if is_comparison(*op) => Some((**rhs).clone()),
        _ => None,
    }
}

/// The operator of an infix expression.
fn operator(node: &Node<'_>) -> Option<BinaryOp> {
    tokens(node).find_map(|t| {
        Some(match t.kind() {
            K::PLUS => BinaryOp::Add,
            K::MINUS => BinaryOp::Sub,
            K::STAR => BinaryOp::Mul,
            K::SLASH | K::DIV_KW => BinaryOp::Div,
            K::PERCENT => BinaryOp::Mod,
            K::CARET => BinaryOp::Pow,
            K::CONCAT => BinaryOp::Concat,
            K::EQ => BinaryOp::Eq,
            K::NEQ | K::BANG_EQ => BinaryOp::Ne,
            K::LT => BinaryOp::Lt,
            K::LE => BinaryOp::Le,
            K::GT => BinaryOp::Gt,
            K::GE => BinaryOp::Ge,
            K::AND_KW => BinaryOp::And,
            K::OR_KW => BinaryOp::Or,
            K::XOR_KW => BinaryOp::Xor,
            K::IN_KW => BinaryOp::In,
            K::STARTS_KW => BinaryOp::StartsWith,
            K::ENDS_KW => BinaryOp::EndsWith,
            K::CONTAINS_KW => BinaryOp::Contains,
            K::REGEX_EQ => BinaryOp::Matches,
            _ => return None,
        })
    })
}

/// Stands for an expression that `node` should have after it.
pub(super) fn missing(node: &Node<'_>) -> Expr {
    Expr {
        kind: ExprKind::Error,
        span: TextRange::empty(node.text_range().end()),
    }
}
