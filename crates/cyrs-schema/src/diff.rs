//! Schema diff (spec 0002 §9, §12).
//!
//! A pure function producing a stable [`SchemaDiff`] between two
//! [`InMemorySchema`] values. The output is designed to be serialised
//! as JSON for CI "schema-compat" gates: consumer projects run
//! `cypher schema diff old.toml new.toml` and compare the `breaking`
//! list to decide whether the new schema is a drop-in replacement.
//!
//! Breaking is what can make a query invalid that was valid, or data that was:
//! something is removed, changes its type, is newly required, connects fewer
//! labels, or loses its default. All else is an addition.
//!
//! The diff is **structural**: it does not know about the semantic
//! content of queries that depend on the schema. A downstream CI gate
//! that wants stronger compatibility should check breakages against
//! its own corpus.

use std::collections::BTreeMap;

use smol_str::SmolStr;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{InMemorySchema, ParamDecl, PropertyDecl, in_memory::RelDecl};

/// Structured diff between two schemas.
///
/// Iteration order of each field is deterministic (`BTreeMap`-backed
/// internally), so the serialised JSON is suitable for snapshot tests
/// and CI attestation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct SchemaDiff {
    /// Additive-only changes: new labels, rels, parameters, and
    /// optional properties.
    pub adds: Vec<DiffEntry>,
    /// Removals of previously-declared items.
    pub removes: Vec<DiffEntry>,
    /// Changes that are structurally backwards-incompatible.
    pub breaking: Vec<DiffEntry>,
}

impl SchemaDiff {
    /// `true` iff every bucket is empty — the two schemas are
    /// semantically equal.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.adds.is_empty() && self.removes.is_empty() && self.breaking.is_empty()
    }

    /// `true` iff there is at least one breaking change.
    #[must_use]
    pub fn has_breaking(&self) -> bool {
        !self.breaking.is_empty()
    }
}

/// One discrete change recorded in a [`SchemaDiff`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct DiffEntry {
    /// Kind of change: `"add"`, `"remove"`, `"breaking"`. Matches the
    /// bucket the entry appears in; duplicated on the entry so a flat
    /// serialised stream is self-describing.
    pub kind: String,
    /// Category of item affected: `"label"`, `"rel_type"`, `"parameter"`,
    /// `"label_property"`, `"rel_type_property"`,
    /// `"rel_type_endpoints"`, `"parameter_type"`,
    /// `"parameter_default"`.
    pub category: String,
    /// Stable path identifier (`Person`, `Person.age`, `ACTED_IN.role`,
    /// `$since_year`). Sort key for deterministic output.
    pub path: String,
    /// Human-readable description of the change. Stable wording for
    /// snapshot tests.
    pub detail: String,
}

/// Compute the diff between `old` and `new`, each part sorted by category,
/// path and detail.
#[must_use]
pub fn diff(old: &InMemorySchema, new: &InMemorySchema) -> SchemaDiff {
    let mut out = SchemaDiff::default();
    let labels = |schema: &InMemorySchema| by_name(schema.labels.clone());
    for (name, change) in changes(labels(old), labels(new)) {
        match change {
            Change::Added(_) => out.add("label", &name, format!("added label `{name}`")),
            Change::Removed(_) => {
                let detail = format!("removed label `{name}`");
                out.remove("label", &name, &detail, &detail);
            }
            Change::Kept(old, new) => out.properties("label_property", &name, &old, &new),
        }
    }

    let types =
        |schema: &InMemorySchema| by_name(schema.rel_types().map(|r| (r.name.clone(), r.clone())));
    for (name, change) in changes(types(old), types(new)) {
        match change {
            Change::Added(_) => {
                let detail = format!("added relationship type `{name}`");
                out.add("rel_type", &name, detail);
            }
            Change::Removed(_) => {
                let detail = format!("removed relationship type `{name}`");
                out.remove("rel_type", &name, &detail, &detail);
            }
            Change::Kept(old, new) => out.rel_type(&old, &new),
        }
    }

    let parameters =
        |schema: &InMemorySchema| by_name(schema.parameters().map(|p| (p.name.clone(), p.clone())));
    for (name, change) in changes(parameters(old), parameters(new)) {
        out.parameter(&format!("${name}"), change);
    }

    for part in [&mut out.adds, &mut out.removes, &mut out.breaking] {
        part.sort_by(|a, b| {
            (&a.category, &a.path, &a.detail).cmp(&(&b.category, &b.path, &b.detail))
        });
    }
    out
}

/// What happened to something that has a name.
enum Change<T> {
    Added(T),
    Removed(T),
    Kept(T, T),
}

fn by_name<T>(items: impl IntoIterator<Item = (SmolStr, T)>) -> BTreeMap<SmolStr, T> {
    items.into_iter().collect()
}

fn changes<T>(
    old: BTreeMap<SmolStr, T>,
    mut new: BTreeMap<SmolStr, T>,
) -> Vec<(SmolStr, Change<T>)> {
    let mut out = Vec::new();
    for (name, old) in old {
        let change = match new.remove(&name) {
            Some(new) => Change::Kept(old, new),
            None => Change::Removed(old),
        };
        out.push((name, change));
    }
    out.extend(
        new.into_iter()
            .map(|(name, new)| (name, Change::Added(new))),
    );
    out
}

