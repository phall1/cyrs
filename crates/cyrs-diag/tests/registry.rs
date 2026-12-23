//! Registry invariants for `DiagCode` (spec §10.2).
//!
//! These tests enforce the stability guarantees the spec requires:
//! every code is unique, well-formatted, and falls inside its declared
//! range.

#![forbid(unsafe_code)]

use std::{collections::BTreeSet, fs, path::Path};

use cyrs_diag::DiagCode;

#[test]
fn all_codes_well_formatted() {
    for c in DiagCode::ALL {
        let s = c.as_str();
        // e.g. "E0001" — one letter + exactly four digits
        assert_eq!(s.len(), 5, "malformed code: {s}");
        let first = s.as_bytes()[0];
        assert!(
            matches!(first, b'E' | b'W' | b'N'),
            "code must begin with E/W/N: {s}",
        );
        assert!(s[1..].chars().all(|ch| ch.is_ascii_digit()));
    }
}

#[test]
fn severity_char_matches_range() {
    for c in DiagCode::ALL {
        let n = *c as u32;
        let expected = match n {
            0..=5999 => 'E',
            6000..=7999 => 'W',
            8000..=8999 => 'N',
            _ => panic!("code {} is outside any registered range", c.as_str()),
        };
        assert_eq!(c.severity_char(), expected, "{}", c.as_str());
    }
}

/// The `E4500..=E4999` block is permanently reserved for external
/// embedders (e.g. a host that embeds cyrs and mints its own codes for
/// storage-model rejections cyrs cannot diagnose). cyrs's own
/// `DiagCode` enum must never assign a code in that range — its native
/// dialect / compatibility codes are confined to `E4000..=E4499`.
///
/// This test mechanically enforces the policy documented on
/// `DiagCode`: adding a native variant in the reserved range fails CI
/// here. See feat-request §3.1 / `docs/embedder-issues/0003`.
#[test]
fn embedder_reserved_range_is_empty() {
    const RESERVED: std::ops::RangeInclusive<u32> = 4500..=4999;
    for c in DiagCode::ALL {
        let n = *c as u32;
        assert!(
            !RESERVED.contains(&n),
            "code {} ({n}) falls in the embedder-reserved range \
             E4500..=E4999 — native cyrs codes must stay below E4500",
            c.as_str(),
        );
    }
}

/// `try_from_u16` searches `ALL` by number, and a number is never reused.
#[test]
fn listed_in_numeric_order() {
    assert!(DiagCode::ALL.is_sorted_by(|a, b| (*a as u32) < (*b as u32)));
}

/// Codes that once had a meaning stay retired (spec §10.2).
#[test]
fn retired_codes_stay_retired() {
    for retired in [
        3, 12, 13, 44, 62, 63, 65, 68, 93, 97, 1003, 1004, 1005, 2001, 2002, 2003, 2004, 2005,
        2006, 3005, 3011, 4001, 4002, 4011, 4012, 4013, 4014, 4015, 4017, 4018, 4019, 4022, 5001,
        5002, 6001, 6002, 6003, 6004, 6005, 6006, 6007, 7001, 7002, 7003, 7004, 8001, 8002, 8003,
    ] {
        assert_eq!(DiagCode::try_from_u16(retired), None, "{retired}");
    }
}

/// Every code a query can produce is registered and has a golden case.
#[test]
fn golden_files_cover_every_code() {
    // The fallback for unknown numbers, the parser's guard against standing
    // still, and three that only `schema check` reports.
    const ELSEWHERE: [&str; 4] = ["E0001", "E0002", "E3010", "W6010"];
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut tested: BTreeSet<String> = ELSEWHERE.map(str::to_owned).into();
    for dir in ["cyrs-syntax/tests/golden/errors", "cyrs-sema/tests/golden"] {
        for file in fs::read_dir(crates.join(dir)).unwrap() {
            let text = fs::read_to_string(file.unwrap().path()).unwrap();
            let codes = text.lines().filter_map(|line| line.strip_prefix('['));
            tested.extend(codes.filter_map(|line| Some(line.split_once("] ")?.0.to_owned())));
        }
    }
    let registered = DiagCode::ALL.iter().map(|code| code.as_str().to_owned());
    assert_eq!(tested, registered.collect());
}
