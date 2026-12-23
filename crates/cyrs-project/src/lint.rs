//! Lint rules and their levels (spec 0003 §6).
//!
//! | Rule                   | Code  | Finds                                    |
//! |------------------------|-------|------------------------------------------|
//! | `unused-pattern-var`   | W6011 | a variable that is bound but never used  |
//! | `redundant-match`      | W6012 | a `MATCH` that repeats an earlier one    |
//! | `unrestricted-pattern` | W6013 | a pattern without a label or type        |
//! | `cartesian-product`    | W6014 | patterns that nothing connects           |
//! | `wildcard-return`      | W6015 | `RETURN *` of many variables             |
//! | `optional-match-where` | W6016 | `WHERE` on what `OPTIONAL MATCH` binds   |
//!
//! A manifest that names any other rule does not load. `dead-pattern-var` and
//! `unused-import-schema` are old names without a rule, which are ignored.

use serde::{Deserialize, Serialize};

/// The level at which a lint rule fires.
///
/// Wire format: lowercase strings `"allow" | "warn" | "deny"`. Any other
/// string is rejected at TOML-parse time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LintLevel {
    /// The rule is disabled; no diagnostic is emitted.
    Allow,
    /// The rule emits a warning-severity diagnostic.
    Warn,
    /// The rule emits an error-severity diagnostic.
    Deny,
}

/// The names a manifest may use, sorted.
pub const REGISTERED_LINT_RULES: &[&str] = &[
    "cartesian-product",
    "dead-pattern-var",
    "optional-match-where",
    "redundant-match",
    "unrestricted-pattern",
    "unused-import-schema",
    "unused-pattern-var",
    "wildcard-return",
];

/// The code of what a rule reports; `None` for the names without a rule.
#[must_use]
pub fn lint_rule_code(name: &str) -> Option<&'static str> {
    match name {
        "unused-pattern-var" => Some("W6011"),
        "redundant-match" => Some("W6012"),
        "unrestricted-pattern" => Some("W6013"),
        "cartesian-product" => Some("W6014"),
        "wildcard-return" => Some("W6015"),
        "optional-match-where" => Some("W6016"),
        _ => None,
    }
}

/// Is `name` a known lint rule name?
#[must_use]
pub fn is_registered_lint_rule(name: &str) -> bool {
    REGISTERED_LINT_RULES.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_sorted_and_have_codes() {
        assert!(REGISTERED_LINT_RULES.is_sorted_by(|a, b| a < b));
        let codes = REGISTERED_LINT_RULES
            .iter()
            .filter_map(|rule| lint_rule_code(rule));
        assert_eq!(codes.count(), 6);
        assert!(is_registered_lint_rule("wildcard-return"));
        assert!(!is_registered_lint_rule("not-a-rule"));
        assert_eq!(lint_rule_code("dead-pattern-var"), None);
    }
}
