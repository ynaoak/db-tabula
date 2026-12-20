//! Cloudflare D1 client (full [`DbClient`]) over D1's HTTP API.
//!
//! D1 is SQLite run by Cloudflare, so the *dialect* is [`Dialect::Sqlite`] —
//! DDL, UPSERT and introspection are SQLite's — but the *transport* is the
//! account-scoped REST endpoint
//! `POST /accounts/{account_id}/d1/database/{database_id}/raw`, authenticated
//! with an API token holding the `D1 Read` (and, to write, `D1 Edit`)
//! permission. There is no wire protocol, so no SSH tunnel applies.
//!
//! The `/raw` form is used rather than `/query` because it returns each
//! result set as `{ columns, rows }`: column order survives (a JSON object
//! would not guarantee it) and duplicate column names are not collapsed.
//!
//! Three properties of the API shape this module:
//!
//! - **Untyped bind parameters, at most 100 per statement.** Parameters are
//!   documented as strings, so a `BLOB` or exact integer cannot be bound
//!   faithfully. Writes ([`DbClient::upsert`] / [`DbClient::delete`]) therefore
//!   render values as inline SQLite literals ([`crate::sqlvalue::literal`]) and
//!   chunk by statement size (D1 caps a statement at 100 KB) as well as row
//!   count. Bind parameters are used only for identifiers passed to
//!   `pragma_*` table-valued functions, which are strings anyway.
//! - **No session.** Every request is its own auto-committed unit; `BEGIN` /
//!   `ROLLBACK` cannot span requests. [`DbClient::execute_atomic`] sends the
//!   statements as one `batch` request, which D1 executes as a single SQL
//!   transaction. A rolled-back preview cannot be expressed at all, so
//!   [`DbClient::preview_write`] keeps the trait's "unsupported" default.
//! - **No declared types on results.** A result cell is plain JSON, so a
//!   `BOOLEAN` column reads back as the integer SQLite stores it as, and
//!   [`crate::convert::coerce`] narrows it to the sink column's type — the
//!   same path [`super::SqliteClient`] takes for any computed column.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value as Json};

use crate::error::{Error, Result};
use crate::model::{
    Column, DataType, Dialect, ForeignKeyInfo, IndexInfo, Row, TableDetails, TableSchema, Value,
};
use crate::sqlvalue;

use super::sql::{delete_sql_with_tuples, upsert_sql_with_tuples};
use super::sqlite::normalize_timestamp;
use super::{reject_multi_statement, DbClient, TableInfo};

/// Cloudflare API root.
const BASE: &str = "https://api.cloudflare.com/client/v4";

/// Environment variable holding the API token when a connection does not
/// carry one itself — the same name `wrangler` reads.
pub const TOKEN_ENV: &str = "CLOUDFLARE_API_TOKEN";

/// Environment variable overriding [`BASE`] — for a mock server in tests, or
/// a proxy in front of the API.
const BASE_ENV: &str = "CLOUDFLARE_API_BASE_URL";

/// Cloudflare abandons an API request after 30 s; leave headroom for the
/// network on top of that rather than hang on a dead connection.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// Upper bound on one generated write statement. D1 rejects statements over
/// 100,000 bytes; the margin absorbs the `INSERT … ON CONFLICT` scaffolding,
/// which is added after the tuples are measured.
const MAX_STATEMENT_BYTES: usize = 90_000;

/// User tables. Like [`super::SqliteClient`]'s, minus D1's own bookkeeping
/// tables (`_cf_KV`, `_cf_METADATA`), which the API refuses to read anyway.
/// `substr` rather than `LIKE`, where `_` would be a wildcard.
const LIST_TABLES_SQL: &str = "SELECT name \
     FROM sqlite_master \
     WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND substr(name, 1, 4) <> '_cf_' \
     ORDER BY name";

/// Columns and key order in one query — see `sqlite.rs`'s `TABLE_INFO_SQL`.
const TABLE_INFO_SQL: &str = "SELECT name, type, \"notnull\", pk \
     FROM pragma_table_info(?) \
     ORDER BY cid";

