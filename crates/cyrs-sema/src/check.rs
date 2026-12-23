//! Bottom-up type inference and the checks that need types (spec §7.2, §7.4, §7.5).
//!
//! One walk over the program visits every expression once, in evaluation
//! order, so each variable's type is known before it is used.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use cyrs_diag::{DiagCode, Diagnostic, DiagnosticsSink};
use cyrs_hir::{
    BinaryOp, Clause, ClauseKind, Definition, Degree, Direction, EdgePattern, Expr, ExprKind,
    GraphPattern, Initializer, ItemKind, LabelExpr, LetItem, LinearQuery, Literal, MapItem,
    NodePattern, ObjectRef, Page, PathPattern, PathStep, PathTerm, Predicate, ProcedureCall,
    Program, Projection, PropertyKey, Query, QueryPart, RemoveItem, Session, SetItem, Temporal,
    TextRange, TypeRef, UnaryOp, VarId, VarKind, column_named, visit::Element,
};
use cyrs_schema::builtins::{Builtin, Kinds, Returns, builtin};
use cyrs_schema::{PropertyDecl, SchemaProvider};
use smol_str::SmolStr;

use crate::Type;
use crate::names::kind_name;

/// What an instant can be added to or subtracted from.
const TEMPORAL: Kinds = Kinds::INSTANT.or(Kinds::DURATION);

/// Values that have named parts.
const HAS_FIELDS: Kinds = Kinds::ELEMENT.or(Kinds::MAP).or(TEMPORAL);

pub(crate) struct Checker<'a> {
    program: &'a Program,
    schema: Option<&'a dyn SchemaProvider>,
    parameters: BTreeMap<SmolStr, Type>,
    /// Type of each variable, by [`VarId`].
    types: Vec<Type>,
    /// Operands of the `CASE` expressions around the current one.
    case_operands: Vec<Type>,
    /// Reads of undeclared properties. A later `n:Label` test can explain one,
    /// so they are reported at the end.
    unknown_reads: Vec<UnknownRead>,
    /// Labels that a query tests for or adds, beside those in patterns.
    tested: BTreeMap<VarId, Vec<SmolStr>>,
    sink: &'a mut DiagnosticsSink,
}

struct UnknownRead {
    var: Option<VarId>,
    base: Type,
    property: SmolStr,
    span: TextRange,
}

impl<'a> Checker<'a> {
    pub(crate) fn new(
        program: &'a Program,
        schema: Option<&'a dyn SchemaProvider>,
        parameters: &[(SmolStr, Type)],
        sink: &'a mut DiagnosticsSink,
    ) -> Self {
        let types = program.vars.iter().map(|var| {
            let one = match var.kind {
                VarKind::Node => Type::Node(None),
                VarKind::Edge => Type::Relationship(None),
                VarKind::Path => Type::Path,
                VarKind::Graph => Type::Graph,
                VarKind::Table => Type::Table,
                VarKind::Value => Type::Any,
            };
            match var.degree {
                Degree::One | Degree::Optional => one,
                Degree::Group | Degree::List => Type::list(one),
            }
        });
        Checker {
            program,
            schema,
            parameters: parameters.iter().cloned().collect(),
            types: types.collect(),
            case_operands: Vec::new(),
            unknown_reads: Vec::new(),
            tested: BTreeMap::new(),
            sink,
        }
    }

    /// Checks everything and returns the type of each variable.
    pub(crate) fn run(mut self) -> Vec<Type> {
        for item in &self.program.items {
            match &item.kind {
                ItemKind::Query(query) => self.query(query),
                ItemKind::Session(session) => self.session(session),
                ItemKind::StartTransaction { .. } | ItemKind::Commit | ItemKind::Rollback => {}
            }
        }
        self.report_unknown_reads();
        self.types
    }

    fn error(&mut self, code: DiagCode, span: TextRange, message: String) {
        self.sink.push(Diagnostic::error(code, span, message));
    }

    fn ty(&self, var: VarId) -> &Type {
        &self.types[var.0 as usize]
    }

    fn bind(&mut self, var: VarId, ty: Type) {
        self.types[var.0 as usize] = ty;
    }

    // --- Queries ----------------------------------------------------------

    fn session(&mut self, session: &Session) {
        match session {
            Session::SetSchema(object) | Session::SetGraph(object) => self.object(object),
            Session::SetParameter {
                name, ty, value, ..
            } => {
                let ty = self.initializer(value, ty.as_ref());
                self.parameters.insert(name.clone(), ty);
            }
            Session::SetTimeZone(_) | Session::Reset(_) | Session::Close => {}
        }
    }

    fn query(&mut self, query: &Query) {
        for Definition { var, ty, value } in &query.definitions {
            let ty = self.initializer(value, ty.as_ref());
            self.bind(*var, ty);
        }
        let mut previous: Option<&QueryPart> = None;
        for part in &query.parts {
            for (i, item) in part.yields.iter().flatten().enumerate() {
                let columns = previous.map_or(&[][..], |p| &p.columns);
                if let Some(column) = column_named(columns, &item.name, i) {
                    self.bind(item.var, self.ty(column.var).clone());
                }
            }
            self.linear(&part.first);
            for (_, arm) in &part.rest {
                self.linear(arm);
            }
            self.combine_columns(part);
            previous = Some(part);
        }
    }

