//! Patterns.

use std::collections::{BTreeSet, HashSet};

use cyrs_syntax::{SyntaxKind as K, SyntaxNode, SyntaxToken, TextRange};
use smol_str::SmolStr;

use super::expr::missing;
use super::{Cx, Env};
use crate::cst::{
    child, children, entries, has, integer, is_name, name_text, names, param_text, tokens,
};
use crate::model::*;

/// Builds a [`PathTerm`], supplying the nodes the source leaves out.
#[derive(Default)]
struct TermBuilder {
    start: Option<NodePattern>,
    steps: Vec<(PathStep, NodePattern)>,
    pending: Option<PathStep>,
}

impl TermBuilder {
    fn node(&mut self, node: NodePattern) {
        if self.start.is_none() {
            self.start = Some(node);
        } else {
            let step = self.pending.take().unwrap_or(PathStep::Same);
            self.steps.push((step, node));
        }
    }

    fn step(&mut self, cx: &mut Cx, step: PathStep, at: TextRange) {
        if self.start.is_none() || self.pending.is_some() {
            self.node(cx.anonymous_node(at));
        }
        self.pending = Some(step);
    }

    fn finish(mut self, cx: &mut Cx, at: TextRange) -> PathTerm {
        if self.start.is_none() || self.pending.is_some() {
            self.node(cx.anonymous_node(at));
        }
        PathTerm {
            start: self.start.unwrap_or_else(|| cx.anonymous_node(at)),
            steps: self.steps,
        }
    }
}

impl Cx {
    fn anonymous_node(&mut self, at: TextRange) -> NodePattern {
        let at = TextRange::empty(at.start());
        NodePattern {
            var: self.anonymous(VarKind::Node, at),
            labels: None,
            props: Vec::new(),
            filter: None,
            span: at,
        }
    }

    /// The pattern of a `MATCH`, `EXISTS` or comprehension.
    pub(super) fn graph_pattern(&mut self, node: &SyntaxNode) -> GraphPattern {
        let mode = child(node, K::PATH_MODE).map(|mode| {
            if has(&mode, K::REPEATABLE_KW) {
                MatchMode::RepeatableElements
            } else {
                MatchMode::DifferentEdges
            }
        });
        let before = self.env;
        // Element predicates may mention variables bound later on.
        for pattern in children(node, K::PATTERN) {
            self.declare(&pattern);
        }
        let paths: Vec<_> = children(node, K::PATTERN)
            .map(|pattern| self.path_pattern(&pattern))
            .collect();
        if mode != Some(MatchMode::RepeatableElements) {
            self.check_distinct_edges(&paths);
        }
        let keep = child(node, K::KEEP_CLAUSE)
            .and_then(|keep| child(&keep, K::PATH_SELECTOR))
            .map(|prefix| path_prefix(&prefix));
        if mode == Some(MatchMode::RepeatableElements) {
            for path in &paths {
                let ends =
                    path.prefix.is_finite() || keep.as_ref().is_some_and(PathPrefix::is_finite);
                if !ends && is_endless(&path.term) {
                    let message = "this matches infinitely many paths; \
                                   add an upper bound, TRAIL or ANY SHORTEST";
                    self.error(HirErrorKind::Invalid(message), path.span);
                }
            }
        }
        let filter = self.where_child(node).map(Box::new);
        let yields = child(node, K::YIELD_SUBCLAUSE).map(|y| self.pattern_yield(&y, before));
        GraphPattern {
            mode,
            paths,
            keep,
            filter,
            yields,
        }
    }

    /// `MATCH … YIELD a, b`: hide what the pattern bound, except these.
    fn pattern_yield(&mut self, node: &SyntaxNode, before: Env) -> Vec<VarId> {
        let mut kept = Vec::new();
        for item in children(node, K::YIELD_ITEM) {
            let Some(token) = names(&item).next() else {
                continue;
            };
            let name = name_text(&token);
            match self.lookup(&name) {
                Some(var) => {
                    self.reference(var, token.text_range(), false);
                    kept.push(var);
                }
                None => self.error(HirErrorKind::Unresolved(name), token.text_range()),
            }
        }
        let mut names = self.since(before);
        names.retain(|(_, var)| kept.contains(var));
        self.rescope(before, names);
        kept
    }

