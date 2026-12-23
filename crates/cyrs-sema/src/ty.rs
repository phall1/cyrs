//! The types that checking infers (spec §7.2).

use std::collections::BTreeMap;
use std::fmt;

use cyrs_hir::{TypeKind, TypeRef};
use cyrs_schema::PropertyType;
use cyrs_schema::builtins::Kinds;
use smol_str::SmolStr;

/// What is known about a value.
///
/// Every type admits null, as in the language itself, so nullability is not
/// tracked. [`Type::Any`] means nothing is known and is never an error.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[allow(missing_docs)]
pub enum Type {
    #[default]
    Any,
    Null,
    Bool,
    Int,
    Float,
    /// `Int` or `Float`.
    Num,
    String,
    Bytes,
    Date,
    Time,
    Datetime,
    Duration,
    List(Box<Type>),
    /// Fields when they are known.
    Map(Option<BTreeMap<SmolStr, Type>>),
    /// Labels, one of which the node has, when they are known.
    Node(Option<Vec<SmolStr>>),
    /// Types, one of which the relationship has, when they are known.
    Relationship(Option<Vec<SmolStr>>),
    Path,
    Graph,
    Table,
}

impl Type {
    /// A list of `element`.
    #[must_use]
    pub fn list(element: Type) -> Type {
        Type::List(Box::new(element))
    }

    /// The kinds of value this type admits.
    #[must_use]
    pub fn kinds(&self) -> Kinds {
        match self {
            Type::Any | Type::Null => Kinds::ANY,
            Type::Bool => Kinds::BOOL,
            Type::Int => Kinds::INT,
            Type::Float => Kinds::FLOAT,
            Type::Num => Kinds::NUMBER,
            Type::String => Kinds::STRING,
            Type::Bytes => Kinds::BYTES,
            Type::Date | Type::Time | Type::Datetime => Kinds::INSTANT,
            Type::Duration => Kinds::DURATION,
            Type::List(_) => Kinds::LIST,
            Type::Map(_) => Kinds::MAP,
            Type::Node(_) => Kinds::NODE,
            Type::Relationship(_) => Kinds::EDGE,
            Type::Path => Kinds::PATH,
            Type::Graph => Kinds::GRAPH,
            Type::Table => Kinds::TABLE,
        }
    }

    /// Whether a value of this type can be one of `kinds`.
    #[must_use]
    pub fn is(&self, kinds: Kinds) -> bool {
        self.kinds().intersects(kinds)
    }

    /// The type of the elements, when this is a list.
    #[must_use]
    pub fn element(&self) -> Type {
        match self {
            Type::List(element) => (**element).clone(),
            _ => Type::Any,
        }
    }

    /// The most precise type that admits both.
    #[must_use]
    pub fn join(self, other: Type) -> Type {
        let names = |a: Option<Vec<SmolStr>>, b: Option<Vec<SmolStr>>| {
            let (mut a, b) = (a?, b?);
            a.extend(b);
            a.sort_unstable();
            a.dedup();
            Some(a)
        };
        match (self, other) {
            (a, b) if a == b => a,
            (Type::Null, x) | (x, Type::Null) => x,
            (a, b) if a.numeric() && b.numeric() => Type::Num,
            (Type::List(a), Type::List(b)) => Type::list(a.join(*b)),
            (Type::Map(_), Type::Map(_)) => Type::Map(None),
            (Type::Node(a), Type::Node(b)) => Type::Node(names(a, b)),
            (Type::Relationship(a), Type::Relationship(b)) => Type::Relationship(names(a, b)),
            _ => Type::Any,
        }
    }

    fn numeric(&self) -> bool {
        matches!(self, Type::Int | Type::Float | Type::Num)
    }
}

impl From<&PropertyType> for Type {
    fn from(ty: &PropertyType) -> Type {
        match ty {
            PropertyType::String | PropertyType::Enum(..) => Type::String,
            PropertyType::Int => Type::Int,
            PropertyType::Float => Type::Float,
            PropertyType::Bool => Type::Bool,
            PropertyType::Date => Type::Date,
            PropertyType::Datetime => Type::Datetime,
            PropertyType::List(element) => Type::list(Type::from(&**element)),
            PropertyType::Opaque(_) | PropertyType::Any => Type::Any,
        }
    }
}

impl From<&TypeRef> for Type {
    fn from(ty: &TypeRef) -> Type {
        match &ty.kind {
            TypeKind::Any | TypeKind::AnyProperty | TypeKind::Unknown(_) => Type::Any,
            TypeKind::Null | TypeKind::Nothing => Type::Null,
            TypeKind::Bool => Type::Bool,
            TypeKind::String(_) => Type::String,
            TypeKind::Bytes(_) => Type::Bytes,
            TypeKind::Int { .. } => Type::Int,
            TypeKind::Decimal { .. } => Type::Num,
            TypeKind::Float { .. } => Type::Float,
            TypeKind::Date => Type::Date,
            TypeKind::Time(_) => Type::Time,
            TypeKind::DateTime(_) => Type::Datetime,
            TypeKind::Duration(_) => Type::Duration,
            TypeKind::Path => Type::Path,
            TypeKind::List(element, _) => {
                Type::list(element.as_deref().map_or(Type::Any, Type::from))
            }
            TypeKind::Record(fields) => Type::Map(fields.as_ref().map(|fields| {
                let field = |f: &cyrs_hir::Field| (f.name.clone(), Type::from(&f.ty));
                fields.iter().map(field).collect()
            })),
            TypeKind::Union(types) => {
                let joined = types.iter().map(Type::from).reduce(Type::join);
                joined.unwrap_or_default()
            }
            TypeKind::Node(node) => {
                let labels = node.as_deref().map(|n| n.shape.labels.clone());
                Type::Node(labels.filter(|labels| !labels.is_empty()))
            }
            TypeKind::Edge(edge) => {
                let labels = edge.as_deref().map(|e| e.shape.labels.clone());
                Type::Relationship(labels.filter(|labels| !labels.is_empty()))
            }
            TypeKind::Graph(_) => Type::Graph,
            TypeKind::Table(_) => Type::Table,
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::List(element) if **element != Type::Any => write!(f, "List<{element}>"),
            Type::Null => f.write_str("Null"),
            Type::Num => f.write_str("Num"),
            Type::Date => f.write_str("Date"),
            Type::Time => f.write_str("Time"),
            Type::Datetime => f.write_str("Datetime"),
            other => other.kinds().fmt(f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_keeps_what_both_sides_share() {
        assert_eq!(Type::Int.join(Type::Null), Type::Int);
        assert_eq!(Type::Int.join(Type::Float), Type::Num);
        assert_eq!(Type::Int.join(Type::String), Type::Any);
        let mixed = Type::list(Type::Int).join(Type::list(Type::String));
        assert_eq!(mixed, Type::list(Type::Any));
    }

    #[test]
    fn unknown_values_fit_everywhere() {
        assert!(Type::Any.is(Kinds::INT) && Type::Null.is(Kinds::PATH));
        assert!(Type::Num.is(Kinds::INT) && !Type::Float.is(Kinds::INT));
    }

    #[test]
    fn display() {
        assert_eq!(Type::list(Type::Int).to_string(), "List<Int>");
        assert_eq!(Type::list(Type::Any).to_string(), "List");
        assert_eq!(Type::Node(None).to_string(), "Node");
    }
}
