//! Runs plans on a small graph in memory (spec 0005 §5), so that tests can
//! compare results. That is the evidence that a plan means what the query
//! says.
//!
//! It does what the documentation of each operator says and nothing clever:
//! every operator makes all its rows before the next one starts. What needs a
//! catalog or regular expressions is [`Error::Unsupported`].

mod expr;
mod functions;
mod temporal;
pub mod value;

use std::collections::{BTreeMap, HashMap};

use cyrs_plan::{
    Action, ApplyMode, Count, Direction, Expr, LabelExpr, NewElement, Op, OpId, PathMode,
    PathSearch, Plan, PropertyKey, RemoveItem, SetItem, SetOp, Statement, VarId,
};
use smol_str::SmolStr;

use value::{Element, Graph, Value, order_all};

/// Why there is no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The query fails.
    Failed(String),
    /// This evaluator cannot run it.
    Unsupported(String),
}

type Result<T> = std::result::Result<T, Error>;

fn fail<T>(why: impl Into<String>) -> Result<T> {
    Err(Error::Failed(why.into()))
}

fn unsupported<T>(what: impl Into<String>) -> Result<T> {
    Err(Error::Unsupported(what.into()))
}

/// What queries work on.
#[derive(Debug, Clone, Default)]
pub struct World {
    /// The graph.
    pub graph: Graph,
    /// Parameters.
    pub params: BTreeMap<SmolStr, Value>,
    /// Procedures by name.
    pub procedures: BTreeMap<String, Procedure>,
}

/// A procedure that is a table: it returns the rows whose inputs are its
/// arguments.
#[derive(Debug, Clone, Default)]
pub struct Procedure {
    /// Names of the inputs.
    pub inputs: Vec<SmolStr>,
    /// Names of the outputs.
    pub outputs: Vec<SmolStr>,
    /// Inputs, then outputs.
    pub rows: Vec<Vec<Value>>,
}

/// The result of a query.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    /// Names of the columns.
    pub columns: Vec<SmolStr>,
    /// The rows.
    pub rows: Vec<Vec<Value>>,
}

/// Runs the statements of a plan and returns the result of the last one.
///
/// # Errors
/// If it fails, or needs something this evaluator does not have.
pub fn run(plan: &Plan, world: &mut World) -> Result<Output> {
    let mut output = Output {
        columns: Vec::new(),
        rows: Vec::new(),
    };
    for statement in &plan.statements {
        let Action::Query { root, columns } = &statement.action else {
            return unsupported("sessions and transactions");
        };
        let empty = Row {
            values: vec![Value::Null; plan.vars.len()],
            trace: Vec::new(),
        };
        let mut run = Run {
            plan,
            statement,
            world,
            case_operand: Value::Null,
        };
        let rows = run.rows(*root, &empty)?;
        let ends = world.graph.alive(false).filter_map(|(_, edge)| edge.ends);
        for (from, to) in ends {
            if [from, to].iter().any(|n| world.graph.elements[*n].deleted) {
                return fail("a deleted node still has edges");
            }
        }
        output = result(statement, *root, columns, &rows, world);
    }
    Ok(output)
}

fn result(
    statement: &Statement,
    root: OpId,
    columns: &[cyrs_plan::Column],
    rows: &[Row],
    world: &World,
) -> Output {
    // A call on its own returns all that the procedure does.
    if let Op::Call {
        procedure,
        yields: None,
        ..
    } = statement.op(root)
    {
        let procedure = &world.procedures[&procedure.name.join(".")];
        let rows = rows.iter().map(|row| row.trace.clone());
        return Output {
            columns: procedure.outputs.clone(),
            rows: rows.filter(|row| !row.is_empty()).collect(),
        };
    }
    let pick = |row: &Row| columns.iter().map(|c| row.get(c.var).clone()).collect();
    let rows = if columns.is_empty() { &[] } else { rows };
    Output {
        columns: columns.iter().map(|c| c.name.clone()).collect(),
        rows: rows.iter().map(pick).collect(),
    }
}

#[derive(Debug, Clone)]
struct Row {
    /// The value of every variable of the plan, null if it has none yet.
    values: Vec<Value>,
    /// The nodes and edges that a pattern went along since the start of the
    /// nested plan.
    trace: Vec<Value>,
}

impl Row {
    fn get(&self, var: VarId) -> &Value {
        &self.values[var.0 as usize]
    }