    /// Bring the element variables of a path into scope ahead of lowering,
    /// except those in groups, which only exist per repetition.
    fn declare(&mut self, node: &SyntaxNode) {
        for n in node.children() {
            match n.kind() {
                K::PATTERN_PART
                | K::NAMED_PATTERN_PART
                | K::SHORTEST_PATH_PATTERN
                | K::PATH_ALTERNATION
                | K::PATH_TERM => self.declare(&n),
                K::PAREN_PATH if child(&n, K::REL_LENGTH).is_none() => self.declare(&n),
                K::NODE_PATTERN if child(&n, K::REL_LENGTH).is_none() => {
                    self.declare_element(child(&n, K::NAME), VarKind::Node);
                }
                K::REL_PATTERN if child(&n, K::REL_LENGTH).is_none() => {
                    let detail = child(&n, K::REL_DETAIL);
                    let detail = detail.filter(|d| child(d, K::REL_LENGTH).is_none());
                    let name = detail.and_then(|d| child(&d, K::NAME));
                    self.declare_element(name, VarKind::Edge);
                }
                _ => {}
            }
        }
    }

    fn declare_element(&mut self, name: Option<SyntaxNode>, kind: VarKind) {
        let Some(name) = name else { return };
        let text = names(&name)
            .next()
            .map(|t| name_text(&t))
            .unwrap_or_default();
        if self.lookup(&text).is_some() {
            return;
        }
        if self.closed_patterns {
            // Reported once; later uses in the pattern resolve.
            self.error(HirErrorKind::Unresolved(text.clone()), name.text_range());
        }
        self.bind_text(text, kind, name.text_range(), false);
    }

    /// The variable of a pattern element: a new one, or a visible one of a
    /// compatible kind.
    fn element_var(&mut self, name: Option<SyntaxNode>, kind: VarKind, at: TextRange) -> VarId {
        let Some(name) = name else {
            return self.anonymous(kind, at);
        };
        let at = name.text_range();
        let text = names(&name)
            .next()
            .map(|t| name_text(&t))
            .unwrap_or_default();
        let Some(var) = self.lookup(&text) else {
            return self.bind_text(text, kind, at, false);
        };
        let found = self.out.var(var);
        if found.def == at {
            return var;
        }
        let (bound, degree) = (found.kind, found.degree);
        let compatible = bound == kind || bound == VarKind::Value;
        if !compatible || matches!(degree, Degree::Group | Degree::List) {
            self.error(
                HirErrorKind::KindConflict {
                    name: text,
                    bound: if compatible { VarKind::Value } else { bound },
                    used: kind,
                },
                at,
            );
        }
        self.reference(var, at, false);
        var
    }

    fn check_distinct_edges(&mut self, paths: &[PathPattern]) {
        let mut seen = BTreeSet::new();
        for path in paths {
            for (step, _) in &path.term.steps {
                let PathStep::Edge(edge) = step else { continue };
                if !seen.insert(edge.var) {
                    let name = self.out.var(edge.var).name.clone();
                    self.error(HirErrorKind::RepeatedEdge(name), edge.span);
                }
            }
        }
    }

    // --- Paths -------------------------------------------------------------

    pub(super) fn path_pattern(&mut self, node: &SyntaxNode) -> PathPattern {
        let named = child(node, K::NAMED_PATTERN_PART);
        let holder = named.as_ref().unwrap_or(node);
        let mut prefix = child(holder, K::PATH_SELECTOR)
            .map(|selector| path_prefix(&selector))
            .unwrap_or_default();
        let part = match child(holder, K::SHORTEST_PATH_PATTERN) {
            Some(function) => {
                prefix.search = if has(&function, K::ALLSHORTESTPATHS_KW) {
                    PathSearch::AllShortest
                } else {
                    PathSearch::AnyShortest
                };
                let inner = child(&function, K::PATTERN_PART);
                if let Some(inner) = &inner {
                    self.check_shortest_path(inner);
                }
                inner
            }
            None => child(holder, K::PATTERN_PART),
        };
        let term = self.path_child(part.as_ref().unwrap_or(holder));
        let var = named.and_then(|n| child(&n, K::NAME));
        let var = var.map(|name| self.bind(&name, VarKind::Path, false));
        PathPattern {
            var,
            prefix,
            term,
            span: node.text_range(),
        }
    }

