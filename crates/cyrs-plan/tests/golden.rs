//! Plans as text, and that JSON keeps all of them. What plans mean is tested
//! by running them, in `cyrs-tck`.

use cyrs_hir::DialectMode;
use cyrs_plan::{Plan, plan};

#[test]
fn golden() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");
    cyrs_testkit::golden(dir, |query| {
        let parse = cyrs_syntax::parse(query);
        assert_eq!(parse.errors(), [], "{query}");
        match plan(&cyrs_hir::lower(&parse, DialectMode::GqlAligned)) {
            Err(error) => format!("no plan: {error}"),
            Ok(plan) => {
                let json = serde_json::to_string(&plan).expect("a plan is plain data");
                let back: Plan = serde_json::from_str(&json).expect("what was written");
                assert_eq!(back, plan, "{json}");
                plan.to_string()
            }
        }
    });
}
