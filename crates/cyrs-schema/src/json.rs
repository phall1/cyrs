//! A schema written as JSON: what the agent's `schema_set`, the language
//! server's `initializationOptions` and the WebAssembly build accept.

use std::collections::BTreeMap;

use serde::Deserialize;
use smol_str::SmolStr;

use crate::{
    Cardinality, EndpointDecl, FunctionSignature, ParamDecl, ProcMode, ProcedureSignature,
    PropertyDecl, PropertyType, SchemaProvider, YieldDecl,
};

/// A [`SchemaProvider`] that deserialises from JSON. Every key is optional:
///
/// ```json
/// {
///   "labels": ["Person"],
///   "rel_types": ["KNOWS"],
///   "node_properties": {"Person": [{"name": "age", "type": "Int", "required": true}]},
///   "rel_properties": {"KNOWS": [{"name": "since", "type": "Date"}]},
///   "rel_endpoints": {"KNOWS": [{"source": "Person", "target": "Person"}]},
///   "functions": [{"name": "my.fn", "params": ["x"], "variadic": "rest", "return_type": "Int"}],
///   "procedures": [{"name": "db.labels", "params": [], "yield_columns": ["label"]}]
/// }
/// ```
///
/// Types are `String`, `Int`, `Float`, `Bool`, `Date`, `Datetime`, `List<…>`
/// and `Any`; anything else is `Any`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct JsonSchema {
    labels: Vec<SmolStr>,
    rel_types: Vec<SmolStr>,
    node_properties: BTreeMap<SmolStr, Vec<Property>>,
    rel_properties: BTreeMap<SmolStr, Vec<Property>>,
    rel_endpoints: BTreeMap<SmolStr, Vec<Endpoint>>,
    functions: Vec<Function>,
    procedures: Vec<Procedure>,
}

#[derive(Debug, Clone, Deserialize)]
struct Property {
    name: SmolStr,
    #[serde(rename = "type", default)]
    ty: String,
    #[serde(default)]
    required: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct Endpoint {
    source: SmolStr,
    target: SmolStr,
}

#[derive(Debug, Clone, Deserialize)]
struct Function {
    name: SmolStr,
    #[serde(default)]
    params: Vec<SmolStr>,
    #[serde(default)]
    return_type: String,
    #[serde(default)]
    variadic: Option<SmolStr>,
}

#[derive(Debug, Clone, Deserialize)]
struct Procedure {
    name: SmolStr,
    #[serde(default)]
    params: Vec<SmolStr>,
    #[serde(default)]
    yield_columns: Vec<SmolStr>,
}

fn property_type(name: &str) -> PropertyType {
    if let Some(element) = name
        .strip_prefix("List<")
        .and_then(|rest| rest.strip_suffix('>'))
    {
        return PropertyType::List(Box::new(property_type(element)));
    }
    match name {
        "String" => PropertyType::String,
        "Int" => PropertyType::Int,
        "Float" => PropertyType::Float,
        "Bool" => PropertyType::Bool,
        "Date" => PropertyType::Date,
        "Datetime" => PropertyType::Datetime,
        _ => PropertyType::Any,
    }
}

fn properties(
    declared: &[SmolStr],
    properties: &BTreeMap<SmolStr, Vec<Property>>,
    name: &str,
) -> Option<Vec<PropertyDecl>> {
    let of = properties.get(name);
    if of.is_none() && !declared.iter().any(|d| d == name) {
        return None;
    }
    let decl = |p: &Property| PropertyDecl::new(p.name.clone(), property_type(&p.ty), p.required);
    Some(of.into_iter().flatten().map(decl).collect())
}

fn param(name: &SmolStr) -> ParamDecl {
    ParamDecl {
        name: name.clone(),
        ty: PropertyType::Any,
        default: None,
    }
}

impl SchemaProvider for JsonSchema {
    fn labels(&self) -> Vec<SmolStr> {
        self.labels.clone()
    }

    fn relationship_types(&self) -> Vec<SmolStr> {
        self.rel_types.clone()
    }

    fn node_properties(&self, label: &str) -> Option<Vec<PropertyDecl>> {
        properties(&self.labels, &self.node_properties, label)
    }

    fn relationship_properties(&self, rel_type: &str) -> Option<Vec<PropertyDecl>> {
        properties(&self.rel_types, &self.rel_properties, rel_type)
    }

    fn relationship_endpoints(&self, rel_type: &str) -> Vec<EndpointDecl> {
        let pairs = self.rel_endpoints.get(rel_type).into_iter().flatten();
        pairs
            .map(|pair| EndpointDecl {
                from: pair.source.clone(),
                to: pair.target.clone(),
                cardinality: Cardinality::ManyToMany,
            })
            .collect()
    }

    fn function(&self, name: &str) -> Option<FunctionSignature> {
        let function = self.functions.iter().find(|f| f.name == name)?;
        Some(FunctionSignature {
            name: function.name.clone(),
            params: function.params.iter().map(param).collect(),
            variadic: function.variadic.as_ref().map(param),
            return_ty: property_type(&function.return_type),
        })
    }

    fn procedure(&self, name: &str) -> Option<ProcedureSignature> {
        let procedure = self.procedures.iter().find(|p| p.name == name)?;
        let column = |name: &SmolStr| YieldDecl {
            name: name.clone(),
            ty: PropertyType::Any,
        };
        Some(ProcedureSignature {
            name: procedure.name.clone(),
            params: procedure.params.iter().map(param).collect(),
            yields: procedure.yield_columns.iter().map(column).collect(),
            mode: ProcMode::Read,
        })
    }
}
