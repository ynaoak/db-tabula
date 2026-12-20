//! Value enums shared by several commands' arguments.

use clap::ValueEnum;

use db_tabula::csvgen::Mode;
use db_tabula::export;
use db_tabula::model::Dialect;
use db_tabula::query::Format;

/// Which configured backend a query runs against.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum OnArg {
    Source,
    Sink,
}

impl OnArg {
    /// The label used in history target strings (`config:<path>:<label>`).
    pub(crate) fn label(self) -> &'static str {
        match self {
            OnArg::Source => "source",
            OnArg::Sink => "sink",
        }
    }
}

/// Result output format for `query`.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum FormatArg {
    Table,
    /// One record per block, one `column | value` line per column — for wide
    /// rows and long text (psql's `\x`, MySQL's `\G`).
    #[value(alias = "expanded", alias = "x")]
    Vertical,
    Csv,
    Json,
}

/// Output format for `export`, as a CLI value.
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum ExportFormatArg {
    Csv,
    Tsv,
    Jsonl,
}

impl From<ExportFormatArg> for export::ExportFormat {
    fn from(f: ExportFormatArg) -> export::ExportFormat {
        match f {
            ExportFormatArg::Csv => export::ExportFormat::Csv,
            ExportFormatArg::Tsv => export::ExportFormat::Tsv,
            ExportFormatArg::Jsonl => export::ExportFormat::Jsonl,
        }
    }
}

/// Parse `--delimiter`: exactly one ASCII character. Multi-byte delimiters
/// are not CSV, and `"` / newline would collide with the quoting rules.
pub(crate) fn parse_delimiter(s: &str) -> std::result::Result<u8, String> {
    let bytes = s.as_bytes();
    if bytes.len() != 1 || !bytes[0].is_ascii() {
        return Err("delimiter must be exactly one ASCII character".into());
    }
    if matches!(bytes[0], b'"' | b'\n' | b'\r') {
        return Err("delimiter cannot be a quote or newline character".into());
    }
    Ok(bytes[0])
}

impl From<FormatArg> for Format {
    fn from(f: FormatArg) -> Format {
        match f {
            FormatArg::Table => Format::Table,
            FormatArg::Vertical => Format::Vertical,
            FormatArg::Csv => Format::Csv,
            FormatArg::Json => Format::Json,
        }
    }
}

/// UPSERT vs plain INSERT, as a CLI value.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum ModeArg {
    Insert,
    Upsert,
}

impl From<ModeArg> for Mode {
    fn from(m: ModeArg) -> Mode {
        match m {
            ModeArg::Insert => Mode::Insert,
            ModeArg::Upsert => Mode::Upsert,
        }
    }
}

/// Lowest confidence `relations` reports.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum ConfidenceArg {
    Low,
    Medium,
    High,
}

impl From<ConfidenceArg> for core_wasm::analyze::Confidence {
    fn from(c: ConfidenceArg) -> Self {
        match c {
            ConfidenceArg::Low => Self::Low,
            ConfidenceArg::Medium => Self::Medium,
            ConfidenceArg::High => Self::High,
        }
    }
}

/// Diagnostic output format (`lint` findings, `history` entries).
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum ReportFormat {
    Human,
    Json,
}

/// Which SQL template `sqlgen` generates.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum GenKind {
    Select,
    Insert,
    Update,
    Delete,
    Count,
}

/// A backend kind, as a CLI value for `conn add`.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum ConnType {
    Bigquery,
    Spanner,
    Postgres,
    Mysql,
    Sqlserver,
    Sqlite,
    /// Cloudflare D1 (SQLite over Cloudflare's HTTP API).
    D1,
}

/// A SQL dialect override, as a CLI value.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum DialectArg {
    Postgres,
    Mysql,
    Sqlserver,
    Sqlite,
    Spanner,
    Bigquery,
}

impl From<DialectArg> for Dialect {
    fn from(d: DialectArg) -> Dialect {
        match d {
            DialectArg::Postgres => Dialect::Postgres,
            DialectArg::Mysql => Dialect::MySql,
            DialectArg::Sqlserver => Dialect::SqlServer,
            DialectArg::Sqlite => Dialect::Sqlite,
            DialectArg::Spanner => Dialect::Spanner,
            DialectArg::Bigquery => Dialect::BigQuery,
        }
    }
}

/// Output format for `analyze`.
#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum AnalyzeFormat {
    /// Aligned text tables to stdout.
    Text,
    /// A single JSON object (`{ digest, indexCheck }`).
    Json,
}
