//! Values, the graph they live in, and how they compare (openCypher 9 §3).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use smol_str::SmolStr;

pub use super::temporal::{Duration, Moment};

/// A value. Nodes and edges are positions in [`Graph::elements`].
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `NULL`
    Null,
    /// A truth value.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A float.
    Float(f64),
    /// A string.
    String(SmolStr),
    /// A date, a time or both.
    Moment(Moment),
    /// A duration.
    Duration(Duration),
    /// A list.
    List(Vec<Value>),
    /// A map or record.
    Map(BTreeMap<SmolStr, Value>),
    /// A node.
    Node(usize),
    /// An edge.
    Edge(usize),
    /// Nodes and edges in turn.
    Path(Vec<Value>),
}

/// A node or an edge.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Element {
    /// Its labels, or its one type.
    pub labels: BTreeSet<SmolStr>,
    /// Its properties, none of them null.
    pub props: BTreeMap<SmolStr, Value>,
    /// Source and destination of an edge.
    pub ends: Option<(usize, usize)>,
    /// Whether an edge has a direction.
    pub directed: bool,
    /// Whether it is gone. Old rows can still refer to it.
    pub deleted: bool,
}

/// A property graph.
#[derive(Debug, Clone, Default)]
pub struct Graph {
    /// Nodes and edges in the order they were created.
    pub elements: Vec<Element>,
}

impl Value {
    /// Whether two values are equal, or `None` if that is not known.
    #[must_use]
    pub fn equals(&self, other: &Self) -> Option<bool> {
        let all = |pairs: &mut dyn Iterator<Item = (&Value, &Value)>| {
            let mut known = Some(true);
            for (a, b) in pairs {
                match a.equals(b) {
                    Some(false) => return Some(false),
                    None => known = None,
                    Some(true) => {}
                }
            }
            known
        };
        match (self, other) {
            (Value::Null, _) | (_, Value::Null) => None,
            (Value::List(a), Value::List(b)) if a.len() == b.len() => all(&mut a.iter().zip(b)),
            (Value::Map(a), Value::Map(b)) if a.keys().eq(b.keys()) => {
                all(&mut a.values().zip(b.values()))
            }
            (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
                Some(self.compare_numbers(other) == Some(Ordering::Equal))
            }
            // The same instant in two zones.
            (Value::Moment(a), Value::Moment(b)) => Some(a.compare(b) == Some(Ordering::Equal)),
            _ => Some(self == other),
        }
    }

