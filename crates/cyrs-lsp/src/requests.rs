//! The questions a client can ask.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use cyrs_db::FileId;
use cyrs_lang_services as services;
use cyrs_syntax::{LineIndex, TextRange};
use lsp_server::{ErrorCode, Request, Response};
use lsp_types::request::{
    CodeActionRequest, Completion, ExecuteCommand, FoldingRangeRequest, Formatting, GotoDefinition,
    HoverRequest, InlayHintRequest, PrepareRenameRequest, RangeFormatting, References, Rename,
    Request as _, SemanticTokensFullRequest, SemanticTokensRangeRequest, SignatureHelpRequest,
    WorkspaceSymbolRequest,
};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionParams, CodeActionResponse, CompletionParams,
    CompletionResponse, DocumentFormattingParams, DocumentRangeFormattingParams,
    ExecuteCommandParams, FoldingRange, FoldingRangeKind, FoldingRangeParams, GotoDefinitionParams,
    GotoDefinitionResponse, Hover, HoverContents, HoverParams, InlayHint, InlayHintKind,
    InlayHintLabel, InlayHintParams, Location, MarkupContent, MarkupKind, ParameterInformation,
    ParameterLabel, PrepareRenameResponse, Range, ReferenceParams, RenameParams, SemanticTokens,
    SemanticTokensParams, SemanticTokensRangeParams, SemanticTokensRangeResult,
    SemanticTokensResult, SignatureHelp, SignatureHelpParams, SignatureInformation,
    SymbolInformation, TextDocumentPositionParams, TextEdit, Uri, WorkspaceEdit,
    WorkspaceSymbolParams, WorkspaceSymbolResponse,
};

use crate::convert::{self, bytes, offset, path_of};
use crate::server::Server;

type Answer<T> = Result<T, (ErrorCode, String)>;

/// Answers a request. Every request gets a response: the client waits for it.
pub(crate) fn answer(server: &Server, request: Request) -> Response {
    match request.method.as_str() {
        HoverRequest::METHOD => call::<HoverRequest>(server, request, hover),
        Completion::METHOD => call::<Completion>(server, request, completion),
        SignatureHelpRequest::METHOD => {
            call::<SignatureHelpRequest>(server, request, signature_help)
        }
        GotoDefinition::METHOD => call::<GotoDefinition>(server, request, definition),
        References::METHOD => call::<References>(server, request, references),
        PrepareRenameRequest::METHOD => {
            call::<PrepareRenameRequest>(server, request, prepare_rename)
        }
        Rename::METHOD => try_call::<Rename>(server, request, rename),
        WorkspaceSymbolRequest::METHOD => call::<WorkspaceSymbolRequest>(server, request, symbols),
        CodeActionRequest::METHOD => call::<CodeActionRequest>(server, request, code_actions),
        FoldingRangeRequest::METHOD => call::<FoldingRangeRequest>(server, request, folding),
        SemanticTokensFullRequest::METHOD => {
            call::<SemanticTokensFullRequest>(server, request, all_tokens)
        }
        SemanticTokensRangeRequest::METHOD => {
            call::<SemanticTokensRangeRequest>(server, request, some_tokens)
        }
        InlayHintRequest::METHOD => call::<InlayHintRequest>(server, request, inlay_hints),
        Formatting::METHOD => call::<Formatting>(server, request, format),
        RangeFormatting::METHOD => call::<RangeFormatting>(server, request, format_range),
        ExecuteCommand::METHOD => try_call::<ExecuteCommand>(server, request, execute),
        method => {
            let message = format!("no such method: {method}");
            Response::new_err(request.id, ErrorCode::MethodNotFound as i32, message)
        }
    }
}

fn call<R: lsp_types::request::Request>(
    server: &Server,
    request: Request,
    handle: impl Fn(&Server, R::Params) -> R::Result,
) -> Response {
    try_call::<R>(server, request, |server, params| Ok(handle(server, params)))
}

fn try_call<R: lsp_types::request::Request>(
    server: &Server,
    request: Request,
    handle: impl Fn(&Server, R::Params) -> Answer<R::Result>,
) -> Response {
    let answer = serde_json::from_value(request.params)
        .map_err(|error| (ErrorCode::InvalidParams, error.to_string()))
        .and_then(|params| handle(server, params));
    match answer {
        Ok(result) => Response::new_ok(request.id, result),
        Err((code, message)) => Response::new_err(request.id, code as i32, message),
    }
}

