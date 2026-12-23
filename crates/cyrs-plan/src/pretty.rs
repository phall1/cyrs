//! Readable form of plans.
//!
//! One line per operator in the order they run. Nested plans are indented
//! below the operator that runs them; those in expressions are numbered.

use std::collections::BTreeSet;
use std::fmt::{self, Write};

use cyrs_hir::Direction;
use smol_str::SmolStr;

use crate::{
    Action, Aggregate, ApplyMode, BinaryOp, Catalog, CatalogPath, Column, Count, Expr, Field,
    GraphTypeSource, LabelExpr, Literal, NewElement, ObjectRef, Op, OpId, PathRoot, PathSearch,
    Plan, Predicate, PropertyKey, RemoveItem, SessionReset, SetItem, SetOp, Statement, UnaryOp,
    VarId,
};

impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names = BTreeSet::new();
        let named = self.vars.iter().map(|var| &var.name);
        let ambiguous = named.filter(|name| !names.insert(*name)).collect();
        for (i, statement) in self.statements.iter().enumerate() {
            if i > 0 {
                f.write_str(";\n")?;
            }
            let mut printer = Printer {
                plan: self,
                statement,
                ambiguous: &ambiguous,
                out: String::new(),
                depth: 0,
                nested: Vec::new(),
            };
            printer.action(&statement.action)?;
            f.write_str(&printer.out)?;
        }
        Ok(())
    }
}

struct Printer<'a> {
    plan: &'a Plan,
    statement: &'a Statement,
    /// Names that several variables have.
    ambiguous: &'a BTreeSet<&'a SmolStr>,
    out: String,
    depth: usize,
    /// Plans mentioned on the current line.
    nested: Vec<OpId>,
}

/// Quote a name unless it is a plain identifier.
fn name(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    if plain {
        name.to_owned()
    } else {
        format!("`{}`", name.replace('`', "``"))
    }
}

fn join<T>(items: &[T], separator: &str, f: impl Fn(&T) -> String) -> String {
    items.iter().map(f).collect::<Vec<_>>().join(separator)
}

