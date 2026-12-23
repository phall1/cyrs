//! What to say about the thing under the cursor.

use std::fmt::Write as _;

use cyrs_db::{DatabaseSnapshot, FileId};
use cyrs_hir::{Degree, VarId, VarKind, name_text};
use cyrs_schema::{PropertyDecl, SchemaProvider};
use cyrs_sema::Type;
use cyrs_syntax::{SyntaxKind as K, SyntaxToken, TextRange, TextSize};

use crate::call::Signature;
use crate::complete::properties_of;
use crate::symbol::{SymbolKind, symbol};
use crate::view::is_function_name;
use crate::{previous, tokens_at};

/// A tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Hover {
    /// Markdown; empty if there is nothing to say.
    pub markdown: String,
    /// What it is about; empty, at the cursor, if there is nothing to say.
    pub range: TextRange,
}

/// Describes what is at `offset`: a variable, label, relationship type,
/// parameter, property, function or keyword.
#[must_use]
pub fn hover(db: &DatabaseSnapshot, file: FileId, offset: TextSize) -> Hover {
    let empty = || Hover {
        markdown: String::new(),
        range: TextRange::empty(offset),
    };
    let Ok(parse) = db.parse_cst(file) else {
        return empty();
    };
    let describe = |token: SyntaxToken| {
        let markdown = describe(db, file, &token)?;
        let range = token.text_range();
        Some(Hover { markdown, range })
    };
    let root = parse.syntax();
    let mut tokens = tokens_at(&root, offset);
    tokens.find_map(describe).unwrap_or_else(empty)
}

fn describe(db: &DatabaseSnapshot, file: FileId, token: &SyntaxToken) -> Option<String> {
    let program = db.program(file).ok()?;
    let schema = db.schema();
    let schema = schema.as_deref();
    if let Some(symbol) = symbol(&program, token) {
        let name = &symbol.name;
        return Some(match (symbol.kind, symbol.var) {
            (SymbolKind::Label, _) => label(schema, name),
            (SymbolKind::RelationshipType, _) => relationship_type(schema, name),
            (SymbolKind::Variable, Some(var)) => variable(db, file, var)?,
            _ => format!("**parameter** `${name}`"),
        });
    }
    if is_function_name(token) {
        let name = qualified_name(token);
        let signature = Signature::of_function(schema, &name)
            .or_else(|| Signature::of_procedure(schema, &name))?;
        return Some(format!("```cypher\n{signature}\n```"));
    }
    if let Some(dot) = previous(token).filter(|t| t.kind() == K::DOT) {
        let name = name_text(token.kind(), token.text());
        let mut declared = properties_of(db, file, &dot).into_iter();
        let property = declared.find(|p| p.name == name)?;
        return Some(format!("**property** {}", property_text(&property)));
    }
    keyword(token)
}

/// The whole dotted name of a call, from any part of it.
fn qualified_name(token: &SyntaxToken) -> String {
    let called = token
        .parent_ancestors()
        .find(|n| matches!(n.kind(), K::FUNCTION_CALL | K::PROCEDURE_NAME));
    let text = called.map_or_else(String::new, |n| n.text().to_string());
    let name = text.split('(').next().unwrap_or_default();
    name.split_whitespace().collect()
}

fn variable(db: &DatabaseSnapshot, file: FileId, id: VarId) -> Option<String> {
    let (program, analysis) = (db.program(file).ok()?, db.analysis(file).ok()?);
    let var = program.var(id);
    let ty = analysis.types.get(id.0 as usize).unwrap_or(&Type::Any);
    let kind = match (var.kind, ty) {
        (VarKind::Value, Type::Any) => "Value".to_owned(),
        (VarKind::Value, ty) => ty.to_string(),
        (VarKind::Edge, _) => "Relationship".to_owned(),
        (kind, _) => format!("{kind:?}"),
    };
    let mut text = format!("**variable** `{}` ({kind})", var.name);
    let named = match ty {
        Type::Node(Some(names)) => format!("labelled {}", one_of(names)),
        Type::Relationship(Some(names)) => format!("of type {}", one_of(names)),
        _ => String::new(),
    };
    let degree = match var.degree {
        Degree::One => "",
        Degree::Optional => "null when the optional part does not match",
        Degree::Group => "a list, one per repetition, outside the repeated pattern",
        Degree::List => "a list",
    };
    for line in [named.as_str(), degree] {
        if !line.is_empty() {
            let _ = write!(text, "\n\n{line}");
        }
    }
    Some(text)
}

