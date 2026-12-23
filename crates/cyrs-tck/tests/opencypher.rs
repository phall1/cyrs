//! The openCypher TCK as a two-sided gate (spec 0001 §17.5).
//!
//! Every valid query must pass analysis in both dialects and get a plan;
//! every query that must fail before it runs must get an error.

use std::collections::BTreeMap;
use std::path::Path;

use cyrs_schema::{
    ParamDecl, ProcMode, ProcedureSignature, PropertyDecl, PropertyType, SchemaProvider, YieldDecl,
};
use cyrs_sema::DialectMode;
use cyrs_tck::eval::{self, Error, Output, Procedure, World, value::Graph};
use cyrs_tck::gherkin::{self, Case, Expected, Scenario, Step, Table, load, scenarios};
use cyrs_tck::pipeline;
use smol_str::SmolStr;

/// Queries that only fail for a reason analysis cannot see.
const UNDETECTABLE: [(&str, &str); 1] = [(
    "clauses/call/Call1[11]",
    "a standalone CALL takes its arguments from the parameters, which arrive with the request",
)];

/// Scenarios about `a OR b XOR c`, which GQL groups the other way.
const OTHER_IN_GQL: [&str; 2] = [
    "expressions/precedence/Precedence1[1]",
    "expressions/precedence/Precedence1[14]",
];

/// The procedures of one scenario; it declares no labels or properties.
struct Procedures(Vec<ProcedureSignature>);

impl Procedures {
    fn new(procedures: &[gherkin::Procedure]) -> Self {
        Procedures(procedures.iter().map(|p| signature(&p.signature)).collect())
    }
}

/// `test.my.proc(in :: INTEGER?) :: (out :: STRING?)`.
fn signature(text: &str) -> ProcedureSignature {
    let (call, yields) = text.split_once(") :: (").expect("a procedure signature");
    let (name, params) = call.split_once('(').expect("a parameter list");
    ProcedureSignature {
        name: name.into(),
        params: fields(params)
            .map(|(name, ty)| ParamDecl {
                name,
                ty,
                default: None,
            })
            .collect(),
        yields: fields(yields.trim_end_matches(')'))
            .map(|(name, ty)| YieldDecl { name, ty })
            .collect(),
        mode: ProcMode::Read,
    }
}

fn fields(text: &str) -> impl Iterator<Item = (SmolStr, PropertyType)> {
    text.split(", ").filter(|f| !f.is_empty()).map(|field| {
        let (name, ty) = field.split_once(" :: ").expect("`name :: TYPE?`");
        let ty = match ty {
            "INTEGER?" => PropertyType::Int,
            "FLOAT?" | "NUMBER?" => PropertyType::Float,
            "STRING?" => PropertyType::String,
            other => panic!("unknown type {other}"),
        };
        (name.into(), ty)
    })
}

impl SchemaProvider for Procedures {
    fn labels(&self) -> Vec<SmolStr> {
        Vec::new()
    }
    fn relationship_types(&self) -> Vec<SmolStr> {
        Vec::new()
    }
    fn has_label(&self, _: &str) -> bool {
        true
    }
    fn has_relationship_type(&self, _: &str) -> bool {
        true
    }
    fn node_properties(&self, _: &str) -> Option<Vec<PropertyDecl>> {
        None
    }
    fn relationship_properties(&self, _: &str) -> Option<Vec<PropertyDecl>> {
        None
    }
    fn procedure(&self, name: &str) -> Option<ProcedureSignature> {
        self.0.iter().find(|p| p.name == name).cloned()
    }
}

fn check(case: &Case, dialect: DialectMode) -> pipeline::Outcome {
    pipeline::run(
        &case.query,
        dialect,
        Some(&Procedures::new(&case.procedures)),
    )
}

fn cases() -> Vec<Case> {
    load(&tck().join("features")).expect("the vendored TCK is readable")
}

