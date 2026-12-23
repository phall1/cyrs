//! Expressions.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use cyrs_plan::{
    BinaryOp, Degree, Expr, Field, LabelExpr, ListPredicateKind, Literal, Predicate, UnaryOp,
};
use smol_str::SmolStr;

use super::functions::{self, int, number};
use super::value::{Graph, Value, order_all};
use super::{Result, Row, Run, fail, temporal, unsupported};

use Value::{Bool, Float, Int, List, Map, Null, String as Str};

impl Run<'_> {
    pub(super) fn all(&mut self, exprs: &[Expr], row: &Row) -> Result<Vec<Value>> {
        exprs.iter().map(|e| self.expr(e, row)).collect()
    }

    pub(super) fn expr(&mut self, expr: &Expr, row: &Row) -> Result<Value> {
        Ok(match expr {
            Expr::Literal(literal) => constant(literal)?,
            Expr::Var(var) => row.get(*var).clone(),
            Expr::Param(name) => match self.world.params.get(name) {
                Some(value) => value.clone(),
                None => return fail(format!("no parameter {name}")),
            },
            Expr::CaseOperand => self.case_operand.clone(),
            Expr::Prop(base, key) => {
                let base = self.expr(base, row)?;
                property(&self.world.graph, &base, key)?
            }
            Expr::Index(base, index) => {
                let (base, index) = (self.expr(base, row)?, self.expr(index, row)?);
                match (&base, &index) {
                    (Null, _) | (_, Null) => Null,
                    (List(items), Int(i)) => at(items.len(), *i)
                        .and_then(|i| items.get(i).cloned())
                        .unwrap_or(Null),
                    (Map(_) | Value::Node(_) | Value::Edge(_), Str(key)) => {
                        property(&self.world.graph, &base, key)?
                    }
                    _ => return fail(format!("{base:?}[{index:?}]")),
                }
            }
            Expr::Slice(base, from, to) => self.slice(base, from.as_deref(), to.as_deref(), row)?,
            Expr::List(items) => List(self.all(items, row)?),
            Expr::Map(fields) => Map(self.record(fields, row)?),
            Expr::Path(parts) => path(self.all(parts, row)?),
            Expr::Call { name, args, .. } => {
                let args = self.all(args, row)?;
                functions::call(&self.world.graph, &name.to_lowercase(), &args)?
            }
            Expr::Aggregate(aggregate) => self.within_row(aggregate, row)?,
            Expr::Binary(op, a, b) => self.binary(*op, a, b, row)?,
            Expr::Unary(op, operand) => match (op, self.expr(operand, row)?) {
                (_, Null) => Null,
                (UnaryOp::Not, Bool(b)) => Bool(!b),
                (UnaryOp::Neg, Float(f)) => Float(-f),
                (UnaryOp::Neg, Int(i)) => i
                    .checked_neg()
                    .map_or_else(|| fail("overflow"), |i| Ok(Int(i)))?,
                (UnaryOp::Pos, v @ (Int(_) | Float(_))) => v,
                (_, v) => return fail(format!("{op:?} {v:?}")),
            },
            Expr::Is {
                operand,
                test,
                negated,
            } => {
                let value = self.expr(operand, row)?;
                match self.test(&value, test, row)? {
                    Bool(b) => Bool(b != *negated),
                    other => other,
                }
            }
            Expr::Cast(value, ty) => {
                use cyrs_hir::TypeKind;
                let value = self.expr(value, row)?;
                let function = match ty.kind {
                    TypeKind::Int { .. } => "tointeger",
                    TypeKind::Float { .. } | TypeKind::Decimal { .. } => "tofloat",
                    TypeKind::String(_) => "tostring",
                    TypeKind::Bool => "toboolean",
                    _ => return unsupported("CAST to that type"),
                };
                functions::convert(function, &value)?
            }
            Expr::TableQuery(body, columns) => {
                let rows = self.rows(*body, row)?;
                let record = |row: &Row| {
                    let fields = columns.iter();
                    Map(fields
                        .map(|c| (c.name.clone(), row.get(c.var).clone()))
                        .collect())
                };
                List(rows.iter().map(record).collect())
            }
            Expr::Typed(..) | Expr::Graph(_) | Expr::Table(_) => {
                return unsupported("types, tables and graphs as values");
            }
            Expr::Case {
                operand,
                arms,
                otherwise,
            } => {
                let operand = match operand {
                    Some(operand) => self.expr(operand, row)?,
                    None => Null,
                };
                let saved = std::mem::replace(&mut self.case_operand, operand);
                let result = self.case(arms, otherwise.as_deref(), row);
                self.case_operand = saved;
                result?
            }
            Expr::ListComprehension {
                var,
                list,
                filter,
                value,
            } => {
                let Some(items) = self.list(list, row)? else {
                    return Ok(Null);
                };
                let mut row = row.clone();
                let mut out = Vec::new();
                for item in items {
                    row.set(*var, item.clone());
                    if let Some(filter) = filter
                        && self.expr(filter, &row)? != Bool(true)
                    {
                        continue;
                    }
                    out.push(match value {
                        Some(value) => self.expr(value, &row)?,
                        None => item,
                    });
                }
                List(out)
            }
            Expr::ListPredicate {
                kind,
                var,
                list,
                filter,
            } => {
                let Some(items) = self.list(list, row)? else {
                    return Ok(Null);
                };
                let mut row = row.clone();
                let (mut yes, mut no, mut unknown) = (0, 0, 0);
                for item in items {
                    row.set(*var, item.clone());
                    let verdict = match filter {
                        Some(filter) => self.expr(filter, &row)?,
                        None => item,
                    };
                    match verdict {
                        Bool(true) => yes += 1,
                        Bool(false) => no += 1,
                        _ => unknown += 1,
                    }
                }
                quantify(*kind, yes, no, unknown)
            }
            Expr::Let(items, value) => {
                let mut row = row.clone();
                for (var, item) in items {
                    let item = self.expr(item, &row)?;
                    row.set(*var, item);
                }
                self.expr(value, &row)?
            }
            Expr::Exists(body) => Bool(!self.rows(*body, row)?.is_empty()),
            Expr::Scalar(body, var) => match self.rows(*body, row)?.as_slice() {
                [] => Null,
                [row] => row.get(*var).clone(),
                _ => return fail("several rows where one is expected"),
            },
            Expr::Collect(body, value) => {
                let rows = self.rows(*body, row)?;
                List(
                    rows.iter()
                        .map(|row| self.expr(value, row))
                        .collect::<Result<_>>()?,
                )
            }
        })
    }

    fn list(&mut self, list: &Expr, row: &Row) -> Result<Option<Vec<Value>>> {
        match self.expr(list, row)? {
            Null => Ok(None),
            List(items) => Ok(Some(items)),
            other => fail(format!("{other:?} is not a list")),
        }
    }

    fn slice(
        &mut self,
        base: &Expr,
        from: Option<&Expr>,
        to: Option<&Expr>,
        row: &Row,
    ) -> Result<Value> {
        let Some(items) = self.list(base, row)? else {
            return Ok(Null);
        };
        let mut bound = |bound: Option<&Expr>, default: usize| {
            Ok(match bound.map(|b| self.expr(b, row)).transpose()? {
                None => Some(default),
                Some(Null) => None,
                Some(Int(i)) if i >= 0 => Some(usize::try_from(i).unwrap_or(usize::MAX)),
                Some(Int(i)) => Some(at(items.len(), i).unwrap_or(0)),
                Some(other) => return fail(format!("{other:?} is not a position")),
            })
        };
        let (Some(from), Some(to)) = (bound(from, 0)?, bound(to, items.len())?) else {
            return Ok(Null);
        };
        let slice = items.get(from.min(items.len())..to.min(items.len()));
        Ok(List(slice.unwrap_or_default().to_vec()))
    }

    fn record(&mut self, fields: &[Field], row: &Row) -> Result<BTreeMap<SmolStr, Value>> {
        let mut map = BTreeMap::new();
        for field in fields {
            match field {
                Field::Entry(name, value) => {
                    map.insert(name.clone(), self.expr(value, row)?);
                }
                Field::All(value) => {
                    let value = self.expr(value, row)?;
                    if let Map(all) = functions::call(&self.world.graph, "properties", &[value])? {
                        map.extend(all);
                    }
                }
            }
        }
        Ok(map)
    }

    fn case(
        &mut self,
        arms: &[(Expr, Expr)],
        otherwise: Option<&Expr>,
        row: &Row,
    ) -> Result<Value> {
        for (condition, value) in arms {
            if self.expr(condition, row)? == Bool(true) {
                return self.expr(value, row);
            }
        }
        otherwise.map_or(Ok(Null), |value| self.expr(value, row))
    }

    /// An aggregate over the elements of the group variables in it.
    fn within_row(&mut self, aggregate: &cyrs_plan::Aggregate, row: &Row) -> Result<Value> {
        let mut groups = Vec::new();
        for arg in &aggregate.args {
            variables(arg, &mut groups);
        }
        groups.retain(|var| self.plan.vars[var.0 as usize].degree == Degree::Group);
        let length = groups.iter().map(|var| match row.get(*var) {
            List(items) => items.len(),
            _ => 0,
        });
        let mut rows = Vec::new();
        for i in 0..length.max().unwrap_or(0) {
            let mut row = row.clone();
            for var in &groups {
                let List(items) = row.get(*var) else { continue };
                let item = items.get(i).cloned().unwrap_or(Null);
                row.set(*var, item);
            }
            rows.push(self.all(&aggregate.args, &row)?);
        }
        if rows.is_empty() {
            // One row of null, which is ignored: the value for no rows.
            rows.push(vec![Null]);
        }
        functions::aggregate(&aggregate.name, aggregate.distinct, rows)
    }

    fn binary(&mut self, op: BinaryOp, a: &Expr, b: &Expr, row: &Row) -> Result<Value> {
        let a = self.expr(a, row)?;
        // The second operand of a decided condition is not looked at.
        match (op, &a) {
            (BinaryOp::And, Bool(false)) => return Ok(Bool(false)),
            (BinaryOp::Or, Bool(true)) => return Ok(Bool(true)),
            _ => {}
        }
        let b = self.expr(b, row)?;
        let truth = |known: Option<bool>| known.map_or(Null, Bool);
        let ordered = |test: fn(Ordering) -> bool| match a.compare(&b) {
            None => Null,
            Some(order) => Bool(order.is_some_and(test)),
        };
        Ok(match op {
            BinaryOp::And | BinaryOp::Or | BinaryOp::Xor => {
                let decided = op == BinaryOp::Or;
                match (&a, &b) {
                    (Bool(a), Bool(b)) if op == BinaryOp::Xor => Bool(a != b),
                    (_, Bool(b)) if op != BinaryOp::Xor && *b == decided => Bool(decided),
                    (Bool(_), Bool(_)) => Bool(!decided),
                    (Null | Bool(_), Null | Bool(_)) => Null,
                    _ => return fail(format!("{a:?} {op:?} {b:?}")),
                }
            }
            BinaryOp::Eq => truth(a.equals(&b)),
            BinaryOp::Ne => truth(a.equals(&b).map(|equal| !equal)),
            BinaryOp::Lt => ordered(Ordering::is_lt),
            BinaryOp::Le => ordered(Ordering::is_le),
            BinaryOp::Gt => ordered(Ordering::is_gt),
            BinaryOp::Ge => ordered(Ordering::is_ge),
            BinaryOp::In => match &b {
                Null => Null,
                List(items) => {
                    let found: Vec<_> = items.iter().map(|item| a.equals(item)).collect();
                    let unknown = found.contains(&None);
                    truth(if found.contains(&Some(true)) {
                        Some(true)
                    } else {
                        (!unknown).then_some(false)
                    })
                }
                _ => return fail(format!("IN {b:?}")),
            },
            BinaryOp::StartsWith | BinaryOp::EndsWith | BinaryOp::Contains => match (&a, &b) {
                (Str(a), Str(b)) => Bool(match op {
                    BinaryOp::StartsWith => a.starts_with(b.as_str()),
                    BinaryOp::EndsWith => a.ends_with(b.as_str()),
                    _ => a.contains(b.as_str()),
                }),
                _ => Null,
            },
            BinaryOp::Matches => return unsupported("=~"),
            _ => arithmetic(op, &a, &b)?,
        })
    }

    fn test(&mut self, value: &Value, test: &Predicate<Expr>, row: &Row) -> Result<Value> {
        Ok(match (test, value) {
            (Predicate::Null | Predicate::Truth(None), value) => Bool(*value == Null),
            (Predicate::Truth(Some(b)), value) => Bool(*value == Bool(*b)),
            (_, Null) => Null,
            (Predicate::Labeled(labels), Value::Node(id) | Value::Edge(id)) => {
                Bool(has_labels(&self.world.graph.live(*id)?.labels, labels))
            }
            (Predicate::Directed, Value::Edge(id)) => Bool(self.world.graph.live(*id)?.directed),
            (Predicate::SourceOf(edge) | Predicate::DestinationOf(edge), Value::Node(node)) => {
                let Value::Edge(edge) = self.expr(edge, row)? else {
                    return Ok(Null);
                };
                let edge = self.world.graph.live(edge)?;
                let source = matches!(test, Predicate::SourceOf(_));
                let end = edge.ends.map(|(from, to)| if source { from } else { to });
                Bool(edge.directed && end == Some(*node))
            }
            _ => return unsupported("that predicate"),
        })
    }
}

