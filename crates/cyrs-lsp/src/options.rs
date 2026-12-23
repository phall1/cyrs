//! What a client can set in `initializationOptions`.

use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use cyrs_db::DialectMode;
use cyrs_schema::{JsonSchema, SchemaProvider};
use serde::Deserialize;

/// Every key is optional. An object that does not parse is ignored, with a
/// warning in the log: a bad setting should not cost someone their editor.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Options {
    /// Where the schema comes from. It takes precedence over the project's.
    schema_source: SchemaSource,
    /// JSON file, for `file`.
    schema_path: Option<String>,
    /// Program and arguments that print JSON, for `command`. Split at blanks,
    /// not run by a shell.
    schema_command: Option<String>,
    /// Dialect of files outside a project.
    dialect: Dialect,
    /// How long to collect file system events before acting on them.
    watched_files_debounce_ms: Option<u64>,
    /// Whether to report lints.
    pub(crate) lints: bool,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SchemaSource {
    #[default]
    None,
    File,
    Command,
}

#[derive(Debug, Default, Clone, Copy, Deserialize)]
enum Dialect {
    #[default]
    GqlAligned,
    OpenCypherV9,
}

impl Options {
    pub(crate) fn parse(value: Option<serde_json::Value>) -> Self {
        let parsed = value.map(serde_json::from_value).transpose();
        parsed
            .inspect_err(|error| tracing::warn!("ignoring initializationOptions: {error}"))
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub(crate) fn dialect(&self) -> DialectMode {
        match self.dialect {
            Dialect::GqlAligned => DialectMode::GqlAligned,
            Dialect::OpenCypherV9 => DialectMode::OpenCypherV9,
        }
    }

    pub(crate) fn debounce(&self) -> Duration {
        Duration::from_millis(self.watched_files_debounce_ms.unwrap_or(250).min(5_000))
    }

    pub(crate) fn schema(&self) -> Option<Arc<dyn SchemaProvider>> {
        self.load_schema()
            .inspect_err(|error| tracing::warn!("no schema: {error:#}"))
            .ok()
            .flatten()
    }

    fn load_schema(&self) -> Result<Option<Arc<dyn SchemaProvider>>> {
        let json = match self.schema_source {
            SchemaSource::None => return Ok(None),
            SchemaSource::File => {
                let path = self
                    .schema_path
                    .as_deref()
                    .context("schemaPath is missing")?;
                std::fs::read(path).with_context(|| format!("reading {path}"))?
            }
            SchemaSource::Command => {
                let command = self.schema_command.as_deref().unwrap_or_default();
                let mut words = command.split_whitespace();
                let program = words.next().context("schemaCommand is missing")?;
                let output = Command::new(program).args(words).output();
                let output = output.with_context(|| format!("running {command:?}"))?;
                if !output.status.success() {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    bail!("{command:?} failed with {}: {stderr}", output.status);
                }
                output.stdout
            }
        };
        let schema: JsonSchema = serde_json::from_slice(&json).context("parsing the schema")?;
        Ok(Some(Arc::new(schema)))
    }
}
