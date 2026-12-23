//! The language server on standard input and output. Logs go to standard
//! error; `CYPHER_LSP_LOG` sets the filter.

#![forbid(unsafe_code)]

use anyhow::Result;
use lsp_server::Connection;

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("CYPHER_LSP_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let (connection, io_threads) = Connection::stdio();
    let result = cyrs_lsp::serve(&connection);
    // The writer stops when nothing can send to it any more.
    drop(connection);
    io_threads.join()?;
    result
}