fn constant(literal: &Literal) -> Result<Value> {
    Ok(match literal {
        Literal::Null => Null,
        Literal::Bool(b) => Bool(*b),
        Literal::Int(i) => Int(*i),
        Literal::Float(f) => Float(*f),
        Literal::String(s) => Str(s.clone()),
        Literal::Temporal(kind, text) => {
            temporal::literal(&format!("{kind:?}").to_lowercase(), text)?
        }
        Literal::Bytes(_) | Literal::Decimal(_) => {
            return unsupported("that literal");
        }
    })
}

pub(super) fn has_labels(labels: &std::collections::BTreeSet<SmolStr>, expr: &LabelExpr) -> bool {
    match expr {
        LabelExpr::Name(name) => labels.contains(name),
        LabelExpr::Any => !labels.is_empty(),
        LabelExpr::Not(e) => !has_labels(labels, e),
        LabelExpr::And(all) => all.iter().all(|e| has_labels(labels, e)),
        LabelExpr::Or(any) => any.iter().any(|e| has_labels(labels, e)),
    }
}

fn property(graph: &Graph, base: &Value, key: &SmolStr) -> Result<Value> {
    let map = match base {
        Null => return Ok(Null),
        Map(map) => map,
        Value::Moment(moment) => return Ok(moment.get(key).unwrap_or(Null)),
        Value::Duration(duration) => return Ok(duration.get(key).unwrap_or(Null)),
        Value::Node(id) | Value::Edge(id) => &graph.live(*id)?.props,
        _ => return fail(format!("{base:?} has no properties")),
    };
    Ok(map.get(key).cloned().unwrap_or(Null))
}

