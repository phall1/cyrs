//! Two tables of functions, in crates that do not know each other.

use std::collections::BTreeSet;

#[test]
fn lowering_and_typing_agree_on_aggregates() {
    let lowered = |name: &&str| cyrs_hir::is_aggregate(name);
    let typed = cyrs_schema::builtins::BUILTINS
        .iter()
        .filter(|f| f.aggregate)
        .map(|f| f.name);
    let typed: BTreeSet<_> = typed.collect();
    let names = cyrs_schema::builtins::BUILTINS.iter().map(|f| f.name);
    assert_eq!(names.filter(lowered).collect::<BTreeSet<_>>(), typed);
    assert!(typed.len() > 10);
}
