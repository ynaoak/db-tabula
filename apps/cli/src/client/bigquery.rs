//! BigQuery client via the REST `jobs.query` / `getQueryResults` endpoints.
//!
//! BigQuery is db-tabula's read side: it implements [`DbClient::connect`] and
//! [`DbClient::query`]. Introspection, DDL execution, and UPSERT are not
//! provided (BigQuery is not used as a sync target here) and return
//! [`Error::Unsupported`].

use serde::Deserialize;
use serde_json::json;

use crate::auth::TokenSource;
use crate::config::BigQueryConfig;
use crate::error::{Error, Result};
use crate::model::{Dialect, Row, TableSchema, Value};

use super::{reject_multi_statement, DbClient, RowSink, TableInfo};

const BASE: &str = "https://bigquery.googleapis.com/bigquery/v2";

/// A BigQuery emulator's REST base URL, when one is configured.
///
/// `BIGQUERY_EMULATOR_HOST` is the variable Google's own client libraries read
/// to redirect at an emulator, so it is the one to honour. Unlike Spanner's,
/// this one is a full URL (`http://localhost:9050`) rather than a host:port,
/// which is how the emulators document it — but a bare host:port is accepted
/// too, because writing one is the obvious mistake to make after setting the
/// Spanner variable.
fn emulator_base() -> Option<String> {
    let host = std::env::var("BIGQUERY_EMULATOR_HOST").ok()?;
    let host = host.trim().trim_end_matches('/');
    if host.is_empty() {
        return None;
    }
    let root = if host.starts_with("http://") || host.starts_with("https://") {
        host.to_string()
    } else {
        format!("http://{host}")
    };
    Some(format!("{root}/bigquery/v2"))
}

/// Whether a BigQuery connection needs Google Cloud credentials.
///
/// An emulator authenticates nobody, so requiring a token would make it
/// unusable on a machine with no GCP credentials at all — which is the
/// machine it exists for.
pub fn needs_credentials() -> bool {
    emulator_base().is_none()
}

/// Attach `Authorization` when there is a token to attach. Against an
/// emulator there is none, and an empty or bogus header would be worse than
/// no header at all.
fn authorized(req: reqwest::RequestBuilder, bearer: Option<String>) -> reqwest::RequestBuilder {
    match bearer {
        Some(value) => req.header("Authorization", value),
        None => req,
    }
}

/// Reads query result sets from BigQuery.
pub struct BigQueryClient {
    http: reqwest::Client,
    /// `None` when talking to an emulator, which wants no credentials.
    auth: Option<TokenSource>,
    cfg: BigQueryConfig,
    /// API root — production, or an emulator's when
    /// `BIGQUERY_EMULATOR_HOST` is set.
    base: String,
}

impl BigQueryClient {
    pub fn new(cfg: BigQueryConfig, auth: Option<TokenSource>) -> BigQueryClient {
        let base = emulator_base();
        BigQueryClient {
            http: reqwest::Client::new(),
            // Ignore any token when an emulator is the target: it is not just
            // unnecessary there, it may not exist.
            auth: if base.is_some() { None } else { auth },
            cfg,
            base: base.unwrap_or_else(|| BASE.to_string()),
        }
    }

    /// The `Authorization` header value, or `None` against an emulator.
    async fn bearer(&self) -> Result<Option<String>> {
        match &self.auth {
            Some(auth) => Ok(Some(format!("Bearer {}", auth.token().await?))),
            None => Ok(None),
        }
    }

    /// Ask BigQuery to plan (not run) `sql` via `jobs.query` with `dryRun:
    /// true` — the same `jobs.query` endpoint [`Self::stream_query`] uses for
    /// real execution, so this needs no new API surface. BigQuery's dry-run
    /// response carries no plan tree (unlike Postgres/MySQL `EXPLAIN`), only
    /// the estimated bytes the query would scan and whether it would be
    /// served from the results cache — which [`DbClient::explain`] reports as
    /// the closest analog available through this REST client.
    async fn dry_run(&self, sql: &str) -> Result<DryRunResponse> {
        let url = format!("{}/projects/{}/queries", self.base, self.cfg.project_id);
        let body = json!({
            "query": sql,
            "useLegacySql": false,
            "dryRun": true,
            "location": self.cfg.location,
        });
        self.post_json(&url, &body).await
    }
}

