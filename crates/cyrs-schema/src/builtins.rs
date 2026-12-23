//! The functions every query can call: one table for name, arguments and result.
//!
//! Arguments are described by [`Kinds`], which can say "a node or an edge", and
//! not by [`PropertyType`](crate::PropertyType), which cannot.

use std::fmt;

/// A set of value kinds: what an argument or an operand may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Kinds(u32);

macro_rules! kinds {
    ($($name:ident = $bit:literal $text:literal),* $(,)?) => {
        impl Kinds {
            $(#[doc = $text] pub const $name: Kinds = Kinds(1 << $bit);)*
            const NAMES: &[(Kinds, &str)] = &[$((Kinds::$name, $text)),*];
        }
    };
}

kinds! {
    NODE = 0 "Node",
    EDGE = 1 "Relationship",
    PATH = 2 "Path",
    MAP = 3 "Map",
    LIST = 4 "List",
    STRING = 5 "String",
    BYTES = 6 "Bytes",
    BOOL = 7 "Bool",
    INT = 8 "Int",
    FLOAT = 9 "Float",
    INSTANT = 10 "Temporal",
    DURATION = 11 "Duration",
    GRAPH = 12 "Graph",
    TABLE = 13 "Table",
}

impl Kinds {
    /// Every kind.
    pub const ANY: Kinds = Kinds(u32::MAX);
    /// `Int | Float`.
    pub const NUMBER: Kinds = Kinds::INT.or(Kinds::FLOAT);
    /// `Node | Relationship`.
    pub const ELEMENT: Kinds = Kinds::NODE.or(Kinds::EDGE);

    /// Union of two sets.
    #[must_use]
    pub const fn or(self, other: Kinds) -> Kinds {
        Kinds(self.0 | other.0)
    }

    /// Whether the sets share a kind.
    #[must_use]
    pub const fn intersects(self, other: Kinds) -> bool {
        self.0 & other.0 != 0
    }
}

impl fmt::Display for Kinds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if *self == Kinds::ANY {
            return f.write_str("Any");
        }
        let mut separator = "";
        for (kind, name) in Kinds::NAMES {
            if self.intersects(*kind) {
                write!(f, "{separator}{name}")?;
                separator = " | ";
            }
        }
        Ok(())
    }
}

/// The type a built-in function returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Returns {
    Any,
    Bool,
    Int,
    Float,
    String,
    Bytes,
    Date,
    Time,
    Datetime,
    Duration,
    Map,
    Node,
    /// `List<Any>`.
    List,
    /// `List<Int>`.
    Ints,
    /// `List<String>`.
    Strings,
    /// `List<Node>`.
    Nodes,
    /// `List<Relationship>`.
    Edges,
    /// The type of the first argument.
    Arg,
    /// The type of the first argument whose type is known.
    AnyArg,
    /// The element type of the first argument.
    Element,
    /// A list of the first argument.
    ListOfArg,
}

/// One built-in function.
#[derive(Debug, Clone, Copy)]
pub struct Builtin {
    /// Lower-case name.
    pub name: &'static str,
    /// Parameters. A name ending in `?` is optional, in `*` repeatable.
    params: &'static [(&'static str, Kinds)],
    /// Result type.
    pub returns: Returns,
    /// Combines many rows into one value.
    pub aggregate: bool,
    /// Same arguments, same result.
    pub deterministic: bool,
    /// A null argument makes the result null.
    pub null_propagating: bool,
}

impl Builtin {
    /// Parameters as `(name, accepted kinds, required)`.
    pub fn params(&self) -> impl Iterator<Item = (&'static str, Kinds, bool)> {
        self.params.iter().map(|(name, kinds)| {
            let bare = name.trim_end_matches(['?', '*']);
            (bare, *kinds, bare.len() == name.len())
        })
    }

    /// What argument `index` may be; `None` when there is no such parameter.
    #[must_use]
    pub fn param(&self, index: usize) -> Option<Kinds> {
        let last = self.params.last().filter(|_| self.is_variadic());
        self.params.get(index).or(last).map(|(_, kinds)| *kinds)
    }

    /// Whether the last parameter repeats.
    #[must_use]
    pub fn is_variadic(&self) -> bool {
        self.params
            .last()
            .is_some_and(|(name, _)| name.ends_with('*'))
    }

    const fn volatile(mut self) -> Self {
        self.deterministic = false;
        self
    }