#[test]
fn valid_queries_are_accepted_and_planned() {
    let mut failures = Vec::new();
    let mut count = 0;
    for case in cases().iter().filter(|c| c.expected == Expected::Valid) {
        for dialect in [DialectMode::OpenCypherV9, DialectMode::GqlAligned] {
            count += 1;
            let found = check(case, dialect);
            if !found.errors.is_empty() || found.plan.is_none() {
                let errors = found.errors;
                failures.push(format!("{} {}\n{errors:#?}", case.id, case.query));
            }
        }
    }
    assert!(
        count > 8_000,
        "only {count} checks ran; is the corpus there?"
    );
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn invalid_queries_are_rejected() {
    let mut failures = Vec::new();
    let mut count = 0;
    for case in &cases() {
        let Expected::Invalid(reason) = &case.expected else {
            continue;
        };
        count += 1;
        let known = UNDETECTABLE.iter().any(|(id, _)| *id == case.id);
        let found = check(case, DialectMode::OpenCypherV9);
        if found.errors.is_empty() != known {
            failures.push(format!(
                "{} should fail with {reason}: {}",
                case.id, case.query
            ));
        }
    }
    assert!(count > 550, "only {count} checks ran; is the corpus there?");
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

fn tck() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tck/full")
}

/// The graph, parameters and procedures that a scenario starts with.
fn world(scenario: &Scenario) -> World {
    let mut world = World::default();
    if let Some(name) = &scenario.graph {
        let file = tck().join(format!("graphs/{name}/{name}.cypher"));
        let query = std::fs::read_to_string(file).expect("a named graph");
        execute(
            &query,
            DialectMode::OpenCypherV9,
            &Procedures(Vec::new()),
            &mut world,
        )
        .expect("the graph is created");
    }
    for row in &scenario.parameters {
        let value = world.graph.read(&row[1]);
        world.params.insert(row[0].as_str().into(), value);
    }
    for procedure in &scenario.procedures {
        let signature = signature(&procedure.signature);
        let mut read = |row: &Vec<String>| row.iter().map(|cell| world.graph.read(cell)).collect();
        let rows = procedure.table.iter().skip(1).map(&mut read).collect();
        let procedure = Procedure {
            inputs: signature.params.into_iter().map(|p| p.name).collect(),
            outputs: signature.yields.into_iter().map(|y| y.name).collect(),
            rows,
        };
        world
            .procedures
            .insert(signature.name.to_string(), procedure);
    }
    world
}

fn execute(
    query: &str,
    dialect: DialectMode,
    schema: &Procedures,
    world: &mut World,
) -> Result<Output, Error> {
    let found = pipeline::run(query, dialect, Some(schema));
    if let Some(error) = found.errors.first() {
        return Err(Error::Failed(error.message.to_string()));
    }
    eval::run(&found.plan.expect("a plan"), world)
}

/// What the TCK counts to see side effects.
fn census(graph: &Graph) -> BTreeMap<&'static str, Vec<String>> {
    let mut census: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for nodes in [true, false] {
        for (id, element) in graph.alive(nodes) {
            let kind = if nodes { "nodes" } else { "relationships" };
            census.entry(kind).or_default().push(id.to_string());
            if nodes {
                let labels = element.labels.iter().map(ToString::to_string);
                census.entry("labels").or_default().extend(labels);
            }
            for (key, value) in &element.props {
                let entry = format!("{id}.{key} = {}", graph.show(value, false));
                census.entry("properties").or_default().push(entry);
            }
        }
    }
    let labels = census.entry("labels").or_default();
    labels.sort();
    labels.dedup();
    census
}

fn side_effects(before: &Graph, after: &Graph) -> Table {
    let (before, after) = (census(before), census(after));
    let mut out = Table::new();
    let empty = Vec::new();
    for (sign, from, to) in [("+", &after, &before), ("-", &before, &after)] {
        for (kind, items) in from {
            let old = to.get(kind).unwrap_or(&empty);
            let new = items.iter().filter(|item| !old.contains(item)).count();
            if new > 0 {
                out.push(vec![format!("{sign}{kind}"), new.to_string()]);
            }
        }
    }
    out.sort();
    out
}

