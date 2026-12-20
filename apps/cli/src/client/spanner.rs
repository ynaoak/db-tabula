//! Spanner client via the REST API.
//!
//! The full [`DbClient`]: it introspects table designs from
//! `INFORMATION_SCHEMA`, runs queries, executes DDL (via `updateDatabaseDdl`),
//! and writes rows with `insertOrUpdate` mutations — Spanner's native UPSERT
//! keyed on the primary key, which is exactly what eliminates the
//! source/target diff.

use serde::Deserialize;
use serde_json::{json, Value as Json};

use crate::auth::TokenSource;
use crate::config::SpannerConn;
use crate::error::{Error, Result};
use crate::model::{Column, DataType, Dialect, Row, TableSchema, Value};

use super::{DbClient, TableInfo};

const BASE: &str = "https://spanner.googleapis.com/v1";

/// The Cloud Spanner emulator's REST base URL, when one is configured.
///
/// `SPANNER_EMULATOR_HOST` is the variable every Google client library reads,
/// so it is the one to honour — but those libraries speak gRPC and this client
/// speaks REST, and the emulator serves the two on different ports (9010 gRPC,
/// 9020 REST). Anyone following the usual instructions therefore has `:9010`
/// exported, which would fail every request here for a reason that looks
/// nothing like a port mismatch. Rewriting that one well-known port is far
/// kinder than being technically correct and silently broken.
fn emulator_base() -> Option<String> {
    let host = std::env::var("SPANNER_EMULATOR_HOST").ok()?;
    let host = host.trim();
    if host.is_empty() {
        return None;
    }
    let host = match host.strip_suffix(":9010") {
        Some(bare) => format!("{bare}:9020"),
        None => host.to_string(),
    };
    let host = host.strip_prefix("http://").unwrap_or(&host);
    Some(format!("http://{host}/v1"))
}

/// Whether a Spanner connection needs Google Cloud credentials.
///
/// The emulator authenticates nobody, so requiring a token would make it
/// unusable exactly where it is most useful — a machine with no GCP
/// credentials at all.
pub fn needs_credentials() -> bool {
    emulator_base().is_none()
}

/// [`DbClient::list_tables`] query. Spanner has no user-visible schema layer
/// above a table (unlike Postgres/SQL Server); tables live directly under the
/// empty-string catalog/schema, the same convention [`SpannerClient::read_schema_in`]
/// uses for its `INFORMATION_SCHEMA.COLUMNS` lookup.
const LIST_TABLES_SQL: &str = "SELECT TABLE_NAME \
     FROM INFORMATION_SCHEMA.TABLES \
     WHERE TABLE_CATALOG = '' AND TABLE_SCHEMA = '' AND TABLE_TYPE = 'BASE TABLE' \
     ORDER BY TABLE_NAME";

/// Attach `Authorization` when there is a token to attach. Against the
/// emulator there is none, and sending an empty or bogus header would be
/// worse than sending nothing.
fn authorized(req: reqwest::RequestBuilder, bearer: Option<String>) -> reqwest::RequestBuilder {
    match bearer {
        Some(value) => req.header("Authorization", value),
        None => req,
    }
}

pub struct SpannerClient {
    http: reqwest::Client,
    /// `None` when talking to the emulator, which wants no credentials.
    auth: Option<TokenSource>,
    conn: SpannerConn,
    /// API root — the production endpoint, or the emulator's when
    /// `SPANNER_EMULATOR_HOST` is set.
    base: String,
}

impl SpannerClient {
    pub fn new(conn: SpannerConn, auth: Option<TokenSource>) -> SpannerClient {
        let base = emulator_base();
        SpannerClient {
            http: reqwest::Client::new(),
            // Ignore any token when the emulator is the target: it is not
            // just unnecessary there, it may not exist.
            auth: if base.is_some() { None } else { auth },
            conn,
            base: base.unwrap_or_else(|| BASE.to_string()),
        }
    }

    fn database_path(&self) -> String {
        format!(
            "projects/{}/instances/{}/databases/{}",
            self.conn.project_id, self.conn.instance, self.conn.database
        )
    }

    /// The `Authorization` header value, or `None` against the emulator.
    async fn bearer(&self) -> Result<Option<String>> {
        match &self.auth {
            Some(auth) => Ok(Some(format!("Bearer {}", auth.token().await?))),
            None => Ok(None),
        }
    }