    /// Gives the columns of `a UNION b` the types that both sides share.
    fn combine_columns(&mut self, part: &QueryPart) {
        for (i, column) in part.columns.iter().enumerate() {
            let arms = part.rest.iter().map(|(_, arm)| arm);
            let types = std::iter::once(&part.first).chain(arms).filter_map(|arm| {
                let same_name = column_named(&arm.columns, &column.name, i);
                same_name.or(arm.columns.get(i))
            });
            let joined = types.map(|c| self.ty(c.var).clone()).reduce(Type::join);
            if let Some(ty) = joined {
                self.bind(column.var, ty);
            }
        }
    }

    fn linear(&mut self, query: &LinearQuery) {
        self.clauses(&query.clauses);
    }

    fn clauses(&mut self, clauses: &[Clause]) {
        for clause in clauses {
            self.clause(clause);
        }
    }

    fn clause(&mut self, clause: &Clause) {
        match &clause.kind {
            ClauseKind::Match { pattern, .. } => self.pattern(pattern),
            ClauseKind::OptionalBlock(clauses) => self.clauses(clauses),
            ClauseKind::Filter(condition) => self.condition(condition),
            ClauseKind::Let(items) => self.definitions(items),
            ClauseKind::For { var, list, index } => {
                let element = match self.infer(list) {
                    Type::Table => Type::Map(None),
                    found => self.element_of(&found, list.span),
                };
                self.bind(*var, element);
                if let Some((_, var)) = index {
                    self.bind(*var, Type::Int);
                }
            }
            ClauseKind::Project(projection) => self.projection(projection),
            ClauseKind::Page(page) => self.page(page),
            ClauseKind::Call(call) => self.procedure(call, clause.span),
            ClauseKind::Subquery { body, .. } => self.query(body),
            ClauseKind::Use(object) => self.object(object),
            ClauseKind::Create(paths) => {
                for path in paths {
                    self.path(path, true);
                }
            }
            ClauseKind::Merge {
                pattern,
                on_create,
                on_match,
            } => {
                self.path(pattern, true);
                for element in pattern.term.elements() {
                    self.merge_key(element);
                }
                for item in on_create.iter().chain(on_match) {
                    self.set_item(item);
                }
            }
            ClauseKind::Set(items) => items.iter().for_each(|item| self.set_item(item)),
            ClauseKind::Remove(items) => items.iter().for_each(|item| self.remove_item(item)),
            ClauseKind::Delete { targets, .. } => {
                for target in targets {
                    self.expect(target, Kinds::ELEMENT.or(Kinds::PATH), "DELETE");
                }
            }
            ClauseKind::Finish | ClauseKind::Catalog(_) => {}
        }
    }

    fn definitions(&mut self, items: &[LetItem]) {
        for item in items {
            let found = self.infer(&item.value);
            let ty = self.declared(item.ty.as_ref(), found, item.value.span);
            self.bind(item.var, ty);
        }
    }

    /// The type of a variable declared as `declared` that holds a `found`.
    fn declared(&mut self, declared: Option<&TypeRef>, found: Type, span: TextRange) -> Type {
        let Some(declared) = declared else {
            return found;
        };
        let ty = Type::from(declared);
        if !found.is(ty.kinds()) {
            let message = format!("expected a value of type `{declared}` but found `{found}`");
            self.error(DiagCode::E5003, span, message);
        }
        ty
    }

    fn initializer(&mut self, value: &Initializer, declared: Option<&TypeRef>) -> Type {
        match value {
            Initializer::Object(object) => {
                self.object(object);
                Type::Any
            }
            Initializer::Query(query) => {
                self.query(query);
                Type::Table
            }
            Initializer::Value(value) => {
                let found = self.infer(value);
                self.declared(declared, found, value.span)
            }
        }
    }

    fn object(&mut self, object: &ObjectRef) {
        if let ObjectRef::Expr(e) = object {
            self.infer(e);
        }
    }

    fn projection(&mut self, projection: &Projection) {
        for item in &projection.items {
            let ty = self.infer(&item.expr);
            self.bind(item.var, ty);
        }
        for key in projection.group_by.iter().flatten() {
            self.infer(key);
        }
        if let Some(filter) = &projection.filter {
            self.condition(filter);
        }
        self.page(&projection.page);
    }

    fn page(&mut self, page: &Page) {
        for key in &page.order_by {
            self.infer(&key.expr);
        }
        for (count, clause) in [(&page.offset, "OFFSET"), (&page.limit, "LIMIT")] {
            if let Some(count) = count {
                self.expect(count, Kinds::INT, clause);
            }
        }
    }

    fn procedure(&mut self, call: &ProcedureCall, span: TextRange) {
        let args = call.args.iter().flatten();
        let args: Vec<(Type, TextRange)> = args.map(|e| (self.infer(e), e.span)).collect();
        let name = call.name.name.join(".");
        if self.vendor_prefix(&name, span) {
            return;
        }
        let Some(schema) = self.schema else {
            return;
        };
        let Some(signature) = schema.procedure(&name) else {
            self.error(DiagCode::E3008, span, format!("unknown procedure `{name}`"));
            return;
        };
        let least = signature.params.iter().filter(|p| p.default.is_none());
        let most = signature.params.len();
        if call.args.is_some() {
            self.arity(
                "procedure",
                &name,
                args.len(),
                (least.count(), Some(most)),
                span,
            );
        }
        for ((found, span), param) in args.into_iter().zip(&signature.params) {
            let expected = Type::from(&param.ty);
            self.argument("procedure", &name, &found, expected.kinds(), span);
        }
        for item in call.yields.iter().flatten() {
            match signature.yields.iter().find(|y| y.name == item.name) {
                Some(column) => self.bind(item.var, Type::from(&column.ty)),
                None => self.error(
                    DiagCode::E3013,
                    item.span,
                    format!(
                        "procedure `{name}` does not return a column `{}`",
                        item.name
                    ),
                ),
            }
        }
    }