    fn check_shortest_path(&mut self, node: &SyntaxNode) {
        let nodes = children(node, K::NODE_PATTERN).count();
        let edges = children(node, K::REL_PATTERN).count();
        if (nodes, edges) != (2, 1) {
            self.error(
                HirErrorKind::Invalid("shortestPath takes a single relationship"),
                node.text_range(),
            );
        }
    }

    /// The path in a `PATTERN_PART`: elements, or alternatives.
    fn path_child(&mut self, node: &SyntaxNode) -> PathTerm {
        let Some(alternation) = child(node, K::PATH_ALTERNATION) else {
            return self.path_term(node);
        };
        let at = alternation.text_range();
        let terms = children(&alternation, K::PATH_TERM)
            .map(|term| self.path_term(&term))
            .collect();
        let step = PathStep::Union {
            multiset: has(&alternation, K::MULTISET_ALT),
            terms,
        };
        let mut builder = TermBuilder::default();
        builder.step(self, step, at);
        builder.finish(self, at)
    }

    fn path_term(&mut self, node: &SyntaxNode) -> PathTerm {
        let mut builder = TermBuilder::default();
        for element in node.children() {
            let at = element.text_range();
            match element.kind() {
                K::NODE_PATTERN => match child(&element, K::REL_LENGTH) {
                    None => {
                        let node = self.node_pattern(&element);
                        builder.node(node);
                    }
                    Some(range) => {
                        let quantifier = self.quantifier(&range);
                        let group = self.group(quantifier, |cx| PathTerm {
                            start: cx.node_pattern(&element),
                            steps: Vec::new(),
                        });
                        builder.step(self, group, at);
                    }
                },
                K::REL_PATTERN => {
                    let step = self.edge_step(&element);
                    builder.step(self, step, at);
                }
                K::PAREN_PATH => {
                    let step = self.paren_path(&element);
                    builder.step(self, step, at);
                }
                K::SIMPLIFIED_PATH => {
                    let direction = direction(&element);
                    let mut term = None;
                    let body = element.children().find(|n| n.kind() != K::REL_LENGTH);
                    if let Some(body) = body {
                        term = Some(self.simplified(&body, direction));
                    }
                    let term = term.unwrap_or_else(|| TermBuilder::default().finish(self, at));
                    let range = child(&element, K::REL_LENGTH);
                    let step = match (range, &term.steps[..]) {
                        (None, [_]) => term.steps.into_iter().next().map(|(step, _)| step),
                        (range, _) => {
                            let range = range.map(|r| self.quantifier(&r).0);
                            Some(PathStep::Group(Box::new(PathGroup {
                                var: None,
                                mode: None,
                                term,
                                filter: None,
                                quantifier: range,
                                exports: Vec::new(),
                            })))
                        }
                    };
                    builder.step(self, step.unwrap_or(PathStep::Same), at);
                }
                _ => {}
            }
        }
        builder.finish(self, node.text_range())
    }

    /// `(p = mode path WHERE …) quantifier?`
    fn paren_path(&mut self, node: &SyntaxNode) -> PathStep {
        let range = child(node, K::REL_LENGTH).map(|r| self.quantifier(&r));
        let prefix = child(node, K::PATH_SELECTOR).map(|m| path_prefix(&m));
        let prefix = prefix.unwrap_or_default();
        if prefix.search != PathSearch::All {
            let message = "a search prefix applies to a whole path, not to a part of it";
            self.error(HirErrorKind::Invalid(message), node.text_range());
        }
        let mut filter = None;
        let mut var = None;
        let step = self.group(range.unwrap_or_default(), |cx| {
            if let Some(part) = child(node, K::PATTERN_PART) {
                cx.declare(&part);
            }
            let term = cx.path_child(child(node, K::PATTERN_PART).as_ref().unwrap_or(node));
            var = child(node, K::NAME).map(|name| cx.bind(&name, VarKind::Path, false));
            filter = cx.where_child(node);
            term
        });
        match step {
            PathStep::Group(group) => PathStep::Group(Box::new(PathGroup {
                var,
                mode: prefix.mode,
                filter,
                quantifier: range.map(|r| r.0),
                ..*group
            })),
            other => other,
        }
    }