/// A position from the front, or from the end if it is negative.
fn at(length: usize, i: i64) -> Option<usize> {
    let distance = usize::try_from(i.unsigned_abs()).ok()?;
    if i < 0 {
        length.checked_sub(distance)
    } else {
        Some(distance)
    }
}

fn path(parts: Vec<Value>) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for part in parts {
        let parts = match part {
            Null => return Null,
            Value::Path(parts) | List(parts) => parts,
            other => vec![other],
        };
        for part in parts {
            if !(matches!(part, Value::Node(_)) && out.last() == Some(&part)) {
                out.push(part);
            }
        }
    }
    Value::Path(out)
}

fn quantify(kind: ListPredicateKind, yes: usize, no: usize, unknown: usize) -> Value {
    let (known, answer) = match kind {
        ListPredicateKind::Any => (yes > 0, yes > 0),
        ListPredicateKind::All => (no > 0, no == 0),
        ListPredicateKind::None => (yes > 0, yes == 0),
        ListPredicateKind::Single => (yes > 1, yes == 1),
    };
    if known || unknown == 0 {
        Bool(answer)
    } else {
        Null
    }
}

fn variables(expr: &Expr, out: &mut Vec<cyrs_plan::VarId>) {
    if let Expr::Var(var) = expr {
        out.push(*var);
    }
    expr.for_each_child(&mut |child| variables(child, out));
}

