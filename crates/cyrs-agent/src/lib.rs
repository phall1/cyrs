//! `cyrs-agent`: the front end as a JSON protocol (spec 0001 §15).
//!
//! A [`Session`] answers one request at a time. The `cypher-agent` program
//! runs one over standard input and output, a line for each request and each
//! response; the C, Python and WebAssembly bindings call the same function.
//! It reads and writes no files, starts no processes and uses no network.
//!
//! | `op`           | Request                             | Response                                             |
//! |----------------|-------------------------------------|------------------------------------------------------|
//! | `parse`        | `text`, `dialect`                   | `cst_string`, `syntax_errors`                        |
//! | `check`        | `text`, `dialect`, `lints`          | `diagnostics`                                        |
//! | `complete`     | `text`, `dialect`, `offset`         | `items`: `label`, `kind`, `detail`                   |
//! | `hover`        | `text`, `dialect`, `offset`         | `markdown`, `range`                                  |
//! | `format`       | `text`                              | `formatted`                                          |
//! | `rewrite`      | `text`, `dialect`, `fix_ids`        | `applied_edits`, `resulting_text`, `unknown_fix_ids` |
//! | `plan`         | `text`, `dialect`                   | `plan_json`                                          |
//! | `explain`      | `text`, `dialect`                   | `markdown`                                           |
//! | `schema_set`   | `schema_json` or `schema_toml`      | `ok`                                                 |
//! | `schema_clear` |                                     | `ok`                                                 |
//! | `shutdown`     |                                     |                                                      |
//!
//! `dialect` is `gql_aligned` (the default) or `open_cypher_v9`. Offsets and
//! ranges count bytes of UTF-8. `schema_json` is a [`JsonSchema`],
//! `schema_toml` the text of a schema file. A request that fails is answered
//! by `{"op": "error", "message": …}`.
//!
//! Every response has a `proto_version`. A request may have one too, and is
//! refused if it is not [`PROTO_VERSION`]. The version changes when something
//! is removed or gets another meaning, not when something is added.

#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::Arc;

use cyrs_db::{Database, DialectMode, FileId, UnknownFileId};
use cyrs_lang_services as services;
use cyrs_schema::{JsonSchema, SchemaProvider};
use cyrs_syntax::{TextRange, TextSize};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The version of the protocol.
pub const PROTO_VERSION: u32 = 2;

#[derive(Deserialize)]
struct Envelope {
    proto_version: Option<u32>,
    #[serde(flatten)]
    request: Request,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Parse(Source),
    Check {
        #[serde(flatten)]
        source: Source,
        #[serde(default)]
        lints: bool,
    },
    Complete {
        #[serde(flatten)]
        source: Source,
        offset: u32,
    },
    Hover {
        #[serde(flatten)]
        source: Source,
        offset: u32,
    },
    Format {
        text: String,
    },
    Rewrite {
        #[serde(flatten)]
        source: Source,
        #[serde(default)]
        fix_ids: Vec<String>,
    },
    Plan(Source),
    Explain(Source),
    SchemaSet {
        schema_json: Option<Value>,
        schema_toml: Option<String>,
    },
    SchemaClear,
    Shutdown,
}

#[derive(Deserialize)]
struct Source {
    text: String,
    #[serde(default)]
    dialect: Dialect,
}

#[derive(Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Dialect {
    #[default]
    GqlAligned,
    OpenCypherV9,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Response {
    Parse {
        cst_string: String,
        syntax_errors: Vec<String>,
    },
    Check {
        diagnostics: Vec<Value>,
    },
    Complete {
        items: Vec<Item>,
    },
    Hover {
        markdown: String,
        range: [u32; 2],
    },
    Format {
        formatted: String,
    },
    Rewrite {
        applied_edits: Vec<Edit>,
        resulting_text: String,
        unknown_fix_ids: Vec<String>,
    },
    Plan {
        plan_json: Value,
    },
    Explain {
        markdown: String,
    },
    SchemaSet {
        ok: bool,
    },
    SchemaClear {
        ok: bool,
    },
    Shutdown,
    Error {
        message: String,
    },
}

#[derive(Serialize)]
struct Item {
    label: String,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

#[derive(Serialize)]
struct Edit {
    fix_id: String,
    range: [u32; 2],
    replacement: String,
}

#[derive(Serialize)]
struct Reply {
    proto_version: u32,
    #[serde(flatten)]
    response: Response,
}

/// Why a request got no better answer.
struct Failure(String);

impl<E: ToString> From<E> for Failure {
    fn from(error: E) -> Self {
        Failure(error.to_string())
    }
}

/// A conversation: a schema, once set, applies to the requests after it.
#[derive(Debug, Default)]
pub struct Session {
    db: Database,
    /// One file per dialect, whose text each request replaces, so that a long
    /// session does not grow (spec 0001 §11.6).
    files: [Option<FileId>; 2],
    shut_down: bool,
}

impl Session {
    /// A session without a schema.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a `shutdown` request has been answered.
    #[must_use]
    pub fn is_shut_down(&self) -> bool {
        self.shut_down
    }