    async fn create_session(&self) -> Result<Session> {
        let url = format!("{}/{}/sessions", self.base, self.database_path());
        let resp: SessionResponse = self.post_json(&url, &json!({})).await?;
        Ok(Session { name: resp.name })
    }

    async fn delete_session(&self, session: &Session) {
        // Best effort; failure to clean up a session is non-fatal.
        let url = format!("{}/{}", self.base, session.name);
        if let Ok(bearer) = self.bearer().await {
            let _ = authorized(self.http.delete(&url), bearer).send().await;
        }
    }

    async fn execute_sql(
        &self,
        session: &Session,
        sql: &str,
        params: Json,
        param_types: Json,
    ) -> Result<ResultSet> {
        let url = format!("{}/{}:executeSql", self.base, session.name);
        let body = json!({
            "sql": sql,
            "params": params,
            "paramTypes": param_types,
        });
        self.post_json(&url, &body).await
    }

    async fn commit(&self, session: &Session, mutations: Json) -> Result<()> {
        let url = format!("{}/{}:commit", self.base, session.name);
        let body = json!({
            "singleUseTransaction": {"readWrite": {}},
            "mutations": mutations,
        });
        let _: CommitResponse = self.post_json(&url, &body).await?;
        Ok(())
    }

    async fn post_json<T: for<'de> Deserialize<'de>>(&self, url: &str, body: &Json) -> Result<T> {
        self.send_json(self.http.post(url), body).await
    }

    /// `PATCH`, which `databases.updateDdl` requires — see [`Self::execute`].
    async fn patch_json<T: for<'de> Deserialize<'de>>(&self, url: &str, body: &Json) -> Result<T> {
        self.send_json(self.http.patch(url), body).await
    }

    async fn send_json<T: for<'de> Deserialize<'de>>(
        &self,
        req: reqwest::RequestBuilder,
        body: &Json,
    ) -> Result<T> {
        let resp = authorized(req, self.bearer().await?)
            .json(body)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(Error::Api {
                api: "Spanner",
                status: status.as_u16(),
                body: text,
            });
        }
        serde_json::from_str(&text).map_err(Error::from)
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(&self, url: &str) -> Result<T> {
        let resp = authorized(self.http.get(url), self.bearer().await?)
            .send()
            .await?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            return Err(Error::Api {
                api: "Spanner",
                status: status.as_u16(),
                body: text,
            });
        }
        serde_json::from_str(&text).map_err(Error::from)
    }

    /// Poll a long-running DDL operation until it completes.
    async fn await_operation(&self, mut op: Operation) -> Result<()> {
        for _ in 0..120 {
            if op.done {
                return match op.error {
                    Some(status) => Err(Error::Api {
                        api: "Spanner",
                        status: status.code as u16,
                        body: status.message,
                    }),
                    None => Ok(()),
                };
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            op = self.get_json(&format!("{}/{}", self.base, op.name)).await?;
        }
        Err(Error::schema(format!(
            "DDL operation `{}` did not complete in time",
            op.name
        )))
    }

    async fn read_schema_in(&self, session: &Session, table: &str) -> Result<TableSchema> {
        let columns_rs = self
            .execute_sql(
                session,
                "SELECT COLUMN_NAME, SPANNER_TYPE, IS_NULLABLE \
                 FROM INFORMATION_SCHEMA.COLUMNS \
                 WHERE TABLE_NAME = @table AND TABLE_SCHEMA = '' \
                 ORDER BY ORDINAL_POSITION",
                json!({ "table": table }),
                json!({ "table": {"code": "STRING"} }),
            )
            .await?;

        let mut columns = Vec::new();
        for row in columns_rs.rows.unwrap_or_default() {
            let name = cell_str(&row, 0)?;
            let spanner_type = cell_str(&row, 1)?;
            let nullable = cell_str(&row, 2)?.eq_ignore_ascii_case("YES");
            columns.push(Column {
                name,
                data_type: DataType::parse_spanner(&spanner_type)?,
                nullable,
            });
        }

        if columns.is_empty() {
            return Err(Error::table_not_found(table));
        }

        let pk_rs = self
            .execute_sql(
                session,
                "SELECT COLUMN_NAME \
                 FROM INFORMATION_SCHEMA.INDEX_COLUMNS \
                 WHERE TABLE_NAME = @table AND INDEX_TYPE = 'PRIMARY_KEY' \
                 ORDER BY ORDINAL_POSITION",
                json!({ "table": table }),
                json!({ "table": {"code": "STRING"} }),
            )
            .await?;

        let mut primary_key = Vec::new();
        for row in pk_rs.rows.unwrap_or_default() {
            primary_key.push(cell_str(&row, 0)?);
        }

        let schema = TableSchema {
            table: table.to_string(),
            columns,
            primary_key,
        };
        schema.validate()?;
        Ok(schema)
    }
}

