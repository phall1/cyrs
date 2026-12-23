//! What could be typed at the cursor.

use std::collections::{BTreeMap, HashSet};

use cyrs_db::{DatabaseSnapshot, FileId};
use cyrs_hir::{Binding, is_name};
use cyrs_schema::PropertyDecl;
use cyrs_schema::builtins::{BUILTINS, builtin};
use cyrs_sema::Type;
use cyrs_syntax::{KEYWORDS, KeywordClass, SyntaxKind as K, SyntaxToken, TextRange, TextSize};
use smol_str::{SmolStr, ToSmolStr};

use crate::call::Signature;
use crate::symbol::{SymbolInfo, SymbolKind, symbols};
use crate::{previous, tokens_at};

/// What a completion inserts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CompletionItemKind {
    /// A keyword.
    Keyword,
    /// A node label.
    Label,
    /// A relationship type.
    RelationshipType,
    /// A query parameter.
    Parameter,
    /// A property.
    Property,
    /// A variable.
    Variable,
    /// A function.
    Function,
}

impl CompletionItemKind {
    /// The name the agent protocol and the language bindings use.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            CompletionItemKind::Keyword => "keyword",
            CompletionItemKind::Label => "label",
            CompletionItemKind::RelationshipType => "relationship_type",
            CompletionItemKind::Parameter => "parameter",
            CompletionItemKind::Property => "property",
            CompletionItemKind::Variable => "variable",
            CompletionItemKind::Function => "function",
        }
    }
}

/// One completion.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CompletionItem {
    /// What to insert.
    pub label: SmolStr,
    /// What it is.
    pub kind: CompletionItemKind,
    /// Its type or signature.
    pub detail: Option<SmolStr>,
}

fn item(label: impl Into<SmolStr>, kind: CompletionItemKind) -> CompletionItem {
    CompletionItem {
        label: label.into(),
        kind,
        detail: None,
    }
}

/// Everything that fits at `offset`, whatever part of it is already typed:
/// labels and types after `:`, properties after `.`, parameters after `$`,
/// else variables, functions and keywords.
#[must_use]
pub fn complete(db: &DatabaseSnapshot, file: FileId, offset: TextSize) -> Vec<CompletionItem> {
    let Ok(parse) = db.parse_cst(file) else {
        return Vec::new();
    };
    // The word being typed says nothing about what fits here.
    let before = tokens_at(&parse.syntax(), offset).find(|t| t.text_range().start() < offset);
    let before = match before {
        Some(token) if is_name(token.kind()) || token.kind().is_trivia() => previous(&token),
        other => other,
    };
    match before {
        Some(token) if token.text().starts_with('$') => known(db, file, offset, |kind| {
            (kind == SymbolKind::Parameter).then_some(CompletionItemKind::Parameter)
        }),
        Some(token) if token.kind() == K::DOT => {
            let property = |p: PropertyDecl| CompletionItem {
                detail: Some(if p.required {
                    format!("{} (required)", p.ty).into()
                } else {
                    p.ty.to_smolstr()
                }),
                ..item(p.name, CompletionItemKind::Property)
            };
            properties_of(db, file, &token)
                .into_iter()
                .map(property)
                .collect()
        }
        Some(token) => match label_context(&token) {
            Some((nodes, edges)) => known(db, file, offset, |kind| match kind {
                SymbolKind::Label if nodes => Some(CompletionItemKind::Label),
                SymbolKind::RelationshipType if edges => Some(CompletionItemKind::RelationshipType),
                _ => None,
            }),
            None => expressions(db, file, offset),
        },
        None => expressions(db, file, offset),
    }
}

/// Whether a label (`.0`) or relationship type (`.1`) can follow `token`.
fn label_context(token: &SyntaxToken) -> Option<(bool, bool)> {
    let mut tokens = std::iter::successors(Some(token.clone()), previous);
    // Back over the operators of a label expression to what starts it.
    let start = tokens.find(|t| {
        !matches!(t.kind(), K::PIPE | K::AMP | K::BANG | K::L_PAREN) && !is_plain_name(t)
    })?;
    if start.kind() != K::COLON {
        return None;
    }
    let mut depth = 0;
    let open = tokens.find(|t| {
        match t.kind() {
            K::R_PAREN | K::R_BRACK | K::R_BRACE => depth += 1,
            K::L_PAREN | K::L_BRACK | K::L_BRACE if depth == 0 => return true,
            K::L_PAREN | K::L_BRACK | K::L_BRACE => depth -= 1,
            _ => {}
        }
        false
    });
    let Some(open) = open else {
        return Some((true, true));
    };
    let after_dash = previous(&open).is_some_and(|t| matches!(t.kind(), K::MINUS | K::TILDE));
    match open.kind() {
        K::L_BRACE => None,
        K::L_BRACK if after_dash => Some((false, true)),
        K::L_PAREN => Some((true, false)),
        _ => Some((true, true)),
    }
}

