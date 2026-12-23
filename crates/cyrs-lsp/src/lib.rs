//! `cyrs-lsp`: the Cypher and GQL language server (spec 0001 §14).
//!
//! [`Server`] is the whole server without a transport: messages in, messages
//! out. [`serve`] runs it over a [`Connection`]; the `web-lsp` feature runs it
//! in a browser's worker. What it knows about queries comes from
//! `cyrs-lang-services`; this crate keeps track of files and translates.
//!
//! It checks a file whenever its text changes, and finds the project
//! (`cypher-project.toml`) a file belongs to: its schema, its dialects, and
//! its other files, so that labels, types and parameters can be followed
//! across them.

#![forbid(unsafe_code)]

mod convert;
mod options;
mod requests;
mod server;
#[cfg(feature = "web-lsp")]
pub mod web;

pub use server::Server;

use anyhow::{Result, ensure};
use lsp_server::{Connection, Message};
use lsp_types::{
    CodeActionProviderCapability, CompletionOptions, ExecuteCommandOptions,
    FoldingRangeProviderCapability, HoverProviderCapability, OneOf, RenameOptions,
    SemanticTokensFullOptions, SemanticTokensLegend, SemanticTokensOptions, ServerCapabilities,
    SignatureHelpOptions, TextDocumentSyncCapability, TextDocumentSyncKind,
    WorkDoneProgressOptions, WorkspaceFoldersServerCapabilities, WorkspaceServerCapabilities,
};

/// What the server tells the client it can do.
#[must_use]
pub fn server_capabilities() -> ServerCapabilities {
    let characters = |all: &[&str]| Some(all.iter().map(ToString::to_string).collect());
    let token_types = convert::TOKEN_TYPES.map(|(_, name)| name).to_vec();
    let tokens = SemanticTokensOptions {
        legend: SemanticTokensLegend {
            token_types,
            token_modifiers: Vec::new(),
        },
        range: Some(true),
        full: Some(SemanticTokensFullOptions::Bool(true)),
        ..SemanticTokensOptions::default()
    };
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: characters(&[":", ".", "$"]),
            ..CompletionOptions::default()
        }),
        signature_help_provider: Some(SignatureHelpOptions {
            trigger_characters: characters(&["(", ","]),
            ..SignatureHelpOptions::default()
        }),
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        rename_provider: Some(OneOf::Right(RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: WorkDoneProgressOptions::default(),
        })),
        workspace_symbol_provider: Some(OneOf::Left(true)),
        code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
        document_formatting_provider: Some(OneOf::Left(true)),
        document_range_formatting_provider: Some(OneOf::Left(true)),
        folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
        semantic_tokens_provider: Some(tokens.into()),
        inlay_hint_provider: Some(OneOf::Left(true)),
        execute_command_provider: Some(ExecuteCommandOptions {
            commands: vec!["cypher.explainPlan".into(), "cypher.lowerToHir".into()],
            ..ExecuteCommandOptions::default()
        }),
        workspace: Some(WorkspaceServerCapabilities {
            workspace_folders: Some(WorkspaceFoldersServerCapabilities {
                supported: Some(true),
                change_notifications: Some(OneOf::Left(true)),
            }),
            file_operations: None,
        }),
        ..ServerCapabilities::default()
    }
}

/// Serves one client, from `initialize` until it sends `exit` or hangs up.
///
/// # Errors
/// If `initialize` goes wrong, the connection breaks, or the client exits
/// without asking the server to shut down.
pub fn serve(connection: &Connection) -> Result<()> {
    let capabilities = serde_json::to_value(server_capabilities())?;
    let params = connection.initialize(capabilities)?;
    let mut server = Server::new(serde_json::from_value(params)?);
    loop {
        let message = match server.wait() {
            None => connection.receiver.recv().ok(),
            Some(wait) => match connection.receiver.recv_timeout(wait) {
                Err(error) if error.is_timeout() => {
                    send(connection, server.timed_out())?;
                    continue;
                }
                received => received.ok(),
            },
        };
        match message {
            None => return Ok(()),
            Some(Message::Notification(exit)) if exit.method == "exit" => {
                ensure!(server.is_shut_down(), "`exit` without `shutdown`");
                return Ok(());
            }
            Some(message) => send(connection, server.handle(message))?,
        }
    }
}

fn send(connection: &Connection, messages: Vec<Message>) -> Result<()> {
    for message in messages {
        connection.sender.send(message)?;
    }
    Ok(())
}
