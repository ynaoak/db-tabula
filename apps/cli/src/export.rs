//! Export a query/table to CSV/TSV or JSON Lines, streamed in chunks.
//!
//! CSV is the inverse of [`crate::csvgen`]: the cell encoding round-trips
//! with the `csv` importer — `NULL` becomes an empty field, `BYTES` become
//! base64, and booleans become `true`/`false`. That makes `NULL` and the
//! empty string indistinguishable in CSV; JSON Lines is the type-faithful
//! alternative (real `null`, numbers as numbers), one object per row, which
//! is also the format data pipelines ingest line-by-line.
//!
//! Columns are emitted in [`crate::model::Row`] order (the result set's
//! column order), determined from the first row.
//!
//! Two options exist purely for the "open it in Excel" workflow:
//!
//! - [`ExportOptions::bom`] prepends a UTF-8 BOM. Excel decides a CSV's
//!   encoding by sniffing, and without the BOM it decodes UTF-8 Japanese as
//!   the legacy locale encoding — instant mojibake. Every other consumer
//!   ignores the BOM.
//! - [`ExportOptions::escape_formulas`] neutralizes CSV formula injection
//!   (OWASP): a *text* cell starting with `=`, `+`, `-`, `@`, tab, or CR is
//!   evaluated by Excel/LibreOffice as a formula, so a hostile database
//!   value like `=HYPERLINK(...)` runs in the spreadsheet of whoever opens
//!   the export. Escaping prefixes such cells with `'` (Excel's own
//!   "treat as text" marker). Genuinely numeric cells (`Int64`/`Float64`)
//!   are never prefixed — `-5` stays a number.

use std::io::Write;

use crate::client::{DbClient, RowSink};
use crate::error::{Error, Result};
use crate::model::{Row, Value};

/// Output format for [`export`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Csv,
    /// CSV with a tab delimiter.
    Tsv,
    /// JSON Lines: one object per row. Type-faithful (`null` vs `""`,
    /// numbers as numbers) where CSV cannot be.
    Jsonl,
}

/// Options for [`export`].
#[derive(Clone, Copy, Debug)]
pub struct ExportOptions {
    pub format: ExportFormat,
    /// Write a header row of column names (CSV/TSV; JSONL rows are
    /// self-describing).
    pub header: bool,
    /// Prepend a UTF-8 BOM so Excel decodes UTF-8 correctly (CSV/TSV only).
    pub bom: bool,
    /// Prefix text cells that Excel would evaluate as formulas with `'`
    /// (CSV/TSV only).
    pub escape_formulas: bool,
    /// Field delimiter (CSV only; TSV is tab by definition). Must be a
    /// single ASCII byte.
    pub delimiter: u8,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            format: ExportFormat::Csv,
            header: true,
            bom: false,
            escape_formulas: false,
            delimiter: b',',
        }
    }
}

/// Stream the result of `sql` from `client` to `writer` as `opts.format`.
/// Returns the number of data rows written. With `opts.header`, CSV/TSV get
/// a header row of column names (taken from the first row; an empty result
/// writes nothing — streaming never sees column metadata for zero rows).
pub async fn export<C: DbClient, W: Write>(
    client: &C,
    sql: &str,
    chunk_size: usize,
    opts: &ExportOptions,
    mut writer: W,
) -> Result<usize> {
    match opts.format {
        ExportFormat::Csv | ExportFormat::Tsv => {
            if opts.bom {
                writer.write_all(b"\xEF\xBB\xBF")?;
            }
            let delimiter = match opts.format {
                ExportFormat::Tsv => b'\t',
                _ => opts.delimiter,
            };
            let mut wtr = csv::WriterBuilder::new()
                .delimiter(delimiter)
                .from_writer(writer);
            let mut sink = CsvSink {
                wtr: &mut wtr,
                columns: None,
                header: opts.header,
                escape_formulas: opts.escape_formulas,
                rows: 0,
            };
            client.stream_query(sql, chunk_size, &mut sink).await?;
            let rows = sink.rows;
            drop(sink);
            wtr.flush()?;
            Ok(rows)
        }
        ExportFormat::Jsonl => {
            if opts.bom {
                // A BOM on JSONL breaks the first line for strict parsers;
                // refuse instead of writing a file that fails downstream.
                return Err(Error::config(
                    "--bom applies to CSV/TSV (Excel); JSON Lines must not carry a BOM",
                ));
            }
            let mut sink = JsonlSink {
                writer: &mut writer,
                columns: None,
                rows: 0,
            };
            client.stream_query(sql, chunk_size, &mut sink).await?;
            let rows = sink.rows;
            writer.flush()?;
            Ok(rows)
        }
    }
}