impl DbClient for SpannerClient {
    fn name(&self) -> String {
        format!("Spanner({})", self.database_path())
    }

    fn dialect(&self) -> Dialect {
        Dialect::Spanner
    }

    async fn connect(&self) -> Result<()> {
        let session = self.create_session().await?;
        self.delete_session(&session).await;
        Ok(())
    }

    async fn read_schema(&self, table: &str) -> Result<TableSchema> {
        let session = self.create_session().await?;
        let result = self.read_schema_in(&session, table).await;
        self.delete_session(&session).await;
        result
    }

    async fn table_details(&self, _table: &str) -> Result<crate::model::TableDetails> {
        Err(Error::Unsupported {
            client: self.name(),
            op: "table_details",
        })
    }

    async fn list_tables(&self) -> Result<Vec<TableInfo>> {
        let session = self.create_session().await?;
        let result = self
            .execute_sql(&session, LIST_TABLES_SQL, json!({}), json!({}))
            .await
            .and_then(|rs| rs.into_rows());
        self.delete_session(&session).await;
        let rows = result?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let name = match row.get("TABLE_NAME") {
                Some(Value::String(s)) => s.clone(),
                _ => return Err(Error::schema("list_tables: missing TABLE_NAME")),
            };
            out.push(TableInfo { schema: None, name });
        }
        Ok(out)
    }

    /// Not supported: Spanner's query plans are only available via the Cloud
    /// console or the `queryMode=PLAN` option on `ExecuteSql`, neither of
    /// which this REST-based read/write client surfaces today.
    async fn explain(&self, _sql: &str) -> Result<String> {
        Err(Error::config(
            "Spanner execution plans are not supported here; use the Cloud console's query plan \
             view, or call ExecuteSql with queryMode=PLAN directly",
        ))
    }

    async fn query(&self, sql: &str) -> Result<Vec<Row>> {
        let session = self.create_session().await?;
        let result = self
            .execute_sql(&session, sql, json!({}), json!({}))
            .await
            .and_then(|rs| rs.into_rows());
        self.delete_session(&session).await;
        result
    }

    async fn execute(&self, statements: &[String]) -> Result<()> {
        if statements.is_empty() {
            return Ok(());
        }
        let url = format!("{}/{}/ddl", self.base, self.database_path());
        // `databases.updateDdl` is a PATCH, not a POST. Posting to it had
        // never been exercised by a test and fails outright — the emulator
        // answers 501 UNIMPLEMENTED — so every DDL apply against Spanner
        // (`migrate --yes`, `sync` creating its target) was broken.
        let op: Operation = self
            .patch_json(&url, &json!({ "statements": statements }))
            .await?;
        self.await_operation(op).await
    }

    async fn upsert(
        &self,
        schema: &TableSchema,
        rows: &[Vec<Value>],
        batch_size: usize,
    ) -> Result<u64> {
        if rows.is_empty() {
            return Ok(0);
        }
        let columns = schema.column_names();
        let session = self.create_session().await?;

        let mut written = 0u64;
        let result = async {
            for chunk in rows.chunks(batch_size.max(1)) {
                let values: Vec<Json> = chunk
                    .iter()
                    .map(|row| Json::Array(row.iter().map(to_spanner_json).collect()))
                    .collect();
                let mutations = json!([{
                    "insertOrUpdate": {
                        "table": schema.table,
                        "columns": columns,
                        "values": values,
                    }
                }]);
                self.commit(&session, mutations).await?;
                written += chunk.len() as u64;
                tracing::debug!(
                    batch = chunk.len(),
                    total = written,
                    "committed Spanner batch"
                );
            }
            Ok::<(), Error>(())
        }
        .await;

        self.delete_session(&session).await;
        result?;
        Ok(written)
    }

    async fn delete(
        &self,
        schema: &TableSchema,
        keys: &[Vec<Value>],
        batch_size: usize,
    ) -> Result<u64> {
        if keys.is_empty() {
            return Ok(0);
        }
        let session = self.create_session().await?;

        let mut deleted = 0u64;
        let result = async {
            for chunk in keys.chunks(batch_size.max(1)) {
                let key_list: Vec<Json> = chunk
                    .iter()
                    .map(|key| Json::Array(key.iter().map(to_spanner_json).collect()))
                    .collect();
                let mutations = json!([{
                    "delete": {
                        "table": schema.table,
                        "keySet": { "keys": key_list },
                    }
                }]);
                self.commit(&session, mutations).await?;
                deleted += chunk.len() as u64;
                tracing::debug!(
                    batch = chunk.len(),
                    total = deleted,
                    "deleted Spanner batch"
                );
            }
            Ok::<(), Error>(())
        }
        .await;

        self.delete_session(&session).await;
        result?;
        Ok(deleted)
    }
}