impl DbClient for BigQueryClient {
    fn name(&self) -> String {
        format!("BigQuery(project={})", self.cfg.project_id)
    }

    fn dialect(&self) -> Dialect {
        Dialect::BigQuery
    }

    async fn connect(&self) -> Result<()> {
        // Obtaining a token validates credentials and reachability.
        self.bearer().await.map(|_| ())
    }

    async fn read_schema(&self, _table: &str) -> Result<TableSchema> {
        Err(Error::unsupported(self.name(), "read_schema"))
    }

    /// Not supported: this client is configured with a billing project only
    /// (see [`BigQueryConfig`]) — there is no dataset in scope to enumerate
    /// tables from, since queries reference fully-qualified
    /// `` `project.dataset.table` `` names of the caller's choosing rather
    /// than a single bound dataset. Query a specific dataset's
    /// `INFORMATION_SCHEMA.TABLES` directly instead (see this module's docs).
    async fn table_details(&self, _table: &str) -> Result<crate::model::TableDetails> {
        Err(Error::Unsupported {
            client: self.name(),
            op: "table_details",
        })
    }

    async fn list_tables(&self) -> Result<Vec<TableInfo>> {
        Err(Error::unsupported(self.name(), "list_tables"))
    }

    async fn explain(&self, sql: &str) -> Result<String> {
        reject_multi_statement(sql)?;
        let stats = self.dry_run(sql).await?;
        let bytes = stats
            .total_bytes_processed
            .unwrap_or_else(|| "unknown".to_string());
        let cache_hit = stats
            .cache_hit
            .map(|b| b.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        Ok(format!(
            "dry run (no data read): estimated bytes processed: {bytes}\ncache hit: {cache_hit}"
        ))
    }

    async fn execute(&self, _statements: &[String]) -> Result<()> {
        Err(Error::unsupported(self.name(), "execute"))
    }

    async fn upsert(
        &self,
        _schema: &TableSchema,
        _rows: &[Vec<Value>],
        _batch_size: usize,
    ) -> Result<u64> {
        Err(Error::unsupported(self.name(), "upsert"))
    }

    async fn delete(
        &self,
        _schema: &TableSchema,
        _keys: &[Vec<Value>],
        _batch_size: usize,
    ) -> Result<u64> {
        Err(Error::unsupported(self.name(), "delete"))
    }

    async fn query(&self, sql: &str) -> Result<Vec<Row>> {
        // Collect the stream into one Vec (one chunk).
        let mut collect = Collect(Vec::new());
        self.stream_query(sql, usize::MAX, &mut collect).await?;
        Ok(collect.0)
    }

    async fn stream_query<S: RowSink>(
        &self,
        sql: &str,
        chunk_size: usize,
        sink: &mut S,
    ) -> Result<usize> {
        let url = format!("{}/projects/{}/queries", self.base, self.cfg.project_id);
        let body = json!({
            "query": sql,
            "useLegacySql": false,
            "maxResults": self.cfg.page_size,
            // Wait up to 60s for the job to finish inline; otherwise we poll.
            "timeoutMs": 60_000,
            "location": self.cfg.location,
        });

        let first: QueryResponse = self.post_json(&url, &body).await?;

        let job = first.job_reference.clone().ok_or_else(|| Error::Api {
            api: "BigQuery",
            status: 0,
            body: "query response missing jobReference".into(),
        })?;
        let location = job.location.or_else(|| self.cfg.location.clone());

        // The column schema is only on the first response; carry it forward.
        let schema = first
            .schema
            .clone()
            .ok_or_else(|| Error::schema("BigQuery response had no schema"))?;

        let cs = chunk_size.max(1);
        let mut total = 0usize;
        let mut buf: Vec<Row> = Vec::new();
        let mut page = first;
        loop {
            if page.job_complete {
                if let Some(rs) = &page.rows {
                    for r in rs {
                        buf.push(parse_row(&schema.fields, r)?);
                        total += 1;
                        if buf.len() >= cs {
                            sink.receive(std::mem::take(&mut buf)).await?;
                        }
                    }
                }
            }

            let next_token = if page.job_complete {
                page.page_token.clone()
            } else {
                None
            };
            let needs_poll = !page.job_complete;

            if next_token.is_none() && !needs_poll {
                break;
            }

            // Either page forward, or poll the not-yet-complete job.
            let mut url = format!(
                "{}/projects/{}/queries/{}",
                self.base, self.cfg.project_id, job.job_id
            );
            let mut query: Vec<(String, String)> =
                vec![("maxResults".into(), self.cfg.page_size.to_string())];
            if let Some(loc) = &location {
                query.push(("location".into(), loc.clone()));
            }
            if let Some(tok) = &next_token {
                query.push(("pageToken".into(), tok.clone()));
            } else {
                // Polling an incomplete job: wait for completion.
                query.push(("timeoutMs".into(), "60000".into()));
            }
            let qs = query
                .iter()
                .map(|(k, v)| format!("{k}={}", urlencode(v)))
                .collect::<Vec<_>>()
                .join("&");
            url.push('?');
            url.push_str(&qs);

            page = self.get_json(&url).await?;
        }

        if !buf.is_empty() {
            sink.receive(buf).await?;
        }
        Ok(total)
    }
}

/// A [`RowSink`] that accumulates every row into one `Vec`.
struct Collect(Vec<Row>);

impl RowSink for Collect {
    async fn receive(&mut self, rows: Vec<Row>) -> Result<()> {
        self.0.extend(rows);
        Ok(())
    }
}

impl BigQueryClient {
    async fn post_json<T: for<'de> Deserialize<'de>>(
        &self,
        url: &str,
        body: &serde_json::Value,
    ) -> Result<T> {
        let resp = authorized(self.http.post(url), self.bearer().await?)
            .json(body)
            .send()
            .await?;
        read_json(resp).await
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, url: &str) -> Result<T> {
        let resp = authorized(self.http.get(url), self.bearer().await?)
            .send()
            .await?;
        read_json(resp).await
    }
}

async fn read_json<T: for<'de> Deserialize<'de>>(resp: reqwest::Response) -> Result<T> {
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        return Err(Error::Api {
            api: "BigQuery",
            status: status.as_u16(),
            body: text,
        });
    }
    serde_json::from_str(&text).map_err(Error::from)
}