    fn set(&mut self, var: VarId, value: Value) {
        self.values[var.0 as usize] = value;
    }

    fn with(&self, var: VarId, value: Value) -> Self {
        let mut row = self.clone();
        row.set(var, value);
        row
    }
}

struct Run<'a> {
    plan: &'a Plan,
    statement: &'a Statement,
    world: &'a mut World,
    case_operand: Value,
}

/// Rows of operators that ran already: one may be the input of two others.
type Done = HashMap<OpId, Vec<Row>>;

impl Run<'_> {
    /// The rows of an operator, where `Op::Argument` is `outer`.
    fn rows(&mut self, root: OpId, outer: &Row) -> Result<Vec<Row>> {
        let outer = Row {
            values: outer.values.clone(),
            trace: Vec::new(),
        };
        self.operator(root, &outer, &mut Done::new())
    }

    fn operator(&mut self, id: OpId, outer: &Row, done: &mut Done) -> Result<Vec<Row>> {
        if let Some(rows) = done.get(&id) {
            return Ok(rows.clone());
        }
        let statement = self.statement;
        let op = statement.op(id);
        let rows = match op {
            Op::Argument => vec![outer.clone()],
            Op::SetOp {
                input,
                left,
                right,
                kind,
                columns,
            } => {
                self.operator(*input, outer, done)?;
                let mut side = |id: OpId, pick: fn(&(VarId, VarId, VarId)) -> VarId| {
                    let rows = self.operator(id, outer, done)?;
                    let rename = |row: &Row| {
                        let mut new = outer.clone();
                        for column in columns {
                            new.set(column.0, row.get(pick(column)).clone());
                        }
                        new
                    };
                    Ok(rows.iter().map(rename).collect::<Vec<_>>())
                };
                combine(*kind, side(*left, |c| c.1)?, side(*right, |c| c.2)?)
            }
            _ => {
                let [input, _] = op.inputs();
                let input = input.expect("every other operator has an input");
                let input = self.operator(input, outer, done)?;
                self.apply(op, input, outer)?
            }
        };
        done.insert(id, rows.clone());
        Ok(rows)
    }

    fn apply(&mut self, op: &Op, input: Vec<Row>, outer: &Row) -> Result<Vec<Row>> {
        let mut out = Vec::new();
        match op {
            Op::Argument | Op::SetOp { .. } => unreachable!("they have no single input"),
            Op::NodeScan { var, labels, .. } => {
                for row in input {
                    let nodes: Vec<_> = self.world.graph.alive(true).map(|(id, _)| id).collect();
                    for id in nodes {
                        if self.matches(id, labels.as_ref()) {
                            let mut row = row.with(*var, Value::Node(id));
                            row.trace = vec![Value::Node(id)];
                            out.push(row);
                        }
                    }
                }
            }
            Op::Expand { .. } => {
                for row in input {
                    self.expand(op, &row, &mut out)?;
                }
            }
            Op::Repeat { from, min, .. } => {
                for row in input {
                    let Value::Node(node) = *row.get(*from) else {
                        continue;
                    };
                    let mut first = row.clone();
                    first.trace = vec![Value::Node(node)];
                    self.repeat(op, &row, first, &mut Vec::new(), *min, &mut out)?;
                }
            }
            Op::Branch {
                branches, distinct, ..
            } => {
                for row in input {
                    let start = out.len();
                    for branch in branches {
                        for mut found in self.rows(*branch, &row)? {
                            let known = out[start..].iter().any(|other: &Row| {
                                self.same_names(other, &found)
                                    && other.trace.ends_with(&found.trace)
                            });
                            if !(*distinct && known) {
                                found.trace = [row.trace.clone(), found.trace].concat();
                                out.push(found);
                            }
                        }
                    }
                }
            }
            Op::DistinctEdges { edges, .. } => {
                out = input;
                out.retain(|row| {
                    let mut all = Vec::new();
                    for var in edges {
                        collect_edges(row.get(*var), &mut all);
                    }
                    is_unique(&all)
                });
            }
            Op::SelectPaths {
                body,
                path,
                search,
                mode,
                ..
            } => {
                for row in input {
                    let mut found = self.rows(*body, &row)?;
                    found.retain(|row| allows(*mode, row.get(*path)));
                    self.select(found, *path, search, *mode, &mut out)?;
                }
            }
            Op::Filter { predicate, .. } => {
                for row in input {
                    match self.expr(predicate, &row)? {
                        Value::Bool(true) => out.push(row),
                        Value::Bool(false) | Value::Null => {}
                        other => return fail(format!("the condition is {other:?}")),
                    }
                }
            }
            Op::Extend { items, .. } => {
                for mut row in input {
                    for (var, value) in items {
                        let value = self.expr(value, &row)?;
                        row.set(*var, value);
                    }
                    out.push(row);
                }
            }
            Op::Project { items, .. } => {
                for row in input {
                    let mut new = outer.clone();
                    for (var, value) in items {
                        new.set(*var, self.expr(value, &row)?);
                    }
                    out.push(new);
                }
            }
            Op::Aggregate {
                keys, aggregates, ..
            } => out = self.group(keys, aggregates, &input, outer)?,
            Op::Distinct { .. } => {
                for row in input {
                    if !out
                        .iter()
                        .any(|other: &Row| expr::same(&other.values, &row.values))
                    {
                        out.push(row);
                    }
                }
            }
            Op::Sort { keys, .. } => {
                let mut keyed = Vec::new();
                for row in input {
                    let values = keys.iter().map(|key| self.expr(&key.expr, &row));
                    keyed.push((values.collect::<Result<Vec<_>>>()?, row));
                }
                keyed.sort_by(|(a, _), (b, _)| {
                    let by_key = keys.iter().zip(a.iter().zip(b)).map(|(key, (a, b))| {
                        let nulls = (*b == Value::Null).cmp(&(*a == Value::Null));
                        if nulls.is_ne() {
                            return if key.nulls_first {
                                nulls
                            } else {
                                nulls.reverse()
                            };
                        }
                        let order = a.order(b);
                        if key.descending {
                            order.reverse()
                        } else {
                            order
                        }
                    });
                    by_key.fold(std::cmp::Ordering::Equal, std::cmp::Ordering::then)
                });
                out = keyed.into_iter().map(|(_, row)| row).collect();
            }
            Op::Skip { count, .. } => {
                let count = expr::count(&self.expr(count, outer)?)?;
                out = input.into_iter().skip(count).collect();
            }
            Op::Limit { count, .. } => {
                let count = expr::count(&self.expr(count, outer)?)?;
                out = input.into_iter().take(count).collect();
            }
            Op::Unnest {
                list, var, index, ..
            } => {
                for row in input {
                    let items = match self.expr(list, &row)? {
                        Value::Null => continue,
                        Value::List(items) => items,
                        other => return fail(format!("{other:?} is not a list")),
                    };
                    for (i, item) in items.into_iter().enumerate() {
                        let mut row = row.with(*var, item);
                        if let Some((base, var)) = index {
                            row.set(*var, expr::position(*base, i));
                        }
                        out.push(row);
                    }
                }
            }
            Op::Apply {
                body, mode, binds, ..
            } => {
                for row in input {
                    let found = self.rows(*body, &row)?;
                    if *mode == ApplyMode::Unit
                        || (*mode == ApplyMode::Optional && found.is_empty())
                    {
                        out.push(row);
                        continue;
                    }
                    out.extend(found.iter().map(|found| take(&row, found, binds)));
                }
            }
            Op::Call { .. } => {
                for row in input {
                    self.call(op, &row, &mut out)?;
                }
            }
            Op::Create { elements, .. } => {
                for mut row in input {
                    self.create(elements, &mut row, false)?;
                    out.push(row);
                }
            }
            Op::Merge {
                body,
                binds,
                elements,
                on_create,
                on_match,
                ..
            } => {
                for mut row in input {
                    let found = self.rows(*body, &row)?;
                    if found.is_empty() {
                        self.create(elements, &mut row, true)?;
                        self.set(on_create, &row)?;
                        out.push(row);
                        continue;
                    }
                    for found in found {
                        let row = take(&row, &found, binds);
                        self.set(on_match, &row)?;
                        out.push(row);
                    }
                }
            }
            Op::Set { items, .. } => {
                out = input;
                for row in &out {
                    self.set(items, row)?;
                }
            }
            Op::Remove { items, .. } => {
                out = input;
                for row in &out {
                    self.remove(items, row)?;
                }
            }
            Op::Delete {
                targets, detach, ..
            } => {
                out = input;
                for row in &out {
                    for value in self.all(targets, row)? {
                        self.delete(&value, *detach)?;
                    }
                }
            }
            Op::Finish { .. } => {}
            Op::UseGraph { .. } | Op::UseSchema { .. } | Op::Catalog { .. } => {
                return unsupported("graphs and schemas by name");
            }
        }
        Ok(out)
    }

    /// Whether all variables with a name are equal.
    fn same_names(&self, a: &Row, b: &Row) -> bool {
        let both = a.values.iter().zip(&b.values);
        let mut named = both
            .zip(&self.plan.vars)
            .filter(|(_, var)| !var.name.is_empty());
        named.all(|((a, b), _)| a.order(b).is_eq())
    }

    fn matches(&self, id: usize, labels: Option<&LabelExpr>) -> bool {
        let element = &self.world.graph.elements[id];
        labels.is_none_or(|labels| expr::has_labels(&element.labels, labels))
    }

    fn expand(&self, op: &Op, row: &Row, out: &mut Vec<Row>) -> Result<()> {
        let Op::Expand {
            from,
            edge,
            to,
            into,
            direction,
            labels,
            to_labels,
            ..
        } = op
        else {
            unreachable!("called for `Expand`");
        };
        let start = match row.get(*from) {
            Value::Node(node) => *node,
            Value::Null => return Ok(()),
            other => return fail(format!("{other:?} is not a node")),
        };
        for (id, element) in self.world.graph.alive(false) {
            let (source, destination) = element.ends.expect("an edge has ends");
            let (left, right, neither) = sides(*direction);
            let (forward, backward) = if element.directed {
                (right, left)
            } else {
                (neither, neither)
            };
            let other = if forward && source == start {
                destination
            } else if backward && destination == start {
                source
            } else {
                continue;
            };
            let fits = !*into || *row.get(*to) == Value::Node(other);
            if fits && self.matches(id, labels.as_ref()) && self.matches(other, to_labels.as_ref())
            {
                let mut row = row.with(*edge, Value::Edge(id));
                row.set(*to, Value::Node(other));
                if row.trace.is_empty() {
                    row.trace.push(Value::Node(start));
                }
                row.trace.extend([Value::Edge(id), Value::Node(other)]);
                out.push(row);
            }
        }
        Ok(())
    }

    /// Adds a row for `state`, if it repeated often enough, and for every way
    /// to go on from there. `exports` has one entry per repetition.
    fn repeat(
        &mut self,
        op: &Op,
        row: &Row,
        state: Row,
        exports: &mut Vec<Vec<Value>>,
        min: u64,
        out: &mut Vec<Row>,
    ) -> Result<()> {
        let Op::Repeat {
            to,
            into,
            body,
            start,
            end,
            max,
            path,
            exports: names,
            lists,
            ..
        } = op
        else {
            unreachable!("called for `Repeat`");
        };
        let here = state.trace.last().cloned().unwrap_or(Value::Null);
        let times = exports.len() as u64;
        if times >= min && (!*into || *row.get(*to) == here) {
            let mut found = row.with(*to, here.clone());
            for (i, (_, outer)) in names.iter().enumerate() {
                let mut values = exports.iter().map(|values| values[i].clone());
                let value = if *lists {
                    Value::List(values.collect())
                } else {
                    values.next().unwrap_or(Value::Null)
                };
                found.set(*outer, value);
            }
            found.set(*path, Value::Path(state.trace.clone()));
            join(&mut found.trace, &state.trace);
            out.push(found);
        }
        if max.is_some_and(|max| times >= max) {
            return Ok(());
        }
        for next in self.rows(*body, &row.with(*start, here))? {
            let mut longer = state.clone();
            join(&mut longer.trace, &next.trace);
            if longer.trace.last() != Some(next.get(*end)) {
                longer.trace.push(next.get(*end).clone());
            }
            let mut edges = Vec::new();
            collect_edges(&Value::Path(longer.trace.clone()), &mut edges);
            // Without an upper bound something above drops repeated edges.
            if max.is_none() && (!is_unique(&edges) || next.trace.len() < 2) {
                continue;
            }
            exports.push(
                names
                    .iter()
                    .map(|(inner, _)| next.get(*inner).clone())
                    .collect(),
            );
            self.repeat(op, row, longer, exports, min, out)?;
            exports.pop();
        }
        Ok(())
    }

    fn select(
        &self,
        found: Vec<Row>,
        path: VarId,
        search: &PathSearch,
        mode: PathMode,
        out: &mut Vec<Row>,
    ) -> Result<()> {
        let nodes_of = |row: &Row| match row.get(path) {
            Value::Path(parts) => (parts.first().cloned(), parts.last().cloned()),
            _ => (None, None),
        };
        let length = |row: &Row| match row.get(path) {
            Value::Path(parts) => parts.len() / 2,
            _ => 0,
        };
        let number = |count: &Count| match count {
            Count::Number(n) => Ok(usize::try_from(*n).unwrap_or(usize::MAX)),
            Count::Parameter(name) => {
                expr::count(self.world.params.get(name).unwrap_or(&Value::Null))
            }
        };
        let mut partitions: Vec<Vec<Row>> = Vec::new();
        for row in found {
            match partitions
                .iter()
                .position(|p| nodes_of(&p[0]) == nodes_of(&row))
            {
                Some(i) => partitions[i].push(row),
                None => partitions.push(vec![row]),
            }
        }
        for mut rows in partitions {
            rows.sort_by_key(length);
            let shortest = length(&rows[0]);
            match search {
                PathSearch::All => {}
                PathSearch::AnyShortest => rows.truncate(1),
                PathSearch::AllShortest => rows.retain(|row| length(row) == shortest),
                PathSearch::Shortest(_) | PathSearch::ShortestGroups(_)
                    if mode == PathMode::Walk =>
                {
                    return unsupported("several shortest walks, which may repeat edges");
                }
                PathSearch::Any(count) | PathSearch::Shortest(count) => {
                    rows.truncate(number(count)?);
                }
                PathSearch::ShortestGroups(count) => {
                    let mut lengths: Vec<_> = rows.iter().map(length).collect();
                    lengths.dedup();
                    lengths.truncate(number(count)?);
                    rows.retain(|row| lengths.contains(&length(row)));
                }
            }
            out.append(&mut rows);
        }
        Ok(())
    }

    fn group(
        &mut self,
        keys: &[(VarId, Expr)],
        aggregates: &[(VarId, cyrs_plan::Aggregate)],
        input: &[Row],
        outer: &Row,
    ) -> Result<Vec<Row>> {
        let mut groups: Vec<(Vec<Value>, Vec<&Row>)> = Vec::new();
        if keys.is_empty() {
            groups.push((Vec::new(), Vec::new()));
        }
        for row in input {
            let key = keys.iter().map(|(_, key)| self.expr(key, row));
            let key = key.collect::<Result<Vec<_>>>()?;
            match groups.iter_mut().find(|(k, _)| order_all(k, &key).is_eq()) {
                Some((_, rows)) => rows.push(row),
                None => groups.push((key, vec![row])),
            }
        }
        let mut out = Vec::new();
        for (key, rows) in groups {
            let mut new = outer.clone();
            for ((var, _), value) in keys.iter().zip(key) {
                new.set(*var, value);
            }
            for (var, aggregate) in aggregates {
                let args = rows.iter().map(|row| self.all(&aggregate.args, row));
                let mut args = args.collect::<Result<Vec<_>>>()?;
                if args.is_empty() && !aggregate.args.is_empty() {
                    // Null is ignored: the value for no rows.
                    args.push(vec![Value::Null; aggregate.args.len()]);
                }
                let value = functions::aggregate(&aggregate.name, aggregate.distinct, args)?;
                new.set(*var, value);
            }
            out.push(new);
        }
        Ok(out)
    }

    fn call(&mut self, op: &Op, row: &Row, out: &mut Vec<Row>) -> Result<()> {
        let Op::Call {
            procedure,
            args,
            yields,
            optional,
            ..
        } = op
        else {
            unreachable!("called for `Call`");
        };
        let name = procedure.name.join(".");
        let Some(procedure) = self.world.procedures.get(&name).cloned() else {
            return unsupported("that procedure");
        };
        let params = &self.world.params;
        let given = procedure.inputs.iter().map(|name| params.get(name));
        let given: Option<Vec<_>> = given.map(Option::<&Value>::cloned).collect();
        let args = match (args, given) {
            (Some(args), _) => self.all(args, row)?,
            (None, Some(given)) => given,
            (None, None) => return fail("a missing parameter"),
        };
        let before = out.len();
        for found in &procedure.rows {
            let (inputs, outputs) = found.split_at(procedure.inputs.len());
            if order_all(inputs, &args).is_ne() {
                continue;
            }
            let mut row = row.clone();
            if yields.is_none() {
                row.trace = outputs.to_vec();
            }
            for (name, var) in yields.iter().flatten() {
                let column = procedure.outputs.iter().position(|output| output == name);
                row.set(*var, outputs[column.expect("a checked column")].clone());
            }
            out.push(row);
        }
        // A procedure without results is only called for its effect.
        if out.len() == before && (*optional || procedure.outputs.is_empty()) {
            out.push(row.clone());
        }
        Ok(())
    }

    fn create(&mut self, elements: &[NewElement], row: &mut Row, merge: bool) -> Result<()> {
        for element in elements {
            let (NewElement::Node { props, .. } | NewElement::Edge { props, .. }) = element;
            let mut values = BTreeMap::new();
            for (key, value) in props {
                let value = self.expr(value, row)?;
                if value == Value::Null && merge {
                    return fail("MERGE with a null property");
                }
                store(&mut values, key, value)?;
            }
            let mut new = Element {
                props: values,
                ..Element::default()
            };
            let var = match element {
                NewElement::Node { var, labels, .. } => {
                    new.labels = labels.iter().cloned().collect();
                    let id = self.world.graph.add(new);
                    row.set(*var, Value::Node(id));
                    continue;
                }
                NewElement::Edge {
                    var,
                    labels,
                    from,
                    to,
                    directed,
                    ..
                } => {
                    let (&Value::Node(from), &Value::Node(to)) = (row.get(*from), row.get(*to))
                    else {
                        return fail("an edge without its nodes");
                    };
                    new.labels.extend(labels.iter().cloned());
                    new.ends = Some((from, to));
                    new.directed = *directed;
                    *var
                }
            };
            let id = self.world.graph.add(new);
            row.set(var, Value::Edge(id));
        }
        Ok(())
    }

    /// The element to change, unless it is null.
    fn target(&mut self, target: &Expr, row: &Row) -> Result<Option<&mut Element>> {
        match self.expr(target, row)? {
            Value::Null => Ok(None),
            Value::Node(id) | Value::Edge(id) => Ok(Some(&mut self.world.graph.elements[id])),
            other => fail(format!("{other:?} cannot be changed")),
        }
    }

    fn key(&mut self, key: &PropertyKey<Expr>, row: &Row) -> Result<SmolStr> {
        match key {
            PropertyKey::Name(name) => Ok(name.clone()),
            PropertyKey::Computed(e) => match self.expr(e, row)? {
                Value::String(name) => Ok(name),
                other => fail(format!("{other:?} is not a property name")),
            },
        }
    }

    fn set(&mut self, items: &[SetItem<Expr>], row: &Row) -> Result<()> {
        for item in items {
            match item {
                SetItem::Property { target, key, value } => {
                    let (key, value) = (self.key(key, row)?, self.expr(value, row)?);
                    if let Some(element) = self.target(target, row)? {
                        store(&mut element.props, &key, value)?;
                    }
                }
                SetItem::Map {
                    target,
                    value,
                    merge,
                } => {
                    let map = match self.expr(value, row)? {
                        Value::Map(map) => map,
                        value => {
                            match functions::call(&self.world.graph, "properties", &[value])? {
                                Value::Map(map) => map,
                                _ => continue,
                            }
                        }
                    };
                    if let Some(element) = self.target(target, row)? {
                        if !merge {
                            element.props.clear();
                        }
                        for (key, value) in map {
                            store(&mut element.props, &key, value)?;
                        }
                    }
                }
                SetItem::Labels { target, labels } => {
                    if let Some(element) = self.target(target, row)? {
                        element.labels.extend(labels.iter().cloned());
                    }
                }
            }
        }
        Ok(())
    }

    fn remove(&mut self, items: &[RemoveItem<Expr>], row: &Row) -> Result<()> {
        for item in items {
            match item {
                RemoveItem::Property { target, key } => {
                    let key = self.key(key, row)?;
                    if let Some(element) = self.target(target, row)? {
                        element.props.remove(&key);
                    }
                }
                RemoveItem::Labels { target, labels } => {
                    if let Some(element) = self.target(target, row)? {
                        element.labels.retain(|label| !labels.contains(label));
                    }
                }
            }
        }
        Ok(())
    }

    fn delete(&mut self, value: &Value, detach: bool) -> Result<()> {
        match value {
            Value::Null => {}
            Value::Edge(id) => self.world.graph.elements[*id].deleted = true,
            Value::Node(id) => {
                self.world.graph.elements[*id].deleted = true;
                for element in &mut self.world.graph.elements {
                    let touches = element.ends.is_some_and(|(a, b)| a == *id || b == *id);
                    element.deleted |= detach && touches;
                }
            }
            Value::Path(parts) => {
                for part in parts {
                    self.delete(part, detach)?;
                }
            }
            _ => return fail(format!("{value:?} cannot be deleted")),
        }
        Ok(())
    }
}