pub(super) fn arithmetic(op: BinaryOp, a: &Value, b: &Value) -> Result<Value> {
    let int_result = |result: Option<i64>| result.map_or_else(|| fail("overflow"), |i| Ok(Int(i)));
    Ok(match (op, a, b) {
        (_, Null, _) | (_, _, Null) => Null,
        (BinaryOp::Add, Value::Moment(m), Value::Duration(d))
        | (BinaryOp::Add, Value::Duration(d), Value::Moment(m)) => Value::Moment(m.plus(d)?),
        (BinaryOp::Sub, Value::Moment(m), Value::Duration(d)) => {
            Value::Moment(m.plus(&d.negated())?)
        }
        (BinaryOp::Add, Value::Duration(a), Value::Duration(b)) => Value::Duration(a.plus(b)),
        (BinaryOp::Sub, Value::Duration(a), Value::Duration(b)) => {
            Value::Duration(a.plus(&b.negated()))
        }
        (BinaryOp::Mul, Value::Duration(d), n) | (BinaryOp::Mul, n, Value::Duration(d)) => {
            Value::Duration(d.times(number(n)?))
        }
        (BinaryOp::Div, Value::Duration(d), n) => Value::Duration(d.times(1.0 / number(n)?)),
        (BinaryOp::Pow, a, b) => Float(number(a)?.powf(number(b)?)),
        (BinaryOp::Add, Int(a), Int(b)) => int_result(a.checked_add(*b))?,
        (BinaryOp::Sub, Int(a), Int(b)) => int_result(a.checked_sub(*b))?,
        (BinaryOp::Mul, Int(a), Int(b)) => int_result(a.checked_mul(*b))?,
        (BinaryOp::Div | BinaryOp::Mod, Int(_), Int(0)) => return fail("division by zero"),
        (BinaryOp::Div, Int(a), Int(b)) => int_result(a.checked_div(*b))?,
        (BinaryOp::Mod, Int(a), Int(b)) => int_result(a.checked_rem(*b))?,
        (BinaryOp::Add | BinaryOp::Concat, List(a), List(b)) => {
            List([a.clone(), b.clone()].concat())
        }
        (BinaryOp::Add, List(a), b) => List([a.clone(), vec![b.clone()]].concat()),
        (BinaryOp::Add, a, List(b)) => List([vec![a.clone()], b.clone()].concat()),
        (BinaryOp::Add | BinaryOp::Concat, Str(a), Str(b)) => Str(format!("{a}{b}").into()),
        (BinaryOp::Add, Str(_), Int(_) | Float(_)) | (BinaryOp::Add, Int(_) | Float(_), Str(_)) => {
            let text = |v| functions::convert("tostring", v);
            arithmetic(op, &text(a)?, &text(b)?)?
        }
        (BinaryOp::Concat, Value::Path(_), Value::Path(_)) => path(vec![a.clone(), b.clone()]),
        (BinaryOp::Add, a, b) => Float(number(a)? + number(b)?),
        (BinaryOp::Sub, a, b) => Float(number(a)? - number(b)?),
        (BinaryOp::Mul, a, b) => Float(number(a)? * number(b)?),
        (BinaryOp::Div, a, b) => Float(number(a)? / number(b)?),
        (BinaryOp::Mod, a, b) => Float(number(a)? % number(b)?),
        _ => return fail(format!("{a:?} {op:?} {b:?}")),
    })
}

/// Whether two rows are the same to `DISTINCT`.
pub(super) fn same(a: &[Value], b: &[Value]) -> bool {
    order_all(a, b).is_eq()
}

/// A number of rows.
pub(super) fn count(value: &Value) -> Result<usize> {
    match value {
        Int(i) if *i >= 0 => Ok(usize::try_from(*i).unwrap_or(usize::MAX)),
        _ => fail(format!("{value:?} is not a number of rows")),
    }
}

/// Used to number rows.
pub(super) fn position(base: u8, i: usize) -> Value {
    int(usize::from(base) + i)
}
