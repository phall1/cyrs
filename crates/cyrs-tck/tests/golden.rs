//! What GQL queries return: their plans, run on one small graph.
//!
//! ```text
//! Ann(30) -KNOWS{since: 1}-> Bob(40) -KNOWS{since: 2}-> Cid(20)
//!    ^                         |                          |
//!    +-------- KNOWS{since: 4} ---------------------------+
//! Bob -KNOWS{since: 3}-> Dee(no age)
//! Ann -LIVES_IN-> Oslo,  Dee -LIVES_IN-> Rome,  Oslo ~NEAR{km: 9}~ Rome
//! ```

use cyrs_sema::DialectMode;
use cyrs_tck::eval::{Error, World, run};
use cyrs_tck::pipeline;

const GRAPH: &str = "
INSERT (a:Person {name: 'Ann', age: 30}), (b:Person&Admin {name: 'Bob', age: 40}),
       (c:Person {name: 'Cid', age: 20}), (d:Person {name: 'Dee'}),
       (o:City {name: 'Oslo'}), (r:City {name: 'Rome'}),
       (a)-[:KNOWS {since: 1}]->(b), (b)-[:KNOWS {since: 2}]->(c),
       (b)-[:KNOWS {since: 3}]->(d), (c)-[:KNOWS {since: 4}]->(a),
       (a)-[:LIVES_IN]->(o), (d)-[:LIVES_IN]->(r), (o)~[:NEAR {km: 9}]~(r)";

fn table(query: &str, world: &mut World) -> String {
    let found = pipeline::run(query, DialectMode::GqlAligned, None);
    if !found.errors.is_empty() {
        let errors = found.errors.iter().map(|e| format!("error: {}", e.message));
        return errors.collect::<Vec<_>>().join("\n");
    }
    match run(&found.plan.expect("a plan"), world) {
        Err(Error::Failed(why)) => format!("fails: {why}"),
        Err(Error::Unsupported(what)) => format!("not supported: {what}"),
        Ok(output) => {
            let mut lines = vec![output.columns.join(" | ")];
            for row in &output.rows {
                let cells = row.iter().map(|value| world.graph.show(value, false));
                lines.push(cells.collect::<Vec<_>>().join(" | "));
            }
            lines.join("\n")
        }
    }
}

#[test]
fn golden() {
    let mut world = World::default();
    assert_eq!(table(GRAPH, &mut world), "");
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");
    cyrs_testkit::golden(dir, |query| table(query, &mut world.clone()));
}