impl Printer<'_> {
    fn var(&self, id: VarId) -> String {
        let var = &self.plan.vars[id.0 as usize];
        if var.name.is_empty() {
            return format!("#{}", id.0);
        }
        if self.ambiguous.contains(&var.name) {
            format!("{}#{}", name(&var.name), id.0)
        } else {
            name(&var.name)
        }
    }

    fn vars(&self, ids: &[VarId]) -> String {
        join(ids, ", ", |id| self.var(*id))
    }

    fn line(&mut self, text: &str) -> fmt::Result {
        writeln!(self.out, "{:1$}{text}", "", self.depth * 2)?;
        self.depth += 1;
        for body in std::mem::take(&mut self.nested) {
            writeln!(self.out, "{:1$}@{2}:", "", self.depth * 2, body.0)?;
            self.body(body, None)?;
        }
        self.depth -= 1;
        Ok(())
    }

    fn body(&mut self, last: OpId, stop: Option<OpId>) -> fmt::Result {
        self.depth += 1;
        self.chain(last, stop)?;
        self.depth -= 1;
        Ok(())
    }

    /// Everything from the start, or after `stop`, up to `last`.
    fn chain(&mut self, last: OpId, stop: Option<OpId>) -> fmt::Result {
        let mut ops = Vec::new();
        let mut next = Some(last);
        while let Some(id) = next.filter(|id| Some(*id) != stop) {
            ops.push(id);
            next = match self.statement.op(id) {
                Op::SetOp { input, .. } => Some(*input),
                op => op.inputs()[0],
            };
        }
        for id in ops.into_iter().rev() {
            self.op(self.statement.op(id))?;
        }
        Ok(())
    }

    /// Both operands of a set operation, `A UNION B`, start from the rows of
    /// `input`, which are printed before. In `A UNION B UNION C` the left
    /// operand is itself one; the three come out as siblings.
    fn set_op(&mut self, op: &Op) -> fmt::Result {
        let mut ops = vec![op];
        let mut first = OpId(0);
        while let Some(Op::SetOp { left, input, .. }) = ops.last() {
            first = *left;
            match self.statement.op(*left) {
                op @ Op::SetOp { input: same, .. } if same == input => ops.push(op),
                _ => break,
            }
        }
        let Op::SetOp { input, .. } = op else {
            return Ok(());
        };
        self.line("|")?;
        self.body(first, Some(*input))?;
        for op in ops.into_iter().rev() {
            let Op::SetOp {
                right,
                kind,
                columns,
                ..
            } = op
            else {
                continue;
            };
            let (kind, all) = match kind {
                SetOp::Union { all } => ("Union", *all),
                SetOp::Except { all } => ("Except", *all),
                SetOp::Intersect { all } => ("Intersect", *all),
                SetOp::Otherwise => ("Otherwise", false),
            };
            let all = if all { " all" } else { "" };
            let columns = join(columns, ", ", |(out, l, r)| {
                format!("{} = {} | {}", self.var(*out), self.var(*l), self.var(*r))
            });
            self.line(format!("{kind}{all} {columns}").trim_end())?;
            self.body(*right, Some(*input))?;
        }
        Ok(())
    }

    fn action(&mut self, action: &Action) -> fmt::Result {
        let text = match action {
            Action::Query { root, columns } => {
                self.chain(*root, None)?;
                if columns.is_empty() {
                    return Ok(());
                }
                format!("Return {}", self.columns(columns))
            }
            Action::SetSchema(schema) => format!("SetSchema {}", self.object(schema)),
            Action::SetGraph(graph) => format!("SetGraph {}", self.object(graph)),
            Action::SetTimeZone(zone) => format!("SetTimeZone '{zone}'"),
            Action::SetParameter {
                name,
                if_not_exists,
                value,
            } => {
                let keep = if *if_not_exists { " if not exists" } else { "" };
                format!("SetParameter{keep} ${name} = {}", self.expr(value))
            }
            Action::Reset(SessionReset::Parameter(name)) => format!("Reset ${name}"),
            Action::Reset(target) => format!("Reset {target:?}"),
            Action::Close => "Close".to_owned(),
            Action::StartTransaction { write } => match write {
                None => "StartTransaction".to_owned(),
                Some(true) => "StartTransaction read write".to_owned(),
                Some(false) => "StartTransaction read only".to_owned(),
            },
            Action::Commit => "Commit".to_owned(),
            Action::Rollback => "Rollback".to_owned(),
        };
        self.line(&text)
    }

    fn columns(&self, columns: &[Column]) -> String {
        join(columns, ", ", |c| {
            let var = self.var(c.var);
            let name = name(&c.name);
            if var == name {
                var
            } else {
                format!("{var} AS {name}")
            }
        })
    }

    // --- Operators -----------------------------------------------------------

    fn op(&mut self, op: &Op) -> fmt::Result {
        match op {
            Op::Argument => Ok(()),
            Op::NodeScan { var, labels, .. } => {
                let text = format!("NodeScan {}{}", self.var(*var), labels_of(labels.as_ref()));
                self.line(&text)
            }
            Op::Expand {
                from,
                edge,
                to,
                into,
                direction,
                labels,
                to_labels,
                ..
            } => {
                let (open, close) = arrows(*direction);
                let text = format!(
                    "Expand{} ({}){open}[{}{}]{close}({}{})",
                    if *into { " into" } else { "" },
                    self.var(*from),
                    self.var(*edge),
                    labels_of(labels.as_ref()),
                    self.var(*to),
                    labels_of(to_labels.as_ref()),
                );
                self.line(&text)
            }
            Op::Repeat { .. } => self.repeat(op),
            Op::Branch {
                branches, distinct, ..
            } => {
                self.line(if *distinct {
                    "Branch distinct"
                } else {
                    "Branch"
                })?;
                self.depth += 1;
                for branch in branches {
                    self.line("|")?;
                    self.body(*branch, None)?;
                }
                self.depth -= 1;
                Ok(())
            }
            Op::DistinctEdges { edges, .. } => {
                let text = format!("DistinctEdges {}", self.vars(edges));
                self.line(&text)
            }
            Op::SelectPaths {
                body,
                path,
                search,
                mode,
                ..
            } => {
                let search = match search {
                    PathSearch::All => "all".to_owned(),
                    PathSearch::Any(n) => format!("any {}", count(n)),
                    PathSearch::AnyShortest => "any shortest".to_owned(),
                    PathSearch::AllShortest => "all shortest".to_owned(),
                    PathSearch::Shortest(n) => format!("shortest {}", count(n)),
                    PathSearch::ShortestGroups(n) => format!("shortest {} groups", count(n)),
                };
                let mode = format!("{mode:?}").to_lowercase();
                let text = format!("SelectPaths {} {search} {mode}", self.var(*path));
                self.line(&text)?;
                self.body(*body, None)
            }
            Op::Filter { predicate, .. } => {
                let text = format!("Filter {}", self.expr(predicate));
                self.line(&text)
            }
            Op::Extend { items, .. } => {
                let text = format!("Extend {}", self.items(items));
                self.line(&text)
            }
            Op::Project { items, .. } => {
                let text = format!("Project {}", self.items(items));
                self.line(text.trim_end())
            }
            Op::Aggregate {
                keys, aggregates, ..
            } => {
                let mut text = "Aggregate".to_owned();
                if !keys.is_empty() {
                    write!(text, " by {}", self.items(keys))?;
                }
                for (i, (var, aggregate)) in aggregates.iter().enumerate() {
                    let separator = if i == 0 { ":" } else { "," };
                    let value = self.aggregate(aggregate);
                    write!(text, "{separator} {value} AS {}", self.var(*var))?;
                }
                self.line(&text)
            }
            Op::Distinct { .. } => self.line("Distinct"),
            Op::Sort { keys, .. } => {
                let mut parts = Vec::new();
                for key in keys {
                    let direction = if key.descending { " desc" } else { "" };
                    let nulls = match (key.nulls_first, key.descending) {
                        (true, false) => " nulls first",
                        (false, true) => " nulls last",
                        _ => "",
                    };
                    parts.push(format!("{}{direction}{nulls}", self.expr(&key.expr)));
                }
                self.line(&format!("Sort {}", parts.join(", ")))
            }
            Op::Skip { count, .. } => {
                let text = format!("Skip {}", self.expr(count));
                self.line(&text)
            }
            Op::Limit { count, .. } => {
                let text = format!("Limit {}", self.expr(count));
                self.line(&text)
            }
            Op::Unnest {
                list, var, index, ..
            } => {
                let mut text = format!("Unnest {} AS {}", self.expr(list), self.var(*var));
                if let Some((first, var)) = index {
                    write!(text, " at {} from {first}", self.var(*var))?;
                }
                self.line(&text)
            }
            Op::SetOp { .. } => self.set_op(op),
            Op::Apply {
                body, mode, binds, ..
            } => {
                let mode = match mode {
                    ApplyMode::Inner => "",
                    ApplyMode::Optional => " optional",
                    ApplyMode::Unit => " unit",
                };
                let text = format!("Apply{mode} {}", self.vars(binds));
                self.line(text.trim_end())?;
                self.body(*body, None)
            }
            Op::Call {
                procedure,
                args,
                yields,
                optional,
                ..
            } => {
                let optional = if *optional { " optional" } else { "" };
                let mut text = format!("Call{optional} {}", catalog_path(procedure));
                if let Some(args) = args {
                    write!(text, "({})", self.exprs(args))?;
                }
                if let Some(yields) = yields {
                    let yields = join(yields, ", ", |(column, var)| {
                        format!("{} AS {}", name(column), self.var(*var))
                    });
                    write!(text, " yield {yields}")?;
                }
                self.line(&text)
            }
            Op::UseGraph { graph, .. } => {
                let text = format!("UseGraph {}", self.object(graph));
                self.line(&text)
            }
            Op::UseSchema { schema, .. } => {
                let text = format!("UseSchema {}", self.object(schema));
                self.line(&text)
            }
            Op::Create { elements, .. } => {
                let text = format!("Create {}", self.elements(elements));
                self.line(text.trim_end())
            }
            Op::Merge {
                body,
                binds,
                elements,
                on_create,
                on_match,
                ..
            } => {
                let mut text = format!("Merge {}", self.vars(binds));
                write!(text, " else create {}", self.elements(elements))?;
                for (when, items) in [("create", on_create), ("match", on_match)] {
                    if !items.is_empty() {
                        write!(text, " on {when} set {}", self.set_items(items))?;
                    }
                }
                self.line(&text)?;
                self.body(*body, None)
            }
            Op::Set { items, .. } => {
                let text = format!("Set {}", self.set_items(items));
                self.line(&text)
            }
            Op::Remove { items, .. } => {
                let mut parts = Vec::new();
                for item in items {
                    parts.push(match item {
                        RemoveItem::Property { target, key } => self.property(target, key),
                        RemoveItem::Labels { target, labels } => {
                            format!("{}:{}", self.expr(target), join(labels, "&", |l| name(l)))
                        }
                    });
                }
                self.line(&format!("Remove {}", parts.join(", ")))
            }
            Op::Delete {
                targets, detach, ..
            } => {
                let detach = if *detach { " detach" } else { "" };
                let text = format!("Delete{detach} {}", self.exprs(targets));
                self.line(&text)
            }
            Op::Catalog { command, .. } => {
                let text = self.catalog(command);
                self.line(&text)
            }
            Op::Finish { .. } => self.line("Finish"),
        }
    }

    fn repeat(&mut self, op: &Op) -> fmt::Result {
        let Op::Repeat {
            from,
            to,
            into,
            body,
            start,
            end,
            min,
            max,
            path,
            exports,
            lists,
            ..
        } = op
        else {
            return Ok(());
        };
        let mut text = format!(
            "Repeat{} {min}..{} {} -> {} by {} -> {} AS {}",
            if *into { " into" } else { "" },
            max.map(|n| n.to_string()).unwrap_or_default(),
            self.var(*from),
            self.var(*to),
            self.var(*start),
            self.var(*end),
            self.var(*path),
        );
        if !exports.is_empty() {
            let what = if *lists { "list" } else { "optional" };
            let exports = join(exports, ", ", |(inner, outer)| {
                format!("{} AS {}", self.var(*inner), self.var(*outer))
            });
            write!(text, " {what} {exports}")?;
        }
        self.line(&text)?;
        self.body(*body, None)
    }

    fn items(&mut self, items: &[(VarId, Expr)]) -> String {
        let mut parts = Vec::new();
        for (var, value) in items {
            parts.push(if *value == Expr::Var(*var) {
                self.var(*var)
            } else {
                format!("{} AS {}", self.expr(value), self.var(*var))
            });
        }
        parts.join(", ")
    }

    fn elements(&mut self, elements: &[NewElement]) -> String {
        let mut parts = Vec::new();
        for element in elements {
            parts.push(match element {
                NewElement::Node { var, labels, props } => {
                    let labels = join(labels, "", |l| format!(":{}", name(l)));
                    let props = self.props(props);
                    format!("({}{labels}{props})", self.var(*var))
                }
                NewElement::Edge {
                    var,
                    labels,
                    from,
                    to,
                    directed,
                    props,
                } => {
                    let (open, close) = if *directed { ("-", "->") } else { ("~", "~") };
                    format!(
                        "({}){open}[{}{}{}]{close}({})",
                        self.var(*from),
                        self.var(*var),
                        join(labels, "", |l| format!(":{}", name(l))),
                        self.props(props),
                        self.var(*to)
                    )
                }
            });
        }
        parts.join(", ")
    }

    fn props(&mut self, props: &[(SmolStr, Expr)]) -> String {
        if props.is_empty() {
            return String::new();
        }
        let mut parts = Vec::new();
        for (key, value) in props {
            parts.push(format!("{}: {}", name(key), self.expr(value)));
        }
        format!(" {{{}}}", parts.join(", "))
    }

    fn property(&mut self, target: &Expr, key: &PropertyKey<Expr>) -> String {
        let target = self.expr(target);
        match key {
            PropertyKey::Name(key) => format!("{target}.{}", name(key)),
            PropertyKey::Computed(key) => format!("{target}[{}]", self.expr(key)),
        }
    }

    fn set_items(&mut self, items: &[SetItem<Expr>]) -> String {
        let mut parts = Vec::new();
        for item in items {
            parts.push(match item {
                SetItem::Property { target, key, value } => {
                    format!("{} = {}", self.property(target, key), self.expr(value))
                }
                SetItem::Map {
                    target,
                    value,
                    merge,
                } => {
                    let op = if *merge { "+=" } else { "=" };
                    format!("{} {op} {}", self.expr(target), self.expr(value))
                }
                SetItem::Labels { target, labels } => {
                    format!("{}:{}", self.expr(target), join(labels, "&", |l| name(l)))
                }
            });
        }
        parts.join(", ")
    }

    fn catalog(&mut self, command: &Catalog<Expr>) -> String {
        let flag = |on: bool, text: &'static str| if on { text } else { "" };
        match command {
            Catalog::CreateSchema {
                name,
                if_not_exists,
            } => format!(
                "CreateSchema{} {}",
                flag(*if_not_exists, " if not exists"),
                catalog_path(name)
            ),
            Catalog::CreateGraph {
                name,
                or_replace,
                if_not_exists,
                ty,
                copy_of,
            } => {
                let mut text = format!(
                    "CreateGraph{}{} {} {}",
                    flag(*or_replace, " or replace"),
                    flag(*if_not_exists, " if not exists"),
                    catalog_path(name),
                    self.graph_type(ty)
                );
                if let Some(graph) = copy_of {
                    text += " copy of ";
                    text += &self.object(graph);
                }
                text
            }
            Catalog::CreateGraphType {
                name,
                or_replace,
                if_not_exists,
                source,
            } => format!(
                "CreateGraphType{}{} {} {}",
                flag(*or_replace, " or replace"),
                flag(*if_not_exists, " if not exists"),
                catalog_path(name),
                self.graph_type(source)
            ),
            Catalog::Drop {
                object,
                name,
                if_exists,
            } => format!(
                "Drop{object:?}{} {}",
                flag(*if_exists, " if exists"),
                catalog_path(name)
            ),
        }
    }

    fn graph_type(&mut self, source: &GraphTypeSource<Expr>) -> String {
        match source {
            GraphTypeSource::Any => "any".to_owned(),
            GraphTypeSource::Named(path) => format!("typed {}", catalog_path(path)),
            GraphTypeSource::Like(graph) => format!("like {}", self.object(graph)),
            GraphTypeSource::Inline(ty) => ty.to_string(),
        }
    }

    fn object(&mut self, object: &ObjectRef<Expr>) -> String {
        match object {
            ObjectRef::Path(path) => catalog_path(path),
            ObjectRef::Expr(e) => format!("({})", self.expr(e)),
        }
    }

    // --- Expressions ----------------------------------------------------------------

    fn exprs(&mut self, exprs: &[Expr]) -> String {
        let mut parts = Vec::new();
        for expr in exprs {
            parts.push(self.expr(expr));
        }
        parts.join(", ")
    }

    fn aggregate(&mut self, aggregate: &Aggregate) -> String {
        let distinct = if aggregate.distinct { "distinct " } else { "" };
        let args = if aggregate.args.is_empty() {
            "*".to_owned()
        } else {
            self.exprs(&aggregate.args)
        };
        format!("{}({distinct}{args})", aggregate.name)
    }

    fn nested(&mut self, body: OpId) -> String {
        self.nested.push(body);
        format!("@{}", body.0)
    }

    /// Operands of operators get parentheses unless they are atoms.
    fn operand(&mut self, expr: &Expr) -> String {
        let text = self.expr(expr);
        let compound = matches!(
            expr,
            Expr::Binary(..)
                | Expr::Unary(..)
                | Expr::Is { .. }
                | Expr::Cast(..)
                | Expr::Typed(..)
                | Expr::Graph(_)
                | Expr::Table(_)
        );
        if compound { format!("({text})") } else { text }
    }

    fn expr(&mut self, expr: &Expr) -> String {
        match expr {
            Expr::Literal(literal) => literal_text(literal),
            Expr::Var(var) => self.var(*var),
            Expr::Param(param) => format!("${param}"),
            Expr::CaseOperand => "_".to_owned(),
            Expr::Prop(base, key) => format!("{}.{}", self.operand(base), name(key)),
            Expr::Index(base, index) => format!("{}[{}]", self.operand(base), self.expr(index)),
            Expr::Slice(base, from, to) => {
                let base = self.operand(base);
                let from = from.as_ref().map(|e| self.expr(e)).unwrap_or_default();
                let to = to.as_ref().map(|e| self.expr(e)).unwrap_or_default();
                format!("{base}[{from}..{to}]")
            }
            Expr::List(items) => format!("[{}]", self.exprs(items)),
            Expr::Path(items) => format!("path[{}]", self.exprs(items)),
            Expr::Map(fields) => {
                let mut parts = Vec::new();
                for field in fields {
                    parts.push(match field {
                        Field::Entry(key, value) => format!("{}: {}", name(key), self.expr(value)),
                        Field::All(value) => format!("..{}", self.operand(value)),
                    });
                }
                format!("{{{}}}", parts.join(", "))
            }
            Expr::Call {
                name: function,
                args,
                distinct,
            } => {
                let distinct = if *distinct { "distinct " } else { "" };
                format!("{function}({distinct}{})", self.exprs(args))
            }
            Expr::Aggregate(aggregate) => format!("{} within row", self.aggregate(aggregate)),
            Expr::Binary(op, lhs, rhs) => {
                let lhs = self.operand(lhs);
                format!("{lhs} {} {}", binary(*op), self.operand(rhs))
            }
            Expr::Unary(op, operand) => {
                let op = match op {
                    UnaryOp::Not => "NOT ",
                    UnaryOp::Neg => "-",
                    UnaryOp::Pos => "+",
                };
                format!("{op}{}", self.operand(operand))
            }
            Expr::Is {
                operand,
                test,
                negated,
            } => {
                let operand = self.operand(operand);
                let not = if *negated { "NOT " } else { "" };
                format!("{operand} IS {not}{}", self.predicate(test))
            }
            Expr::Cast(operand, ty) => format!("CAST({} AS {ty})", self.expr(operand)),
            Expr::Typed(operand, ty) => format!("{} TYPED {ty}", self.operand(operand)),
            Expr::Case {
                operand,
                arms,
                otherwise,
            } => {
                let mut text = "CASE".to_owned();
                if let Some(operand) = operand {
                    let _ = write!(text, " {}", self.expr(operand));
                }
                for (condition, value) in arms {
                    let condition = self.expr(condition);
                    let _ = write!(text, " WHEN {condition} THEN {}", self.expr(value));
                }
                if let Some(otherwise) = otherwise {
                    let _ = write!(text, " ELSE {}", self.expr(otherwise));
                }
                text + " END"
            }
            Expr::ListComprehension {
                var,
                list,
                filter,
                value,
            } => {
                let mut text = self.element(*var, list, filter.as_deref());
                if let Some(value) = value {
                    let _ = write!(text, " | {}", self.expr(value));
                }
                format!("[{text}]")
            }
            Expr::ListPredicate {
                kind,
                var,
                list,
                filter,
            } => {
                let kind = format!("{kind:?}").to_uppercase();
                format!("{kind}({})", self.element(*var, list, filter.as_deref()))
            }
            Expr::Let(items, value) => {
                let items = self.items(items);
                format!("LET {items} IN {} END", self.expr(value))
            }
            Expr::Exists(body) => format!("EXISTS {}", self.nested(*body)),
            Expr::Scalar(body, var) => format!("VALUE {}.{}", self.nested(*body), self.var(*var)),
            Expr::Collect(body, value) => {
                let body = self.nested(*body);
                format!("[{body} | {}]", self.expr(value))
            }
            Expr::TableQuery(body, columns) => {
                format!("TABLE {}({})", self.nested(*body), self.columns(columns))
            }
            Expr::Graph(object) => format!("GRAPH {}", self.object(object)),
            Expr::Table(object) => format!("TABLE {}", self.object(object)),
        }
    }

    fn element(&mut self, var: VarId, list: &Expr, filter: Option<&Expr>) -> String {
        let list = self.expr(list);
        let filter = filter.map(|e| format!(" WHERE {}", self.expr(e)));
        format!("{} IN {list}{}", self.var(var), filter.unwrap_or_default())
    }

    fn predicate(&mut self, test: &Predicate<Expr>) -> String {
        match test {
            Predicate::Null => "NULL".to_owned(),
            Predicate::Truth(Some(true)) => "TRUE".to_owned(),
            Predicate::Truth(Some(false)) => "FALSE".to_owned(),
            Predicate::Truth(None) => "UNKNOWN".to_owned(),
            Predicate::Typed(ty) => format!("TYPED {ty}"),
            Predicate::Normalized(form) => {
                format!("{} NORMALIZED", format!("{form:?}").to_uppercase())
            }
            Predicate::Directed => "DIRECTED".to_owned(),
            Predicate::Labeled(labels) => format!("LABELED {}", label_text(labels)),
            Predicate::SourceOf(edge) => format!("SOURCE OF {}", self.operand(edge)),
            Predicate::DestinationOf(edge) => format!("DESTINATION OF {}", self.operand(edge)),
        }
    }
}