    /// `*`, `+`, `?`, `{n}`, `{n,m}` (GQL §16.11).
    fn quantifier(&mut self, node: &SyntaxNode) -> (Quantifier, Degree) {
        let tokens: Vec<_> = tokens(node).collect();
        let range = |min, max| (Quantifier { min, max }, Degree::Group);
        match tokens.first().map(SyntaxToken::kind) {
            Some(K::PLUS) => range(1, None),
            Some(K::QUESTION) => (
                Quantifier {
                    min: 0,
                    max: Some(1),
                },
                Degree::Optional,
            ),
            Some(K::L_BRACE) => match bounds(&tokens, K::COMMA) {
                (min, max, true) => {
                    let min = min.unwrap_or(0);
                    if max.is_some_and(|max| max < min) {
                        let message = "the upper bound is less than the lower bound";
                        self.error(HirErrorKind::Invalid(message), node.text_range());
                    }
                    range(min, max)
                }
                (min, _, false) => range(min.unwrap_or(0), min),
            },
            _ => range(0, None),
        }
    }

    /// Lower a repeated path. Each variable it binds becomes a new one of
    /// the given degree outside.
    fn group(
        &mut self,
        (quantifier, degree): (Quantifier, Degree),
        path: impl FnOnce(&mut Self) -> PathTerm,
    ) -> PathStep {
        let before = self.env;
        let term = path(self);
        let mut exports = Vec::new();
        if degree != Degree::One {
            let mut names = self.since(before);
            for (_, name_of) in &mut names {
                let inner = *name_of;
                let var = self.out.var(inner).clone();
                let outer = self.new_var(var.name, var.kind, var.def);
                self.out.vars[outer.0 as usize].degree = degree;
                exports.push((inner, outer));
                self.exported.insert(inner, outer);
                *name_of = outer;
            }
            self.rescope(before, names);
        }
        PathStep::Group(Box::new(PathGroup {
            var: None,
            mode: None,
            term,
            filter: None,
            quantifier: Some(quantifier),
            exports,
        }))
    }

    // --- Elements --------------------------------------------------------------

    fn node_pattern(&mut self, node: &SyntaxNode) -> NodePattern {
        let at = node.text_range();
        NodePattern {
            var: self.element_var(child(node, K::NAME), VarKind::Node, at),
            labels: labels(node),
            props: self.properties(node),
            filter: self.where_child(node),
            span: at,
        }
    }

    fn edge_pattern(&mut self, node: &SyntaxNode, name: Option<SyntaxNode>) -> EdgePattern {
        let at = node.text_range();
        let detail = child(node, K::REL_DETAIL);
        let var = self.element_var(name, VarKind::Edge, at);
        let mut edge = EdgePattern {
            var,
            labels: None,
            props: Vec::new(),
            filter: None,
            direction: direction(node),
            span: at,
        };
        if let Some(detail) = detail {
            edge.labels = labels(&detail);
            edge.props = self.properties(&detail);
            edge.filter = self.where_child(&detail);
        }
        edge
    }

    /// An edge, repeated if it has `*1..2` inside or `{1,2}` after it.
    fn edge_step(&mut self, node: &SyntaxNode) -> PathStep {
        let detail = child(node, K::REL_DETAIL);
        let name = detail.as_ref().and_then(|d| child(d, K::NAME));
        if let Some(hops) = detail.and_then(|d| child(&d, K::REL_LENGTH)) {
            return self.variable_length(node, name, hop_range(&hops));
        }
        let Some(range) = child(node, K::REL_LENGTH) else {
            return PathStep::Edge(self.edge_pattern(node, name));
        };
        let quantifier = self.quantifier(&range);
        self.group(quantifier, |cx| {
            let edge = cx.edge_pattern(node, name);
            cx.single_edge(edge)
        })
    }