    const fn handles_null(mut self) -> Self {
        self.null_propagating = false;
        self
    }

    const fn aggregate(mut self) -> Self {
        self.aggregate = true;
        self.null_propagating = false;
        self
    }
}

/// The built-in called `name`, in any case.
#[must_use]
pub fn builtin(name: &str) -> Option<&'static Builtin> {
    let find = |name: &str| {
        let at = BUILTINS.binary_search_by(|b| b.name.cmp(name)).ok()?;
        Some(&BUILTINS[at])
    };
    if name.bytes().any(|b| b.is_ascii_uppercase()) {
        find(&name.to_ascii_lowercase())
    } else {
        find(name)
    }
}

const fn f(
    name: &'static str,
    params: &'static [(&'static str, Kinds)],
    returns: Returns,
) -> Builtin {
    Builtin {
        name,
        params,
        returns,
        aggregate: false,
        deterministic: true,
        null_propagating: true,
    }
}

const ANY: Kinds = Kinds::ANY;
const STR: Kinds = Kinds::STRING;
const INT: Kinds = Kinds::INT;
const NUM: Kinds = Kinds::NUMBER;
const LIST: Kinds = Kinds::LIST;
const PATH: Kinds = Kinds::PATH;
const EDGE: Kinds = Kinds::EDGE;
const NODE: Kinds = Kinds::NODE;
const NUM_OR_DURATION: Kinds = NUM.or(Kinds::DURATION);
const TEXT: Kinds = STR.or(Kinds::BYTES);
const INSTANT: Kinds = Kinds::INSTANT;
/// What a temporal constructor reads: text, a record of fields, or another instant.
const MOMENT: Kinds = STR.or(Kinds::MAP).or(INSTANT);
const SPAN: Kinds = STR.or(Kinds::MAP).or(Kinds::DURATION);

const X: &[(&str, Kinds)] = &[("x", NUM)];
const S: &[(&str, Kinds)] = &[("s", STR)];
const TRIM: &[(&str, Kinds)] = &[("s", TEXT), ("characters?", TEXT)];
const NOW: &[(&str, Kinds)] = &[("value?", MOMENT)];
/// `date.transaction()` and the like take a time zone.
const CLOCK: &[(&str, Kinds)] = &[("timezone?", STR)];
const TRUNCATE: &[(&str, Kinds)] = &[("unit", STR), ("value?", INSTANT), ("fields?", Kinds::MAP)];
const BETWEEN: &[(&str, Kinds)] = &[("from", INSTANT), ("to", INSTANT)];
const PERCENTILE: &[(&str, Kinds)] = &[("x", NUM_OR_DURATION), ("percentile", NUM)];