/// A document that a request is about.
struct Document<'a> {
    server: &'a Server,
    id: FileId,
    text: std::sync::Arc<str>,
    index: LineIndex,
}

impl<'a> Document<'a> {
    /// `None` if it is not open. Most requests then have an empty answer.
    fn find(server: &'a Server, uri: &Uri) -> Option<Self> {
        let id = server.files.get(&path_of(uri))?.id;
        let text = server.db.source_of(id).ok()?;
        Some(Document {
            server,
            id,
            index: LineIndex::new(&text),
            text,
        })
    }

    fn at(
        server: &'a Server,
        at: &TextDocumentPositionParams,
    ) -> Option<(Self, cyrs_syntax::TextSize)> {
        let document = Document::find(server, &at.text_document.uri)?;
        let offset = offset(&document.index, at.position);
        Some((document, offset))
    }

    fn range(&self, range: TextRange) -> Range {
        cyrs_diag::to_lsp_range(range, &self.index)
    }

    fn whole(&self) -> TextRange {
        TextRange::up_to(cyrs_syntax::TextLen::text_len(&*self.text))
    }

    fn edit(&self, uri: Uri, edits: Vec<(TextRange, String)>) -> WorkspaceEdit {
        let edits = edits.into_iter();
        let edits = edits.map(|(range, text)| TextEdit::new(self.range(range), text));
        // The protocol's type; a `Uri` caches what it has parsed.
        #[allow(clippy::mutable_key_type)]
        let changes = HashMap::from([(uri, edits.collect())]);
        WorkspaceEdit::new(changes)
    }
}

/// Finds the places on the client's side of the wire, reading each file once.
fn locations(server: &Server, found: Vec<services::Location>) -> Vec<Option<Location>> {
    let mut files: BTreeMap<PathBuf, Option<(Uri, LineIndex)>> = BTreeMap::new();
    let open = |path: &PathBuf| {
        if let Some(file) = server.files.get(path) {
            let text = server.db.source_of(file.id).ok()?;
            return Some((file.uri.clone(), LineIndex::new(&text)));
        }
        let text = std::fs::read_to_string(path).ok()?;
        let uri = services::file_uri(path).parse().ok()?;
        Some((uri, LineIndex::new(&text)))
    };
    let mut locate = |found: services::Location| {
        let file = files.entry(found.path).or_insert_with_key(open);
        let (uri, index) = file.as_ref()?;
        let range = cyrs_diag::to_lsp_range(found.range, index);
        Some(Location::new(uri.clone(), range))
    };
    found.into_iter().map(&mut locate).collect()
}

fn hover(server: &Server, params: HoverParams) -> Option<Hover> {
    let at = params.text_document_position_params;
    Document::at(server, &at).and_then(|(document, offset)| {
        let hover = services::hover(&server.db, document.id, offset);
        (!hover.markdown.is_empty()).then(|| Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: hover.markdown,
            }),
            range: Some(document.range(hover.range)),
        })
    })
}

fn completion(server: &Server, params: CompletionParams) -> Option<CompletionResponse> {
    let at = params.text_document_position;
    Document::at(server, &at).map(|(document, offset)| {
        let items = services::complete(&server.db, document.id, offset).into_iter();
        CompletionResponse::Array(items.map(convert::completion).collect())
    })
}

fn signature_help(server: &Server, params: SignatureHelpParams) -> Option<SignatureHelp> {
    let at = params.text_document_position_params;
    Document::at(server, &at).and_then(|(document, offset)| {
        let help = services::signature_help(&server.db, document.id, offset)?;
        // Every argument past the last belongs to a parameter that repeats.
        let last = help.signature.params.len().saturating_sub(1);
        let active = u32::try_from(help.active.min(last)).ok();
        let label = help.signature.to_string();
        let parameter = |param: String| ParameterInformation {
            label: ParameterLabel::Simple(param),
            documentation: None,
        };
        Some(SignatureHelp {
            signatures: vec![SignatureInformation {
                label,
                documentation: None,
                parameters: Some(help.signature.params.into_iter().map(parameter).collect()),
                active_parameter: active,
            }],
            active_signature: Some(0),
            active_parameter: active,
        })
    })
}