    // --- Updates -----------------------------------------------------------

    fn set_item(&mut self, item: &SetItem) {
        match item {
            SetItem::Property { target, key, value } => {
                let element = self.expect(target, Kinds::ELEMENT, "SET");
                let found = self.infer(value);
                match key {
                    PropertyKey::Name(name) => {
                        self.stored(&element, name, &found, target.span.cover(value.span));
                    }
                    PropertyKey::Computed(key) => self.computed_key(key),
                }
            }
            SetItem::Map { target, value, .. } => {
                self.expect(target, Kinds::ELEMENT, "SET");
                self.expect(value, Kinds::ELEMENT.or(Kinds::MAP), "SET");
            }
            SetItem::Labels { target, labels } => {
                self.expect(target, Kinds::NODE, "SET");
                self.known_labels(Kinds::NODE, labels, target.span);
                self.compatible_labels(labels, target.span);
                self.tested_labels(target, labels);
            }
        }
    }

    fn remove_item(&mut self, item: &RemoveItem) {
        match item {
            RemoveItem::Property { target, key } => {
                self.expect(target, Kinds::ELEMENT, "REMOVE");
                if let PropertyKey::Computed(key) = key {
                    self.computed_key(key);
                }
            }
            RemoveItem::Labels { target, labels } => {
                self.expect(target, Kinds::NODE, "REMOVE");
                self.known_labels(Kinds::NODE, labels, target.span);
            }
        }
    }

    fn computed_key(&mut self, key: &Expr) {
        self.expect(key, Kinds::STRING, "a property name");
    }

    // --- Patterns ----------------------------------------------------------

    fn pattern(&mut self, pattern: &GraphPattern) {
        for path in &pattern.paths {
            self.path(path, false);
        }
        if let Some(filter) = &pattern.filter {
            self.condition(filter);
        }
    }

    fn path(&mut self, path: &PathPattern, creating: bool) {
        self.term(&path.term, creating);
    }

    fn term(&mut self, term: &PathTerm, creating: bool) {
        self.element(Element::Node(&term.start), creating);
        let mut from = &term.start;
        for (step, to) in &term.steps {
            match step {
                PathStep::Edge(edge) => self.element(Element::Edge(edge), creating),
                PathStep::Same => {}
                PathStep::Group(group) => {
                    self.term(&group.term, creating);
                    if let Some(filter) = &group.filter {
                        self.condition(filter);
                    }
                    for (inner, outer) in &group.exports {
                        self.bind(*outer, Type::list(self.ty(*inner).clone()));
                    }
                }
                PathStep::Union { terms, .. } => {
                    for term in terms {
                        self.term(term, creating);
                    }
                }
            }
            self.element(Element::Node(to), creating);
            if let PathStep::Edge(edge) = step {
                self.endpoints(from, edge, to);
            }
            from = to;
        }
    }

    fn element(&mut self, element: Element<'_>, creating: bool) {
        let (kinds, used) = match element {
            Element::Node(_) => (Kinds::NODE, VarKind::Node),
            Element::Edge(_) => (Kinds::EDGE, VarKind::Edge),
        };
        self.element_variable(element.var(), kinds, used, element.span());

        let required = element.labels().and_then(required_names);
        if let Some(labels) = element.labels() {
            self.known_labels(kinds, labels.names(), element.span());
        }
        if let (true, Some(labels), Element::Node(_)) = (creating, &required, element) {
            self.compatible_labels(labels, element.span());
        }
        let ty = (!element.props().is_empty()).then(|| match element {
            Element::Node(_) => Type::Node(required.clone()),
            Element::Edge(_) => Type::Relationship(required.clone()),
        });
        self.narrow(element.var(), required);
        for (name, value) in element.props() {
            let found = self.infer(value);
            if let Some(ty) = &ty {
                self.stored(ty, name, &found, element.span());
            }
        }
        if let Some(filter) = element.filter() {
            self.condition(filter);
        }
    }

    /// `WITH 1 AS n MATCH (n)`: a value takes part in a pattern.
    fn element_variable(&mut self, var: VarId, kinds: Kinds, used: VarKind, span: TextRange) {
        let info = self.program.var(var);
        let found = self.ty(var);
        if info.kind == VarKind::Value && !found.is(kinds) {
            let message = format!(
                "variable `{}` holds a value of type `{found}` but is used as a {} here",
                info.name,
                kind_name(used)
            );
            self.error(DiagCode::E2008, span, message);
        }
    }

    /// Adds what a pattern says about the labels of `var`.
    fn narrow(&mut self, var: VarId, names: Option<Vec<SmolStr>>) {
        let (Some(mut names), Type::Node(known) | Type::Relationship(known)) =
            (names, &mut self.types[var.0 as usize])
        else {
            return;
        };
        names.extend(known.take().unwrap_or_default());
        names.sort_unstable();
        names.dedup();
        *known = Some(names);
    }

    // --- Schema ------------------------------------------------------------