/// Every built-in, sorted by name.
#[rustfmt::skip]
pub const BUILTINS: &[Builtin] = &[
    f("abs", &[("x", NUM_OR_DURATION)], Returns::Arg),
    f("acos", X, Returns::Float),
    f("asin", X, Returns::Float),
    f("atan", X, Returns::Float),
    f("atan2", &[("y", NUM), ("x", NUM)], Returns::Float),
    f("avg", &[("x", NUM_OR_DURATION)], Returns::Float).aggregate(),
    f("btrim", TRIM, Returns::String),
    f("byte_length", &[("x", TEXT)], Returns::Int),
    f("cardinality", &[("x", LIST.or(PATH).or(Kinds::MAP).or(Kinds::TABLE))], Returns::Int),
    f("ceil", X, Returns::Float),
    f("ceiling", X, Returns::Float),
    f("char_length", S, Returns::Int),
    f("character_length", S, Returns::Int),
    f("coalesce", &[("values*", ANY)], Returns::AnyArg).handles_null(),
    f("collect", &[("x", ANY)], Returns::ListOfArg).aggregate(),
    f("collect_list", &[("x", ANY)], Returns::ListOfArg).aggregate(),
    f("cos", X, Returns::Float),
    f("cosh", X, Returns::Float),
    f("cot", X, Returns::Float),
    f("count", &[("x", ANY)], Returns::Int).aggregate(),
    f("current_date", &[], Returns::Date).volatile(),
    f("current_time", &[], Returns::Time).volatile(),
    f("current_timestamp", &[], Returns::Datetime).volatile(),
    f("date", NOW, Returns::Date).volatile(),
    f("date.realtime", CLOCK, Returns::Date).volatile(),
    f("date.statement", CLOCK, Returns::Date).volatile(),
    f("date.transaction", CLOCK, Returns::Date).volatile(),
    f("date.truncate", TRUNCATE, Returns::Date),
    f("datetime", NOW, Returns::Datetime).volatile(),
    f("datetime.fromepoch", &[("seconds", NUM), ("nanoseconds", NUM)], Returns::Datetime),
    f("datetime.fromepochmillis", &[("milliseconds", NUM)], Returns::Datetime),
    f("datetime.realtime", CLOCK, Returns::Datetime).volatile(),
    f("datetime.statement", CLOCK, Returns::Datetime).volatile(),
    f("datetime.transaction", CLOCK, Returns::Datetime).volatile(),
    f("datetime.truncate", TRUNCATE, Returns::Datetime),
    f("degrees", X, Returns::Float),
    f("duration", &[("value", SPAN)], Returns::Duration),
    f("duration.between", BETWEEN, Returns::Duration),
    f("duration.indays", BETWEEN, Returns::Duration),
    f("duration.inmonths", BETWEEN, Returns::Duration),
    f("duration.inseconds", BETWEEN, Returns::Duration),
    f("duration_between", &[("from", INSTANT), ("to", INSTANT), ("unit?", STR)], Returns::Duration),
    f("e", &[], Returns::Float),
    f("element_id", &[("x", Kinds::ELEMENT)], Returns::Any),
    f("elementid", &[("x", Kinds::ELEMENT)], Returns::String),
    f("elements", &[("path", PATH)], Returns::List),
    f("endnode", &[("relationship", EDGE)], Returns::Node),
    f("exists", &[("x", ANY)], Returns::Bool).handles_null(),
    f("exp", X, Returns::Float),
    f("floor", X, Returns::Float),
    f("head", &[("list", LIST)], Returns::Element),
    f("id", &[("x", Kinds::ELEMENT.or(PATH))], Returns::Int),
    f("keys", &[("x", Kinds::ELEMENT.or(Kinds::MAP))], Returns::Strings),
    f("labels", &[("n", NODE)], Returns::Strings),
    f("last", &[("list", LIST)], Returns::Element),
    f("left", &[("original", TEXT), ("length", INT)], Returns::Arg),
    f("length", &[("x", PATH.or(STR).or(LIST))], Returns::Int),
    f("ln", X, Returns::Float),
    f("local_datetime", NOW, Returns::Datetime).volatile(),
    f("local_time", NOW, Returns::Time).volatile(),
    f("local_timestamp", &[], Returns::Datetime).volatile(),
    f("localdatetime", NOW, Returns::Datetime).volatile(),
    f("localdatetime.realtime", CLOCK, Returns::Datetime).volatile(),
    f("localdatetime.statement", CLOCK, Returns::Datetime).volatile(),
    f("localdatetime.transaction", CLOCK, Returns::Datetime).volatile(),
    f("localdatetime.truncate", TRUNCATE, Returns::Datetime),
    f("localtime", NOW, Returns::Time).volatile(),
    f("localtime.realtime", CLOCK, Returns::Time).volatile(),
    f("localtime.statement", CLOCK, Returns::Time).volatile(),
    f("localtime.transaction", CLOCK, Returns::Time).volatile(),
    f("localtime.truncate", TRUNCATE, Returns::Time),
    f("log", &[("x", NUM), ("argument?", NUM)], Returns::Float),
    f("log10", X, Returns::Float),
    f("lower", S, Returns::String),
    f("ltrim", TRIM, Returns::String),
    f("max", &[("x", ANY)], Returns::Arg).aggregate(),
    f("min", &[("x", ANY)], Returns::Arg).aggregate(),
    f("mod", &[("dividend", NUM), ("divisor", NUM)], Returns::Arg),
    f("nodes", &[("path", PATH)], Returns::Nodes),
    f("normalize", &[("s", STR), ("form?", STR)], Returns::String),
    f("nullif", &[("x", ANY), ("y", ANY)], Returns::Arg).handles_null(),
    f("octet_length", &[("x", TEXT)], Returns::Int),
    f("path_length", &[("path", PATH)], Returns::Int),
    f("percentile_cont", PERCENTILE, Returns::Float).aggregate(),
    f("percentile_disc", PERCENTILE, Returns::Arg).aggregate(),
    f("percentilecont", PERCENTILE, Returns::Float).aggregate(),
    f("percentiledisc", PERCENTILE, Returns::Arg).aggregate(),
    f("pi", &[], Returns::Float),
    f("power", &[("base", NUM), ("exponent", NUM)], Returns::Float),
    f("properties", &[("x", Kinds::ELEMENT.or(Kinds::MAP))], Returns::Map),
    f("property_exists", &[("x", Kinds::ELEMENT), ("name", STR)], Returns::Bool),
    f("radians", X, Returns::Float),
    f("rand", &[], Returns::Float).volatile(),
    f("range", &[("start", INT), ("end", INT), ("step?", INT)], Returns::Ints),
    f("relationships", &[("path", PATH)], Returns::Edges),
    f("replace", &[("original", STR), ("search", STR), ("replace", STR)], Returns::String),
    f("reverse", &[("x", STR.or(LIST))], Returns::Arg),
    f("right", &[("original", TEXT), ("length", INT)], Returns::Arg),
    f("round", &[("x", NUM), ("precision?", INT), ("mode?", STR)], Returns::Float),
    f("rtrim", TRIM, Returns::String),
    f("session_user", &[], Returns::String),
    f("sign", X, Returns::Int),
    f("sin", X, Returns::Float),
    f("sinh", X, Returns::Float),
    f("size", &[("x", LIST.or(STR))], Returns::Int),
    f("split", &[("original", STR), ("delimiter", STR.or(LIST))], Returns::Strings),
    f("sqrt", X, Returns::Float),
    f("startnode", &[("relationship", EDGE)], Returns::Node),
    f("stddev_pop", X, Returns::Float).aggregate(),
    f("stddev_samp", X, Returns::Float).aggregate(),
    f("stdev", X, Returns::Float).aggregate(),
    f("stdevp", X, Returns::Float).aggregate(),
    f("substring", &[("original", STR), ("start", INT), ("length?", INT)], Returns::String),
    f("sum", &[("x", NUM_OR_DURATION)], Returns::Arg).aggregate(),
    f("tail", &[("list", LIST)], Returns::Arg),
    f("tan", X, Returns::Float),
    f("tanh", X, Returns::Float),
    f("time", NOW, Returns::Time).volatile(),
    f("time.realtime", CLOCK, Returns::Time).volatile(),
    f("time.statement", CLOCK, Returns::Time).volatile(),
    f("time.transaction", CLOCK, Returns::Time).volatile(),
    f("time.truncate", TRUNCATE, Returns::Time),
    f("timestamp", &[], Returns::Int).volatile(),
    f("toboolean", &[("x", STR.or(Kinds::BOOL).or(INT))], Returns::Bool),
    f("tofloat", &[("x", STR.or(NUM))], Returns::Float),
    f("tointeger", &[("x", STR.or(NUM).or(Kinds::BOOL))], Returns::Int),
    f("tolower", S, Returns::String),
    f("tostring", &[("x", STR.or(NUM).or(Kinds::BOOL).or(INSTANT).or(Kinds::DURATION))], Returns::String),
    f("toupper", S, Returns::String),
    f("trim", &[("s", ANY), ("characters?", TEXT.or(INT)), ("side?", STR)], Returns::Arg),
    f("type", &[("r", EDGE)], Returns::String),
    f("upper", S, Returns::String),
    f("values", &[("map", Kinds::MAP)], Returns::List),
    f("zoned_datetime", NOW, Returns::Datetime).volatile(),
    f("zoned_time", NOW, Returns::Time).volatile(),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorted_lower_case_and_unique() {
        for pair in BUILTINS.windows(2) {
            assert!(pair[0].name < pair[1].name, "{} is misplaced", pair[1].name);
        }
        for b in BUILTINS {
            assert_eq!(b.name, b.name.to_ascii_lowercase());
            assert!(builtin(&b.name.to_ascii_uppercase()).is_some());
        }
    }

    #[test]
    fn optional_parameters_follow_required_ones() {
        for b in BUILTINS {
            let required: Vec<bool> = b.params().map(|(_, _, required)| required).collect();
            assert!(required.is_sorted_by(|a, b| a >= b), "{}", b.name);
        }
    }

    #[test]
    fn kinds_print_as_alternatives() {
        assert_eq!(Kinds::LIST.or(Kinds::STRING).to_string(), "List | String");
        assert_eq!(Kinds::ANY.to_string(), "Any");
    }
}