/// Whether an edge may lead left, lead right, or have no direction.
fn sides(direction: Direction) -> (bool, bool, bool) {
    match direction {
        Direction::Left => (true, false, false),
        Direction::Right => (false, true, false),
        Direction::Undirected => (false, false, true),
        Direction::LeftOrUndirected => (true, false, true),
        Direction::UndirectedOrRight => (false, true, true),
        Direction::LeftOrRight => (true, true, false),
        Direction::Any => (true, true, true),
    }
}

/// `row` with some variables of another.
fn take(row: &Row, from: &Row, binds: &[VarId]) -> Row {
    let mut row = row.clone();
    for var in binds {
        row.set(*var, from.get(*var).clone());
    }
    row
}

/// Goes on along a pattern from the node where it stopped.
fn join(trace: &mut Vec<Value>, more: &[Value]) {
    let overlap = usize::from(trace.last().is_some() && trace.last() == more.first());
    trace.extend_from_slice(&more[overlap..]);
}

/// A property can hold a plain value or a list of them; null removes it.
fn store(props: &mut BTreeMap<SmolStr, Value>, key: &SmolStr, value: Value) -> Result<()> {
    let is_plain = |v: &Value| {
        matches!(
            v,
            Value::Bool(_)
                | Value::Int(_)
                | Value::Float(_)
                | Value::String(_)
                | Value::Moment(_)
                | Value::Duration(_)
        )
    };
    match value {
        Value::Null => drop(props.remove(key)),
        Value::List(items) if !items.iter().all(is_plain) => {
            return fail("a property cannot hold that list");
        }
        value if is_plain(&value) || matches!(value, Value::List(_)) => {
            props.insert(key.clone(), value);
        }
        value => return fail(format!("a property cannot hold {value:?}")),
    }
    Ok(())
}