    /// `<` and friends: `None` if the values cannot be compared, and
    /// `Some(None)` if all of them are false, as for NaN.
    #[must_use]
    pub fn compare(&self, other: &Self) -> Option<Option<Ordering>> {
        match (self, other) {
            (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
                Some(self.compare_numbers(other))
            }
            (Value::String(a), Value::String(b)) => Some(Some(a.cmp(b))),
            (Value::Bool(a), Value::Bool(b)) => Some(Some(a.cmp(b))),
            (Value::Moment(a), Value::Moment(b)) => a.compare(b).map(Some),
            (Value::List(a), Value::List(b)) => {
                for (a, b) in a.iter().zip(b) {
                    if !a.equals(b)? {
                        return a.compare(b);
                    }
                }
                Some(Some(a.len().cmp(&b.len())))
            }
            _ => None,
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn compare_numbers(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
            (Value::Int(a), Value::Float(b)) => (*a as f64).partial_cmp(b),
            (Value::Float(a), Value::Int(b)) => a.partial_cmp(&(*b as f64)),
            (Value::Float(a), Value::Float(b)) => a.partial_cmp(b),
            _ => None,
        }
    }

    /// The order of `ORDER BY`, in which every value has a place. It also
    /// says which values are the same to `DISTINCT` and to grouping.
    #[must_use]
    pub fn order(&self, other: &Self) -> Ordering {
        let by_rank = self.rank().cmp(&other.rank());
        by_rank.then_with(|| match (self, other) {
            (Value::List(a) | Value::Path(a), Value::List(b) | Value::Path(b)) => order_all(a, b),
            (Value::Map(a), Value::Map(b)) => {
                let keys = a.keys().cmp(b.keys());
                keys.then_with(|| {
                    let pairs = a.values().zip(b.values()).map(|(a, b)| a.order(b));
                    pairs.fold(Ordering::Equal, Ordering::then)
                })
            }
            (Value::Node(a), Value::Node(b)) | (Value::Edge(a), Value::Edge(b)) => a.cmp(b),
            _ => self.compare(other).flatten().unwrap_or(Ordering::Equal),
        })
    }

    fn is_nan(&self) -> bool {
        matches!(self, Value::Float(f) if f.is_nan())
    }

    fn rank(&self) -> u8 {
        match self {
            Value::Map(_) => 0,
            Value::Node(_) => 1,
            Value::Edge(_) => 2,
            Value::List(_) => 3,
            Value::Path(_) => 4,
            Value::Moment(_) => 5,
            Value::Duration(_) => 6,
            Value::String(_) => 7,
            Value::Bool(_) => 8,
            Value::Int(_) | Value::Float(_) if !self.is_nan() => 9,
            Value::Int(_) | Value::Float(_) => 10,
            Value::Null => 11,
        }
    }
}

/// Orders lists element by element.
#[must_use]
pub fn order_all(a: &[Value], b: &[Value]) -> Ordering {
    let pairs = a.iter().zip(b).map(|(a, b)| a.order(b));
    pairs
        .fold(Ordering::Equal, Ordering::then)
        .then(a.len().cmp(&b.len()))
}

impl Graph {
    /// Adds a node or an edge.
    pub fn add(&mut self, element: Element) -> usize {
        self.elements.push(element);
        self.elements.len() - 1
    }

    /// Elements that are not deleted: nodes, or else edges.
    pub fn alive(&self, nodes: bool) -> impl Iterator<Item = (usize, &Element)> {
        let all = self.elements.iter().enumerate();
        all.filter(move |(_, e)| !e.deleted && e.ends.is_none() == nodes)
    }

    /// Writes a value as the TCK does, with labels and keys sorted, and the
    /// elements of lists too if their order does not matter.
    #[must_use]
    pub fn show(&self, value: &Value, sort_lists: bool) -> String {
        let show = |value: &Value| self.show(value, sort_lists);
        match value {
            Value::Null => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Int(i) => i.to_string(),
            // Without the sign of -0.0.
            Value::Float(f) => format!("{:?}", f + 0.0),
            Value::String(s) => format!("'{s}'"),
            Value::Moment(moment) => format!("'{moment}'"),
            Value::Duration(duration) => format!("'{duration}'"),
            Value::List(items) => {
                let mut items: Vec<_> = items.iter().map(show).collect();
                if sort_lists {
                    items.sort();
                }
                format!("[{}]", items.join(", "))
            }
            Value::Map(map) => self.show_map(map, sort_lists),
            Value::Node(id) => format!("({})", self.show_element(*id, sort_lists)),
            Value::Edge(id) => format!("[{}]", self.show_element(*id, sort_lists)),
            Value::Path(parts) => {
                let mut out = String::from("<");
                for (i, part) in parts.iter().enumerate() {
                    let Value::Edge(id) = part else {
                        out += &show(part);
                        continue;
                    };
                    let forward = self.elements[*id]
                        .ends
                        .is_some_and(|(from, _)| parts[i - 1] == Value::Node(from));
                    let (left, right) = if forward { ("-", "->") } else { ("<-", "-") };
                    write!(out, "{left}{}{right}", show(part)).expect("infallible");
                }
                out + ">"
            }
        }
    }

    fn show_map(&self, map: &BTreeMap<SmolStr, Value>, sort_lists: bool) -> String {
        let entry = |(key, value)| format!("{key}: {}", self.show(value, sort_lists));
        format!(
            "{{{}}}",
            map.iter().map(entry).collect::<Vec<_>>().join(", ")
        )
    }

    fn show_element(&self, id: usize, sort_lists: bool) -> String {
        let element = &self.elements[id];
        let mut out: String = element.labels.iter().flat_map(|l| [":", l]).collect();
        if !element.props.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out += &self.show_map(&element.props, sort_lists);
        }
        out
    }