fn arrows(direction: Direction) -> (&'static str, &'static str) {
    match direction {
        Direction::Left => ("<-", "-"),
        Direction::Right => ("-", "->"),
        Direction::Undirected => ("~", "~"),
        Direction::LeftOrUndirected => ("<~", "~"),
        Direction::UndirectedOrRight => ("~", "~>"),
        Direction::LeftOrRight => ("<-", "->"),
        Direction::Any => ("-", "-"),
    }
}

fn count(count: &Count) -> String {
    match count {
        Count::Number(n) => n.to_string(),
        Count::Parameter(name) => format!("${name}"),
    }
}

fn labels_of(labels: Option<&LabelExpr>) -> String {
    labels.map_or_else(String::new, |l| format!(" :{}", label_text(l)))
}

fn label_text(labels: &LabelExpr) -> String {
    let operand = |l: &LabelExpr| match l {
        LabelExpr::And(_) | LabelExpr::Or(_) => format!("({})", label_text(l)),
        _ => label_text(l),
    };
    match labels {
        LabelExpr::Name(label) => name(label),
        LabelExpr::Any => "%".to_owned(),
        LabelExpr::Not(inner) => format!("!{}", operand(inner)),
        LabelExpr::And(parts) => join(parts, "&", operand),
        LabelExpr::Or(parts) => join(parts, "|", operand),
    }
}