/// Maximum characters per column in [`DbClient::explain`]'s rendered table.
const EXPLAIN_MAX_COL_WIDTH: usize = 60;

/// A Cloudflare D1 database reached over the HTTP API.
pub struct D1Client {
    http: reqwest::Client,
    /// `…/accounts/{account}/d1/database/{database}/raw`.
    endpoint: String,
    token: String,
    label: String,
}

impl D1Client {
    /// A client for database `database_id` (the UUID `wrangler d1 list`
    /// prints) in account `account_id`.
    ///
    /// `api_token` falls back to `$CLOUDFLARE_API_TOKEN` when `None` or
    /// empty, so a saved connection need not hold the secret. No request is
    /// made here; [`DbClient::connect`] verifies the token and database.
    pub fn new(account_id: &str, database_id: &str, api_token: Option<&str>) -> Result<D1Client> {
        let base = std::env::var(BASE_ENV).unwrap_or_else(|_| BASE.to_string());
        Self::with_base(&base, account_id, database_id, resolve_token(api_token)?)
    }

    fn with_base(
        base: &str,
        account_id: &str,
        database_id: &str,
        token: String,
    ) -> Result<D1Client> {
        let account_id = account_id.trim();
        let database_id = database_id.trim();
        if account_id.is_empty() || database_id.is_empty() {
            return Err(Error::config(
                "a D1 connection needs both an account ID and a database ID",
            ));
        }
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()?;
        Ok(D1Client {
            http,
            endpoint: format!(
                "{}/accounts/{account_id}/d1/database/{database_id}/raw",
                base.trim_end_matches('/')
            ),
            token,
            label: format!("D1({database_id})"),
        })
    }

    /// POST `body` to the `/raw` endpoint, returning one result per
    /// statement executed.
    async fn post(&self, body: &Json) -> Result<Vec<RawResult>> {
        let resp = self
            .http
            .post(&self.endpoint)
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        // Failures still come back as the JSON envelope (with `errors`) on
        // every status D1 uses, so prefer its message over the raw body.
        let envelope: Option<Envelope> = serde_json::from_str(&text).ok();
        match envelope {
            Some(env) if status.is_success() && env.success => Ok(env.result),
            Some(env) if !env.errors.is_empty() => Err(Error::Api {
                api: "Cloudflare D1",
                status: status.as_u16(),
                body: env
                    .errors
                    .iter()
                    .map(|e| format!("{} (code {})", e.message, e.code))
                    .collect::<Vec<_>>()
                    .join("; "),
            }),
            _ => Err(Error::Api {
                api: "Cloudflare D1",
                status: status.as_u16(),
                body: text,
            }),
        }
    }

    /// Run one SQL text (which D1 allows to hold several `;`-separated
    /// statements) with string bind `params`.
    async fn run(&self, sql: &str, params: &[&str]) -> Result<Vec<RawResult>> {
        let body = if params.is_empty() {
            json!({ "sql": sql })
        } else {
            json!({ "sql": sql, "params": params })
        };
        self.post(&body).await
    }

    /// Run `sql` and return the rows of its last result set — the one a
    /// caller of a multi-statement script means, as with the other clients.
    async fn rows(&self, sql: &str, params: &[&str]) -> Result<Vec<Row>> {
        let results = self.run(sql, params).await?;
        Ok(results
            .into_iter()
            .rev()
            .find_map(|r| r.results)
            .map(RawRows::into_rows)
            .unwrap_or_default())
    }

    /// Run `statements` as one D1 `batch` request — a single transaction —
    /// returning the total rows changed.
    async fn batch(&self, statements: &[String]) -> Result<u64> {
        if statements.is_empty() {
            return Ok(0);
        }
        let batch: Vec<Json> = statements.iter().map(|s| json!({ "sql": s })).collect();
        let results = self.post(&json!({ "batch": batch })).await?;
        Ok(results.iter().map(RawResult::changes).sum())
    }
}

