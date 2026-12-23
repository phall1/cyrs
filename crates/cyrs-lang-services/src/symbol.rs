//! Names: what they stand for, where they are declared, who uses them.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use cyrs_db::{DatabaseSnapshot, FileId};
use cyrs_hir::{Program, VarId, VarKind, is_name, name_text, param_text};
use cyrs_project::ProjectManifest;
use cyrs_schema::file::{DeclarationKind, declarations};
use cyrs_syntax::{SyntaxKind as K, SyntaxNode, SyntaxToken, TextRange, TextSize, lex};
use smol_str::SmolStr;

use crate::{tokens_at, tokens_in};

/// What a name stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum SymbolKind {
    /// A node label.
    Label,
    /// A relationship type.
    RelationshipType,
    /// A query parameter.
    Parameter,
    /// A variable, which only its own query can see.
    Variable,
}

/// A name in a query.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Symbol {
    /// Its text, without quotes, escapes or `$`.
    pub name: SmolStr,
    /// What it stands for.
    pub kind: SymbolKind,
    /// Where it stands.
    pub range: TextRange,
    /// Which variable it is, if it is one.
    pub var: Option<VarId>,
}

/// A range of bytes in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Location {
    /// The file.
    pub path: PathBuf,
    /// The range.
    pub range: TextRange,
}

/// A label, relationship type or parameter of the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SymbolInfo {
    /// Its name.
    pub name: SmolStr,
    /// What it is.
    pub kind: SymbolKind,
    /// Where the project's schema file declares it.
    pub declaration: Option<Location>,
    /// Its uses in open files, in order.
    pub references: Vec<Location>,
}

/// Why [`rename`] refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RenameError {
    /// There is no variable or parameter there.
    NotRenamable,
    /// The new name is not a name.
    InvalidName,
    /// Another variable in the same scope has the new name.
    NameTaken,
}

impl fmt::Display for RenameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RenameError::NotRenamable => "only variables and parameters can be renamed",
            RenameError::InvalidName => "the new name is not a valid name; quote it with backticks",
            RenameError::NameTaken => "another variable in the same scope has this name",
        })
    }
}

impl std::error::Error for RenameError {}

/// The symbol at `offset`.
#[must_use]
pub fn symbol_at(db: &DatabaseSnapshot, file: FileId, offset: TextSize) -> Option<Symbol> {
    let root = db.parse_cst(file).ok()?.syntax();
    let program = db.program(file).ok()?;
    tokens_at(&root, offset).find_map(|token| symbol(&program, &token))
}

pub(crate) fn symbol(program: &Program, token: &SyntaxToken) -> Option<Symbol> {
    let range = token.text_range();
    let (name, kind, var) = match token.kind() {
        K::PARAM | K::SUBST_PARAM => (param_text(token.text()), SymbolKind::Parameter, None),
        kind if !is_name(kind) => return None,
        _ => {
            if let Some(kind) = label_kind(program, token) {
                (name_text(token.kind(), token.text()), kind, None)
            } else {
                let found = program.ref_at(range.start()).filter(|r| r.span == range)?;
                let name = program.var(found.var).name.clone();
                (name, SymbolKind::Variable, Some(found.var))
            }
        }
    };
    Some(Symbol {
        name,
        kind,
        range,
        var,
    })
}

/// Whether a name is a label or a relationship type.
fn label_kind(program: &Program, token: &SyntaxToken) -> Option<SymbolKind> {
    let parent = token.parent()?;
    let list = match parent.kind() {
        // The first token is `:`, `IS` or `LABELED`.
        K::LABEL_EXPR | K::REL_TYPE_EXPR => (parent.first_token()? != *token).then_some(parent)?,
        K::NAME => parent.ancestors().skip(1).find(|n| !is_label_operator(n))?,
        _ => return None,
    };
    let on_edge = || {
        let subject = list.prev_sibling().and_then(|n| n.first_token());
        let subject = subject.and_then(|t| program.ref_at(t.text_range().start()));
        subject.is_some_and(|r| program.var(r.var).kind == VarKind::Edge)
    };
    match list.kind() {
        K::LABEL_EXPR if on_edge() => Some(SymbolKind::RelationshipType),
        K::LABEL_EXPR => Some(SymbolKind::Label),
        K::REL_TYPE_EXPR | K::SIMPLIFIED_PATH => Some(SymbolKind::RelationshipType),
        _ => None,
    }
}

fn is_label_operator(node: &SyntaxNode) -> bool {
    matches!(
        node.kind(),
        K::LABEL_NEGATION_EXPR
            | K::LABEL_CONJUNCTION_EXPR
            | K::LABEL_DISJUNCTION_EXPR
            | K::LABEL_PAREN_EXPR
            | K::SIMPLIFIED_ALTERNATION
            | K::SIMPLIFIED_CONCAT
            | K::SIMPLIFIED_CONJUNCTION
            | K::SIMPLIFIED_QUANTIFIED
            | K::SIMPLIFIED_DIRECTED
            | K::SIMPLIFIED_NEGATION
            | K::SIMPLIFIED_PAREN
    )
}

/// Every label, relationship type and parameter that the schema declares or an
/// open file uses, sorted by kind and name.
#[must_use]
pub fn symbols(db: &DatabaseSnapshot, project: Option<&ProjectManifest>) -> Vec<SymbolInfo> {
    let mut found: BTreeMap<_, (Option<Location>, Vec<Location>)> = BTreeMap::new();
    if let Some(schema) = db.schema() {
        let labels = schema.labels().into_iter();
        let types = schema.relationship_types().into_iter();
        let labels = labels.map(|name| (SymbolKind::Label, name));
        let types = types.map(|name| (SymbolKind::RelationshipType, name));
        found.extend(labels.chain(types).map(|key| (key, Default::default())));
    }
    for (key, location) in project.into_iter().flat_map(declared) {
        found.entry(key).or_default().0 = Some(location);
    }
    for file in db.file_ids() {
        for (symbol, location) in uses(db, file) {
            if symbol.kind != SymbolKind::Variable {
                let entry = found.entry((symbol.kind, symbol.name)).or_default();
                entry.1.push(location);
            }
        }
    }
    let info = |((kind, name), (declaration, references))| SymbolInfo {
        name,
        kind,
        declaration,
        references,
    };
    found.into_iter().map(info).collect()
}

