//! Functions of values: scalar ones and aggregates.

use std::cmp::Ordering;

use smol_str::{SmolStr, format_smolstr};

use super::value::{Graph, Value};
use super::{Error, Result, fail, temporal, unsupported};

use Value::{Bool, Float, Int, List, Null, String as Str};

/// A function without `DISTINCT`, given its name in lower case.
pub(super) fn call(graph: &Graph, name: &str, args: &[Value]) -> Result<Value> {
    if let Some(result) = temporal::call(name, args) {
        return result;
    }
    let elements = |list: &[Value], edges: bool| {
        let is_edge = |v: &&Value| matches!(v, Value::Edge(_)) == edges;
        List(list.iter().filter(is_edge).cloned().collect())
    };
    let strings = |items: Vec<&str>| List(items.into_iter().map(|s| Str(s.into())).collect());
    Ok(match (name, args) {
        ("coalesce", args) => args.iter().find(|v| **v != Null).cloned().unwrap_or(Null),
        ("nullif", [a, b]) if a.equals(b) == Some(true) => Null,
        ("nullif", [a, _]) => a.clone(),
        ("e", []) => Float(std::f64::consts::E),
        ("pi", []) => Float(std::f64::consts::PI),
        ("rand", []) => Float(0.5),
        ("exists", [v]) => Bool(*v != Null),
        (_, args) if args.contains(&Null) && is_known(name) => Null,
        ("id" | "element_id" | "elementid", [Value::Node(id) | Value::Edge(id)]) => {
            Int(i64::try_from(*id).expect("few elements"))
        }
        ("same", items) => Bool(items.windows(2).all(|pair| pair[0] == pair[1])),
        ("all_different", items) => Bool(
            items
                .iter()
                .enumerate()
                .all(|(i, item)| !items[..i].contains(item)),
        ),
        ("labels", [Value::Node(id)]) => strings(
            graph
                .live(*id)?
                .labels
                .iter()
                .map(SmolStr::as_str)
                .collect(),
        ),
        ("type", [Value::Edge(id)]) => {
            // The type of a deleted relationship is still known.
            let label = graph.elements[*id].labels.first();
            Str(label.cloned().unwrap_or_default())
        }
        ("properties", [Value::Node(id) | Value::Edge(id)]) => {
            Value::Map(graph.live(*id)?.props.clone())
        }
        ("properties", [Value::Map(map)]) => Value::Map(map.clone()),
        ("keys", [Value::Node(id) | Value::Edge(id)]) => {
            strings(graph.live(*id)?.props.keys().map(SmolStr::as_str).collect())
        }
        ("keys", [Value::Map(map)]) => strings(map.keys().map(SmolStr::as_str).collect()),
        ("property_exists", [Value::Node(id) | Value::Edge(id), Str(key)]) => {
            Bool(graph.live(*id)?.props.contains_key(key))
        }
        ("startnode", [Value::Edge(id)]) => end(graph, *id, |(from, _)| from),
        ("endnode", [Value::Edge(id)]) => end(graph, *id, |(_, to)| to),
        ("nodes", [Value::Path(parts)]) => elements(parts, false),
        ("relationships" | "edges", [Value::Path(parts)]) => elements(parts, true),
        ("elements", [Value::Path(parts)]) => List(parts.clone()),
        ("length" | "path_length", [Value::Path(parts)]) => int(parts.len() / 2),
        ("size" | "cardinality" | "length", [List(items)]) => int(items.len()),
        ("cardinality", [Value::Map(map)]) => int(map.len()),
        ("size" | "char_length" | "character_length" | "length", [Str(s)]) => {
            int(s.chars().count())
        }
        ("head", [List(items)]) => items.first().cloned().unwrap_or(Null),
        ("last", [List(items)]) => items.last().cloned().unwrap_or(Null),
        ("tail", [List(items)]) => List(items.get(1..).unwrap_or_default().to_vec()),
        ("reverse", [List(items)]) => List(items.iter().rev().cloned().collect()),
        ("reverse", [Str(s)]) => Str(s.chars().rev().collect()),
        ("range", [Int(from), Int(to)]) => range(*from, *to, 1)?,
        ("range", [Int(from), Int(to), Int(step)]) => range(*from, *to, *step)?,
        ("tointeger" | "tofloat" | "tostring" | "toboolean", [v]) => convert(name, v)?,
        ("abs", [Int(i)]) => Int(i.abs()),
        ("abs", [Value::Duration(d)]) => Value::Duration(d.abs()),
        ("sign", [v]) => Int(number(v)?.partial_cmp(&0.0).map_or(0, |o| o as i64)),
        ("mod", [a, b]) => super::expr::arithmetic(cyrs_plan::BinaryOp::Mod, a, b)?,
        ("power", [a, b]) => Float(number(a)?.powf(number(b)?)),
        ("atan2", [a, b]) => Float(number(a)?.atan2(number(b)?)),
        ("log", [base, v]) => Float(number(v)?.log(number(base)?)),
        (_, [v @ (Int(_) | Float(_))]) => Float(real(name, number(v)?)?),
        (_, [Str(s), rest @ ..]) => text(name, s, rest)?,
        _ if is_known(name) => return fail(format!("{name} of {args:?}")),
        _ => return unsupported(name),
    })
}