fn urlencode(s: &str) -> String {
    // Minimal percent-encoding for query-string values.
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ---- Response model -------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
struct QueryResponse {
    schema: Option<BqSchema>,
    #[serde(rename = "jobReference")]
    job_reference: Option<JobReference>,
    rows: Option<Vec<BqRow>>,
    #[serde(rename = "pageToken")]
    page_token: Option<String>,
    #[serde(rename = "jobComplete", default)]
    job_complete: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct BqSchema {
    #[serde(default)]
    fields: Vec<BqField>,
}

#[derive(Debug, Clone, Deserialize)]
struct BqField {
    name: String,
    #[serde(rename = "type")]
    typ: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    fields: Option<Vec<BqField>>,
}

/// The subset of a `jobs.query` `dryRun: true` response [`DbClient::explain`]
/// reads.
#[derive(Debug, Clone, Deserialize)]
struct DryRunResponse {
    #[serde(rename = "totalBytesProcessed", default)]
    total_bytes_processed: Option<String>,
    #[serde(rename = "cacheHit", default)]
    cache_hit: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
struct JobReference {
    #[serde(rename = "jobId")]
    job_id: String,
    #[serde(default)]
    location: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct BqRow {
    #[serde(default)]
    f: Vec<BqCell>,
}

#[derive(Debug, Clone, Deserialize)]
struct BqCell {
    v: serde_json::Value,
}

// ---- Decoding -------------------------------------------------------------

fn parse_row(fields: &[BqField], row: &BqRow) -> Result<Row> {
    if row.f.len() != fields.len() {
        return Err(Error::schema(format!(
            "row has {} cells but schema has {} fields",
            row.f.len(),
            fields.len()
        )));
    }
    let mut out = Row::new();
    for (field, cell) in fields.iter().zip(&row.f) {
        out.insert(field.name.clone(), parse_cell(field, &cell.v)?);
    }
    Ok(out)
}

fn parse_cell(field: &BqField, v: &serde_json::Value) -> Result<Value> {
    if v.is_null() {
        return Ok(Value::Null);
    }

    let repeated = field
        .mode
        .as_deref()
        .map(|m| m.eq_ignore_ascii_case("REPEATED"))
        .unwrap_or(false);

    if repeated {
        // v == [ {"v": ...}, ... ]
        let arr = v.as_array().ok_or_else(|| {
            Error::schema(format!("REPEATED field `{}` is not an array", field.name))
        })?;
        let mut items = Vec::with_capacity(arr.len());
        for elem in arr {
            let inner = elem.get("v").unwrap_or(&serde_json::Value::Null);
            items.push(parse_scalar(field, inner)?);
        }
        return Ok(Value::Array(items));
    }

    parse_scalar(field, v)
}

fn parse_scalar(field: &BqField, v: &serde_json::Value) -> Result<Value> {
    if v.is_null() {
        return Ok(Value::Null);
    }

    let typ = field.typ.to_ascii_uppercase();
    if typ == "RECORD" || typ == "STRUCT" {
        // Preserve nested structures as JSON; map to a JSON target column.
        return Ok(Value::Json(record_to_json(field, v)));
    }

    // All BigQuery scalar values arrive as JSON strings.
    let s = v
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| v.to_string());

    let value = match typ.as_str() {
        "INTEGER" | "INT64" => Value::Int64(
            s.trim()
                .parse::<i64>()
                .map_err(|e| Error::convert(&field.name, format!("bad INT64 `{s}`: {e}")))?,
        ),
        "FLOAT" | "FLOAT64" => Value::Float64(
            s.trim()
                .parse::<f64>()
                .map_err(|e| Error::convert(&field.name, format!("bad FLOAT64 `{s}`: {e}")))?,
        ),
        "NUMERIC" | "BIGNUMERIC" | "DECIMAL" | "BIGDECIMAL" => Value::Numeric(s),
        "BOOLEAN" | "BOOL" => Value::Bool(s.eq_ignore_ascii_case("true")),
        "STRING" => Value::String(s),
        "BYTES" => {
            use base64::prelude::*;
            let bytes = BASE64_STANDARD
                .decode(s.trim())
                .map_err(|e| Error::convert(&field.name, format!("bad base64 BYTES: {e}")))?;
            Value::Bytes(bytes)
        }
        "TIMESTAMP" => Value::Timestamp(epoch_to_rfc3339(&s, &field.name)?),
        "DATE" => Value::Date(s),
        // Spanner has no DATETIME/TIME; keep textual and let conversion decide.
        "DATETIME" | "TIME" | "GEOGRAPHY" | "INTERVAL" => Value::String(s),
        "JSON" => {
            let parsed = serde_json::from_str(&s).unwrap_or(serde_json::Value::String(s));
            Value::Json(parsed)
        }
        other => {
            return Err(Error::schema(format!(
                "unsupported BigQuery type `{other}` in column `{}`",
                field.name
            )))
        }
    };
    Ok(value)
}

/// BigQuery returns TIMESTAMP as epoch seconds (possibly fractional) in a
/// string. Convert to RFC 3339 UTC, which Spanner accepts.
fn epoch_to_rfc3339(s: &str, column: &str) -> Result<String> {
    let secs_f: f64 = s
        .trim()
        .parse()
        .map_err(|e| Error::convert(column, format!("bad TIMESTAMP `{s}`: {e}")))?;
    let secs = secs_f.trunc() as i64;
    let nanos = ((secs_f - secs as f64) * 1_000_000_000.0).round() as u32;
    let dt = chrono::DateTime::from_timestamp(secs, nanos)
        .ok_or_else(|| Error::convert(column, format!("TIMESTAMP out of range: {s}")))?;
    Ok(dt.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true))
}

fn record_to_json(field: &BqField, v: &serde_json::Value) -> serde_json::Value {
    // A RECORD value is { "f": [ {"v": ...}, ... ] }; flatten to {name: value}.
    let (subfields, cells) = match (&field.fields, v.get("f").and_then(|f| f.as_array())) {
        (Some(sf), Some(cells)) => (sf, cells),
        _ => return v.clone(), // unknown shape; keep raw
    };
    let mut map = serde_json::Map::new();
    for (sf, cell) in subfields.iter().zip(cells) {
        let inner = cell.get("v").unwrap_or(&serde_json::Value::Null);
        let val = parse_cell(sf, inner)
            .ok()
            .map(value_to_plain_json)
            .unwrap_or(serde_json::Value::Null);
        map.insert(sf.name.clone(), val);
    }
    serde_json::Value::Object(map)
}

fn value_to_plain_json(v: Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(b),
        Value::Int64(i) => serde_json::Value::from(i),
        Value::Float64(f) => serde_json::Value::from(f),
        Value::Numeric(s) | Value::String(s) | Value::Date(s) | Value::Timestamp(s) => {
            serde_json::Value::String(s)
        }
        Value::Bytes(b) => {
            use base64::prelude::*;
            serde_json::Value::String(BASE64_STANDARD.encode(b))
        }
        Value::Json(j) => j,
        Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(value_to_plain_json).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, typ: &str, mode: Option<&str>) -> BqField {
        BqField {
            name: name.into(),
            typ: typ.into(),
            mode: mode.map(str::to_string),
            fields: None,
        }
    }

    #[test]
    fn dry_run_response_parses_bytes_processed_and_cache_hit() {
        let resp: DryRunResponse = serde_json::from_value(json!({
            "totalBytesProcessed": "123456",
            "cacheHit": false,
        }))
        .unwrap();
        assert_eq!(resp.total_bytes_processed.as_deref(), Some("123456"));
        assert_eq!(resp.cache_hit, Some(false));
    }

    #[test]
    fn dry_run_response_tolerates_missing_fields() {
        let resp: DryRunResponse = serde_json::from_value(json!({})).unwrap();
        assert_eq!(resp.total_bytes_processed, None);
        assert_eq!(resp.cache_hit, None);
    }

    #[test]
    fn decodes_scalar_row() {
        let fields = vec![
            field("id", "INTEGER", Some("REQUIRED")),
            field("name", "STRING", Some("NULLABLE")),
            field("ratio", "FLOAT", None),
        ];
        let row: BqRow = serde_json::from_value(json!({
            "f": [{"v": "7"}, {"v": "alice"}, {"v": "1.5"}]
        }))
        .unwrap();

        let parsed = parse_row(&fields, &row).unwrap();
        assert_eq!(parsed.get("id"), Some(&Value::Int64(7)));
        assert_eq!(parsed.get("name"), Some(&Value::String("alice".into())));
        assert_eq!(parsed.get("ratio"), Some(&Value::Float64(1.5)));
    }

    #[test]
    fn decodes_repeated_and_null() {
        let f = field("tags", "STRING", Some("REPEATED"));
        let v = json!([{"v": "a"}, {"v": "b"}]);
        assert_eq!(
            parse_cell(&f, &v).unwrap(),
            Value::Array(vec![Value::String("a".into()), Value::String("b".into())])
        );

        let null_field = field("x", "INTEGER", None);
        assert_eq!(parse_cell(&null_field, &json!(null)).unwrap(), Value::Null);
    }

    #[test]
    fn converts_timestamp_to_rfc3339() {
        // 2021-01-01T00:00:00Z == 1609459200
        let f = field("ts", "TIMESTAMP", None);
        let v = json!("1609459200");
        assert_eq!(
            parse_scalar(&f, &v).unwrap(),
            Value::Timestamp("2021-01-01T00:00:00Z".into())
        );
    }
}