/// Encode a neutral value as the JSON Spanner expects in a mutation.
fn to_spanner_json(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        // Spanner requires INT64 as a string.
        Value::Int64(i) => Json::String(i.to_string()),
        // serde_json can't hold non-finite floats (they'd silently become
        // null); Spanner's JSON encoding takes them as the strings below.
        Value::Float64(f) if !f.is_finite() => {
            let token = if f.is_nan() {
                "NaN"
            } else if *f > 0.0 {
                "Infinity"
            } else {
                "-Infinity"
            };
            Json::String(token.to_string())
        }
        Value::Float64(f) => Json::from(*f),
        Value::Numeric(s) => Json::String(s.clone()),
        Value::String(s) => Json::String(s.clone()),
        Value::Bytes(b) => {
            use base64::prelude::*;
            Json::String(BASE64_STANDARD.encode(b))
        }
        Value::Date(s) => Json::String(s.clone()),
        Value::Timestamp(s) => Json::String(s.clone()),
        // JSON columns take a JSON-encoded string.
        Value::Json(j) => Json::String(j.to_string()),
        Value::Array(items) => Json::Array(items.iter().map(to_spanner_json).collect()),
    }
}

fn cell_str(row: &[Json], idx: usize) -> Result<String> {
    match row.get(idx) {
        Some(Json::String(s)) => Ok(s.clone()),
        Some(other) => Ok(other.to_string()),
        None => Err(Error::schema(format!(
            "INFORMATION_SCHEMA row missing column at index {idx}"
        ))),
    }
}

// ---- Response model -------------------------------------------------------

struct Session {
    name: String,
}

#[derive(Deserialize)]
struct SessionResponse {
    name: String,
}

#[derive(Deserialize)]
struct ResultSet {
    #[serde(default)]
    metadata: Option<ResultSetMetadata>,
    #[serde(default)]
    rows: Option<Vec<Vec<Json>>>,
}

impl ResultSet {
    /// Decode the result set into neutral [`Row`]s using the column metadata.
    fn into_rows(self) -> Result<Vec<Row>> {
        let fields = self.metadata.map(|m| m.row_type.fields).unwrap_or_default();
        let mut out = Vec::new();
        for raw in self.rows.unwrap_or_default() {
            let mut row = Row::new();
            for (field, value) in fields.iter().zip(&raw) {
                row.insert(field.name.clone(), decode_spanner_value(&field.typ, value)?);
            }
            out.push(row);
        }
        Ok(out)
    }
}

#[derive(Deserialize)]
struct ResultSetMetadata {
    #[serde(rename = "rowType")]
    row_type: StructType,
}

#[derive(Deserialize, Default)]
struct StructType {
    #[serde(default)]
    fields: Vec<Field>,
}

#[derive(Deserialize)]
struct Field {
    #[serde(default)]
    name: String,
    #[serde(rename = "type")]
    typ: SpannerType,
}

#[derive(Deserialize, Clone)]
struct SpannerType {
    code: String,
    #[serde(rename = "arrayElementType", default)]
    array_element_type: Option<Box<SpannerType>>,
}