/// The token to authenticate with: `explicit` when non-empty, else
/// [`TOKEN_ENV`].
fn resolve_token(explicit: Option<&str>) -> Result<String> {
    if let Some(t) = explicit.map(str::trim).filter(|t| !t.is_empty()) {
        return Ok(t.to_string());
    }
    match std::env::var(TOKEN_ENV) {
        Ok(t) if !t.trim().is_empty() => Ok(t.trim().to_string()),
        _ => Err(Error::config(format!(
            "no Cloudflare API token: set {TOKEN_ENV}, or save one on the connection \
             (it needs the D1 Read permission, and D1 Edit to write)"
        ))),
    }
}

/// The Cloudflare v4 API envelope.
#[derive(Debug, Deserialize)]
struct Envelope {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    errors: Vec<ApiMessage>,
    #[serde(default)]
    result: Vec<RawResult>,
}

#[derive(Debug, Deserialize)]
struct ApiMessage {
    #[serde(default)]
    code: i64,
    #[serde(default)]
    message: String,
}

/// One statement's outcome from `/raw`.
#[derive(Debug, Deserialize)]
struct RawResult {
    #[serde(default)]
    results: Option<RawRows>,
    #[serde(default)]
    meta: Option<Meta>,
}

impl RawResult {
    fn changes(&self) -> u64 {
        self.meta.as_ref().map_or(0, |m| m.changes)
    }
}

#[derive(Debug, Deserialize)]
struct Meta {
    #[serde(default)]
    changes: u64,
}

/// A positional result set.
#[derive(Debug, Deserialize)]
struct RawRows {
    #[serde(default)]
    columns: Vec<String>,
    #[serde(default)]
    rows: Vec<Vec<Json>>,
}

impl RawRows {
    fn into_rows(self) -> Vec<Row> {
        let columns = self.columns;
        self.rows
            .into_iter()
            .map(|cells| {
                columns
                    .iter()
                    .cloned()
                    .zip(cells.into_iter().map(decode_cell))
                    .collect()
            })
            .collect()
    }
}

/// Decode one JSON result cell into a neutral [`Value`].
///
/// SQLite's storage classes arrive as JSON: INTEGER and REAL as numbers
/// (told apart by whether the number is integral), TEXT as a string, and a
/// BLOB as an array of byte values. Anything else is kept as JSON rather
/// than guessed at.
fn decode_cell(cell: Json) -> Value {
    match cell {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Int64(i),
            None => n.as_f64().map_or(Value::Null, Value::Float64),
        },
        Json::String(s) => Value::String(s),
        Json::Array(items) => match as_bytes(&items) {
            Some(bytes) => Value::Bytes(bytes),
            None => Value::Json(Json::Array(items)),
        },
        other => Value::Json(other),
    }
}

/// `items` as a byte string, if every element is an integer in `0..=255`.
fn as_bytes(items: &[Json]) -> Option<Vec<u8>> {
    items
        .iter()
        .map(|v| v.as_u64().and_then(|b| u8::try_from(b).ok()))
        .collect()
}

/// A row cell as text, for the introspection queries.
fn text(row: &Row, col: &str) -> Option<String> {
    match row.get(col)? {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(crate::sqlvalue::literal(Dialect::Sqlite, other)),
    }
}