fn verify(
    step: &Step,
    dialect: DialectMode,
    schema: &Procedures,
    world: &mut World,
) -> Result<(), Error> {
    let before = world.graph.clone();
    let output = execute(&step.query, dialect, schema, world);
    let wrong = |what: String| Err(Error::Failed(what));
    let output = match (output, &step.expected) {
        (Ok(output), Expected::Valid) => output,
        (Ok(_), _) => return wrong("it should fail".into()),
        (Err(Error::Failed(_)), Expected::FailsAtRuntime | Expected::Invalid(_)) => return Ok(()),
        (Err(error), _) => return Err(error),
    };
    if let Some([]) = step.result.as_deref()
        && !output.rows.is_empty()
    {
        return wrong(format!("{} rows, not none", output.rows.len()));
    }
    if let Some(expected @ [header, ..]) = step.result.as_deref() {
        let mut names: Vec<_> = output.columns.iter().map(SmolStr::as_str).collect();
        let mut wanted: Vec<_> = header.iter().map(String::as_str).collect();
        // The columns of `*` have no particular order.
        let mut order: Vec<_> = (0..names.len()).collect();
        if step.query.contains('*') {
            order.sort_by_key(|i| names[*i]);
            names.sort_unstable();
            wanted.sort_unstable();
        }
        if names != wanted {
            return wrong(format!("columns {names:?}, not {wanted:?}"));
        }
        let mut scratch = Graph::default();
        let mut rows: Vec<Vec<String>> = Vec::new();
        for row in &expected[1..] {
            let mut cells: Vec<_> = header.iter().zip(row).collect();
            if step.query.contains('*') {
                cells.sort_unstable();
            }
            let mut show = |(_, cell): (_, &String)| {
                let value = scratch.read(cell);
                scratch.show(&value, step.any_list_order)
            };
            rows.push(cells.into_iter().map(&mut show).collect());
        }
        let show = |row: &Vec<_>| {
            let cell = |i: &usize| world.graph.show(&row[*i], step.any_list_order);
            order.iter().map(cell).collect::<Vec<_>>()
        };
        let mut got: Vec<_> = output.rows.iter().map(show).collect();
        if !step.in_order {
            rows.sort();
            got.sort();
        }
        if got != rows {
            return wrong(format!("rows {got:?}\n     not {rows:?}"));
        }
    }
    if let Some(expected) = &step.side_effects {
        let mut expected = expected.clone();
        expected.sort();
        let got = side_effects(&before, &world.graph);
        if got != expected {
            return wrong(format!("side effects {got:?}, not {expected:?}"));
        }
    }
    Ok(())
}

#[test]
fn queries_give_the_right_result() {
    results(DialectMode::OpenCypherV9);
}

#[test]
fn queries_give_the_right_result_in_gql() {
    results(DialectMode::GqlAligned);
}

/// Every scenario of the TCK gives the result and the side effects that it
/// should. In GQL, [`OTHER_IN_GQL`] must not.
fn results(dialect: DialectMode) {
    let mut failures = Vec::new();
    let mut unsupported: BTreeMap<String, usize> = BTreeMap::new();
    let mut passed = 0;
    for scenario in scenarios(&tck().join("features")).expect("readable") {
        let mut world = world(&scenario);
        let schema = Procedures::new(&scenario.procedures);
        let result = scenario.steps.iter().try_for_each(|step| {
            verify(step, dialect, &schema, &mut world).map_err(|error| (step.query.clone(), error))
        });
        let is_other =
            dialect == DialectMode::GqlAligned && OTHER_IN_GQL.contains(&scenario.id.as_str());
        match result {
            Err((_, Error::Failed(_))) if is_other => passed += 1,
            Ok(()) if is_other => failures.push(format!("{} is as in openCypher", scenario.id)),
            Ok(()) => passed += 1,
            Err((_, Error::Unsupported(what))) => *unsupported.entry(what).or_default() += 1,
            Err((query, Error::Failed(why))) => {
                failures.push(format!("{}\n{query}\n  => {why}", scenario.id));
            }
        }
    }
    println!("{passed} passed");
    assert!(unsupported.is_empty(), "not supported: {unsupported:#?}");
    assert!(passed > 3800, "only {passed} passed; is the corpus there?");
    assert!(
        failures.is_empty(),
        "wrong results:\n{}",
        failures.join("\n\n")
    );
}