fn is_plain_name(token: &SyntaxToken) -> bool {
    matches!(token.kind(), K::IDENT | K::QUOTED_IDENT)
}

/// The known symbols that fit, except one that only exists because half of it
/// is at the cursor or because the parser took the next word for it.
fn known(
    db: &DatabaseSnapshot,
    file: FileId,
    offset: TextSize,
    fits: impl Fn(SymbolKind) -> Option<CompletionItemKind>,
) -> Vec<CompletionItem> {
    let (Ok(source), Ok(path), schema) = (db.source_of(file), db.path_of(file), db.schema()) else {
        return Vec::new();
    };
    let rest = source.get(usize::from(offset)..).unwrap_or_default();
    let gap = rest.len() - rest.trim_start().len();
    let here = TextRange::at(offset, TextSize::try_from(gap).unwrap_or_default());
    let artefact = |symbol: &SymbolInfo| {
        let [only] = &symbol.references[..] else {
            return false;
        };
        let declared = schema.as_ref().is_some_and(|schema| match symbol.kind {
            SymbolKind::Label => schema.has_label(&symbol.name),
            SymbolKind::RelationshipType => schema.has_relationship_type(&symbol.name),
            _ => false,
        });
        !declared && only.path == path && only.range.intersect(here).is_some()
    };
    let mut symbols = symbols(db, None);
    symbols.retain(|symbol| !artefact(symbol));
    let items = symbols.into_iter();
    items
        .filter_map(|s| Some(item(s.name, fits(s.kind)?)))
        .collect()
}

/// The properties the schema declares for what is before a `.`.
pub(crate) fn properties_of(
    db: &DatabaseSnapshot,
    file: FileId,
    dot: &SyntaxToken,
) -> Vec<PropertyDecl> {
    let base = previous(dot).filter(|t| is_name(t.kind()));
    let ty = base.and_then(|base| {
        let (program, analysis) = (db.program(file).ok()?, db.analysis(file).ok()?);
        let range = base.text_range();
        let found = program.ref_at(range.start()).filter(|r| r.span == range)?;
        analysis.types.get(found.var.0 as usize).cloned()
    });
    let Some(schema) = db.schema() else {
        return Vec::new();
    };
    let declared: Vec<_> = match ty {
        Some(Type::Node(Some(names))) => names
            .iter()
            .filter_map(|name| schema.node_properties(name))
            .collect(),
        Some(Type::Relationship(Some(names))) => names
            .iter()
            .filter_map(|name| schema.relationship_properties(name))
            .collect(),
        _ => Vec::new(),
    };
    let by_name = declared.into_iter().flatten().map(|p| (p.name.clone(), p));
    by_name.collect::<BTreeMap<_, _>>().into_values().collect()
}

fn expressions(db: &DatabaseSnapshot, file: FileId, offset: TextSize) -> Vec<CompletionItem> {
    let (Ok(program), Ok(analysis)) = (db.program(file), db.analysis(file)) else {
        return Vec::new();
    };
    // Innermost first; a name hides those further out.
    let mut variables: Vec<CompletionItem> = Vec::new();
    let mut names = HashSet::new();
    for Binding { name, var, .. } in program.visible_at(offset) {
        if !name.is_empty() && names.insert(name) {
            let ty = analysis
                .types
                .get(var.0 as usize)
                .filter(|ty| **ty != Type::Any);
            variables.push(CompletionItem {
                detail: ty.map(ToSmolStr::to_smolstr),
                ..item(name.clone(), CompletionItemKind::Variable)
            });
        }
    }
    let functions = BUILTINS.iter().map(|f| CompletionItem {
        detail: Some(Signature::of_builtin(f).to_smolstr()),
        ..item(f.name, CompletionItemKind::Function)
    });
    let keywords = KEYWORDS.iter().filter(|(word, _, class)| {
        let useful = *class != KeywordClass::Soft || matches!(*word, "MERGE" | "UNWIND");
        useful && builtin(word).is_none()
    });
    let keywords = keywords.map(|(word, ..)| item(*word, CompletionItemKind::Keyword));
    variables
        .into_iter()
        .chain(functions)
        .chain(keywords)
        .collect()
}
