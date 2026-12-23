//! A SCIP index of a project, for code search (spec 0001 §14).
//!
//! Labels, relationship types and parameters are global symbols, named
//! `cypher-frontend cyrs-project <project> <version> label/Person#` with
//! `relType/…#` and `param/….` for the others. A schema file defines them; one
//! that nothing defines is described where it is first used. Variables are
//! local to their document.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use cyrs_lang_services::{SymbolKind, file_uri, symbols};
use cyrs_syntax::{LineIndex, TextRange};
use protobuf::{Enum, Message, MessageField};
use scip::symbol::format_symbol;
use scip::types::descriptor::Suffix;
use scip::types::symbol_information::Kind;
use scip::types::{
    Descriptor, Document, Index, Metadata, Occurrence, Package, PositionEncoding, Symbol,
    SymbolInformation, SymbolRole, TextEncoding, ToolInfo,
};

use crate::Queries;

/// Code hosts match these across indexes, so they must never change.
const SCHEME: &str = "cypher-frontend";
const PACKAGE_MANAGER: &str = "cyrs-project";

pub(crate) fn encode(index: &Index) -> Result<Vec<u8>> {
    index.write_to_bytes().context("encoding the index")
}

pub(crate) fn index(queries: &Queries) -> Result<Index> {
    let project = queries.project.as_ref().context("not in a project")?;
    let mut documents: BTreeMap<PathBuf, Builder> = BTreeMap::new();
    let mut open = |path: &Path, source: &str, language: &str| {
        let relative = path.strip_prefix(&project.manifest_dir).unwrap_or(path);
        let document = Document {
            language: language.to_owned(),
            // With `/` on every platform.
            relative_path: relative
                .iter()
                .map(|part| part.to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
            position_encoding: PositionEncoding::UTF8CodeUnitOffsetFromLineStart.into(),
            ..Document::default()
        };
        let lines = LineIndex::new(source);
        documents.insert(path.to_owned(), Builder { document, lines });
    };
    for file in &queries.files {
        open(&file.path, &file.source, "Cypher");
    }
    if let Some(path) = &project.schema_path {
        let path = project.manifest_dir.join(path);
        open(&path, &crate::read(&path)?, "TOML");
    }

    for info in symbols(&queries.db, Some(project)) {
        let (namespace, suffix, kind) = match info.kind {
            SymbolKind::Label => ("label", Suffix::Type, Kind::Class),
            SymbolKind::RelationshipType => ("relType", Suffix::Type, Kind::Interface),
            SymbolKind::Parameter => ("param", Suffix::Term, Kind::Parameter),
            _ => continue,
        };
        let descriptor = |name: &str, suffix: Suffix| Descriptor {
            name: name.to_owned(),
            suffix: suffix.into(),
            ..Descriptor::default()
        };
        let symbol = format_symbol(Symbol {
            scheme: SCHEME.to_owned(),
            package: MessageField::some(Package {
                manager: PACKAGE_MANAGER.to_owned(),
                name: project.name.replace(' ', "  "),
                version: project
                    .version
                    .as_deref()
                    .unwrap_or("HEAD")
                    .replace(' ', "  "),
                ..Package::default()
            }),
            descriptors: vec![
                descriptor(namespace, Suffix::Namespace),
                descriptor(&info.name, suffix),
            ],
            ..Symbol::default()
        });
        let home = info.declaration.iter().chain(&info.references).next();
        if let Some(home) = home.and_then(|home| documents.get_mut(&home.path)) {
            home.describe(&symbol, &info.name, kind);
        }
        let declared = info
            .declaration
            .iter()
            .map(|at| (at, SymbolRole::Definition));
        let used = info
            .references
            .iter()
            .map(|at| (at, SymbolRole::ReadAccess));
        for (at, role) in declared.chain(used) {
            if let Some(document) = documents.get_mut(&at.path) {
                document.occurrence(&symbol, at.range, role);
            }
        }
    }

    for file in &queries.files {
        let program = queries.db.program(file.id)?;
        let Some(document) = documents.get_mut(&file.path) else {
            continue;
        };
        for reference in &program.refs {
            let var = program.var(reference.var);
            if var.name.is_empty() {
                continue;
            }
            let symbol = format!("local {}", u32::from(var.def.start()));
            if reference.span == var.def {
                document.describe(&symbol, &var.name, Kind::Variable);
            }
            let role = if reference.is_def {
                SymbolRole::Definition
            } else {
                SymbolRole::ReadAccess
            };
            document.occurrence(&symbol, reference.span, role);
        }
    }

    let documents = documents.into_values().map(Builder::finish);
    Ok(Index {
        metadata: MessageField::some(Metadata {
            tool_info: MessageField::some(ToolInfo {
                name: env!("CARGO_PKG_NAME").to_owned(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                ..ToolInfo::default()
            }),
            project_root: file_uri(&project.manifest_dir),
            text_document_encoding: TextEncoding::UTF8.into(),
            ..Metadata::default()
        }),
        documents: documents
            .filter(|document| !document.occurrences.is_empty())
            .collect(),
        ..Index::default()
    })
}

struct Builder {
    document: Document,
    lines: LineIndex,
}

impl Builder {
    fn describe(&mut self, symbol: &str, name: &str, kind: Kind) {
        self.document.symbols.push(SymbolInformation {
            symbol: symbol.to_owned(),
            display_name: name.to_owned(),
            kind: kind.into(),
            ..SymbolInformation::default()
        });
    }

    fn occurrence(&mut self, symbol: &str, range: TextRange, role: SymbolRole) {
        let [start, end] = [range.start(), range.end()].map(|at| self.lines.line_col(at));
        let number = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
        let mut range = vec![number(start.line), number(start.col)];
        if end.line != start.line {
            range.push(number(end.line));
        }
        range.push(number(end.col));
        self.document.occurrences.push(Occurrence {
            range,
            symbol: symbol.to_owned(),
            symbol_roles: role.value(),
            ..Occurrence::default()
        });
    }

    fn finish(mut self) -> Document {
        self.document
            .occurrences
            .sort_by(|a, b| a.range.cmp(&b.range));
        self.document
    }
}