    fn known_labels<'n>(
        &mut self,
        kinds: Kinds,
        names: impl IntoIterator<Item = &'n SmolStr>,
        span: TextRange,
    ) {
        let Some(schema) = self.schema else {
            return;
        };
        for name in names {
            if kinds == Kinds::NODE && !schema.has_label(name) {
                self.error(DiagCode::E3001, span, format!("unknown label `:{name}`"));
            }
            if kinds == Kinds::EDGE && !schema.has_relationship_type(name) {
                let message = format!("unknown relationship type `:{name}`");
                self.error(DiagCode::E3002, span, message);
            }
        }
    }

    fn compatible_labels(&mut self, labels: &[SmolStr], span: TextRange) {
        let conflict = |schema: &dyn SchemaProvider| {
            labels.len() > 1 && schema.labels_compatible(labels) == Some(false)
        };
        if self.schema.is_some_and(conflict) {
            let labels = listed(labels, "");
            let message = format!("labels {labels} cannot be combined on a single node");
            self.error(DiagCode::E4023, span, message);
        }
    }

    /// The declarations of property `name` on an element of type `ty`; `None`
    /// when nothing can be said, empty when it is not declared.
    fn property(&self, ty: &Type, name: &str) -> Option<Vec<PropertyDecl>> {
        let schema = self.schema?;
        let (labels, is_node) = match ty {
            Type::Node(labels) => (labels.as_ref()?, true),
            Type::Relationship(labels) => (labels.as_ref()?, false),
            _ => return None,
        };
        // A label whose properties the schema does not know may have any.
        let declared: Option<Vec<_>> = labels
            .iter()
            .map(|label| {
                if is_node {
                    schema.node_properties(label)
                } else {
                    schema.relationship_properties(label)
                }
            })
            .collect();
        let declared = declared?.into_iter().flatten();
        Some(declared.filter(|p| p.name == name).collect())
    }

    /// Checks a value written to, or matched against, a property.
    fn stored(&mut self, ty: &Type, name: &SmolStr, found: &Type, span: TextRange) {
        let Some(declared) = self.property(ty, name) else {
            return;
        };
        let Some(first) = declared.first() else {
            let message = undeclared(ty, name);
            self.error(DiagCode::E3003, span, message);
            return;
        };
        let fits = |p: &PropertyDecl| storable(found, &Type::from(&p.ty));
        if !declared.iter().any(fits) {
            let expected = Type::from(&first.ty);
            let message = format!("property `{name}` expects type `{expected}` but got `{found}`");
            self.error(DiagCode::E3004, span, message);
        }
    }

    fn report_unknown_reads(&mut self) {
        for read in std::mem::take(&mut self.unknown_reads) {
            // The variable may have been narrowed after this read.
            let mut ty = match read.var {
                Some(var) => self.ty(var).clone(),
                None => read.base,
            };
            let tested = read.var.and_then(|var| self.tested.get(&var));
            if let (Some(tested), Type::Node(Some(known)) | Type::Relationship(Some(known))) =
                (tested, &mut ty)
            {
                known.extend(tested.iter().cloned());
            }
            if self
                .property(&ty, &read.property)
                .is_some_and(|p| p.is_empty())
            {
                let message = undeclared(&ty, &read.property);
                let warning = Diagnostic::warning(DiagCode::E3003, read.span, message);
                self.sink
                    .push(warning.with_note("the result is always null"));
            }
        }
    }

    fn tested_labels(&mut self, target: &Expr, labels: &[SmolStr]) {
        if let ExprKind::Var(var) = target.kind {
            let tested = self.tested.entry(var).or_default();
            tested.extend(labels.iter().cloned());
        }
    }

    fn merge_key(&mut self, element: Element<'_>) {
        let Some(schema) = self.schema else {
            return;
        };
        let Some(names) = element.labels().and_then(required_names) else {
            return;
        };
        let keys: BTreeSet<&SmolStr> = element.props().iter().map(|(name, _)| name).collect();
        let (what, constraints): (_, Vec<_>) = match element {
            Element::Node(_) => (
                "label(s)",
                names
                    .iter()
                    .flat_map(|n| schema.label_unique_props(n))
                    .collect(),
            ),
            Element::Edge(_) => (
                "relationship type(s)",
                names
                    .iter()
                    .flat_map(|n| schema.rel_type_unique_props(n))
                    .collect(),
            ),
        };
        let backed = constraints
            .iter()
            .any(|c| c.iter().all(|p| keys.contains(p)));
        if keys.is_empty() || constraints.is_empty() || backed {
            return;
        }
        let keys = keys
            .iter()
            .map(|k| k.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let message = format!(
            "MERGE key {{{keys}}} on {what} {} is not backed by a declared uniqueness constraint",
            listed(&names, ", ")
        );
        self.error(DiagCode::E3009, element.span(), message);
    }

    fn endpoints(&mut self, left: &NodePattern, edge: &EdgePattern, right: &NodePattern) {
        let Some(schema) = self.schema else {
            return;
        };
        let (Type::Relationship(Some(types)), Type::Node(from), Type::Node(to)) =
            (self.ty(edge.var), self.ty(left.var), self.ty(right.var))
        else {
            return;
        };
        if from.is_none() && to.is_none() {
            return;
        }
        let has = |labels: &Option<Vec<SmolStr>>, label: &SmolStr| {
            labels.as_ref().is_none_or(|labels| labels.contains(label))
        };
        let connects = |ty: &SmolStr| {
            let declared = schema.relationship_endpoints(ty);
            let forward = |e: &cyrs_schema::EndpointDecl| has(from, &e.from) && has(to, &e.to);
            let backward = |e: &cyrs_schema::EndpointDecl| has(to, &e.from) && has(from, &e.to);
            declared.is_empty()
                || declared.iter().any(|e| match edge.direction {
                    Direction::Right => forward(e),
                    Direction::Left => backward(e),
                    _ => forward(e) || backward(e),
                })
        };
        if types.iter().any(connects) {
            return;
        }
        let side = |labels: &Option<Vec<SmolStr>>| match labels {
            Some(labels) => format!("`{}`", listed(labels, "|")),
            None => "any node".to_owned(),
        };
        let (from, to) = match edge.direction {
            Direction::Left => (side(to), side(from)),
            _ => (side(from), side(to)),
        };
        let types = listed(types, "|");
        let message = format!("relationship type `{types}` does not connect {from} to {to}");
        self.error(DiagCode::E3012, edge.span, message);
    }

    // --- Expressions ---------------------------------------------------------

    /// Infers `expr`, which `user` needs to be one of `kinds`.
    fn expect(&mut self, expr: &Expr, kinds: Kinds, user: &str) -> Type {
        let found = self.infer(expr);
        if !found.is(kinds) {
            let message = format!("{user} expects `{kinds}` but found `{found}`");
            self.error(DiagCode::E2028, expr.span, message);
        }
        found
    }

    fn condition(&mut self, expr: &Expr) {
        let found = self.infer(expr);
        self.boolean(&found, expr.span);
    }

    fn boolean(&mut self, found: &Type, span: TextRange) {
        if !found.is(Kinds::BOOL) {
            let message = format!("boolean operator requires `Bool` operands but found `{found}`");
            self.error(DiagCode::E2011, span, message);
        }
    }

    /// The element type of a list that something iterates over.
    fn iterated(&mut self, list: &Expr) -> Type {
        let found = self.infer(list);
        self.element_of(&found, list.span)
    }

    fn element_of(&mut self, found: &Type, span: TextRange) -> Type {
        if !found.is(Kinds::LIST) {
            let message = format!(
                "cannot iterate over non-list expression of type `{found}`; \
                 list indexing and slicing require a list target"
            );
            self.error(DiagCode::E5010, span, message);
        }
        found.element()
    }

    fn all(&mut self, items: &[Expr]) -> Type {
        let types: Vec<Type> = items.iter().map(|item| self.infer(item)).collect();
        types.into_iter().reduce(Type::join).unwrap_or_default()
    }

    fn infer_opt(&mut self, expr: Option<&Expr>) -> Option<Type> {
        expr.map(|e| self.infer(e))
    }

    fn infer(&mut self, expr: &Expr) -> Type {
        match &expr.kind {
            ExprKind::Error => Type::Any,
            ExprKind::Literal(literal) => literal_type(literal),
            ExprKind::Var(var) => self.ty(*var).clone(),
            ExprKind::Param(name) => self.parameters.get(name).cloned().unwrap_or_default(),
            ExprKind::CaseOperand => self.case_operands.last().cloned().unwrap_or_default(),
            ExprKind::Prop(base, name) => self.read_property(base, name, expr.span),
            ExprKind::Index(base, index) => self.index(base, index),
            ExprKind::Slice(base, from, to) => {
                let found = self.infer(base);
                if !found.is(Kinds::LIST) {
                    self.not_indexable(&found, base.span);
                }
                for bound in [from, to].into_iter().flatten() {
                    self.expect(bound, Kinds::INT, "a list slice");
                }
                Type::list(found.element())
            }
            ExprKind::List(items) => Type::list(self.all(items)),
            ExprKind::Map(entries) => {
                let field = |(name, value): &(SmolStr, Expr)| (name.clone(), self.infer(value));
                Type::Map(Some(entries.iter().map(field).collect()))
            }
            ExprKind::MapProjection(base, items) => {
                self.expect(base, Kinds::ELEMENT.or(Kinds::MAP), "a map projection");
                for item in items {
                    if let MapItem::Entry(_, value) = item {
                        self.infer(value);
                    }
                }
                Type::Map(None)
            }
            ExprKind::Path(items) => {
                self.all(items);
                Type::Path
            }
            ExprKind::Call { name, args, .. } => self.call(name, args, expr.span),
            ExprKind::Aggregate(aggregate) if aggregate.within_row => {
                // It sees the elements of group variables, not the lists.
                let lists = self.types.clone();
                for (var, ty) in self.program.vars.iter().zip(&mut self.types) {
                    if var.degree == Degree::Group {
                        *ty = ty.element();
                    }
                }
                let result = self.call(&aggregate.name, &aggregate.args, expr.span);
                self.types = lists;
                result
            }
            ExprKind::Aggregate(aggregate) => {
                self.call(&aggregate.name, &aggregate.args, expr.span)
            }
            ExprKind::Binary(op, a, b) => self.binary(*op, a, b),
            ExprKind::Unary(UnaryOp::Not, operand) => {
                self.condition(operand);
                Type::Bool
            }
            ExprKind::Unary(UnaryOp::Neg | UnaryOp::Pos, operand) => {
                let found = self.infer(operand);
                self.numeric(&found, operand, Kinds::NUMBER.or(Kinds::DURATION));
                found
            }
            ExprKind::Is { operand, test, .. } => {
                self.predicate(operand, test);
                Type::Bool
            }
            ExprKind::Cast(operand, ty) => {
                self.infer(operand);
                Type::from(ty)
            }
            ExprKind::Case {
                operand,
                arms,
                otherwise,
            } => self.case(operand.as_deref(), arms, otherwise.as_deref()),
            ExprKind::ListComprehension {
                var,
                list,
                filter,
                value,
            } => {
                let element = self.iterated(list);
                self.bind(*var, element.clone());
                if let Some(filter) = filter {
                    self.condition(filter);
                }
                let value = self.infer_opt(value.as_deref());
                Type::list(value.unwrap_or(element))
            }
            ExprKind::PatternComprehension { pattern, value } => {
                self.pattern(pattern);
                Type::list(self.infer(value))
            }
            ExprKind::ListPredicate {
                var, list, filter, ..
            } => {
                let found = self.infer(list);
                if !found.is(Kinds::LIST) {
                    let message = format!(
                        "list-predicate iterable must be a list but found `{found}`; \
                         ANY/ALL/NONE/SINGLE require a `LIST<T>` source"
                    );
                    self.error(DiagCode::E5011, list.span, message);
                }
                self.bind(*var, found.element());
                if let Some(filter) = filter {
                    self.condition(filter);
                }
                Type::Bool
            }
            ExprKind::Exists(pattern) => {
                self.pattern(pattern);
                Type::Bool
            }
            ExprKind::ExistsQuery(query) => {
                self.query(query);
                Type::Bool
            }
            ExprKind::ValueQuery(query) => {
                self.query(query);
                let column = query.columns().first();
                column.map_or(Type::Any, |c| self.ty(c.var).clone())
            }
            ExprKind::Graph(object) => {
                self.object(object);
                Type::Graph
            }
            ExprKind::Table(table) => {
                self.initializer(table, None);
                Type::Table
            }
            ExprKind::Let(items, body) => {
                self.definitions(items);
                self.infer(body)
            }
        }
    }

    fn read_property(&mut self, base: &Expr, name: &SmolStr, span: TextRange) -> Type {
        let ty = self.expect(base, HAS_FIELDS, "property access");
        match &ty {
            Type::Map(Some(fields)) => fields.get(name).cloned().unwrap_or(Type::Null),
            Type::Date | Type::Time | Type::Datetime | Type::Duration => Type::Any,
            _ => match self.property(&ty, name) {
                None => Type::Any,
                Some(declared) => {
                    if declared.is_empty() {
                        let var = match base.kind {
                            ExprKind::Var(var) => Some(var),
                            _ => None,
                        };
                        self.unknown_reads.push(UnknownRead {
                            var,
                            base: ty,
                            property: name.clone(),
                            span,
                        });
                    }
                    let types = declared.iter().map(|p| Type::from(&p.ty));
                    types.reduce(Type::join).unwrap_or_default()
                }
            },
        }
    }

    /// `list[1]`, or `node['name']`.
    fn index(&mut self, base: &Expr, index: &Expr) -> Type {
        let found = self.infer(base);
        let key = self.infer(index);
        if found.is(Kinds::ELEMENT.or(Kinds::MAP)) && key.is(Kinds::STRING) {
            return match (&found, &index.kind) {
                (Type::Map(Some(fields)), ExprKind::Literal(Literal::String(name))) => {
                    fields.get(name).cloned().unwrap_or(Type::Null)
                }
                _ => Type::Any,
            };
        }
        if !found.is(Kinds::LIST) {
            self.not_indexable(&found, base.span);
        } else if !key.is(Kinds::INT.or(Kinds::STRING))
            || (!key.is(Kinds::INT) && found != Type::Any)
        {
            let message = format!("a list index expects `Int` but found `{key}`");
            self.error(DiagCode::E2028, index.span, message);
        }
        found.element()
    }

    fn not_indexable(&mut self, found: &Type, span: TextRange) {
        let message = format!(
            "cannot index non-list expression of type `{found}`; \
             list indexing and slicing require a list target"
        );
        self.error(DiagCode::E5010, span, message);
    }

    fn case(
        &mut self,
        operand: Option<&Expr>,
        arms: &[(Expr, Expr)],
        other: Option<&Expr>,
    ) -> Type {
        let operand = self.infer_opt(operand);
        let is_simple = operand.is_some();
        self.case_operands.extend(operand);
        let mut result = Type::Null;
        for (condition, value) in arms {
            self.condition(condition);
            result = result.join(self.infer(value));
        }
        if is_simple {
            self.case_operands.pop();
        }
        match other {
            Some(other) => result.join(self.infer(other)),
            None => result,
        }
    }

    fn predicate(&mut self, operand: &Expr, test: &Predicate) {
        match test {
            Predicate::Null | Predicate::Typed(_) => {
                self.infer(operand);
            }
            Predicate::Truth(_) => self.condition(operand),
            Predicate::Normalized(_) => {
                self.expect(operand, Kinds::STRING, "IS NORMALIZED");
            }
            Predicate::Directed => {
                self.expect(operand, Kinds::EDGE, "IS DIRECTED");
            }
            Predicate::Labeled(labels) => {
                let found = self.expect(operand, Kinds::ELEMENT, "a label test");
                let names: Vec<SmolStr> = labels.names().cloned().collect();
                if found != Type::Any {
                    self.known_labels(found.kinds(), &names, operand.span);
                }
                self.tested_labels(operand, &names);
            }
            Predicate::SourceOf(edge) | Predicate::DestinationOf(edge) => {
                self.expect(operand, Kinds::NODE, "an endpoint test");
                self.expect(edge, Kinds::EDGE, "an endpoint test");
            }
        }
    }

    // --- Operators -----------------------------------------------------------

    fn binary(&mut self, op: BinaryOp, a: &Expr, b: &Expr) -> Type {
        let (left, right) = (self.infer(a), self.infer(b));
        match op {
            BinaryOp::And | BinaryOp::Or | BinaryOp::Xor => {
                self.boolean(&left, a.span);
                self.boolean(&right, b.span);
                Type::Bool
            }
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge => Type::Bool,
            BinaryOp::In => {
                self.membership(&left, &right, a.span, b.span);
                Type::Bool
            }
            BinaryOp::StartsWith | BinaryOp::EndsWith | BinaryOp::Contains | BinaryOp::Matches => {
                self.text(&left, a.span);
                self.text(&right, b.span);
                Type::Bool
            }
            BinaryOp::Concat => {
                let joinable = Kinds::STRING
                    .or(Kinds::BYTES)
                    .or(Kinds::LIST)
                    .or(Kinds::PATH);
                for (found, e) in [(&left, a), (&right, b)] {
                    if !found.is(joinable) {
                        let message = format!("`||` expects `{joinable}` but found `{found}`");
                        self.error(DiagCode::E2028, e.span, message);
                    }
                }
                left.join(right)
            }
            _ => self.arithmetic(op, (a, left), (b, right)),
        }
    }

    /// `1 STARTS WITH 'a'` is null, not an error.
    fn text(&mut self, found: &Type, span: TextRange) {
        if !found.is(Kinds::STRING) {
            let message = format!("string operator requires `String` operands but found `{found}`");
            let warning = Diagnostic::warning(DiagCode::E2010, span, message);
            self.sink
                .push(warning.with_note("the result is always null"));
        }
    }

    fn membership(&mut self, item: &Type, list: &Type, item_span: TextRange, list_span: TextRange) {
        if !list.is(Kinds::LIST) {
            let message = format!("`IN` right-hand side must be a list but found `{list}`");
            self.error(DiagCode::E2013, list_span, message);
            return;
        }
        let element = list.element();
        let number = |ty: &Type| ty.is(Kinds::NUMBER);
        let comparable = item.is(element.kinds()) || (number(item) && number(&element));
        if !comparable {
            let message = format!("a `{item}` is never in a list of `{element}`");
            self.sink
                .push(Diagnostic::warning(DiagCode::E2012, item_span, message));
        }
    }

    fn arithmetic(&mut self, op: BinaryOp, a: (&Expr, Type), b: (&Expr, Type)) -> Type {
        let ((a, left), (b, right)) = (a, b);
        let either = |kinds: Kinds| {
            let certain = |ty: &Type| !matches!(ty, Type::Any | Type::Null) && ty.is(kinds);
            certain(&left) || certain(&right)
        };
        let is_add = op == BinaryOp::Add;
        if is_add && either(Kinds::LIST) {
            let element = |ty: &Type| match ty {
                Type::List(element) => (**element).clone(),
                other => other.clone(),
            };
            return Type::list(element(&left).join(element(&right)));
        }
        if is_add && left.is(Kinds::STRING) && right.is(Kinds::STRING) && either(Kinds::STRING) {
            return Type::String;
        }
        if matches!(op, BinaryOp::Add | BinaryOp::Sub) && either(Kinds::INSTANT) {
            let both = !matches!(left, Type::Any | Type::Null) && left.kinds() == right.kinds();
            self.numeric(&left, a, TEMPORAL);
            self.numeric(&right, b, TEMPORAL);
            return if both {
                Type::Duration
            } else {
                left.join(Type::Null)
            };
        }
        let allowed = match op {
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
                Kinds::NUMBER.or(Kinds::DURATION)
            }
            _ => Kinds::NUMBER,
        };
        self.numeric(&left, a, allowed);
        self.numeric(&right, b, allowed);
        match (&left, &right) {
            _ if either(Kinds::DURATION) => Type::Duration,
            _ if op == BinaryOp::Pow => Type::Float,
            (Type::Int, Type::Int) => Type::Int,
            (Type::Float, _) | (_, Type::Float) => Type::Float,
            (Type::Any, _) | (_, Type::Any) if is_add => Type::Any,
            _ => Type::Num,
        }
    }

    fn numeric(&mut self, found: &Type, operand: &Expr, allowed: Kinds) {
        if found.is(allowed) {
            return;
        }
        if let (ExprKind::Var(var), Type::Node(_) | Type::Relationship(_) | Type::Path) =
            (&operand.kind, found)
        {
            let message = format!(
                "variable `{}` has kind `{found}` but is used in an arithmetic expression; \
                 only `Value` variables are valid here",
                self.program.var(*var).name
            );
            self.error(DiagCode::E2007, operand.span, message);
            return;
        }
        let wanted = if allowed == TEMPORAL {
            "temporal"
        } else {
            "numeric"
        };
        let message = format!("arithmetic operand must be {wanted} but found `{found}`");
        self.error(DiagCode::E2009, operand.span, message);
    }

    // --- Calls -----------------------------------------------------------------

    fn call(&mut self, name: &SmolStr, args: &[Expr], span: TextRange) -> Type {
        let found: Vec<Type> = args.iter().map(|arg| self.infer(arg)).collect();
        if let Some(known) = builtin(name) {
            return self.builtin_call(known, name, args, &found, span);
        }
        if self.vendor_prefix(name, span) {
            return Type::Any;
        }
        let Some(schema) = self.schema else {
            return Type::Any;
        };
        let Some(signature) = schema.function(name) else {
            self.error(DiagCode::E3006, span, format!("unknown function `{name}`"));
            return Type::Any;
        };
        let least = signature.params.iter().filter(|p| p.default.is_none());
        let most = signature
            .variadic
            .is_none()
            .then_some(signature.params.len());
        self.arity("function", name, args.len(), (least.count(), most), span);
        let repeated = signature.variadic.iter().cycle();
        for ((found, arg), param) in found
            .iter()
            .zip(args)
            .zip(signature.params.iter().chain(repeated))
        {
            let expected = Type::from(&param.ty).kinds();
            self.argument("function", name, found, expected, arg.span);
        }
        Type::from(&signature.return_ty)
    }

    fn builtin_call(
        &mut self,
        known: &Builtin,
        name: &str,
        args: &[Expr],
        found: &[Type],
        span: TextRange,
    ) -> Type {
        let is_count_star = known.name == "count" && args.is_empty();
        if !is_count_star {
            let least = known.params().filter(|(_, _, required)| *required).count();
            let most = (!known.is_variadic()).then(|| known.params().count());
            self.arity("function", name, args.len(), (least, most), span);
        }
        for (i, (found, arg)) in found.iter().zip(args).enumerate() {
            let expected = known.param(i).unwrap_or(Kinds::ANY);
            self.argument("builtin", name, found, expected, arg.span);
        }
        result_type(known, found)
    }

    fn argument(&mut self, what: &str, name: &str, found: &Type, expected: Kinds, span: TextRange) {
        let number = found.is(Kinds::INT) && expected.intersects(Kinds::NUMBER);
        if !found.is(expected) && !number {
            let message =
                format!("{what} `{name}` argument has type `{found}` but expected `{expected}`");
            self.error(DiagCode::E5012, span, message);
        }
    }

    fn arity(
        &mut self,
        what: &str,
        name: &str,
        given: usize,
        (least, most): (usize, Option<usize>),
        span: TextRange,
    ) {
        if given >= least && most.is_none_or(|most| given <= most) {
            return;
        }
        let expected = match most {
            None => format!("at least {least}"),
            Some(most) if most == least => format!("exactly {least}"),
            Some(most) => format!("{least} to {most}"),
        };
        let message = format!("{what} `{name}` expects {expected} argument(s) but got {given}");
        self.error(DiagCode::E3007, span, message);
    }

    /// Vendor procedures and functions are not part of either language (spec §9.3).
    fn vendor_prefix(&mut self, name: &str, span: TextRange) -> bool {
        let is_apoc = name
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("apoc."));
        if is_apoc {
            let message = format!("`{name}` belongs to a vendor library, not to the language");
            self.error(DiagCode::E4016, span, message);
        }
        is_apoc
    }
}