    fn single_edge(&mut self, edge: EdgePattern) -> PathTerm {
        let at = edge.span;
        let mut builder = TermBuilder::default();
        builder.step(self, PathStep::Edge(edge), at);
        builder.finish(self, at)
    }

    /// Cypher's `-[r*1..2]->`: `r` is a list, new or already bound.
    fn variable_length(
        &mut self,
        node: &SyntaxNode,
        name: Option<SyntaxNode>,
        quantifier: Quantifier,
    ) -> PathStep {
        let edge = self.edge_pattern(node, None);
        let mut exports = Vec::new();
        if let Some(name) = name {
            let text = names(&name)
                .next()
                .map(|t| name_text(&t))
                .unwrap_or_default();
            let bound = self.lookup(&text).filter(|&var| {
                let found = self.out.var(var);
                found.degree == Degree::List || found.kind == VarKind::Value
            });
            let outer = if let Some(var) = bound {
                self.reference(var, name.text_range(), false);
                var
            } else {
                let var = self.element_var(Some(name), VarKind::Edge, edge.span);
                if self.out.var(var).degree == Degree::One {
                    self.out.vars[var.0 as usize].degree = Degree::List;
                }
                var
            };
            exports.push((edge.var, outer));
        }
        PathStep::Group(Box::new(PathGroup {
            var: None,
            mode: None,
            term: self.single_edge(edge),
            filter: None,
            quantifier: Some(quantifier),
            exports,
        }))
    }

    fn properties(&mut self, node: &SyntaxNode) -> Vec<(SmolStr, Expr)> {
        match child(node, K::PROPERTY_MAP) {
            Some(map) => self.map_entries(&map),
            None => Vec::new(),
        }
    }

    pub(super) fn map_entries(&mut self, node: &SyntaxNode) -> Vec<(SmolStr, Expr)> {
        entries(node)
            .into_iter()
            .map(|(key, value)| {
                let value = match value {
                    Some(value) => self.expr(&value),
                    None => missing(node),
                };
                (name_text(&key), value)
            })
            .collect()
    }

    // --- Simplified paths ----------------------------------------------------------

    /// `-/ a b | c /->`: labels stand for edges in the given direction.
    fn simplified(&mut self, node: &SyntaxNode, direction: Direction) -> PathTerm {
        let at = node.text_range();
        if let Some(labels) = simplified_label(node) {
            let edge = EdgePattern {
                var: self.anonymous(VarKind::Edge, at),
                labels: Some(labels),
                props: Vec::new(),
                filter: None,
                direction,
                span: at,
            };
            return self.single_edge(edge);
        }
        let parts = node.children().by_kind(|kind| kind != K::REL_LENGTH);
        let parts: Vec<_> = parts.collect();
        match node.kind() {
            K::SIMPLIFIED_CONCAT => {
                let mut parts = parts.iter().map(|part| self.simplified(part, direction));
                let mut path = parts.next();
                if let Some(path) = &mut path {
                    parts.for_each(|next| path.steps.extend(next.steps));
                }
                path.unwrap_or_else(|| TermBuilder::default().finish(self, at))
            }
            K::SIMPLIFIED_DIRECTED => {
                let direction = self::direction(node);
                self.simplified_child(&parts, direction, at)
            }
            K::SIMPLIFIED_QUANTIFIED => {
                let term = self.simplified_child(&parts, direction, at);
                let range = child(node, K::REL_LENGTH).map(|r| self.quantifier(&r).0);
                let step = PathStep::Group(Box::new(PathGroup {
                    var: None,
                    mode: None,
                    term,
                    filter: None,
                    quantifier: range,
                    exports: Vec::new(),
                }));
                let mut builder = TermBuilder::default();
                builder.step(self, step, at);
                builder.finish(self, at)
            }
            K::SIMPLIFIED_ALTERNATION => {
                let terms = parts.iter().map(|part| self.simplified(part, direction));
                let step = PathStep::Union {
                    terms: terms.collect(),
                    multiset: has(node, K::MULTISET_ALT),
                };
                let mut builder = TermBuilder::default();
                builder.step(self, step, at);
                builder.finish(self, at)
            }
            K::SIMPLIFIED_CONJUNCTION | K::SIMPLIFIED_NEGATION => {
                self.error(
                    HirErrorKind::Invalid("`&` and `!` combine labels, not paths"),
                    at,
                );
                self.simplified_child(&parts, direction, at)
            }
            _ => self.simplified_child(&parts, direction, at),
        }
    }