/// [`RowSink`] that writes each streamed chunk to a CSV writer.
struct CsvSink<'w, W: Write> {
    wtr: &'w mut csv::Writer<W>,
    /// Column order, fixed from the first row seen.
    columns: Option<Vec<String>>,
    header: bool,
    escape_formulas: bool,
    rows: usize,
}

impl<W: Write> RowSink for CsvSink<'_, W> {
    async fn receive(&mut self, rows: Vec<Row>) -> Result<()> {
        for row in &rows {
            if self.columns.is_none() {
                let cols: Vec<String> = row.columns().map(str::to_string).collect();
                if self.header {
                    self.wtr.write_record(&cols)?;
                }
                self.columns = Some(cols);
            }
            let cols = self.columns.as_ref().expect("columns set above");
            let record: Vec<String> = cols
                .iter()
                .map(|c| {
                    let v = row.get(c).unwrap_or(&Value::Null);
                    let cell = value_to_csv(v);
                    if self.escape_formulas && is_formula_risk(v, &cell) {
                        format!("'{cell}")
                    } else {
                        cell
                    }
                })
                .collect();
            self.wtr.write_record(&record)?;
            self.rows += 1;
        }
        Ok(())
    }
}

/// True if `cell` (rendered from `v`) would be evaluated as a formula by
/// Excel/LibreOffice. Only *text-derived* values qualify: `Int64`/`Float64`
/// render as genuine numbers (`-5`), and prefixing them would corrupt the
/// data they carry. The trigger set is OWASP's: `=`, `+`, `-`, `@`, tab, CR.
fn is_formula_risk(v: &Value, cell: &str) -> bool {
    if matches!(v, Value::Int64(_) | Value::Float64(_) | Value::Bool(_)) {
        return false;
    }
    matches!(
        cell.chars().next(),
        Some('=' | '+' | '-' | '@' | '\t' | '\r')
    )
}

/// [`RowSink`] that writes each row as one JSON object per line.
struct JsonlSink<'w, W: Write> {
    writer: &'w mut W,
    /// Column order, fixed from the first row seen.
    columns: Option<Vec<String>>,
    rows: usize,
}

impl<W: Write> RowSink for JsonlSink<'_, W> {
    async fn receive(&mut self, rows: Vec<Row>) -> Result<()> {
        for row in &rows {
            if self.columns.is_none() {
                self.columns = Some(row.columns().map(str::to_string).collect());
            }
            let cols = self.columns.as_ref().expect("columns set above");
            let obj: serde_json::Map<String, serde_json::Value> = cols
                .iter()
                .map(|c| {
                    let v = row
                        .get(c)
                        .map(value_to_json)
                        .unwrap_or(serde_json::Value::Null);
                    (c.clone(), v)
                })
                .collect();
            serde_json::to_writer(&mut *self.writer, &serde_json::Value::Object(obj))?;
            self.writer.write_all(b"\n")?;
            self.rows += 1;
        }
        Ok(())
    }
}

/// Render a [`Value`] as a CSV cell. The inverse of how the `csv` importer reads
/// cells: `NULL` → empty, `BYTES` → base64, `BOOL` → `true`/`false`.
pub fn value_to_csv(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Int64(i) => i.to_string(),
        Value::Float64(f) => f.to_string(),
        Value::Numeric(s) | Value::String(s) | Value::Date(s) | Value::Timestamp(s) => s.clone(),
        Value::Bytes(b) => {
            use base64::prelude::*;
            BASE64_STANDARD.encode(b)
        }
        Value::Json(j) => j.to_string(),
        Value::Array(items) => {
            let json = serde_json::Value::Array(items.iter().map(value_to_json).collect());
            json.to_string()
        }
    }
}