/// The labels an element must have (all or one of), when the expression says so.
fn required_names(labels: &LabelExpr) -> Option<Vec<SmolStr>> {
    match labels {
        LabelExpr::Name(name) => Some(vec![name.clone()]),
        LabelExpr::Any | LabelExpr::Not(_) => None,
        LabelExpr::And(parts) => {
            let known: Vec<_> = parts.iter().filter_map(required_names).flatten().collect();
            (!known.is_empty()).then_some(known)
        }
        LabelExpr::Or(parts) => {
            let all: Option<Vec<_>> = parts.iter().map(required_names).collect();
            all.map(|all| all.concat())
        }
    }
}

/// `:A, :B`.
fn listed(names: &[SmolStr], separator: &str) -> String {
    let names: Vec<String> = names.iter().map(|name| format!(":{name}")).collect();
    names.join(separator)
}

fn undeclared(ty: &Type, property: &str) -> String {
    let (what, names) = match ty {
        Type::Relationship(names) => ("relationship type(s)", names),
        Type::Node(names) => ("label(s)", names),
        _ => ("value", &None),
    };
    let names = listed(names.as_deref().unwrap_or_default(), ", ");
    format!("property `{property}` is not declared on {what} {names}")
}

/// Whether a property of type `declared` can hold a `found`.
fn storable(found: &Type, declared: &Type) -> bool {
    match (found, declared) {
        (Type::List(found), Type::List(declared)) => storable(found, declared),
        (Type::Date | Type::Time | Type::Datetime, Type::Date | Type::Time | Type::Datetime) => {
            found == declared
        }
        _ => found.is(declared.kinds()),
    }
}