/// Whether a wrong argument is an error of the query, not of this module.
fn is_known(name: &str) -> bool {
    !name.contains('.')
}

fn end(graph: &Graph, edge: usize, pick: impl Fn((usize, usize)) -> usize) -> Value {
    graph.elements[edge]
        .ends
        .map_or(Null, |ends| Value::Node(pick(ends)))
}

pub(super) fn int(n: usize) -> Value {
    Int(i64::try_from(n).expect("few elements"))
}

#[allow(clippy::cast_precision_loss)]
pub(super) fn number(value: &Value) -> Result<f64> {
    match value {
        Int(i) => Ok(*i as f64),
        Float(f) => Ok(*f),
        _ => fail(format!("{value:?} is not a number")),
    }
}

fn real(name: &str, x: f64) -> Result<f64> {
    Ok(match name {
        "abs" => x.abs(),
        "ceil" | "ceiling" => x.ceil(),
        "floor" => x.floor(),
        // Halves go up, also below zero.
        "round" => (x + 0.5).floor(),
        "sqrt" => x.sqrt(),
        "exp" => x.exp(),
        "ln" | "log" => x.ln(),
        "log10" => x.log10(),
        "sin" => x.sin(),
        "cos" => x.cos(),
        "tan" => x.tan(),
        "cot" => 1.0 / x.tan(),
        "asin" => x.asin(),
        "acos" => x.acos(),
        "atan" => x.atan(),
        "sinh" => x.sinh(),
        "cosh" => x.cosh(),
        "tanh" => x.tanh(),
        "degrees" => x.to_degrees(),
        "radians" => x.to_radians(),
        _ => return fail(format!("{name} of a number")),
    })
}

fn text(name: &str, s: &str, rest: &[Value]) -> Result<Value> {
    let position = |v: &Value| match v {
        Int(i) if *i >= 0 => Ok(usize::try_from(*i).expect("a short string")),
        _ => fail(format!("{v:?} is not a position")),
    };
    let new = match (name, rest) {
        ("tolower" | "lower", []) => s.to_lowercase(),
        ("toupper" | "upper", []) => s.to_uppercase(),
        ("trim" | "btrim", []) => s.trim().to_owned(),
        ("ltrim", []) => s.trim_start().to_owned(),
        ("rtrim", []) => s.trim_end().to_owned(),
        ("substring", [from]) => s.chars().skip(position(from)?).collect(),
        ("substring", [from, length]) => {
            let from = position(from)?;
            s.chars().skip(from).take(position(length)?).collect()
        }
        ("left", [n]) => s.chars().take(position(n)?).collect(),
        ("right", [n]) => {
            let skip = s.chars().count().saturating_sub(position(n)?);
            s.chars().skip(skip).collect()
        }
        ("replace", [Str(from), Str(to)]) => s.replace(from.as_str(), to),
        ("split", [Str(separator)]) => {
            let parts = s.split(separator.as_str()).map(|part| Str(part.into()));
            return Ok(List(parts.collect()));
        }
        _ if is_known(name) => return fail(format!("{name} of a string")),
        _ => return unsupported(name),
    };
    Ok(Str(new.into()))
}

fn range(from: i64, to: i64, step: i64) -> Result<Value> {
    if step == 0 {
        return fail("a range with step 0");
    }
    let inside = |i: &i64| if step > 0 { *i <= to } else { *i >= to };
    let items = std::iter::successors(Some(from), |i| i.checked_add(step));
    Ok(List(items.take_while(inside).map(Int).collect()))
}