    fn simplified_child(
        &mut self,
        parts: &[SyntaxNode],
        direction: Direction,
        at: TextRange,
    ) -> PathTerm {
        match parts.first() {
            Some(part) => self.simplified(part, direction),
            None => TermBuilder::default().finish(self, at),
        }
    }

    // --- Patterns to write -------------------------------------------------------------

    /// The patterns of `CREATE` or `INSERT`.
    pub(super) fn create_pattern(&mut self, node: &SyntaxNode) -> Vec<PathPattern> {
        let writer = match node.kind() {
            K::INSERT_CLAUSE => Writer::Insert,
            _ => Writer::Create,
        };
        let mut paths = Vec::new();
        for pattern in children(node, K::PATTERN) {
            let known = self.out.vars.len();
            self.declare(&pattern);
            let path = self.path_pattern(&pattern);
            self.check_writable(&pattern, &path, known, writer);
            paths.push(path);
        }
        paths
    }

    pub(super) fn merge_pattern(&mut self, node: &SyntaxNode) -> PathPattern {
        let known = self.out.vars.len();
        let pattern = child(node, K::PATTERN).unwrap_or_else(|| node.clone());
        self.declare(&pattern);
        let path = self.path_pattern(&pattern);
        self.check_writable(&pattern, &path, known, Writer::Merge);
        path
    }

    /// Each element must either exist, in which case it is only named, or be
    /// fully described.
    fn check_writable(
        &mut self,
        source: &SyntaxNode,
        path: &PathPattern,
        known: usize,
        writer: Writer,
    ) {
        // Later variables are those of the pattern itself.
        let is_bound = |var: VarId| (var.0 as usize) < known;
        // `(n {})` describes a node although its map is empty.
        let described: HashSet<TextRange> = source
            .descendants()
            .filter(|n| n.kind() == K::NODE_PATTERN && n.children().nth(1).is_some())
            .map(|n| n.text_range())
            .collect();
        let mut errors = Vec::new();
        let nodes = std::iter::once(&path.term.start).chain(path.term.steps.iter().map(|s| &s.1));
        for node in nodes {
            let described = described.contains(&node.span);
            if is_bound(node.var) && (described || path.term.steps.is_empty()) {
                let name = self.out.var(node.var).name.clone();
                errors.push((HirErrorKind::AlreadyBound(name), node.span));
            }
            if node.filter.is_some() {
                errors.push((
                    HirErrorKind::NotCreatable("no WHERE in a new node"),
                    node.span,
                ));
            }
            let plain = node
                .labels
                .as_ref()
                .is_none_or(|l| l.as_conjunction().is_some());
            if !plain {
                let problem = "a new node needs definite labels";
                errors.push((HirErrorKind::NotCreatable(problem), node.span));
            }
        }
        for (step, node) in &path.term.steps {
            let PathStep::Edge(edge) = step else {
                let problem = "only single relationships can be created";
                errors.push((HirErrorKind::NotCreatable(problem), node.span));
                continue;
            };
            if is_bound(edge.var) {
                let name = self.out.var(edge.var).name.clone();
                errors.push((HirErrorKind::AlreadyBound(name), edge.span));
            }
            // The number of labels, if it is certain which.
            let labels = match &edge.labels {
                None => Some(0),
                Some(labels) => labels.as_conjunction().map(|l| l.len()),
            };
            let problem = match (writer, labels) {
                (Writer::Insert, None) => Some("a new edge needs definite labels"),
                (Writer::Insert, _) | (_, Some(1)) => None,
                _ => Some("a new relationship needs exactly one type"),
            };
            if let Some(problem) = problem {
                errors.push((HirErrorKind::NotCreatable(problem), edge.span));
            }
            let definite = matches!(
                edge.direction,
                Direction::Left | Direction::Right | Direction::Undirected
            );
            if writer != Writer::Merge && !definite {
                let problem = "a new relationship needs a direction";
                errors.push((HirErrorKind::NotCreatable(problem), edge.span));
            }
            if edge.filter.is_some() {
                let problem = "no WHERE in a new relationship";
                errors.push((HirErrorKind::NotCreatable(problem), edge.span));
            }
        }
        if path.prefix != PathPrefix::default() {
            let problem = "a new path has no search prefix";
            errors.push((HirErrorKind::NotCreatable(problem), path.span));
        }
        for (kind, at) in errors {
            self.error(kind, at);
        }
    }
}