fn uses(db: &DatabaseSnapshot, file: FileId) -> Vec<(Symbol, Location)> {
    let (Ok(parse), Ok(program), Ok(path)) =
        (db.parse_cst(file), db.program(file), db.path_of(file))
    else {
        return Vec::new();
    };
    let root = parse.syntax();
    let symbols = tokens_in(root.text_range(), &root).filter_map(|t| symbol(&program, &t));
    let located = symbols.map(|symbol| {
        let location = Location {
            path: path.to_path_buf(),
            range: symbol.range,
        };
        (symbol, location)
    });
    located.collect()
}

type Declared = ((SymbolKind, SmolStr), Location);

/// What the project's schema file declares.
fn declared(project: &ProjectManifest) -> Vec<Declared> {
    let Some(path) = &project.schema_path else {
        return Vec::new();
    };
    let path = project.manifest_dir.join(path);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let located = declarations(&text).into_iter().filter_map(|declaration| {
        let kind = match declaration.kind {
            DeclarationKind::Label => SymbolKind::Label,
            DeclarationKind::RelationshipType => SymbolKind::RelationshipType,
            DeclarationKind::Parameter => SymbolKind::Parameter,
        };
        let start = TextSize::try_from(declaration.range.start).ok()?;
        let end = TextSize::try_from(declaration.range.end).ok()?;
        let location = Location {
            path: path.clone(),
            range: TextRange::new(start, end),
        };
        Some(((kind, declaration.name), location))
    });
    located.collect()
}

/// Where the symbol at `offset` is introduced: a variable in its query, any
/// other symbol in the project's schema file.
#[must_use]
pub fn definition(
    db: &DatabaseSnapshot,
    project: Option<&ProjectManifest>,
    file: FileId,
    offset: TextSize,
) -> Option<Location> {
    let symbol = symbol_at(db, file, offset)?;
    if let Some(var) = symbol.var {
        return Some(Location {
            path: db.path_of(file).ok()?.to_path_buf(),
            range: db.program(file).ok()?.var(var).def,
        });
    }
    let key = (symbol.kind, symbol.name);
    let mut declared = declared(project?).into_iter();
    declared.find(|(k, _)| *k == key).map(|(_, at)| at)
}

/// Every use of the symbol at `offset`: of a variable in its query, of any
/// other symbol in all open files. The declaration, if asked for, comes first.
#[must_use]
pub fn references(
    db: &DatabaseSnapshot,
    project: Option<&ProjectManifest>,
    file: FileId,
    offset: TextSize,
    include_declaration: bool,
) -> Vec<Location> {
    let Some(target) = symbol_at(db, file, offset) else {
        return Vec::new();
    };
    let files: Vec<_> = match target.var {
        Some(_) => vec![file],
        None => db.file_ids().collect(),
    };
    let same = |s: &Symbol| (s.kind, s.var) == (target.kind, target.var) && s.name == target.name;
    let uses = files.into_iter().flat_map(|file| uses(db, file));
    let uses = uses.filter(|(symbol, _)| same(symbol)).map(|(_, at)| at);
    let declaration = definition(db, project, file, offset);
    let uses = uses.filter(|at| Some(at) != declaration.as_ref());
    let first = declaration.clone().filter(|_| include_declaration);
    first.into_iter().chain(uses).collect()
}

/// The edits, all in this file, that rename the variable or parameter at
/// `offset` to `new_name`.
///
/// # Errors
/// If nothing there can be renamed, or `new_name` cannot replace it.
pub fn rename(
    db: &DatabaseSnapshot,
    file: FileId,
    offset: TextSize,
    new_name: &str,
) -> Result<Vec<(TextRange, String)>, RenameError> {
    let target = symbol_at(db, file, offset)
        .filter(|s| matches!(s.kind, SymbolKind::Variable | SymbolKind::Parameter))
        .ok_or(RenameError::NotRenamable)?;
    let is_name = match &lex(new_name).tokens[..] {
        [token] => matches!(token.kind, K::IDENT | K::QUOTED_IDENT),
        _ => false,
    };
    if !is_name {
        return Err(RenameError::InvalidName);
    }
    let program = db.program(file).map_err(|_| RenameError::NotRenamable)?;
    let bare = new_name.trim_matches('`').replace("``", "`");
    let taken = target.var.is_some_and(|var| {
        program.scopes.iter().any(|scope| {
            let visible = || program.bindings_of(scope.innermost);
            visible().any(|b| b.var == var) && visible().any(|b| b.var != var && b.name == bare)
        })
    });
    if taken {
        return Err(RenameError::NameTaken);
    }
    let sigil = |range: TextRange| match db.source_of(file) {
        Ok(source) if source[range].starts_with("$$") => "$$",
        _ if target.kind == SymbolKind::Parameter => "$",
        _ => "",
    };
    let uses = uses(db, file).into_iter().map(|(symbol, _)| symbol);
    let same = uses.filter(|s| (s.kind, s.var) == (target.kind, target.var));
    let same = same.filter(|s| s.name == target.name);
    Ok(same
        .map(|s| (s.range, format!("{}{new_name}", sigil(s.range))))
        .collect())
}