    /// Reads a value of a TCK table. Its nodes and edges become new ones.
    ///
    /// # Panics
    /// If the text is not such a value.
    pub fn read(&mut self, text: &str) -> Value {
        let mut reader = Reader {
            graph: self,
            rest: text,
        };
        let value = reader.value();
        assert_eq!(reader.rest, "", "after the value in {text}");
        value
    }
}

struct Reader<'t, 'g> {
    graph: &'g mut Graph,
    rest: &'t str,
}

impl<'t> Reader<'t, '_> {
    fn eat(&mut self, token: &str) -> bool {
        let found = self.rest.trim_start().strip_prefix(token);
        self.rest = found.unwrap_or(self.rest).trim_start();
        found.is_some()
    }

    fn word(&mut self) -> &'t str {
        let is_end = |c: char| " ,:]})".contains(c);
        let (word, rest) = self
            .rest
            .split_at(self.rest.find(is_end).unwrap_or(self.rest.len()));
        self.rest = rest;
        word
    }

    fn items(&mut self, close: &str, mut item: impl FnMut(&mut Self)) {
        while !self.eat(close) {
            item(self);
            self.eat(",");
        }
    }

    fn value(&mut self) -> Value {
        if self.rest.starts_with("[:") {
            let edge = self.edge((0, 0));
            return Value::Edge(edge);
        }
        if self.rest.starts_with('(') {
            return Value::Node(self.node());
        }
        if self.eat("[") {
            let mut items = Vec::new();
            self.items("]", |r| items.push(r.value()));
            return Value::List(items);
        }
        if self.rest.starts_with('{') {
            return Value::Map(self.map());
        }
        if self.eat("<") {
            return self.path();
        }
        if let Some(rest) = self.rest.strip_prefix('\'') {
            return self.string(rest);
        }
        match self.word() {
            "null" => Value::Null,
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            number => match number.parse() {
                Ok(int) => Value::Int(int),
                Err(_) => Value::Float(number.parse().expect(number)),
            },
        }
    }

    fn string(&mut self, rest: &'t str) -> Value {
        let mut out = String::new();
        let mut chars = rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '\'' => {
                    self.rest = &rest[at + 1..];
                    break;
                }
                '\\' => out.extend(chars.next().map(|(_, c)| c)),
                c => out.push(c),
            }
        }
        Value::String(out.into())
    }

    fn map(&mut self) -> BTreeMap<SmolStr, Value> {
        let mut map = BTreeMap::new();
        if self.eat("{") {
            self.items("}", |r| {
                let key = r.word().into();
                r.eat(":");
                map.insert(key, r.value());
            });
        }
        map
    }

    fn element(&mut self, ends: Option<(usize, usize)>) -> usize {
        let mut labels = BTreeSet::new();
        while self.eat(":") {
            labels.insert(self.word().into());
        }
        self.eat("");
        let props = self.map();
        self.graph.add(Element {
            labels,
            props,
            ends,
            directed: true,
            deleted: false,
        })
    }

    fn node(&mut self) -> usize {
        self.eat("(");
        let id = self.element(None);
        assert!(self.eat(")"), "a node at {}", self.rest);
        id
    }

    fn edge(&mut self, ends: (usize, usize)) -> usize {
        self.eat("[");
        let id = self.element(Some(ends));
        assert!(self.eat("]"), "an edge at {}", self.rest);
        id
    }

    fn path(&mut self) -> Value {
        let mut last = self.node();
        let mut parts = vec![Value::Node(last)];
        while !self.eat(">") {
            let backward = self.eat("<");
            self.eat("-");
            let edge = self.edge((0, 0));
            self.eat("->");
            self.eat("-");
            let next = self.node();
            let ends = if backward { (next, last) } else { (last, next) };
            self.graph.elements[edge].ends = Some(ends);
            parts.extend([Value::Edge(edge), Value::Node(next)]);
            last = next;
        }
        Value::Path(parts)
    }
}
