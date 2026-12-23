//! Inputs for the benches (spec 0001 §17.10).

#![forbid(unsafe_code)]

/// A query of ordinary size.
pub const QUERY: &str = "
MATCH (n:Person {name: $name})-[r:KNOWS*1..3]->(m:Person)
WHERE m.age > 30 AND m.active = true
WITH n, m, r, count(*) AS hops
ORDER BY hops ASC
LIMIT 100
RETURN n.name AS source, m.name AS target, hops
";

/// A file of one statement a line.
#[must_use]
pub fn file(lines: usize) -> String {
    let line = |i: usize| match i % 4 {
        0 => format!("MATCH (p{i}:Label {{id: {i}}}) RETURN p{i}.name;\n"),
        1 => format!(
            "MATCH (a{i}:User)-[:FOLLOWS]->(b{i}:User) WHERE a{i}.age > {i} RETURN a{i}, b{i};\n"
        ),
        2 => format!("UNWIND [1, 2, 3] AS x{i} RETURN x{i};\n"),
        _ => format!("MATCH (n{i}:Item) WITH n{i} WHERE n{i}.active = true RETURN n{i};\n"),
    };
    (0..lines).map(line).collect()
}

/// Where the `n`th edit goes: anywhere, but the same in every run.
#[must_use]
pub fn position(n: u64, length: usize) -> usize {
    let mixed = (n + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    usize::try_from(mixed >> 33).expect("31 bits") % length.max(1)
}
