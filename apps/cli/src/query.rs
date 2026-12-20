//! Render an ad-hoc query result set for the terminal — as an aligned table
//! (default), a vertical record list (psql's `\x` / MySQL's `\G`), CSV, or
//! JSON.
//!
//! The rows come from [`crate::client::DbClient::query`]; this module only
//! formats them, so it is pure and unit-tested.

use crate::client::{DbClient, RowSink};
use crate::error::{Error, Result};
use crate::export::{value_to_csv, value_to_json};
use crate::model::{Row, Value};
use crate::table::{self, TableOptions};
use crate::ui::style;

/// Output format for the `query` command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Table,
    /// One record per block, one `column | value` line per column — psql's
    /// expanded (`\x`) format. The right shape for wide rows and long text:
    /// values are never truncated, and embedded newlines become aligned
    /// continuation lines instead of being flattened.
    Vertical,
    Csv,
    Json,
}

/// The column names across `rows`, in first-seen order.
fn column_order(rows: &[Row]) -> Vec<String> {
    let mut cols: Vec<String> = Vec::new();
    for row in rows {
        for c in row.columns() {
            if !cols.iter().any(|existing| existing == c) {
                cols.push(c.to_string());
            }
        }
    }
    cols
}

/// How a cell is shown in a table: `NULL` is spelled out (vs blank in CSV).
fn cell_display(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "NULL".to_string(),
        Some(value) => value_to_csv(value),
    }
}

/// Format `rows` as `format`. `color`/`max_col_width` apply to the table form.
pub fn render(rows: &[Row], format: Format, color: bool, max_col_width: usize) -> Result<String> {
    let cols = column_order(rows);
    match format {
        Format::Table => {
            let body: Vec<Vec<String>> = rows
                .iter()
                .map(|r| cols.iter().map(|c| cell_display(r.get(c))).collect())
                .collect();
            Ok(table::render(
                &cols,
                &body,
                &TableOptions {
                    color,
                    max_col_width,
                },
            ))
        }
        Format::Vertical => Ok(render_vertical(rows, &cols, color)),
        Format::Csv => {
            let mut wtr = csv::WriterBuilder::new().from_writer(Vec::new());
            wtr.write_record(&cols)?;
            for r in rows {
                let rec: Vec<String> = cols
                    .iter()
                    .map(|c| match r.get(c) {
                        Some(v) => value_to_csv(v),
                        None => String::new(),
                    })
                    .collect();
                wtr.write_record(&rec)?;
            }
            let bytes = wtr
                .into_inner()
                .map_err(|e| Error::config(format!("csv writer: {e}")))?;
            String::from_utf8(bytes).map_err(|e| Error::config(format!("csv utf-8: {e}")))
        }
        Format::Json => {
            let arr: Vec<serde_json::Value> = rows
                .iter()
                .map(|r| {
                    let obj: serde_json::Map<String, serde_json::Value> = cols
                        .iter()
                        .map(|c| {
                            let v = r
                                .get(c)
                                .map(value_to_json)
                                .unwrap_or(serde_json::Value::Null);
                            (c.clone(), v)
                        })
                        .collect();
                    serde_json::Value::Object(obj)
                })
                .collect();
            Ok(serde_json::to_string_pretty(&serde_json::Value::Array(
                arr,
            ))?)
        }
    }
}