fn definition(server: &Server, params: GotoDefinitionParams) -> Option<GotoDefinitionResponse> {
    let at = params.text_document_position_params;
    let found = Document::at(server, &at).and_then(|(document, offset)| {
        services::definition(&server.db, server.project.as_ref(), document.id, offset)
    });
    let found = locations(server, found.into_iter().collect());
    found
        .into_iter()
        .flatten()
        .next()
        .map(GotoDefinitionResponse::Scalar)
}

fn references(server: &Server, params: ReferenceParams) -> Option<Vec<Location>> {
    let at = params.text_document_position;
    let found = Document::at(server, &at).map_or_else(Vec::new, |(document, offset)| {
        let (db, project) = (&server.db, server.project.as_ref());
        let declaration = params.context.include_declaration;
        services::references(db, project, document.id, offset, declaration)
    });
    let found: Vec<_> = locations(server, found).into_iter().flatten().collect();
    Some(found).filter(|found| !found.is_empty())
}

fn prepare_rename(
    server: &Server,
    at: TextDocumentPositionParams,
) -> Option<PrepareRenameResponse> {
    Document::at(server, &at).and_then(|(document, offset)| {
        let symbol = services::symbol_at(&server.db, document.id, offset)?;
        let can = matches!(
            symbol.kind,
            services::SymbolKind::Variable | services::SymbolKind::Parameter
        );
        can.then(|| PrepareRenameResponse::RangeWithPlaceholder {
            range: document.range(symbol.range),
            placeholder: symbol.name.to_string(),
        })
    })
}

fn rename(server: &Server, params: RenameParams) -> Answer<Option<WorkspaceEdit>> {
    let at = params.text_document_position;
    let Some((document, offset)) = Document::at(server, &at) else {
        return Ok(None);
    };
    let edits = services::rename(&server.db, document.id, offset, &params.new_name)
        .map_err(|error| (ErrorCode::InvalidParams, error.to_string()))?;
    Ok(Some(document.edit(at.text_document.uri, edits)))
}

#[allow(clippy::unnecessary_wraps)] // The protocol's type.
fn symbols(server: &Server, params: WorkspaceSymbolParams) -> Option<WorkspaceSymbolResponse> {
    let query = params.query.to_lowercase();
    let mut found = services::symbols(&server.db, server.project.as_ref());
    found.retain(|symbol| symbol.name.to_lowercase().contains(&query));
    let place = |symbol: &services::SymbolInfo| {
        let declaration = symbol.declaration.clone();
        declaration.or_else(|| symbol.references.first().cloned())
    };
    let (found, places): (Vec<_>, Vec<_>) = found
        .into_iter()
        .filter_map(|symbol| place(&symbol).map(|place| (symbol, place)))
        .unzip();
    let located = found.into_iter().zip(locations(server, places));
    let information = |(symbol, location): (services::SymbolInfo, Option<Location>)| {
        #[allow(deprecated)] // A field without a default.
        let information = SymbolInformation {
            name: symbol.name.to_string(),
            kind: convert::symbol_kind(symbol.kind),
            tags: None,
            deprecated: None,
            location: location?,
            container_name: None,
        };
        Some(information)
    };
    Some(WorkspaceSymbolResponse::Flat(
        located.filter_map(information).collect(),
    ))
}

fn code_actions(server: &Server, params: CodeActionParams) -> Option<CodeActionResponse> {
    let uri = params.text_document.uri;
    let document = Document::find(server, &uri)?;
    let requested = bytes(&document.index, params.range);
    let found = services::diagnostics(
        &server.db,
        document.id,
        server.project.as_ref(),
        server.options.lints,
    );
    let mut actions = Vec::new();
    for diagnostic in found.unwrap_or_default() {
        if requested.intersect(diagnostic.primary.range).is_none() {
            continue;
        }
        for fix in &diagnostic.fixes {
            let edits = fix
                .edits
                .iter()
                .map(|e| (e.range, e.replacement.to_string()));
            let action = CodeAction {
                title: format!("{}: {}", diagnostic.code, fix.title),
                kind: Some(CodeActionKind::QUICKFIX),
                edit: Some(document.edit(uri.clone(), edits.collect())),
                ..CodeAction::default()
            };
            actions.push(action.into());
        }
    }
    Some(actions)
}