/// Whose pattern describes new elements.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Writer {
    /// openCypher: a relationship has exactly one type.
    Create,
    /// GQL: an edge has any number of labels.
    Insert,
    /// Like `Create`, and an edge without a direction matches both.
    Merge,
}

// --- Leaves ------------------------------------------------------------------------------

/// Direction of `<-[]->` and every other edge spelling.
fn direction(node: &SyntaxNode) -> Direction {
    let (mut left, mut right, mut tilde) = (false, false, false);
    for token in tokens(node) {
        match token.kind() {
            K::ARROW_L | K::LT => left = true,
            K::ARROW_R | K::GT => right = true,
            K::TILDE => tilde = true,
            _ => {}
        }
    }
    match (left, right, tilde) {
        (true, true, _) => Direction::LeftOrRight,
        (true, false, false) => Direction::Left,
        (true, false, true) => Direction::LeftOrUndirected,
        (false, true, false) => Direction::Right,
        (false, true, true) => Direction::UndirectedOrRight,
        (false, false, true) => Direction::Undirected,
        (false, false, false) => Direction::Any,
    }
}

/// A simplified path that is only a label expression, and so one edge.
fn simplified_label(node: &SyntaxNode) -> Option<LabelExpr> {
    let mut parts = node.children().map(|n| simplified_label(&n));
    match node.kind() {
        K::NAME => Some(LabelExpr::Name(name_text(&names(node).next()?))),
        K::SIMPLIFIED_PAREN => parts.next()?,
        K::SIMPLIFIED_NEGATION => Some(LabelExpr::Not(Box::new(parts.next()??))),
        K::SIMPLIFIED_CONJUNCTION => Some(LabelExpr::And(parts.collect::<Option<_>>()?)),
        K::SIMPLIFIED_ALTERNATION if !has(node, K::MULTISET_ALT) => {
            Some(LabelExpr::Or(parts.collect::<Option<_>>()?))
        }
        _ => None,
    }
}

/// `:A`, `:A:B`, `IS A | !B`
pub(super) fn label_expr(node: &SyntaxNode) -> Option<LabelExpr> {
    if let Some(inner) = node.children().next() {
        return label_term(&inner);
    }
    let mut labels: Vec<_> = tokens(node)
        .skip(1)
        .filter(|t| is_name(t.kind()))
        .map(|t| LabelExpr::Name(name_text(&t)))
        .collect();
    match labels.len() {
        0 | 1 => labels.pop(),
        _ => Some(LabelExpr::And(labels)),
    }
}