fn one_of(names: &[smol_str::SmolStr]) -> String {
    let quoted: Vec<_> = names.iter().map(|name| format!("`{name}`")).collect();
    quoted.join(" or ")
}

fn label(schema: Option<&dyn SchemaProvider>, name: &str) -> String {
    let declared = schema.and_then(|s| s.node_properties(name));
    format!("**label** `{name}`{}", property_list(declared))
}

fn relationship_type(schema: Option<&dyn SchemaProvider>, name: &str) -> String {
    let declared = schema.and_then(|s| s.relationship_properties(name));
    let endpoints = schema.map_or_else(Vec::new, |s| s.relationship_endpoints(name));
    let mut text = format!("**relationship type** `{name}`");
    for pair in endpoints {
        let _ = write!(text, "\n\n`(:{})-[:{name}]->(:{})`", pair.from, pair.to);
    }
    text + &property_list(declared)
}

fn property_list(declared: Option<Vec<PropertyDecl>>) -> String {
    let declared = declared.unwrap_or_default();
    let lines: Vec<_> = declared
        .iter()
        .map(|p| format!("- {}", property_text(p)))
        .collect();
    let gap = if lines.is_empty() { "" } else { "\n\n" };
    format!("{gap}{}", lines.join("\n"))
}

fn property_text(property: &PropertyDecl) -> String {
    let required = if property.required { " (required)" } else { "" };
    format!("`{}`: {}{required}", property.name, property.ty)
}

fn keyword(token: &SyntaxToken) -> Option<String> {
    let blurb = match token.kind() {
        K::MATCH_KW => "find every place a pattern occurs in the graph.",
        K::OPTIONAL_KW => "keep the row, with nulls, when the pattern does not match.",
        K::WHERE_KW => "keep only what satisfies a condition.",
        K::FILTER_KW => "keep only the rows that satisfy a condition.",
        K::WITH_KW => "choose what the rest of the query sees; everything else goes out of scope.",
        K::RETURN_KW => "choose the columns of the result.",
        K::FINISH_KW => "end the query without a result.",
        K::NEXT_KW => "run another query for each row of the one before.",
        K::LET_KW => "name a value.",
        K::FOR_KW | K::UNWIND_KW => "make a row of each element of a list.",
        K::INSERT_KW => "add nodes and relationships.",
        K::CREATE_KW => "add nodes and relationships, or a schema, graph or graph type.",
        K::MERGE_KW => "match a pattern, or create it if it does not occur.",
        K::SET_KW => "change properties and labels.",
        K::REMOVE_KW => "remove properties and labels.",
        K::DELETE_KW => "delete nodes and relationships.",
        K::DETACH_KW => "delete the relationships of a node together with it.",
        K::CALL_KW => "run a procedure or a nested query for each row.",
        K::YIELD_KW => "choose which columns of a procedure to keep.",
        K::USE_KW => "choose the graph to query.",
        K::SELECT_KW => "choose the columns of the result, SQL style.",
        K::UNION_KW => "the rows of both queries, without duplicates unless `ALL`.",
        K::EXCEPT_KW => "the rows of the first query that the second does not return.",
        K::INTERSECT_KW => "the rows both queries return.",
        K::OTHERWISE_KW => "the second query, if the first returns no rows.",
        K::ORDER_KW => "sort the rows.",
        K::GROUP_KW => "aggregate over the rows that share these values.",
        K::HAVING_KW => "keep only the groups that satisfy a condition.",
        K::LIMIT_KW => "keep at most this many rows.",
        K::SKIP_KW | K::OFFSET_KW => "drop this many rows.",
        K::DISTINCT_KW => "drop duplicates.",
        K::NULL_KW => "no value. Comparing with it gives null; use `IS NULL`.",
        K::WALK_KW => "a path may repeat nodes and edges.",
        K::TRAIL_KW => "no edge occurs twice in a path.",
        K::ACYCLIC_KW => "no node occurs twice in a path.",
        K::SIMPLE_KW => "no node occurs twice in a path, except that it may end where it began.",
        K::SHORTEST_KW => "keep the shortest paths between each pair of ends.",
        _ => return None,
    };
    let word = token.text().to_ascii_uppercase();
    Some(format!("**{word}**: {blurb}"))
}