fn entry(kind: &str, category: &str, path: &str, detail: String) -> DiffEntry {
    DiffEntry {
        kind: kind.to_owned(),
        category: category.to_owned(),
        path: path.to_owned(),
        detail,
    }
}

impl SchemaDiff {
    fn add(&mut self, category: &str, path: &str, detail: String) {
        self.adds.push(entry("add", category, path, detail));
    }

    fn breaks(&mut self, category: &str, path: &str, detail: String) {
        self.breaking
            .push(entry("breaking", category, path, detail));
    }

    /// Every removal breaks something too.
    fn remove(&mut self, category: &str, path: &str, detail: &str, breaking: &str) {
        self.removes
            .push(entry("remove", category, path, detail.to_owned()));
        self.breaks(category, path, breaking.to_owned());
    }

    fn rel_type(&mut self, old: &RelDecl, new: &RelDecl) {
        let name = &new.name;
        self.endpoints(name, "start_labels", &old.start_labels, &new.start_labels);
        self.endpoints(name, "end_labels", &old.end_labels, &new.end_labels);
        self.properties("rel_type_property", name, &old.properties, &new.properties);
    }

    fn endpoints(&mut self, name: &str, side: &str, old: &[SmolStr], new: &[SmolStr]) {
        const CATEGORY: &str = "rel_type_endpoints";
        let path = format!("{name}.{side}");
        // No labels at all stand for every label.
        match (old, new) {
            ([], []) => return,
            ([], _) => {
                let detail = format!("relationship `{name}` {side} no longer allows every label");
                return self.breaks(CATEGORY, &path, detail);
            }
            (_, []) => {
                let detail = format!("relationship `{name}` {side} now allows every label");
                return self.add(CATEGORY, &path, detail);
            }
            _ => {}
        }
        let beyond = |some: &[SmolStr], others: &[SmolStr]| {
            let mut extra: Vec<_> = some.iter().filter(|l| !others.contains(l)).collect();
            extra.sort();
            let names: Vec<_> = extra.iter().map(|label| format!("`{label}`")).collect();
            (!names.is_empty()).then(|| names.join(", "))
        };
        if let Some(names) = beyond(new, old) {
            let detail = format!("relationship `{name}` {side} gained {names}");
            self.add(CATEGORY, &path, detail);
        }
        if let Some(names) = beyond(old, new) {
            let detail = format!("relationship `{name}` {side} lost {names}");
            self.breaks(CATEGORY, &path, detail);
        }
    }

    fn properties(
        &mut self,
        category: &str,
        owner: &str,
        old: &[PropertyDecl],
        new: &[PropertyDecl],
    ) {
        let named = |all: &[PropertyDecl]| by_name(all.iter().map(|p| (p.name.clone(), p.clone())));
        for (name, change) in changes(named(old), named(new)) {
            let path = format!("{owner}.{name}");
            let (old, new) = match change {
                Change::Added(new) if new.required => {
                    let detail = format!(
                        "property `{path}` added as required \
                         (existing instances may violate the invariant)"
                    );
                    self.breaks(category, &path, detail);
                    continue;
                }
                Change::Added(_) => {
                    let detail = format!("property `{path}` added as optional");
                    self.add(category, &path, detail);
                    continue;
                }
                Change::Removed(_) => {
                    let detail = format!("property `{path}` removed");
                    self.remove(category, &path, &detail, &detail);
                    continue;
                }
                Change::Kept(old, new) => (old, new),
            };
            if old.ty != new.ty {
                let (from, to) = (old.ty.in_file(), new.ty.in_file());
                let detail = format!("property `{path}` type changed from `{from}` to `{to}`");
                self.breaks(category, &path, detail);
            }
            match (old.required, new.required) {
                (true, false) => {
                    let detail = format!("property `{path}` relaxed from required to optional");
                    self.add(category, &path, detail);
                }
                (false, true) => {
                    let detail = format!("property `{path}` tightened from optional to required");
                    self.breaks(category, &path, detail);
                }
                _ => {}
            }
        }
    }

    fn parameter(&mut self, path: &str, change: Change<ParamDecl>) {
        const DEFAULT: &str = "parameter_default";
        let (old, new) = match change {
            // Queries do not have to use it.
            Change::Added(new) => {
                let with = new.default.map_or("", |_| " with a default");
                return self.add("parameter", path, format!("parameter `{path}` added{with}"));
            }
            Change::Removed(old) => {
                let detail = format!("parameter `{path}` removed");
                let breaking = format!("{detail} (was `{}`)", old.ty.in_file());
                return self.remove("parameter", path, &detail, &breaking);
            }
            Change::Kept(old, new) => (old, new),
        };
        if old.ty != new.ty {
            let (from, to) = (old.ty.in_file(), new.ty.in_file());
            let detail = format!("parameter `{path}` type changed from `{from}` to `{to}`");
            self.breaks("parameter_type", path, detail);
        }
        match (&old.default, &new.default) {
            (Some(old), None) => {
                let detail = format!("parameter `{path}` lost its default value (was `{old}`)");
                self.breaks(DEFAULT, path, detail);
            }
            (None, Some(new)) => {
                let detail = format!("parameter `{path}` gained a default value of `{new}`");
                self.add(DEFAULT, path, detail);
            }
            (Some(old), Some(new)) if old != new => {
                let detail = format!("parameter `{path}` default changed from `{old}` to `{new}`");
                self.add(DEFAULT, path, detail);
            }
            _ => {}
        }
    }
}
