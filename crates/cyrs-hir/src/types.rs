//! Declared types (GQL §18).

use std::fmt;

use smol_str::SmolStr;

/// A type as written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TypeRef {
    /// Which type.
    pub kind: TypeKind,
    /// `NOT NULL`
    pub not_null: bool,
}

/// See [`TypeRef`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TypeKind {
    /// `ANY`, `ANY VALUE`
    Any,
    /// `ANY PROPERTY VALUE`
    AnyProperty,
    /// `NULL`
    Null,
    /// `NOTHING`
    Nothing,
    /// `BOOL`, `BOOLEAN`
    Bool,
    /// `STRING(min, max)`, `CHAR(n)`, `VARCHAR(n)`
    String(Length),
    /// `BYTES(min, max)`, `BINARY(n)`, `VARBINARY(n)`
    Bytes(Length),
    /// An integer type.
    Int {
        /// Not `UNSIGNED`
        signed: bool,
        /// Size in bits, where the name fixes one.
        bits: Option<u16>,
        /// `INT(p)`
        precision: Option<u32>,
    },
    /// `DECIMAL(p, s)`
    Decimal {
        /// Digits.
        precision: Option<u32>,
        /// Digits after the point.
        scale: Option<u32>,
    },
    /// A floating-point type.
    Float {
        /// Size in bits, where the name fixes one.
        bits: Option<u16>,
        /// `FLOAT(p, s)`
        precision: Option<u32>,
        /// See `precision`.
        scale: Option<u32>,
    },
    /// `DATE`
    Date,
    /// `TIME`; whether it carries a zone, if stated.
    Time(Option<bool>),
    /// `DATETIME`, `TIMESTAMP`; whether it carries a zone, if stated.
    DateTime(Option<bool>),
    /// `DURATION`
    Duration(Option<DurationUnit>),
    /// `PATH`
    Path,
    /// `LIST<T>[max]`
    List(Option<Box<TypeRef>>, Option<u64>),
    /// `RECORD {…}`; open if `None`.
    Record(Option<Vec<Field>>),
    /// `T | U`
    Union(Vec<TypeRef>),
    /// `NODE …`; any node if `None`.
    Node(Option<Box<NodeType>>),
    /// `EDGE …`; any edge if `None`.
    Edge(Option<Box<EdgeType>>),
    /// `GRAPH {…}`; any graph if `None`.
    Graph(Option<Box<GraphType>>),
    /// `TABLE {…}`
    Table(Vec<Field>),
    /// Not a predefined type.
    Unknown(SmolStr),
}

/// Bounds on the length of a string. `CHAR` and `BINARY` without a length have
/// length 1, as in SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Length {
    /// At least.
    pub min: Option<u32>,
    /// At most.
    pub max: Option<u32>,
}

/// What a duration counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DurationUnit {
    /// `YEAR TO MONTH`
    YearMonth,
    /// `DAY TO SECOND`
    DaySecond,
}

/// `name :: T`
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Field {
    /// Field or property name.
    pub name: SmolStr,
    /// Its type.
    pub ty: TypeRef,
}

/// The contents of `GRAPH {…}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GraphType {
    /// Node types.
    pub nodes: Vec<NodeType>,
    /// Edge types.
    pub edges: Vec<EdgeType>,
}

/// What an element of some type looks like.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ElementShape {
    /// Labels that identify the type (before `=>`), if it says which.
    pub key_labels: Option<Vec<SmolStr>>,
    /// Its other labels.
    pub labels: Vec<SmolStr>,
    /// Its properties.
    pub properties: Vec<Field>,
}

/// A node type.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NodeType {
    /// Type name.
    pub name: Option<SmolStr>,
    /// Name to refer to it by in the same graph type.
    pub alias: Option<SmolStr>,
    /// Labels and properties.
    pub shape: ElementShape,
}

/// An edge type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct EdgeType {
    /// Type name.
    pub name: Option<SmolStr>,
    /// Labels and properties.
    pub shape: ElementShape,
    /// `false` for `UNDIRECTED` and `~`.
    pub directed: bool,
    /// Source and destination node types; missing if not stated. A bare
    /// alias has an empty shape.
    pub endpoints: Option<(NodeType, NodeType)>,
}

impl fmt::Display for TypeRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.kind.fmt(f)?;
        if self.not_null {
            f.write_str(" NOT NULL")?;
        }
        Ok(())
    }
}

fn arguments(f: &mut fmt::Formatter<'_>, args: [Option<u32>; 2]) -> fmt::Result {
    match args {
        [None, None] => Ok(()),
        [Some(n), None] | [None, Some(n)] => write!(f, "({n})"),
        [Some(a), Some(b)] => write!(f, "({a}, {b})"),
    }
}

fn zone(zoned: Option<bool>) -> &'static str {
    match zoned {
        None => "",
        Some(true) => "ZONED ",
        Some(false) => "LOCAL ",
    }
}