fn label_term(node: &SyntaxNode) -> Option<LabelExpr> {
    let operands = || {
        let mut out = Vec::new();
        for operand in node.children().filter_map(|n| label_term(&n)) {
            match operand {
                LabelExpr::And(parts) if node.kind() == K::LABEL_CONJUNCTION_EXPR => {
                    out.extend(parts);
                }
                LabelExpr::Or(parts) if node.kind() == K::LABEL_DISJUNCTION_EXPR => {
                    out.extend(parts);
                }
                other => out.push(other),
            }
        }
        out
    };
    Some(match node.kind() {
        K::NAME => LabelExpr::Name(name_text(&names(node).next()?)),
        K::LABEL_WILDCARD_EXPR => LabelExpr::Any,
        K::LABEL_NEGATION_EXPR => LabelExpr::Not(Box::new(label_term(&node.children().next()?)?)),
        K::LABEL_PAREN_EXPR => label_term(&node.children().next()?)?,
        K::LABEL_CONJUNCTION_EXPR => LabelExpr::And(operands()),
        K::LABEL_DISJUNCTION_EXPR => LabelExpr::Or(operands()),
        _ => return None,
    })
}

fn bounds(tokens: &[SyntaxToken], separator: K) -> (Option<u64>, Option<u64>, bool) {
    let split = tokens.iter().position(|t| t.kind() == separator);
    let number = |tokens: &[SyntaxToken]| {
        let literal = tokens.iter().find(|t| t.kind() == K::INT_LITERAL)?;
        integer(literal.text())
    };
    match split {
        Some(i) => (number(&tokens[..i]), number(&tokens[i..]), true),
        None => (number(tokens), None, false),
    }
}

/// `*`, `*n`, `*n..m` (openCypher): at least one hop unless stated.
fn hop_range(node: &SyntaxNode) -> Quantifier {
    let tokens: Vec<_> = tokens(node).collect();
    match bounds(&tokens, K::DOT_DOT) {
        (min, max, true) => Quantifier {
            min: min.unwrap_or(1),
            max,
        },
        (Some(n), _, false) => Quantifier {
            min: n,
            max: Some(n),
        },
        (None, _, false) => Quantifier { min: 1, max: None },
    }
}

/// Path mode and search prefix (GQL §16.6).
fn path_prefix(node: &SyntaxNode) -> PathPrefix {
    let mut count = None;
    let (mut all, mut any, mut shortest, mut groups) = (false, false, false, false);
    let mut mode = None;
    for token in tokens(node) {
        match token.kind() {
            K::ALL_KW => all = true,
            K::ANY_KW => any = true,
            K::SHORTEST_KW => shortest = true,
            K::GROUP_KW | K::GROUPS_KW => groups = true,
            K::INT_LITERAL => count = integer(token.text()).map(Count::Number),
            K::PARAM => count = Some(Count::Parameter(param_text(&token))),
            K::WALK_KW => mode = Some(PathMode::Walk),
            K::TRAIL_KW => mode = Some(PathMode::Trail),
            K::SIMPLE_KW => mode = Some(PathMode::Simple),
            K::ACYCLIC_KW => mode = Some(PathMode::Acyclic),
            _ => {}
        }
    }
    let number = || count.clone().unwrap_or(Count::Number(1));
    let search = match (shortest, groups) {
        (true, true) => PathSearch::ShortestGroups(number()),
        (true, false) if all => PathSearch::AllShortest,
        (true, false) if any => PathSearch::AnyShortest,
        (true, false) => PathSearch::Shortest(number()),
        (false, _) if any => PathSearch::Any(number()),
        _ => PathSearch::All,
    };
    PathPrefix { search, mode }
}

fn labels(node: &SyntaxNode) -> Option<LabelExpr> {
    let labels =
        node.first_child_by_kind(&|kind| matches!(kind, K::LABEL_EXPR | K::REL_TYPE_EXPR))?;
    label_expr(&labels)
}

/// Whether part of a path may repeat without limit (GQL §16.7).
fn is_endless(term: &PathTerm) -> bool {
    term.steps.iter().any(|(step, _)| match step {
        PathStep::Edge(_) | PathStep::Same => false,
        PathStep::Union { terms, .. } => terms.iter().any(is_endless),
        PathStep::Group(group) => {
            let restricted = group.mode.is_some_and(|mode| mode != PathMode::Walk);
            let endless = group.quantifier.is_some_and(|q| q.max.is_none());
            !restricted && (endless || is_endless(&group.term))
        }
    })
}