fn folding(server: &Server, params: FoldingRangeParams) -> Option<Vec<FoldingRange>> {
    Document::find(server, &params.text_document.uri).map(|document| {
        let mut folds: BTreeMap<(u32, u32), Option<FoldingRangeKind>> = BTreeMap::new();
        for (range, is_comment) in services::folding_ranges(&server.db, document.id) {
            let range = document.range(range);
            if range.start.line < range.end.line {
                let kind = is_comment.then_some(FoldingRangeKind::Comment);
                folds
                    .entry((range.start.line, range.end.line))
                    .or_insert(kind);
            }
        }
        let fold = |((start_line, end_line), kind)| FoldingRange {
            start_line,
            end_line,
            kind,
            ..FoldingRange::default()
        };
        folds.into_iter().map(fold).collect()
    })
}

fn tokens(document: &Document<'_>, range: TextRange) -> SemanticTokens {
    let tokens = services::highlight(&document.server.db, document.id, range);
    SemanticTokens {
        result_id: None,
        data: convert::semantic_tokens(&document.text, &document.index, tokens),
    }
}

fn all_tokens(server: &Server, params: SemanticTokensParams) -> Option<SemanticTokensResult> {
    let document = Document::find(server, &params.text_document.uri);
    document.map(|document| tokens(&document, document.whole()).into())
}

fn some_tokens(
    server: &Server,
    params: SemanticTokensRangeParams,
) -> Option<SemanticTokensRangeResult> {
    let document = Document::find(server, &params.text_document.uri);
    document.map(|document| tokens(&document, bytes(&document.index, params.range)).into())
}

fn inlay_hints(server: &Server, params: InlayHintParams) -> Option<Vec<InlayHint>> {
    Document::find(server, &params.text_document.uri).map(|document| {
        let range = bytes(&document.index, params.range);
        let hints = services::type_hints(&server.db, document.id, range).into_iter();
        let hint = |(at, ty): (_, String)| InlayHint {
            position: document.range(TextRange::empty(at)).start,
            label: InlayHintLabel::String(format!(": {ty}")),
            kind: Some(InlayHintKind::TYPE),
            text_edits: None,
            tooltip: None,
            padding_left: None,
            padding_right: None,
            data: None,
        };
        hints.map(hint).collect()
    })
}

fn format(server: &Server, params: DocumentFormattingParams) -> Option<Vec<TextEdit>> {
    Document::find(server, &params.text_document.uri).map(|document| {
        let formatted = cyrs_fmt::format(&document.text);
        let edit = || TextEdit::new(document.range(document.whole()), formatted.clone());
        (formatted != *document.text)
            .then(edit)
            .into_iter()
            .collect()
    })
}

/// Formats the document if the range is all of it, else nothing.
fn format_range(server: &Server, params: DocumentRangeFormattingParams) -> Option<Vec<TextEdit>> {
    let uri = &params.text_document.uri;
    let document = Document::find(server, uri)?;
    if bytes(&document.index, params.range) != document.whole() {
        return Some(Vec::new());
    }
    format(
        server,
        DocumentFormattingParams {
            text_document: params.text_document,
            options: params.options,
            work_done_progress_params: params.work_done_progress_params,
        },
    )
}

fn execute(server: &Server, params: ExecuteCommandParams) -> Answer<Option<serde_json::Value>> {
    let invalid = |message: String| (ErrorCode::InvalidParams, message);
    let uri = params
        .arguments
        .first()
        .and_then(|argument| argument.get("uri")?.as_str());
    let uri = uri.ok_or_else(|| invalid("expected the arguments `[{\"uri\": …}]`".into()))?;
    let document = uri
        .parse()
        .ok()
        .and_then(|uri| Document::find(server, &uri));
    let id = document
        .ok_or_else(|| invalid(format!("{uri} is not open")))?
        .id;
    let failed = |error: &dyn std::fmt::Display| (ErrorCode::RequestFailed, error.to_string());
    let text = match params.command.as_str() {
        "cypher.explainPlan" => {
            let plan = server.db.plan_of(id).map_err(|e| failed(&e))?;
            plan.map_err(|e| failed(&e))?.to_string()
        }
        "cypher.lowerToHir" => {
            let program = server.db.program(id).map_err(|e| failed(&e))?;
            format!("{:#?}", program.items)
        }
        other => {
            return Err((
                ErrorCode::MethodNotFound,
                format!("no such command: {other}"),
            ));
        }
    };
    Ok(Some(text.into()))
}