fn collect_edges(value: &Value, out: &mut Vec<Value>) {
    match value {
        Value::Edge(_) => out.push(value.clone()),
        Value::List(items) | Value::Path(items) => items.iter().for_each(|v| collect_edges(v, out)),
        _ => {}
    }
}

fn is_unique(values: &[Value]) -> bool {
    values
        .iter()
        .enumerate()
        .all(|(i, v)| !values[..i].contains(v))
}

fn allows(mode: PathMode, path: &Value) -> bool {
    let Value::Path(parts) = path else {
        return true;
    };
    let (edges, nodes): (Vec<_>, Vec<_>) = parts
        .iter()
        .cloned()
        .partition(|v| matches!(v, Value::Edge(_)));
    match mode {
        PathMode::Walk => true,
        PathMode::Trail => is_unique(&edges),
        PathMode::Acyclic => is_unique(&nodes),
        PathMode::Simple => {
            let closed = nodes.len() > 1 && nodes.first() == nodes.last();
            is_unique(&nodes[usize::from(closed)..])
        }
    }
}

fn combine(kind: SetOp, left: Vec<Row>, right: Vec<Row>) -> Vec<Row> {
    let find = |rows: &[Row], row: &Row| {
        rows.iter()
            .position(|other| expr::same(&other.values, &row.values))
    };
    let (mut out, all) = match kind {
        SetOp::Otherwise => return if left.is_empty() { right } else { left },
        SetOp::Union { all } => ([left, right].concat(), all),
        SetOp::Except { all } | SetOp::Intersect { all } => {
            let keep = matches!(kind, SetOp::Intersect { .. });
            // With `ALL`, each row of the right side counts for one on the
            // left.
            let mut rest = right;
            let mut out = left;
            out.retain(|row| {
                let found = find(&rest, row);
                if let Some(i) = found.filter(|_| all) {
                    rest.swap_remove(i);
                }
                found.is_some() == keep
            });
            (out, all)
        }
    };
    if !all {
        let mut unique: Vec<Row> = Vec::new();
        for row in out {
            if find(&unique, &row).is_none() {
                unique.push(row);
            }
        }
        out = unique;
    }
    out
}