fn catalog_path(path: &CatalogPath) -> String {
    let mut out = match &path.root {
        PathRoot::Default => String::new(),
        PathRoot::Absolute => "/".to_owned(),
        PathRoot::Up(n) => "../".repeat(*n as usize),
        PathRoot::CurrentSchema => "./".to_owned(),
        PathRoot::HomeSchema => "HOME_SCHEMA/".to_owned(),
        PathRoot::Parameter(name) => format!("$${name}/"),
        PathRoot::CurrentGraph => "CURRENT_GRAPH".to_owned(),
        PathRoot::HomeGraph => "HOME_GRAPH".to_owned(),
    };
    for directory in &path.directories {
        out += &name(directory);
        out.push('/');
    }
    out + &join(&path.name, ".", |part| name(part))
}

fn literal_text(literal: &Literal) -> String {
    let quote = |text: &str| format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"));
    match literal {
        Literal::Null => "NULL".to_owned(),
        Literal::Bool(value) => value.to_string().to_uppercase(),
        Literal::Int(value) => value.to_string(),
        Literal::Float(value) => format!("{value:?}"),
        Literal::Decimal(value) => format!("{value}M"),
        Literal::String(value) => quote(value),
        Literal::Bytes(bytes) => {
            let mut text = "X'".to_owned();
            for byte in bytes {
                let _ = write!(text, "{byte:02X}");
            }
            text + "'"
        }
        Literal::Temporal(kind, text) => {
            format!("{} {}", format!("{kind:?}").to_uppercase(), quote(text))
        }
    }
}

fn binary(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Mod => "%",
        BinaryOp::Pow => "^",
        BinaryOp::Concat => "||",
        BinaryOp::Eq => "=",
        BinaryOp::Ne => "<>",
        BinaryOp::Lt => "<",
        BinaryOp::Le => "<=",
        BinaryOp::Gt => ">",
        BinaryOp::Ge => ">=",
        BinaryOp::And => "AND",
        BinaryOp::Or => "OR",
        BinaryOp::Xor => "XOR",
        BinaryOp::In => "IN",
        BinaryOp::StartsWith => "STARTS WITH",
        BinaryOp::EndsWith => "ENDS WITH",
        BinaryOp::Contains => "CONTAINS",
        BinaryOp::Matches => "=~",
    }
}