/// `toInteger` and its kin: null for text that is no such value, an error for
/// types that never convert.
pub(super) fn convert(name: &str, value: &Value) -> Result<Value> {
    #[allow(clippy::cast_possible_truncation)]
    let truncate = |f: f64| Int(f as i64);
    Ok(match (name, value) {
        (_, Null)
        | ("tointeger", Int(_))
        | ("tofloat", Float(_))
        | ("tostring", Str(_))
        | ("toboolean", Bool(_)) => value.clone(),
        ("tointeger", Float(f)) => truncate(*f),
        ("tointeger", Str(s)) => match s.trim().parse() {
            Ok(i) => Int(i),
            Err(_) => s.trim().parse().map_or(Null, truncate),
        },
        ("tofloat", Int(_)) => Float(number(value)?),
        ("tofloat", Str(s)) => s.trim().parse().map_or(Null, Float),
        ("tostring", Int(i)) => Str(format_smolstr!("{i}")),
        ("tostring", Float(f)) => Str(format_smolstr!("{f:?}")),
        ("tostring", Bool(b)) => Str(format_smolstr!("{b}")),
        ("tostring", Value::Moment(moment)) => Str(format_smolstr!("{moment}")),
        ("tostring", Value::Duration(duration)) => Str(format_smolstr!("{duration}")),
        ("toboolean", Str(s)) => s.trim().to_lowercase().parse().map_or(Null, Bool),
        _ => return fail(format!("{name} of {value:?}")),
    })
}

/// An aggregate over the values of its arguments, one entry per row.
pub(super) fn aggregate(name: &str, distinct: bool, mut rows: Vec<Vec<Value>>) -> Result<Value> {
    if rows.iter().all(Vec::is_empty) {
        return Ok(int(rows.len()));
    }
    let setting = rows.first().and_then(|row| row.get(1)).cloned();
    let mut values: Vec<Value> = rows.iter_mut().map(|row| row.swap_remove(0)).collect();
    values.retain(|v| *v != Null);
    if distinct {
        let mut seen: Vec<Value> = Vec::new();
        for value in values {
            if seen.iter().all(|s| s.order(&value) != Ordering::Equal) {
                seen.push(value);
            }
        }
        values = seen;
    }
    let count = values.len();
    #[allow(clippy::cast_precision_loss)]
    let n = count as f64;
    let numbers = || values.iter().map(number).collect::<Result<Vec<_>>>();
    Ok(match name {
        "count" => int(count),
        "collect" | "collect_list" => List(values),
        "min" => values.into_iter().min_by(Value::order).unwrap_or(Null),
        "max" => values.into_iter().max_by(Value::order).unwrap_or(Null),
        "sum" => values.iter().try_fold(Int(0), |sum, v| {
            super::expr::arithmetic(cyrs_plan::BinaryOp::Add, &sum, v)
        })?,
        "avg" if values.is_empty() => Null,
        "avg" => Float(numbers()?.iter().sum::<f64>() / n),
        "stdev" | "stddev_samp" | "stdevp" | "stddev_pop" => {
            let numbers = numbers()?;
            let mean = numbers.iter().sum::<f64>() / n;
            let squares: f64 = numbers.iter().map(|x| (x - mean).powi(2)).sum();
            let sample = matches!(name, "stdev" | "stddev_samp");
            let divisor = if sample { n - 1.0 } else { n };
            Float(if divisor > 0.0 {
                (squares / divisor).sqrt()
            } else {
                0.0
            })
        }
        "percentiledisc" | "percentile_disc" | "percentilecont" | "percentile_cont" => {
            values.sort_by(Value::order);
            percentile(name.contains("disc"), &values, setting.as_ref())?
        }
        _ => return unsupported(name),
    })
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
#[allow(clippy::cast_precision_loss)]
fn percentile(discrete: bool, sorted: &[Value], fraction: Option<&Value>) -> Result<Value> {
    let fraction = number(fraction.unwrap_or(&Null))?;
    if !(0.0..=1.0).contains(&fraction) {
        return fail("a percentile outside 0 to 1");
    }
    let Some(last) = sorted.len().checked_sub(1) else {
        return Ok(Null);
    };
    if discrete {
        let rank = (fraction * sorted.len() as f64).ceil() as usize;
        return Ok(sorted[rank.max(1) - 1].clone());
    }
    let place = fraction * last as f64;
    let (low, high) = (
        &sorted[place.floor() as usize],
        &sorted[place.ceil() as usize],
    );
    let (low, high) = (number(low)?, number(high)?);
    Ok(Float(low + (high - low) * place.fract()))
}

impl Graph {
    /// An element, which must not be deleted.
    pub(super) fn live(&self, id: usize) -> Result<&super::value::Element> {
        let element = &self.elements[id];
        if element.deleted {
            return Err(Error::Failed("a deleted element is used".into()));
        }
        Ok(element)
    }
}