fn literal_type(literal: &Literal) -> Type {
    match literal {
        Literal::Null => Type::Null,
        Literal::Bool(_) => Type::Bool,
        Literal::Int(_) => Type::Int,
        Literal::Float(_) => Type::Float,
        Literal::Decimal(_) => Type::Num,
        Literal::String(_) => Type::String,
        Literal::Bytes(_) => Type::Bytes,
        Literal::Temporal(Temporal::Date, _) => Type::Date,
        Literal::Temporal(Temporal::Time, _) => Type::Time,
        Literal::Temporal(Temporal::DateTime, _) => Type::Datetime,
        Literal::Temporal(Temporal::Duration, _) => Type::Duration,
    }
}

fn result_type(known: &Builtin, args: &[Type]) -> Type {
    let first = || args.first().cloned().unwrap_or_default();
    match known.returns {
        Returns::Any => Type::Any,
        Returns::Bool => Type::Bool,
        Returns::Int => Type::Int,
        Returns::Float => Type::Float,
        Returns::String => Type::String,
        Returns::Bytes => Type::Bytes,
        Returns::Date => Type::Date,
        Returns::Time => Type::Time,
        Returns::Datetime => Type::Datetime,
        Returns::Duration => Type::Duration,
        Returns::Map => Type::Map(None),
        Returns::Node => Type::Node(None),
        Returns::List => Type::list(Type::Any),
        Returns::Ints => Type::list(Type::Int),
        Returns::Strings => Type::list(Type::String),
        Returns::Nodes => Type::list(Type::Node(None)),
        Returns::Edges => Type::list(Type::Relationship(None)),
        Returns::Arg => first(),
        Returns::AnyArg => args.iter().cloned().reduce(Type::join).unwrap_or_default(),
        Returns::Element => first().element(),
        Returns::ListOfArg => Type::list(first()),
    }
}