/// Decode one JSON-encoded Spanner value given its column type.
fn decode_spanner_value(typ: &SpannerType, v: &Json) -> Result<Value> {
    if v.is_null() {
        return Ok(Value::Null);
    }
    let as_str = || {
        v.as_str()
            .map(str::to_string)
            .unwrap_or_else(|| v.to_string())
    };
    let value = match typ.code.to_ascii_uppercase().as_str() {
        "BOOL" => Value::Bool(v.as_bool().unwrap_or_else(|| as_str() == "true")),
        "INT64" => Value::Int64(
            as_str()
                .parse()
                .map_err(|e| Error::schema(format!("bad INT64 from Spanner: {e}")))?,
        ),
        "FLOAT64" | "FLOAT32" => Value::Float64(match v.as_f64() {
            Some(f) => f,
            None => as_str()
                .parse()
                .map_err(|e| Error::schema(format!("bad FLOAT64 from Spanner: {e}")))?,
        }),
        "NUMERIC" => Value::Numeric(as_str()),
        "STRING" => Value::String(as_str()),
        "BYTES" => {
            use base64::prelude::*;
            Value::Bytes(
                BASE64_STANDARD
                    .decode(as_str())
                    .map_err(|e| Error::schema(format!("bad BYTES from Spanner: {e}")))?,
            )
        }
        "DATE" => Value::Date(as_str()),
        "TIMESTAMP" => Value::Timestamp(as_str()),
        "JSON" => Value::Json(serde_json::from_str(&as_str()).unwrap_or(Json::String(as_str()))),
        "ARRAY" => {
            let elem = typ
                .array_element_type
                .as_deref()
                .ok_or_else(|| Error::schema("ARRAY column missing arrayElementType"))?;
            let items = v
                .as_array()
                .ok_or_else(|| Error::schema("ARRAY value is not a JSON array"))?;
            Value::Array(
                items
                    .iter()
                    .map(|e| decode_spanner_value(elem, e))
                    .collect::<Result<_>>()?,
            )
        }
        // STRUCT and anything unrecognized: keep the raw JSON.
        _ => Value::Json(v.clone()),
    };
    Ok(value)
}

#[derive(Deserialize)]
struct CommitResponse {
    #[serde(rename = "commitTimestamp", default)]
    _commit_timestamp: Option<String>,
}

#[derive(Deserialize)]
struct Operation {
    #[serde(default)]
    name: String,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    error: Option<OperationStatus>,
}

#[derive(Deserialize)]
struct OperationStatus {
    #[serde(default)]
    code: i32,
    #[serde(default)]
    message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_tables_sql_uses_the_default_empty_schema_convention() {
        // Matches `read_schema_in`'s `TABLE_SCHEMA = ''` convention for
        // Spanner's (only) unnamed schema.
        let sql = LIST_TABLES_SQL.to_ascii_uppercase();
        assert!(sql.contains("BASE TABLE"));
        assert!(sql.contains("TABLE_CATALOG = ''"));
        assert!(sql.contains("TABLE_SCHEMA = ''"));
        assert!(sql.contains("ORDER BY TABLE_NAME"));
    }

    #[test]
    fn int64_is_encoded_as_string() {
        assert_eq!(to_spanner_json(&Value::Int64(42)), json!("42"));
    }

    #[test]
    fn floats_and_bools_keep_native_json() {
        assert_eq!(to_spanner_json(&Value::Float64(1.5)), json!(1.5));
        assert_eq!(to_spanner_json(&Value::Bool(true)), json!(true));
    }

    #[test]
    fn non_finite_floats_become_spanner_string_tokens() {
        // serde_json would otherwise turn these into `null`.
        assert_eq!(to_spanner_json(&Value::Float64(f64::NAN)), json!("NaN"));
        assert_eq!(
            to_spanner_json(&Value::Float64(f64::INFINITY)),
            json!("Infinity")
        );
        assert_eq!(
            to_spanner_json(&Value::Float64(f64::NEG_INFINITY)),
            json!("-Infinity")
        );
    }

    #[test]
    fn bytes_become_base64() {
        assert_eq!(to_spanner_json(&Value::Bytes(vec![1, 2, 3])), json!("AQID"));
    }

    #[test]
    fn json_value_is_stringified() {
        let v = Value::Json(json!({"a": 1}));
        assert_eq!(to_spanner_json(&v), json!("{\"a\":1}"));
    }

    #[test]
    fn parses_array_and_scalar_spanner_types() {
        assert_eq!(
            DataType::parse_spanner("STRING(MAX)").unwrap(),
            DataType::String
        );
        assert_eq!(DataType::parse_spanner("INT64").unwrap(), DataType::Int64);
        assert_eq!(
            DataType::parse_spanner("ARRAY<STRING(100)>").unwrap(),
            DataType::Array(Box::new(DataType::String))
        );
        assert_eq!(
            DataType::parse_spanner("NUMERIC").unwrap(),
            DataType::Numeric
        );
    }
}