/// A row cell as an integer, for the introspection queries.
fn int(row: &Row, col: &str) -> i64 {
    match row.get(col) {
        Some(Value::Int64(i)) => *i,
        Some(Value::Bool(b)) => i64::from(*b),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

/// Render one value as an inline SQLite literal for a write statement.
/// Timestamps are normalized to UTC RFC 3339 first, as
/// [`super::SqliteClient`] binds them, so they sort and compare as text.
fn d1_literal(v: &Value) -> String {
    match v {
        Value::Timestamp(s) => {
            sqlvalue::literal(Dialect::Sqlite, &Value::Timestamp(normalize_timestamp(s)))
        }
        other => sqlvalue::literal(Dialect::Sqlite, other),
    }
}

/// Group rendered `(…)` tuples into statements of at most `max_rows` tuples
/// and roughly [`MAX_STATEMENT_BYTES`]; `build` turns one group into SQL.
/// A single tuple larger than the limit still gets a statement of its own,
/// and D1's own error then names the problem.
fn chunk_statements(
    tuples: Vec<String>,
    max_rows: usize,
    build: impl Fn(&[String]) -> String,
) -> Vec<(String, usize)> {
    let max_rows = max_rows.max(1);
    let mut out = Vec::new();
    let mut group: Vec<String> = Vec::new();
    let mut bytes = 0usize;
    for t in tuples {
        if !group.is_empty() && (group.len() >= max_rows || bytes + t.len() > MAX_STATEMENT_BYTES) {
            out.push((build(&group), group.len()));
            group.clear();
            bytes = 0;
        }
        bytes += t.len() + 2;
        group.push(t);
    }
    if !group.is_empty() {
        out.push((build(&group), group.len()));
    }
    out
}

fn tuple(values: &[Value]) -> String {
    let inner = values.iter().map(d1_literal).collect::<Vec<_>>().join(", ");
    format!("({inner})")
}

impl DbClient for D1Client {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    async fn connect(&self) -> Result<()> {
        self.run("SELECT 1", &[]).await?;
        Ok(())
    }

    async fn read_schema(&self, table: &str) -> Result<TableSchema> {
        let rows = self.rows(TABLE_INFO_SQL, &[table]).await?;
        if rows.is_empty() {
            return Err(Error::table_not_found(table));
        }
        let mut columns = Vec::with_capacity(rows.len());
        let mut key_parts: Vec<(i64, String)> = Vec::new();
        for row in &rows {
            let name = text(row, "name")
                .ok_or_else(|| Error::schema(format!("{table}: column with no name")))?;
            let declared = text(row, "type").unwrap_or_default();
            let pk = int(row, "pk");
            if pk > 0 {
                key_parts.push((pk, name.clone()));
            }
            columns.push(Column {
                name,
                data_type: DataType::parse_sqlite(&declared),
                nullable: int(row, "notnull") == 0,
            });
        }
        key_parts.sort();
        let schema = TableSchema {
            table: table.to_string(),
            columns,
            primary_key: key_parts.into_iter().map(|(_, name)| name).collect(),
        };
        schema.validate()?;
        Ok(schema)
    }

    async fn table_details(&self, table: &str) -> Result<TableDetails> {
        // The same pragmas `SqliteClient::table_details` reads; see there
        // for what each column means.
        let ix_rows = self
            .rows(
                "SELECT name, \"unique\", origin, partial \
                 FROM pragma_index_list(?) ORDER BY name",
                &[table],
            )
            .await?;
        let mut indexes = Vec::with_capacity(ix_rows.len());
        for row in &ix_rows {
            let name = text(row, "name").unwrap_or_default();
            let col_rows = self
                .rows(
                    "SELECT name FROM pragma_index_info(?) ORDER BY seqno",
                    &[&name],
                )
                .await?;
            let columns = col_rows
                .iter()
                .map(|r| text(r, "name").unwrap_or_else(|| "(expression)".to_string()))
                .collect();
            let mut notes = Vec::new();
            match text(row, "origin").as_deref() {
                Some("pk") => notes.push("primary key"),
                Some("u") => notes.push("unique constraint"),
                _ => {}
            }
            if int(row, "partial") != 0 {
                notes.push("partial");
            }
            indexes.push(IndexInfo {
                name,
                columns,
                unique: int(row, "unique") != 0,
                note: (!notes.is_empty()).then(|| notes.join(", ")),
            });
        }

        let fk_rows = self
            .rows(
                "SELECT id, \"table\", \"from\", \"to\" \
                 FROM pragma_foreign_key_list(?) ORDER BY id, seq",
                &[table],
            )
            .await?;
        let mut foreign_keys: Vec<ForeignKeyInfo> = Vec::new();
        let mut last_id: Option<i64> = None;
        for row in &fk_rows {
            let id = int(row, "id");
            if last_id != Some(id) {
                foreign_keys.push(ForeignKeyInfo {
                    name: None,
                    columns: Vec::new(),
                    ref_table: text(row, "table").unwrap_or_default(),
                    ref_columns: Vec::new(),
                });
                last_id = Some(id);
            }
            let fk = foreign_keys.last_mut().expect("pushed above");
            fk.columns.extend(text(row, "from"));
            fk.ref_columns.extend(text(row, "to"));
        }

        Ok(TableDetails {
            indexes,
            foreign_keys,
        })
    }

    async fn list_tables(&self) -> Result<Vec<TableInfo>> {
        let rows = self.rows(LIST_TABLES_SQL, &[]).await?;
        Ok(rows
            .iter()
            .filter_map(|r| text(r, "name"))
            .map(|name| TableInfo { schema: None, name })
            .collect())
    }

    async fn explain(&self, sql: &str) -> Result<String> {
        reject_multi_statement(sql)?;
        let rows = self.rows(&format!("EXPLAIN QUERY PLAN {sql}"), &[]).await?;
        crate::query::render(
            &rows,
            crate::query::Format::Table,
            false,
            EXPLAIN_MAX_COL_WIDTH,
        )
    }

    async fn query(&self, sql: &str) -> Result<Vec<Row>> {
        self.rows(sql, &[]).await
    }

    /// One request per statement, each committed on its own — the
    /// contract [`DbClient::execute`] promises.
    async fn execute(&self, statements: &[String]) -> Result<()> {
        for stmt in statements {
            self.run(stmt, &[]).await?;
        }
        Ok(())
    }

    fn supports_atomic(&self) -> bool {
        true
    }

    /// The whole batch in one D1 `batch` request, which D1 runs as a single
    /// transaction: a failing statement rolls the earlier ones back.
    async fn execute_atomic(&self, statements: &[String]) -> Result<()> {
        self.batch(statements).await.map(|_| ())
    }

    async fn upsert(
        &self,
        schema: &TableSchema,
        rows: &[Vec<Value>],
        batch_size: usize,
    ) -> Result<u64> {
        let tuples = rows.iter().map(|r| tuple(r)).collect();
        let mut written = 0u64;
        for (sql, n) in chunk_statements(tuples, batch_size, |group| {
            upsert_sql_with_tuples(Dialect::Sqlite, schema, group)
        }) {
            self.run(&sql, &[]).await?;
            written += n as u64;
        }
        Ok(written)
    }

    async fn delete(
        &self,
        schema: &TableSchema,
        keys: &[Vec<Value>],
        batch_size: usize,
    ) -> Result<u64> {
        let tuples = keys.iter().map(|k| tuple(k)).collect();
        let mut deleted = 0u64;
        for (sql, _) in chunk_statements(tuples, batch_size, |group| {
            delete_sql_with_tuples(Dialect::Sqlite, schema, group)
        }) {
            deleted += self
                .run(&sql, &[])
                .await?
                .iter()
                .map(RawResult::changes)
                .sum::<u64>();
        }
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// A one-endpoint HTTP server answering every request with `reply`,
    /// recording each request body (and its `Authorization` header).
    async fn mock(status: u16, reply: Json) -> (String, Arc<Mutex<Vec<(String, Json)>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                // Read headers, then exactly Content-Length body bytes.
                let (head_end, len) = loop {
                    let n = sock.read(&mut chunk).await.expect("read");
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                        let len = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .map_or(0, |v| v.trim().parse().expect("length"));
                        break (i + 4, len);
                    }
                };
                while buf.len() < head_end + len {
                    let n = sock.read(&mut chunk).await.expect("read");
                    buf.extend_from_slice(&chunk[..n]);
                }
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let auth = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .starts_with("authorization:")
                            .then(|| l[14..].trim().to_string())
                    })
                    .unwrap_or_default();
                let body: Json =
                    serde_json::from_slice(&buf[head_end..head_end + len]).expect("json body");
                log.lock().expect("lock").push((auth, body));
                let payload = reply.to_string();
                let resp = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                sock.write_all(resp.as_bytes()).await.expect("write");
            }
        });
        (format!("http://{addr}"), seen)
    }

    fn client(base: &str) -> D1Client {
        D1Client::with_base(base, "acct", "db-uuid", "tok".into()).expect("client")
    }

    fn ok(results: Json) -> Json {
        json!({ "success": true, "errors": [], "messages": [], "result": results })
    }

    #[tokio::test]
    async fn query_decodes_positional_rows_and_sends_bearer_token() {
        let (base, seen) = mock(
            200,
            ok(json!([{
                "success": true,
                "meta": { "changes": 0 },
                "results": {
                    "columns": ["id", "name", "score", "blob", "gone"],
                    "rows": [[1, "ada", 1.5, [77, 90], null]]
                }
            }])),
        )
        .await;
        let rows = client(&base).query("SELECT * FROM t").await.expect("query");
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(
            r.columns().collect::<Vec<_>>(),
            ["id", "name", "score", "blob", "gone"]
        );
        assert_eq!(r.get("id"), Some(&Value::Int64(1)));
        assert_eq!(r.get("name"), Some(&Value::String("ada".into())));
        assert_eq!(r.get("score"), Some(&Value::Float64(1.5)));
        assert_eq!(r.get("blob"), Some(&Value::Bytes(vec![77, 90])));
        assert_eq!(r.get("gone"), Some(&Value::Null));

        let seen = seen.lock().expect("lock");
        assert_eq!(seen[0].0, "Bearer tok");
        assert_eq!(seen[0].1, json!({ "sql": "SELECT * FROM t" }));
    }

    #[tokio::test]
    async fn api_errors_surface_the_cloudflare_message() {
        let (base, _) = mock(
            400,
            json!({
                "success": false,
                "errors": [{ "code": 7500, "message": "no such table: nope" }],
                "result": []
            }),
        )
        .await;
        let err = client(&base)
            .query("SELECT * FROM nope")
            .await
            .expect_err("must fail");
        let msg = err.to_string();
        assert!(msg.contains("no such table: nope"), "{msg}");
        assert!(msg.contains("400"), "{msg}");
    }

    #[tokio::test]
    async fn read_schema_binds_the_table_name_and_orders_the_key() {
        let (base, seen) = mock(
            200,
            ok(json!([{
                "results": {
                    "columns": ["name", "type", "notnull", "pk"],
                    "rows": [
                        ["b", "TEXT", 1, 2],
                        ["a", "INTEGER", 1, 1],
                        ["note", "TEXT", 0, 0]
                    ]
                }
            }])),
        )
        .await;
        let s = client(&base).read_schema("pairs").await.expect("schema");
        assert_eq!(s.primary_key, ["a", "b"]);
        assert_eq!(s.columns[1].data_type, DataType::Int64);
        assert!(s.columns[2].nullable);
        let seen = seen.lock().expect("lock");
        assert_eq!(seen[0].1["params"], json!(["pairs"]));
    }

    #[tokio::test]
    async fn read_schema_of_a_missing_table_is_table_not_found() {
        let (base, _) = mock(
            200,
            ok(json!([{ "results": { "columns": ["name"], "rows": [] } }])),
        )
        .await;
        let err = client(&base)
            .read_schema("nope")
            .await
            .expect_err("missing");
        assert!(matches!(err, Error::TableNotFound(_)));
    }

    fn users() -> TableSchema {
        TableSchema {
            table: "users".into(),
            columns: vec![
                Column {
                    name: "id".into(),
                    data_type: DataType::Int64,
                    nullable: false,
                },
                Column {
                    name: "name".into(),
                    data_type: DataType::String,
                    nullable: true,
                },
            ],
            primary_key: vec!["id".into()],
        }
    }

    #[tokio::test]
    async fn upsert_inlines_escaped_literals_in_batch_sized_statements() {
        let (base, seen) = mock(200, ok(json!([{ "meta": { "changes": 1 } }]))).await;
        let rows = vec![
            vec![Value::Int64(1), Value::String("O'Brien".into())],
            vec![Value::Int64(2), Value::Null],
            vec![Value::Int64(3), Value::String("c".into())],
        ];
        let n = client(&base)
            .upsert(&users(), &rows, 2)
            .await
            .expect("upsert");
        assert_eq!(n, 3);
        let seen = seen.lock().expect("lock");
        assert_eq!(seen.len(), 2);
        assert_eq!(
            seen[0].1["sql"],
            "INSERT INTO \"users\" (\"id\", \"name\") VALUES (1, 'O''Brien'), (2, NULL) \
             ON CONFLICT (\"id\") DO UPDATE SET \"name\" = EXCLUDED.\"name\""
        );
        assert!(seen[0].1.get("params").is_none());
    }

    #[tokio::test]
    async fn delete_counts_changes_reported_by_d1() {
        let (base, seen) = mock(200, ok(json!([{ "meta": { "changes": 2 } }]))).await;
        let keys = vec![vec![Value::Int64(1)], vec![Value::Int64(9)]];
        let n = client(&base)
            .delete(&users(), &keys, 100)
            .await
            .expect("delete");
        assert_eq!(n, 2);
        assert_eq!(
            seen.lock().expect("lock")[0].1["sql"],
            "DELETE FROM \"users\" WHERE (\"id\") IN ((1), (9))"
        );
    }

    #[tokio::test]
    async fn execute_atomic_sends_one_batch_request() {
        let (base, seen) = mock(200, ok(json!([{}, {}]))).await;
        client(&base)
            .execute_atomic(&["UPDATE t SET a = 1".into(), "DELETE FROM t".into()])
            .await
            .expect("batch");
        let seen = seen.lock().expect("lock");
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].1,
            json!({ "batch": [{ "sql": "UPDATE t SET a = 1" }, { "sql": "DELETE FROM t" }] })
        );
    }

    /// `query --atomic`: the whole script is one `batch` request, so D1
    /// applies all of it or none.
    #[tokio::test]
    async fn an_atomic_script_is_one_batch_request() {
        let (base, seen) = mock(200, ok(json!([{}, {}]))).await;
        let n = crate::query::run_atomic(
            &client(&base),
            "INSERT INTO t VALUES (1); UPDATE t SET a = 2;",
            crate::model::Dialect::Sqlite,
        )
        .await
        .expect("atomic");
        assert_eq!(n, 2);
        let seen = seen.lock().expect("lock");
        assert_eq!(seen.len(), 1, "one request: {seen:?}");
        assert_eq!(seen[0].1["batch"].as_array().map(Vec::len), Some(2));
    }

    #[tokio::test]
    async fn an_atomic_script_refuses_its_own_transaction_control() {
        let (base, seen) = mock(200, ok(json!([{}]))).await;
        let err = crate::query::run_atomic(
            &client(&base),
            "BEGIN; DELETE FROM t; COMMIT;",
            crate::model::Dialect::Sqlite,
        )
        .await
        .expect_err("refused");
        assert!(err.to_string().contains("transaction control"), "{err}");
        assert!(seen.lock().expect("lock").is_empty(), "nothing was sent");
    }

    #[test]
    fn chunking_respects_the_statement_size_limit() {
        let big = format!("('{}')", "x".repeat(MAX_STATEMENT_BYTES / 2));
        let chunks = chunk_statements(vec![big.clone(), big.clone(), big], 1000, |g| g.join(","));
        assert_eq!(
            chunks.iter().map(|(_, n)| *n).collect::<Vec<_>>(),
            [1, 1, 1]
        );
    }

    #[test]
    fn timestamps_are_written_as_utc_text() {
        assert_eq!(
            d1_literal(&Value::Timestamp("2024-03-01T12:00:00+09:00".into())),
            "'2024-03-01T03:00:00+00:00'"
        );
        assert_eq!(d1_literal(&Value::Bytes(vec![0xab])), "X'AB'");
    }

    #[test]
    fn list_tables_sql_hides_d1_internal_tables() {
        assert!(LIST_TABLES_SQL.contains("substr(name, 1, 4) <> '_cf_'"));
    }

    #[test]
    fn missing_ids_are_a_config_error() {
        assert!(D1Client::with_base(BASE, " ", "db", "t".into()).is_err());
        assert!(D1Client::with_base(BASE, "a", "", "t".into()).is_err());
    }

    #[test]
    fn explicit_token_wins_over_the_environment() {
        assert_eq!(resolve_token(Some("  abc ")).expect("token"), "abc");
    }
}