/// Render rows as vertical records:
///
/// ```text
/// -[ RECORD 1 ]-
/// id   | 1
/// name | Ada
/// ```
///
/// Values are never truncated (that is what this format is for). Multi-line
/// values continue on following lines, aligned under the value column.
/// Control characters other than the newline are neutralized exactly as in
/// the table format (see [`table::sanitize_keep_newlines`]), so a value
/// containing ANSI escapes cannot restyle the terminal here either.
fn render_vertical(rows: &[Row], cols: &[String], color: bool) -> String {
    let names: Vec<String> = cols.iter().map(|c| table::sanitize_cell(c)).collect();
    let name_w = names
        .iter()
        .map(|n| table::display_width(n))
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&style(color, "1", &format!("-[ RECORD {} ]-", i + 1)));
        out.push('\n');
        for (c, name) in cols.iter().zip(&names) {
            let value = table::sanitize_keep_newlines(&cell_display(row.get(c)));
            for (j, line) in value.split('\n').enumerate() {
                let label = if j == 0 {
                    table::pad(name, name_w)
                } else {
                    " ".repeat(name_w)
                };
                out.push_str(&label);
                out.push_str(" | ");
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out
}

// ─── Fetching ───────────────────────────────────────────────────────────────

/// Collects streamed rows and stops the fetch once `limit` rows are in hand,
/// by returning [`Error::EarlyStop`] — which aborts the backend's stream
/// loop. [`fetch_rows`] catches that sentinel and returns the collected rows.
struct LimitSink {
    rows: Vec<Row>,
    limit: usize,
}

impl RowSink for LimitSink {
    async fn receive(&mut self, mut chunk: Vec<Row>) -> Result<()> {
        let remaining = self.limit - self.rows.len();
        if chunk.len() >= remaining {
            chunk.truncate(remaining);
            self.rows.append(&mut chunk);
            return Err(Error::EarlyStop);
        }
        self.rows.append(&mut chunk);
        Ok(())
    }
}

/// Run `sql` and return `(rows, limited)`. Without a limit this is a plain
/// buffered query. With one, the result is streamed and the fetch stops as
/// soon as `limit` rows have arrived — a limit of 50 against a huge table
/// reads ~50 rows off the wire, not the whole table. `limited` is true only
/// when the cap actually cut the stream short, so "more may exist".
///
/// This lives in the library rather than in the CLI binary because the
/// desktop GUI needs the same guarantee: it used to fetch every row and then
/// truncate the vector, so its "500 rows" picker bounded what was *rendered*
/// while `SELECT * FROM huge_table` still pulled the whole table into memory.
pub async fn fetch_rows<C: DbClient>(
    client: &C,
    sql: &str,
    limit: Option<usize>,
) -> Result<(Vec<Row>, bool)> {
    let Some(limit) = limit else {
        return Ok((client.query(sql).await?, false));
    };
    let mut sink = LimitSink {
        rows: Vec::new(),
        limit,
    };
    // Chunks no bigger than the limit itself, so a small limit never waits
    // on a large chunk to fill.
    let chunk = limit.clamp(1, 500);
    match client.stream_query(sql, chunk, &mut sink).await {
        Ok(_) => Ok((sink.rows, false)),
        Err(Error::EarlyStop) => Ok((sink.rows, true)),
        Err(e) => Err(e),
    }
}

/// Run a SQL script as **one transaction**: every statement applies, or none
/// does. Returns how many statements ran.
///
/// The alternative — and the default for `query` — is to run the statements
/// one by one, each committed as it goes, so a failure halfway leaves the
/// earlier ones applied. This is for scripts that must not land half-done.
/// On Cloudflare D1, which has no session to hold a `BEGIN` open, the script
/// goes out as a single `batch` request that D1 runs as one transaction.
///
/// It returns no rows: the statements are executed, not queried, so a
/// `SELECT` in the script runs but its result is not shown. Refused outright
/// where the backend cannot keep the promise (BigQuery, Spanner) rather than
/// quietly running the statements one by one, and when the script carries its
/// own `BEGIN`/`COMMIT`, which would end the transaction this opens.
pub async fn run_atomic<C: DbClient>(
    client: &C,
    sql: &str,
    dialect: crate::model::Dialect,
) -> Result<usize> {
    let statements = crate::sqlsplit::split_statements(sql, dialect);
    if statements.is_empty() {
        return Err(Error::config(
            "the SQL input contains no statements (comments only?)",
        ));
    }
    if !client.supports_atomic() {
        return Err(Error::config(format!(
            "{} cannot run statements as one transaction — run them one by one instead",
            client.name()
        )));
    }
    if let Some(txn) = statements
        .iter()
        .find(|s| crate::sqlsplit::is_transaction_control(s))
    {
        return Err(Error::config(format!(
            "the script contains transaction control (`{}`) — the statements already \
             run as one transaction, so remove it",
            txn.split_whitespace().next().unwrap_or("BEGIN")
        )));
    }
    client.execute_atomic(&statements).await?;
    Ok(statements.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[(&str, Value)]) -> Row {
        let mut r = Row::new();
        for (k, v) in cells {
            r.insert(*k, v.clone());
        }
        r
    }

    fn rows() -> Vec<Row> {
        vec![
            row(&[
                ("id", Value::Int64(1)),
                ("name", Value::String("Ada".into())),
            ]),
            row(&[("id", Value::Int64(2)), ("name", Value::Null)]),
        ]
    }

    #[test]
    fn table_keeps_column_order_and_marks_null() {
        let out = render(&rows(), Format::Table, false, 40).unwrap();
        assert_eq!(out, "id  name\n──  ────\n1   Ada\n2   NULL\n");
    }

    #[test]
    fn csv_blanks_null() {
        let out = render(&rows(), Format::Csv, false, 40).unwrap();
        assert_eq!(out, "id,name\n1,Ada\n2,\n");
    }

    #[test]
    fn json_is_array_of_objects() {
        let out = render(&rows(), Format::Json, false, 40).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v[0]["id"], serde_json::json!(1));
        assert_eq!(v[1]["name"], serde_json::Value::Null);
    }

    #[test]
    fn empty_result_is_empty_table() {
        assert_eq!(render(&[], Format::Table, false, 40).unwrap(), "");
        assert_eq!(render(&[], Format::Vertical, false, 40).unwrap(), "");
    }

    #[test]
    fn vertical_renders_one_block_per_record() {
        let out = render(&rows(), Format::Vertical, false, 40).unwrap();
        assert_eq!(
            out,
            "-[ RECORD 1 ]-\nid   | 1\nname | Ada\n\n-[ RECORD 2 ]-\nid   | 2\nname | NULL\n"
        );
    }

    /// The whole point of vertical mode: long values are not truncated, and
    /// embedded newlines become aligned continuation lines.
    #[test]
    fn vertical_never_truncates_and_continues_multiline_values() {
        let long = "x".repeat(200);
        let r = vec![row(&[
            ("note", Value::String(format!("line1\nline2\n{long}"))),
            ("id", Value::Int64(7)),
        ])];
        let out = render(&r, Format::Vertical, false, 10).unwrap();
        assert_eq!(
            out,
            format!("-[ RECORD 1 ]-\nnote | line1\n     | line2\n     | {long}\nid   | 7\n")
        );
    }

    /// CJK column names pad by display width so the `|` gutter lines up.
    #[test]
    fn vertical_aligns_cjk_column_names() {
        let r = vec![row(&[
            ("名前", Value::String("Ada".into())),
            ("id", Value::Int64(1)),
        ])];
        let out = render(&r, Format::Vertical, false, 40).unwrap();
        // 名前 = 4 display columns; id pads to 4.
        assert_eq!(out, "-[ RECORD 1 ]-\n名前 | Ada\nid   | 1\n");
    }

    /// ANSI injection is neutralized in vertical mode too.
    #[test]
    fn vertical_sanitizes_ansi_escapes() {
        let r = vec![row(&[("v", Value::String("a\x1b[31mb".into()))])];
        let out = render(&r, Format::Vertical, false, 40).unwrap();
        assert!(out.contains("a␛[31mb"));
        assert!(!out.contains('\x1b'));
    }

    /// CSV stays a faithful machine format: newlines are quoted, not
    /// replaced with pictures.
    #[test]
    fn csv_keeps_raw_newlines_quoted() {
        let r = vec![row(&[("v", Value::String("a\nb".into()))])];
        let out = render(&r, Format::Csv, false, 40).unwrap();
        assert_eq!(out, "v\n\"a\nb\"\n");
    }
}
