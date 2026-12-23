//! Diagnostics, checked against `tests/golden/`.
//!
//! A comment on the first line of a case sets it up: `// openCypher` picks
//! the dialect, `// schema` loads [`Movies`], `// shadowing` enables that
//! warning, `// lint` runs the lints instead of the checks, and
//! `// hint p: String` declares a parameter.

use std::fmt::Write as _;

use cyrs_diag::DiagnosticsSink;
use cyrs_schema::{
    EndpointDecl, InMemorySchema, ParamDecl, ProcMode, ProcedureSignature, PropertyDecl,
    PropertyType, RelDecl, SchemaProvider, YieldDecl,
};
use cyrs_sema::{DialectMode, LintOptions, SemaOptions, Type, analyse, run_lints};
use smol_str::SmolStr;

#[test]
fn diagnostics() {
    let movies = Movies::new();
    cyrs_testkit::golden("tests/golden", |source| {
        let setup = source.lines().next().unwrap_or_default();
        let is = |word: &str| setup.starts_with("//") && setup.contains(word);
        let schema = is("schema").then_some(&movies as &dyn SchemaProvider);
        let options = SemaOptions {
            dialect: if is("openCypher") {
                DialectMode::OpenCypherV9
            } else {
                DialectMode::GqlAligned
            },
            warn_shadowing: is("shadowing"),
            parameter_hints: if is("hint") {
                vec![("p".into(), Type::String)]
            } else {
                Vec::new()
            },
        };
        let parse = cyrs_syntax::parse(source);
        assert!(parse.errors().is_empty(), "{source}: {:?}", parse.errors());
        let program = cyrs_hir::lower(&parse, options.dialect);
        let diagnostics = if is("lint") {
            let mut sink = DiagnosticsSink::new();
            run_lints(&program, schema, &LintOptions::default(), &mut sink);
            sink.into_sorted()
        } else {
            analyse(&parse, &program, schema, &options).diagnostics
        };
        let mut out = String::new();
        for found in diagnostics {
            let text = &source[found.primary.range];
            writeln!(out, "[{}] `{text}`: {}", found.code, found.message).unwrap();
        }
        out
    });
}

/// `(:Person {name, age})-[:ACTED_IN {role}]->(:Movie {title})` and the
/// procedure `db.people(limit :: INTEGER) :: (name :: STRING)`.
struct Movies(InMemorySchema);

impl Movies {
    fn new() -> Self {
        let property = |name: &str, ty, required| PropertyDecl::new(name, ty, required);
        let person = vec![
            property("name", PropertyType::String, true),
            property("age", PropertyType::Int, false),
        ];
        let movie = vec![property("title", PropertyType::String, true)];
        let acted_in = RelDecl {
            name: "ACTED_IN".into(),
            start_labels: vec!["Person".into()],
            end_labels: vec!["Movie".into()],
            properties: vec![property("role", PropertyType::String, false)],
        };
        let schema = InMemorySchema::builder()
            .add_label("Person".into(), person)
            .add_label("Movie".into(), movie)
            .add_rel_type(acted_in);
        Movies(schema.build().expect("a consistent schema"))
    }
}

impl SchemaProvider for Movies {
    fn labels(&self) -> Vec<SmolStr> {
        self.0.labels()
    }
    fn relationship_types(&self) -> Vec<SmolStr> {
        self.0.relationship_types()
    }
    fn labels_compatible(&self, labels: &[SmolStr]) -> Option<bool> {
        Some(labels.len() < 2)
    }
    fn node_properties(&self, label: &str) -> Option<Vec<PropertyDecl>> {
        self.0.node_properties(label)
    }
    fn relationship_properties(&self, rel_type: &str) -> Option<Vec<PropertyDecl>> {
        self.0.relationship_properties(rel_type)
    }
    fn relationship_endpoints(&self, rel_type: &str) -> Vec<EndpointDecl> {
        self.0.relationship_endpoints(rel_type)
    }
    fn label_unique_props(&self, label: &str) -> Vec<Vec<SmolStr>> {
        let key = (label == "Person").then(|| vec!["name".into()]);
        key.into_iter().collect()
    }
    fn procedure(&self, name: &str) -> Option<ProcedureSignature> {
        (name == "db.people").then(|| ProcedureSignature {
            name: name.into(),
            params: vec![ParamDecl {
                name: "limit".into(),
                ty: PropertyType::Int,
                default: None,
            }],
            yields: vec![YieldDecl {
                name: "name".into(),
                ty: PropertyType::String,
            }],
            mode: ProcMode::Read,
        })
    }
}
