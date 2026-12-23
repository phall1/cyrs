//! Signatures of functions and procedures.

use cyrs_db::{DatabaseSnapshot, FileId};
use cyrs_hir::{is_name, name_text};
use cyrs_schema::builtins::{Builtin, builtin};
use cyrs_schema::{ParamDecl, SchemaProvider};
use cyrs_syntax::{SyntaxKind as K, SyntaxToken, TextSize};
use smol_str::SmolStr;

use crate::{previous, tokens_at};

/// How to call a function or a procedure.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Signature {
    /// Its name.
    pub name: SmolStr,
    /// Its parameters: `name: Type`, with `?` after an optional one's name and
    /// `...` before one that repeats.
    pub params: Vec<String>,
    /// What it returns or yields, if that is known.
    pub result: Option<String>,
}

impl std::fmt::Display for Signature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}({})", self.name, self.params.join(", "))?;
        match &self.result {
            Some(result) => write!(f, " :: {result}"),
            None => Ok(()),
        }
    }
}

/// The call around a cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SignatureHelp {
    /// What is called.
    pub signature: Signature,
    /// Which argument the cursor is in, counted from 0.
    pub active: usize,
}

impl Signature {
    pub(crate) fn of_builtin(builtin: &Builtin) -> Self {
        let params: Vec<_> = builtin.params().collect();
        let last = params.len().wrapping_sub(1);
        let render = |(i, (name, kinds, required)): (usize, &(&str, _, bool))| {
            let repeats = builtin.is_variadic() && i == last;
            let before = if repeats { "..." } else { "" };
            let after = if *required || repeats { "" } else { "?" };
            format!("{before}{name}{after}: {kinds}")
        };
        Signature {
            name: builtin.name.into(),
            params: params.iter().enumerate().map(render).collect(),
            result: None,
        }
    }

    fn of_declared(name: SmolStr, params: &[ParamDecl], variadic: Option<&ParamDecl>) -> Self {
        let one = |p: &ParamDecl| {
            let optional = if p.default.is_some() { "?" } else { "" };
            format!("{}{optional}: {}", p.name, p.ty)
        };
        let rest = variadic.map(|p| format!("...{}: {}", p.name, p.ty));
        Signature {
            name,
            params: params.iter().map(one).chain(rest).collect(),
            result: None,
        }
    }

    /// The function called `name`, built in or from the schema.
    pub(crate) fn of_function(schema: Option<&dyn SchemaProvider>, name: &str) -> Option<Self> {
        if let Some(builtin) = builtin(name) {
            return Some(Signature::of_builtin(builtin));
        }
        let f = schema?.function(name)?;
        let result = Some(f.return_ty.to_string());
        let signature = Signature::of_declared(f.name, &f.params, f.variadic.as_ref());
        Some(Signature {
            result,
            ..signature
        })
    }

    pub(crate) fn of_procedure(schema: Option<&dyn SchemaProvider>, name: &str) -> Option<Self> {
        let p = schema?.procedure(name)?;
        let columns: Vec<_> = p
            .yields
            .iter()
            .map(|y| format!("{}: {}", y.name, y.ty))
            .collect();
        let signature = Signature::of_declared(p.name, &p.params, None);
        Some(Signature {
            result: Some(format!("({})", columns.join(", "))),
            ..signature
        })
    }
}

/// The function or procedure whose argument list the cursor is in. Works on
/// tokens because the call is usually unfinished.
#[must_use]
pub fn signature_help(
    db: &DatabaseSnapshot,
    file: FileId,
    offset: TextSize,
) -> Option<SignatureHelp> {
    let root = db.parse_cst(file).ok()?.syntax();
    let before = tokens_at(&root, offset).find(|t| t.text_range().start() < offset)?;
    let mut depth = 0_u32;
    let mut active = 0;
    let mut tokens = std::iter::successors(Some(before), previous);
    let paren = tokens.find(|token| {
        // A closing bracket that ends after the cursor is not behind it.
        match token.kind() {
            K::R_PAREN | K::R_BRACK | K::R_BRACE if token.text_range().end() <= offset => {
                depth += 1;
            }
            K::L_PAREN | K::L_BRACK | K::L_BRACE if depth > 0 => depth -= 1,
            K::L_PAREN | K::L_BRACK | K::L_BRACE => return true,
            K::COMMA if depth == 0 => active += 1,
            _ => {}
        }
        false
    })?;
    let (name, is_procedure) = callee(&paren).filter(|_| paren.kind() == K::L_PAREN)?;
    let schema = db.schema();
    let of = if is_procedure {
        Signature::of_procedure
    } else {
        Signature::of_function
    };
    let signature = of(schema.as_deref(), &name)?;
    Some(SignatureHelp { signature, active })
}

/// The dotted name before a parenthesis, and whether it follows `CALL`.
fn callee(paren: &SyntaxToken) -> Option<(String, bool)> {
    let mut last = previous(paren).filter(|t| is_name(t.kind()))?;
    let mut parts = vec![name_text(last.kind(), last.text())];
    while let Some(dot) = previous(&last).filter(|t| t.kind() == K::DOT) {
        last = previous(&dot).filter(|t| is_name(t.kind()))?;
        parts.push(name_text(last.kind(), last.text()));
    }
    parts.reverse();
    let after_call = previous(&last).is_some_and(|t| t.kind() == K::CALL_KW);
    Some((parts.join("."), after_call))
}