impl fmt::Display for TypeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TypeKind::Any => f.write_str("ANY"),
            TypeKind::AnyProperty => f.write_str("ANY PROPERTY VALUE"),
            TypeKind::Null => f.write_str("NULL"),
            TypeKind::Nothing => f.write_str("NOTHING"),
            TypeKind::Bool => f.write_str("BOOL"),
            TypeKind::String(length) => {
                f.write_str("STRING")?;
                arguments(f, [length.min, length.max])
            }
            TypeKind::Bytes(length) => {
                f.write_str("BYTES")?;
                arguments(f, [length.min, length.max])
            }
            TypeKind::Int {
                signed,
                bits,
                precision,
            } => {
                f.write_str(if *signed { "INT" } else { "UINT" })?;
                if let Some(bits) = bits {
                    write!(f, "{bits}")?;
                }
                arguments(f, [*precision, None])
            }
            TypeKind::Decimal { precision, scale } => {
                f.write_str("DECIMAL")?;
                arguments(f, [*precision, *scale])
            }
            TypeKind::Float {
                bits,
                precision,
                scale,
            } => {
                f.write_str("FLOAT")?;
                if let Some(bits) = bits {
                    write!(f, "{bits}")?;
                }
                arguments(f, [*precision, *scale])
            }
            TypeKind::Date => f.write_str("DATE"),
            TypeKind::Time(zoned) => write!(f, "{}TIME", zone(*zoned)),
            TypeKind::DateTime(zoned) => write!(f, "{}DATETIME", zone(*zoned)),
            TypeKind::Duration(None) => f.write_str("DURATION"),
            TypeKind::Duration(Some(DurationUnit::YearMonth)) => {
                f.write_str("DURATION(YEAR TO MONTH)")
            }
            TypeKind::Duration(Some(DurationUnit::DaySecond)) => {
                f.write_str("DURATION(DAY TO SECOND)")
            }
            TypeKind::Path => f.write_str("PATH"),
            TypeKind::List(element, max) => {
                f.write_str("LIST")?;
                if let Some(element) = element {
                    write!(f, "<{element}>")?;
                }
                if let Some(max) = max {
                    write!(f, "[{max}]")?;
                }
                Ok(())
            }
            TypeKind::Record(None) => f.write_str("RECORD"),
            TypeKind::Record(Some(fields)) => write_fields(f, "RECORD ", fields),
            TypeKind::Table(fields) => write_fields(f, "TABLE ", fields),
            TypeKind::Union(types) => {
                for (i, ty) in types.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" | ")?;
                    }
                    ty.fmt(f)?;
                }
                Ok(())
            }
            TypeKind::Node(None) => f.write_str("NODE"),
            TypeKind::Node(Some(node)) => node.fmt(f),
            TypeKind::Edge(None) => f.write_str("EDGE"),
            TypeKind::Edge(Some(edge)) => edge.fmt(f),
            TypeKind::Graph(None) => f.write_str("GRAPH"),
            TypeKind::Graph(Some(graph)) => write!(f, "GRAPH {graph}"),
            TypeKind::Unknown(name) => f.write_str(name),
        }
    }
}

fn write_fields(f: &mut fmt::Formatter<'_>, prefix: &str, fields: &[Field]) -> fmt::Result {
    write!(f, "{prefix}{{")?;
    for (i, field) in fields.iter().enumerate() {
        let comma = if i > 0 { ", " } else { "" };
        write!(f, "{comma}{} :: {}", field.name, field.ty)?;
    }
    f.write_str("}")
}

impl fmt::Display for ElementShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(labels) = &self.key_labels {
            let colon = if labels.is_empty() { "" } else { ":" };
            write!(f, "{colon}{} => ", labels.join("&"))?;
        }
        if !self.labels.is_empty() {
            write!(f, ":{}", self.labels.join("&"))?;
        }
        if !self.properties.is_empty() {
            write_fields(f, " ", &self.properties)?;
        }
        Ok(())
    }
}

impl fmt::Display for NodeType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = self.name.as_deref().or(self.alias.as_deref());
        write!(f, "({}{})", name.unwrap_or_default(), self.shape)
    }
}

impl fmt::Display for EdgeType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (from, to) = match &self.endpoints {
            Some((from, to)) => (from.to_string(), to.to_string()),
            None => ("()".to_owned(), "()".to_owned()),
        };
        let name = self.name.as_deref().unwrap_or_default();
        if self.directed {
            write!(f, "{from}-[{name}{}]->{to}", self.shape)
        } else {
            write!(f, "{from}~[{name}{}]~{to}", self.shape)
        }
    }
}

impl fmt::Display for GraphType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let nodes = self.nodes.iter().map(ToString::to_string);
        let edges = self.edges.iter().map(ToString::to_string);
        write!(
            f,
            "{{{}}}",
            nodes.chain(edges).collect::<Vec<_>>().join(", ")
        )
    }
}