/// Render a [`Value`] as a `serde_json::Value` (shared with the `query` JSON
/// output). `BYTES` become base64; other scalars keep their text form.
pub fn value_to_json(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int64(i) => serde_json::Value::from(*i),
        Value::Float64(f) => serde_json::Value::from(*f),
        Value::Numeric(s) | Value::String(s) | Value::Date(s) | Value::Timestamp(s) => {
            serde_json::Value::String(s.clone())
        }
        Value::Bytes(b) => {
            use base64::prelude::*;
            serde_json::Value::String(BASE64_STANDARD.encode(b))
        }
        Value::Json(j) => j.clone(),
        Value::Array(items) => serde_json::Value::Array(items.iter().map(value_to_json).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::TableInfo;
    use crate::error::Error;
    use crate::model::{Dialect, TableSchema};

    fn row(cells: &[(&str, Value)]) -> Row {
        let mut r = Row::new();
        for (k, v) in cells {
            r.insert(*k, v.clone());
        }
        r
    }

    /// A stub client whose `query` returns canned rows (the default
    /// `stream_query` re-chunks them).
    struct StubRows(Vec<Row>);
    impl DbClient for StubRows {
        fn name(&self) -> String {
            "stub".into()
        }
        fn dialect(&self) -> Dialect {
            Dialect::Postgres
        }
        async fn table_details(&self, _table: &str) -> Result<crate::model::TableDetails> {
            Ok(crate::model::TableDetails::default())
        }
        async fn connect(&self) -> Result<()> {
            Ok(())
        }
        async fn read_schema(&self, _t: &str) -> Result<TableSchema> {
            Err(Error::unsupported(self.name(), "read_schema"))
        }
        async fn list_tables(&self) -> Result<Vec<TableInfo>> {
            Err(Error::unsupported(self.name(), "list_tables"))
        }
        async fn explain(&self, _sql: &str) -> Result<String> {
            Err(Error::unsupported(self.name(), "explain"))
        }
        async fn query(&self, _sql: &str) -> Result<Vec<Row>> {
            Ok(self.0.clone())
        }
        async fn execute(&self, _s: &[String]) -> Result<()> {
            Ok(())
        }
        async fn upsert(&self, _: &TableSchema, _: &[Vec<Value>], _: usize) -> Result<u64> {
            Ok(0)
        }
        async fn delete(&self, _: &TableSchema, _: &[Vec<Value>], _: usize) -> Result<u64> {
            Ok(0)
        }
    }

    #[test]
    fn value_rendering_round_trips_with_import() {
        assert_eq!(value_to_csv(&Value::Null), "");
        assert_eq!(value_to_csv(&Value::Bool(true)), "true");
        assert_eq!(value_to_csv(&Value::Int64(7)), "7");
        assert_eq!(value_to_csv(&Value::String("hi".into())), "hi");
        assert_eq!(value_to_csv(&Value::Bytes(vec![0x4d, 0x5a])), "TVo=");
    }

    async fn run(client: &StubRows, opts: &ExportOptions) -> (usize, Vec<u8>) {
        let mut buf = Vec::new();
        let n = export(client, "SELECT *", 10, opts, &mut buf)
            .await
            .unwrap();
        (n, buf)
    }

    #[tokio::test]
    async fn exports_header_and_rows() {
        let client = StubRows(vec![
            row(&[
                ("id", Value::Int64(1)),
                ("name", Value::String("Ada".into())),
            ]),
            row(&[("id", Value::Int64(2)), ("name", Value::Null)]),
        ]);
        let (n, buf) = run(&client, &ExportOptions::default()).await;
        assert_eq!(n, 2);
        // Columns keep result-set order (from the first row).
        assert_eq!(String::from_utf8(buf).unwrap(), "id,name\n1,Ada\n2,\n");
    }

    #[tokio::test]
    async fn quotes_cells_containing_separators() {
        let client = StubRows(vec![row(&[
            ("id", Value::Int64(1)),
            ("note", Value::String("a,b\nc".into())),
        ])]);
        let (_, buf) = run(&client, &ExportOptions::default()).await;
        assert_eq!(String::from_utf8(buf).unwrap(), "id,note\n1,\"a,b\nc\"\n");
    }

    #[tokio::test]
    async fn no_header_option() {
        let client = StubRows(vec![row(&[("id", Value::Int64(1))])]);
        let opts = ExportOptions {
            header: false,
            ..Default::default()
        };
        let (_, buf) = run(&client, &opts).await;
        assert_eq!(String::from_utf8(buf).unwrap(), "1\n");
    }

    #[tokio::test]
    async fn tsv_uses_tabs_and_quotes_embedded_tabs() {
        let client = StubRows(vec![row(&[
            ("a", Value::String("x\ty".into())),
            ("b", Value::Int64(2)),
        ])]);
        let opts = ExportOptions {
            format: ExportFormat::Tsv,
            ..Default::default()
        };
        let (_, buf) = run(&client, &opts).await;
        // The embedded tab is quoted so it cannot masquerade as a delimiter.
        assert_eq!(String::from_utf8(buf).unwrap(), "a\tb\n\"x\ty\"\t2\n");
    }

    #[tokio::test]
    async fn bom_prefixes_csv_for_excel() {
        let client = StubRows(vec![row(&[("名前", Value::String("田中".into()))])]);
        let opts = ExportOptions {
            bom: true,
            ..Default::default()
        };
        let (_, buf) = run(&client, &opts).await;
        assert_eq!(&buf[..3], b"\xEF\xBB\xBF");
        assert_eq!(
            String::from_utf8(buf[3..].to_vec()).unwrap(),
            "名前\n田中\n"
        );
    }

    #[tokio::test]
    async fn bom_on_jsonl_is_refused() {
        let client = StubRows(vec![]);
        let opts = ExportOptions {
            format: ExportFormat::Jsonl,
            bom: true,
            ..Default::default()
        };
        let mut buf = Vec::new();
        assert!(export(&client, "SELECT *", 10, &opts, &mut buf)
            .await
            .is_err());
        assert!(buf.is_empty(), "nothing must be written on refusal");
    }

    /// The OWASP CSV-injection set: text cells starting with `=`, `+`, `-`,
    /// `@`, tab, or CR are prefixed with `'` — but genuinely numeric cells
    /// are not, or `-5` would stop being a number on re-import.
    #[tokio::test]
    async fn formula_escaping_neutralizes_hostile_text_but_not_numbers() {
        let client = StubRows(vec![row(&[
            ("f", Value::String("=HYPERLINK(\"http://evil/\")".into())),
            ("g", Value::String("@SUM(1,2)".into())),
            ("h", Value::String("-2+3".into())),
            ("n", Value::Int64(-5)),
            ("x", Value::Float64(-1.5)),
            ("ok", Value::String("plain".into())),
        ])]);
        let opts = ExportOptions {
            escape_formulas: true,
            header: false,
            ..Default::default()
        };
        let (_, buf) = run(&client, &opts).await;
        let out = String::from_utf8(buf).unwrap();
        assert_eq!(
            out,
            "\"'=HYPERLINK(\"\"http://evil/\"\")\",\"'@SUM(1,2)\",'-2+3,-5,-1.5,plain\n"
        );
    }

    /// Without the flag, data fidelity wins: nothing is prefixed.
    #[tokio::test]
    async fn formula_escaping_is_opt_in() {
        let client = StubRows(vec![row(&[("f", Value::String("=1+1".into()))])]);
        let opts = ExportOptions {
            header: false,
            ..Default::default()
        };
        let (_, buf) = run(&client, &opts).await;
        assert_eq!(String::from_utf8(buf).unwrap(), "=1+1\n");
    }

    /// JSONL is the format where NULL and empty string are different — the
    /// distinction CSV structurally cannot make — and numbers stay numbers.
    #[tokio::test]
    async fn jsonl_is_type_faithful() {
        let client = StubRows(vec![
            row(&[
                ("id", Value::Int64(1)),
                ("memo", Value::Null),
                ("tag", Value::String(String::new())),
            ]),
            row(&[
                ("id", Value::Int64(2)),
                ("memo", Value::String("=x".into())),
                ("tag", Value::Bool(true)),
            ]),
        ]);
        let opts = ExportOptions {
            format: ExportFormat::Jsonl,
            ..Default::default()
        };
        let (n, buf) = run(&client, &opts).await;
        assert_eq!(n, 2);
        let out = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2);
        let a: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(a["id"], serde_json::json!(1));
        assert!(a["memo"].is_null());
        assert_eq!(a["tag"], serde_json::json!(""));
        let b: serde_json::Value = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(b["memo"], serde_json::json!("=x"));
        assert_eq!(b["tag"], serde_json::json!(true));
    }

    #[tokio::test]
    async fn custom_delimiter_for_locale_excel() {
        // European Excel expects `;`-separated "CSV".
        let client = StubRows(vec![row(&[
            ("a", Value::String("x;y".into())),
            ("b", Value::Int64(1)),
        ])]);
        let opts = ExportOptions {
            delimiter: b';',
            header: false,
            ..Default::default()
        };
        let (_, buf) = run(&client, &opts).await;
        assert_eq!(String::from_utf8(buf).unwrap(), "\"x;y\";1\n");
    }
}
