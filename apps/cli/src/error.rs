//! Crate-wide error type.

use std::fmt;

/// Result alias used throughout the crate.
pub type Result<T> = std::result::Result<T, Error>;

/// All errors produced by db-tabula.
#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("authentication error: {0}")]
    Auth(String),

    #[error("HTTP transport error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("{api} API returned status {status}: {body}")]
    Api {
        api: &'static str,
        status: u16,
        body: String,
    },

    #[error("schema error: {0}")]
    Schema(String),

    /// The requested table does not exist in the database.
    #[error("table `{0}` does not exist")]
    TableNotFound(String),

    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),

    #[error("SQL Server error: {0}")]
    Mssql(#[from] tiberius::error::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// A client does not support a requested capability.
    #[error("`{client}` does not support operation `{op}`")]
    Unsupported { client: String, op: &'static str },

    /// A streaming fetch was stopped early by the consumer — e.g. `query
    /// --limit` collected enough rows. Not a failure: the initiator catches
    /// this and treats the rows gathered so far as the result. It only
    /// surfaces as an error if a bug lets it escape that initiator.
    #[error("fetch stopped early by the consumer")]
    EarlyStop,

    /// A source value could not be coerced to the target column type.
    #[error("conversion error in column `{column}`: {message}")]
    Convert { column: String, message: String },

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("CSV error: {0}")]
    Csv(#[from] csv::Error),

    /// An SSH tunneling error (`ssh_tunnel`): transport, key-exchange, or
    /// authentication failure while chaining through a saved connection's
    /// hops. Host-key *mismatches* (as opposed to unverified/absent
    /// entries — see [`crate::ssh_tunnel`]'s module docs) also surface
    /// through this variant via [`Error::config`], not this `#[from]`.
    #[error("SSH error: {0}")]
    Ssh(#[from] russh::Error),
}

impl Error {
    pub fn config(msg: impl fmt::Display) -> Self {
        Error::Config(msg.to_string())
    }

    pub fn schema(msg: impl fmt::Display) -> Self {
        Error::Schema(msg.to_string())
    }

    pub fn table_not_found(table: impl Into<String>) -> Self {
        Error::TableNotFound(table.into())
    }

    pub fn convert(column: impl Into<String>, message: impl fmt::Display) -> Self {
        Error::Convert {
            column: column.into(),
            message: message.to_string(),
        }
    }

    pub fn unsupported(client: impl Into<String>, op: &'static str) -> Self {
        Error::Unsupported {
            client: client.into(),
            op,
        }
    }
}