    /// Answers one request.
    #[must_use]
    pub fn respond(&mut self, request: &str) -> String {
        let reply = Reply {
            proto_version: PROTO_VERSION,
            response: self
                .answer(request)
                .unwrap_or_else(|Failure(message)| Response::Error { message }),
        };
        serde_json::to_string(&reply).expect("a response has only string keys")
    }

    fn answer(&mut self, request: &str) -> Result<Response, Failure> {
        let envelope: Envelope = serde_json::from_str(request)?;
        if let Some(version) = envelope.proto_version.filter(|v| *v != PROTO_VERSION) {
            return Err(format!(
                "the request is for version {version} of the protocol, this is version {PROTO_VERSION}"
            )
            .into());
        }
        Ok(match envelope.request {
            Request::Parse(source) => {
                let id = self.open(source)?;
                let parse = self.db.parse_cst(id)?;
                Response::Parse {
                    cst_string: format!("{:#?}", parse.syntax()),
                    syntax_errors: parse.errors().iter().map(|e| e.message.clone()).collect(),
                }
            }
            Request::Check { source, lints } => {
                let id = self.open(source)?;
                let found = services::diagnostics(&self.db, id, None, lints)?;
                Response::Check {
                    diagnostics: found.iter().map(cyrs_diag::json::to_json).collect(),
                }
            }
            Request::Complete { source, offset } => {
                let id = self.open(source)?;
                let items = services::complete(&self.db, id, TextSize::from(offset)).into_iter();
                let item = |item: services::CompletionItem| Item {
                    label: item.label.into(),
                    kind: item.kind.as_str(),
                    detail: item.detail.map(String::from),
                };
                Response::Complete {
                    items: items.map(item).collect(),
                }
            }
            Request::Hover { source, offset } => {
                let id = self.open(source)?;
                let hover = services::hover(&self.db, id, TextSize::from(offset));
                Response::Hover {
                    markdown: hover.markdown,
                    range: bytes(hover.range),
                }
            }
            Request::Format { text } => {
                let options = cyrs_fmt::FormatOptions::default();
                Response::Format {
                    formatted: cyrs_fmt::format_with(&text, &options)?,
                }
            }
            Request::Rewrite { source, fix_ids } => {
                let id = self.open(source)?;
                let rewritten = services::rewrite(&self.db, id, &fix_ids);
                let edit = |edit: services::RewriteEdit| Edit {
                    fix_id: edit.fix_id,
                    range: bytes(edit.range),
                    replacement: edit.replacement,
                };
                Response::Rewrite {
                    applied_edits: rewritten.applied_edits.into_iter().map(edit).collect(),
                    resulting_text: rewritten.resulting_text,
                    unknown_fix_ids: rewritten.unknown_fix_ids,
                }
            }
            Request::Plan(source) => {
                let id = self.open(source)?;
                Response::Plan {
                    plan_json: serde_json::to_value(&*self.db.plan_of(id)??)?,
                }
            }
            Request::Explain(source) => {
                let id = self.open(source)?;
                Response::Explain {
                    markdown: self.db.plan_of(id)??.to_string(),
                }
            }
            Request::SchemaSet {
                schema_json,
                schema_toml,
            } => {
                let schema = schema(schema_json, schema_toml.as_deref())?;
                self.db.set_schema(Some(schema));
                Response::SchemaSet { ok: true }
            }
            Request::SchemaClear => {
                self.db.set_schema(None);
                Response::SchemaClear { ok: true }
            }
            Request::Shutdown => {
                self.shut_down = true;
                Response::Shutdown
            }
        })
    }

    fn open(&mut self, Source { text, dialect }: Source) -> Result<FileId, UnknownFileId> {
        let file = &mut self.files[dialect as usize];
        if let Some(id) = *file {
            self.db.update_file(id, text)?;
            return Ok(id);
        }
        let mode = match dialect {
            Dialect::GqlAligned => DialectMode::GqlAligned,
            Dialect::OpenCypherV9 => DialectMode::OpenCypherV9,
        };
        Ok(*file.insert(self.db.open_file(Path::new("_"), text, mode)))
    }
}

fn schema(json: Option<Value>, toml: Option<&str>) -> Result<Arc<dyn SchemaProvider>, String> {
    match (json, toml) {
        (Some(json), None) => match serde_json::from_value::<JsonSchema>(json) {
            Ok(schema) => Ok(Arc::new(schema)),
            Err(error) => Err(format!("invalid schema_json: {error}")),
        },
        (None, Some(toml)) => match cyrs_schema::file::load_from_toml_str(toml) {
            Ok(schema) => Ok(Arc::new(schema)),
            Err(error) => Err(format!("invalid schema_toml: {error}")),
        },
        _ => Err("expected either schema_json or schema_toml".to_owned()),
    }
}

fn bytes(range: TextRange) -> [u32; 2] {
    [range.start().into(), range.end().into()]
}
