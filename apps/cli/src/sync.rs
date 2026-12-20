//! Differential sync built on the [`crate::client::DbClient`] trait:
//! read → convert to the target design → UPSERT, with optional pruning of rows
//! that no longer exist in the source.

use std::collections::HashSet;

use crate::client::{DbClient, RowSink};
use crate::convert::convert_rows;
use crate::error::{Error, Result};
use crate::model::{Row, TableSchema, Value};

/// Outcome of a sync run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Rows read from the source.
    pub fetched: usize,
    /// Rows written (UPSERTed) to the target. Zero on a dry run.
    pub upserted: u64,
    /// Rows deleted from the target by pruning. Zero when pruning is off or on a
    /// dry run.
    pub deleted: u64,
    /// True if writes were skipped.
    pub dry_run: bool,
}

/// Drives a source client (queried for rows) into a target client (whose design
/// is introspected and into which rows are UPSERTed).
pub struct SyncEngine<S, T> {
    source: S,
    target: T,
    query: String,
    table: String,
    batch_size: usize,
    /// When true, rows present in the target but absent from the source result
    /// set are deleted after the upsert.
    prune: bool,
    /// Allow pruning to proceed when the source returned **zero rows**. Off
    /// by default: an empty source facing a non-empty target is overwhelmingly
    /// a broken source query (a typo'd WHERE, a renamed table), and pruning
    /// then means deleting the entire target — the one outcome a scheduled
    /// `sync --prune --yes` must never reach by accident.
    prune_empty_source: bool,
}

impl<S, T> SyncEngine<S, T>
where
    S: DbClient,
    T: DbClient,
{
    pub fn new(
        source: S,
        target: T,
        query: impl Into<String>,
        table: impl Into<String>,
        batch_size: usize,
        prune: bool,
    ) -> Self {
        SyncEngine {
            source,
            target,
            query: query.into(),
            table: table.into(),
            batch_size,
            prune,
            prune_empty_source: false,
        }
    }

    /// Permit pruning even when the source result set is empty — i.e. allow
    /// a sync to intentionally empty the target. Off by default; see the
    /// field's doc for why.
    pub fn allow_empty_source_prune(mut self, allow: bool) -> Self {
        self.prune_empty_source = allow;
        self
    }

    /// Run the sync. Source rows are **streamed** in chunks of `batch_size`:
    /// each chunk is converted to the target design and UPSERTed, so the full
    /// result set is never held in memory. With `dry_run`, each chunk is still
    /// fetched and converted (surfacing schema/type problems) but nothing is
    /// written. When pruning, the target's keys are streamed afterwards and the
    /// rows absent from the source are deleted (a dry run only reports the
    /// count).
    pub async fn run(&self, dry_run: bool) -> Result<SyncReport> {
        tracing::info!(
            source = %self.source.name(),
            target = %self.target.name(),
            table = %self.table,
            prune = self.prune,
            "starting sync"
        );

        // Read the target design first so a misconfigured target fails fast.
        let schema = self.target.read_schema(&self.table).await?;
        tracing::info!(
            table = %schema.table,
            columns = schema.columns.len(),
            primary_key = ?schema.primary_key,
            "target schema resolved"
        );

        let mut sink = UpsertSink {
            target: &self.target,
            schema: &schema,
            batch_size: self.batch_size,
            apply: !dry_run,
            collect_keys: self.prune,
            pk_idx: primary_key_indices(&schema)?,
            fetched: 0,
            upserted: 0,
            source_keys: HashSet::new(),
        };
        self.source
            .stream_query(&self.query, self.batch_size, &mut sink)
            .await?;
        let fetched = sink.fetched;
        let upserted = sink.upserted;
        tracing::info!(fetched, upserted, "streamed source into target");

        let deleted = if self.prune {
            let to_delete = self.scan_prunable(&schema, &sink.source_keys).await?;
            // The empty-source guard fires in dry runs too: a dry run's job
            // is to predict the real run, and the real run would refuse.
            if fetched == 0 && !to_delete.is_empty() && !self.prune_empty_source {
                return Err(Error::config(format!(
                    "refusing to prune: the source query returned 0 rows, so pruning \
                     would delete every row in `{}` ({} row(s)). If an empty source \
                     is intentional, allow it explicitly (CLI: --prune-empty); \
                     otherwise check the source query",
                    schema.table,
                    to_delete.len()
                )));
            }
            if dry_run {
                tracing::info!(prunable = to_delete.len(), "dry run: not deleting");
                0
            } else if to_delete.is_empty() {
                0
            } else {
                let n = self
                    .target
                    .delete(&schema, &to_delete, self.batch_size)
                    .await?;
                tracing::info!(deleted = n, "pruned rows absent from source");
                n
            }
        } else {
            0
        };

        tracing::info!(upserted, deleted, "sync complete");
        Ok(SyncReport {
            fetched,
            upserted,
            deleted,
            dry_run,
        })
    }

    /// Stream the target's current keys and return those not present in
    /// `source_keys` (the `key_repr` set built while streaming the source).
    async fn scan_prunable(
        &self,
        schema: &TableSchema,
        source_keys: &HashSet<String>,
    ) -> Result<Vec<Vec<Value>>> {
        let dialect = self.target.dialect();
        let pk_cols = schema
            .primary_key
            .iter()
            .map(|k| dialect.quote_ident(k))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {pk_cols} FROM {}",
            dialect.quote_ident(&schema.table)
        );

        let mut sink = PruneScanSink {
            schema,
            source_keys,
            to_delete: Vec::new(),
        };
        self.target
            .stream_query(&sql, self.batch_size, &mut sink)
            .await?;
        Ok(sink.to_delete)
    }
}

/// [`RowSink`] that converts each streamed source chunk to the target design
/// and UPSERTs it, optionally recording each row's primary-key `key_repr` (for
/// pruning) and counting rows.
struct UpsertSink<'a, T: DbClient> {
    target: &'a T,
    schema: &'a TableSchema,
    batch_size: usize,
    apply: bool,
    collect_keys: bool,
    pk_idx: Vec<usize>,
    fetched: usize,
    upserted: u64,
    source_keys: HashSet<String>,
}

impl<T: DbClient> RowSink for UpsertSink<'_, T> {
    async fn receive(&mut self, rows: Vec<Row>) -> Result<()> {
        self.fetched += rows.len();
        let converted = convert_rows(&rows, self.schema)?;
        if self.collect_keys {
            for row in &converted {
                let key: Vec<Value> = self.pk_idx.iter().map(|&i| row[i].clone()).collect();
                self.source_keys.insert(key_repr(&key));
            }
        }
        if self.apply {
            self.upserted += self
                .target
                .upsert(self.schema, &converted, self.batch_size)
                .await?;
        }
        Ok(())
    }
}

/// [`RowSink`] that scans streamed target keys and collects those absent from
/// the source-key set.
struct PruneScanSink<'a> {
    schema: &'a TableSchema,
    source_keys: &'a HashSet<String>,
    to_delete: Vec<Vec<Value>>,
}

impl RowSink for PruneScanSink<'_> {
    async fn receive(&mut self, rows: Vec<Row>) -> Result<()> {
        for row in &rows {
            let mut key = Vec::with_capacity(self.schema.primary_key.len());
            for name in &self.schema.primary_key {
                let v = row.get(name).ok_or_else(|| {
                    Error::schema(format!(
                        "target key column `{name}` missing from query result"
                    ))
                })?;
                key.push(v.clone());
            }
            if !self.source_keys.contains(&key_repr(&key)) {
                self.to_delete.push(key);
            }
        }
        Ok(())
    }
}

/// Resolve the column indices of the primary key within `schema.columns`.
fn primary_key_indices(schema: &TableSchema) -> Result<Vec<usize>> {
    schema
        .primary_key
        .iter()
        .map(|k| {
            schema
                .columns
                .iter()
                .position(|c| c.name.eq_ignore_ascii_case(k))
                .ok_or_else(|| Error::schema(format!("primary key column `{k}` not in columns")))
        })
        .collect()
}

/// Keys present in the target (`target_keys`) but not the source
/// (`source_keys`) — i.e. the rows pruning would delete.
pub fn keys_to_delete(source_keys: &[Vec<Value>], target_keys: &[Vec<Value>]) -> Vec<Vec<Value>> {
    let present: HashSet<String> = source_keys.iter().map(|k| key_repr(k)).collect();
    target_keys
        .iter()
        .filter(|k| !present.contains(&key_repr(k)))
        .cloned()
        .collect()
}

/// A canonical, type-tagged string for a key tuple, so keys can be compared in
/// a `HashSet` even though [`Value`] is not `Hash`/`Eq` (it holds `f64`).
fn key_repr(key: &[Value]) -> String {
    key.iter()
        .map(value_token)
        .collect::<Vec<_>>()
        .join("\u{1}")
}

fn value_token(v: &Value) -> String {
    let (tag, body) = match v {
        Value::Null => ("n", String::new()),
        Value::Bool(b) => ("b", b.to_string()),
        Value::Int64(i) => ("i", i.to_string()),
        Value::Float64(f) => ("f", f.to_string()),
        Value::Numeric(s) => ("d", s.clone()),
        Value::String(s) => ("s", s.clone()),
        Value::Bytes(b) => {
            use base64::prelude::*;
            ("y", BASE64_STANDARD.encode(b))
        }
        Value::Date(s) => ("D", s.clone()),
        Value::Timestamp(s) => ("T", s.clone()),
        Value::Json(j) => ("j", j.to_string()),
        Value::Array(items) => ("a", key_repr(items)),
    };
    format!("{tag}:{body}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::TableInfo;
    use crate::model::{Column, DataType, Dialect, Row, TableSchema};
    use std::cell::RefCell;

    struct StubSource {
        rows: Vec<Row>,
    }
    impl DbClient for StubSource {
        fn name(&self) -> String {
            "stub-source".into()
        }
        fn dialect(&self) -> Dialect {
            Dialect::BigQuery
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
            Ok(self.rows.clone())
        }
        async fn execute(&self, _s: &[String]) -> Result<()> {
            Err(Error::unsupported(self.name(), "execute"))
        }
        async fn upsert(&self, _: &TableSchema, _: &[Vec<Value>], _: usize) -> Result<u64> {
            Err(Error::unsupported(self.name(), "upsert"))
        }
        async fn delete(&self, _: &TableSchema, _: &[Vec<Value>], _: usize) -> Result<u64> {
            Err(Error::unsupported(self.name(), "delete"))
        }
    }

    struct StubTarget {
        schema: TableSchema,
        existing_keys: Vec<Row>,
        upserted: RefCell<Vec<Vec<Value>>>,
        deleted: RefCell<Vec<Vec<Value>>>,
    }
    impl DbClient for StubTarget {
        fn name(&self) -> String {
            "stub-target".into()
        }
        fn dialect(&self) -> Dialect {
            Dialect::Spanner
        }
        async fn table_details(&self, _table: &str) -> Result<crate::model::TableDetails> {
            Ok(crate::model::TableDetails::default())
        }
        async fn connect(&self) -> Result<()> {
            Ok(())
        }
        async fn read_schema(&self, _t: &str) -> Result<TableSchema> {
            Ok(self.schema.clone())
        }
        async fn list_tables(&self) -> Result<Vec<TableInfo>> {
            Err(Error::unsupported(self.name(), "list_tables"))
        }
        async fn explain(&self, _sql: &str) -> Result<String> {
            Err(Error::unsupported(self.name(), "explain"))
        }
        async fn query(&self, _sql: &str) -> Result<Vec<Row>> {
            Ok(self.existing_keys.clone())
        }
        async fn execute(&self, _s: &[String]) -> Result<()> {
            Ok(())
        }
        async fn upsert(
            &self,
            _schema: &TableSchema,
            rows: &[Vec<Value>],
            _batch_size: usize,
        ) -> Result<u64> {
            self.upserted.borrow_mut().extend_from_slice(rows);
            Ok(rows.len() as u64)
        }
        async fn delete(
            &self,
            _schema: &TableSchema,
            keys: &[Vec<Value>],
            _batch_size: usize,
        ) -> Result<u64> {
            self.deleted.borrow_mut().extend_from_slice(keys);
            Ok(keys.len() as u64)
        }
    }

    fn schema() -> TableSchema {
        TableSchema {
            table: "T".into(),
            columns: vec![
                Column {
                    name: "Id".into(),
                    data_type: DataType::Int64,
                    nullable: false,
                },
                Column {
                    name: "Name".into(),
                    data_type: DataType::String,
                    nullable: true,
                },
            ],
            primary_key: vec!["Id".into()],
        }
    }

    fn row(id: i64, name: &str) -> Row {
        let mut r = Row::new();
        r.insert("Id", Value::Int64(id));
        r.insert("Name", Value::String(name.into()));
        r
    }

    fn key_row(id: i64) -> Row {
        let mut r = Row::new();
        r.insert("Id", Value::Int64(id));
        r
    }

    #[test]
    fn keys_to_delete_finds_absent_targets() {
        let source = vec![vec![Value::Int64(1)], vec![Value::Int64(2)]];
        let target = vec![
            vec![Value::Int64(1)],
            vec![Value::Int64(2)],
            vec![Value::Int64(3)],
        ];
        let del = keys_to_delete(&source, &target);
        assert_eq!(del, vec![vec![Value::Int64(3)]]);
    }

    #[test]
    fn key_repr_distinguishes_types() {
        assert_ne!(
            key_repr(&[Value::Int64(1)]),
            key_repr(&[Value::String("1".into())])
        );
    }

    #[tokio::test]
    async fn runs_fetch_convert_upsert() {
        let source = StubSource {
            rows: vec![row(1, "a"), row(2, "b")],
        };
        let target = StubTarget {
            schema: schema(),
            existing_keys: vec![],
            upserted: RefCell::new(vec![]),
            deleted: RefCell::new(vec![]),
        };
        let engine = SyncEngine::new(source, target, "SELECT 1", "T", 10, false);

        let report = engine.run(false).await.unwrap();
        assert_eq!(report.fetched, 2);
        assert_eq!(report.upserted, 2);
        assert_eq!(report.deleted, 0);
        assert_eq!(engine.target.upserted.borrow().len(), 2);
    }

    #[tokio::test]
    async fn streams_source_across_multiple_chunks() {
        // 5 rows with batch_size 2 -> chunks of [2,2,1]; all must be upserted,
        // and pruning must see keys collected across every chunk.
        let source = StubSource {
            rows: (1..=5).map(|i| row(i, "x")).collect(),
        };
        let target = StubTarget {
            schema: schema(),
            existing_keys: vec![key_row(2), key_row(6)], // 6 is absent from source
            upserted: RefCell::new(vec![]),
            deleted: RefCell::new(vec![]),
        };
        let engine = SyncEngine::new(source, target, "SELECT 1", "T", 2, true);

        let report = engine.run(false).await.unwrap();
        assert_eq!(report.fetched, 5);
        assert_eq!(report.upserted, 5);
        assert_eq!(engine.target.upserted.borrow().len(), 5);
        // Only key 6 is pruned; key 2 is in the source (chunk 1).
        assert_eq!(report.deleted, 1);
        assert_eq!(
            engine.target.deleted.borrow().as_slice(),
            &[vec![Value::Int64(6)]]
        );
    }

    #[tokio::test]
    async fn prune_deletes_rows_absent_from_source() {
        let source = StubSource {
            rows: vec![row(1, "a"), row(2, "b")],
        };
        let target = StubTarget {
            schema: schema(),
            // Target currently has keys 1, 2, 3 — so 3 should be pruned.
            existing_keys: vec![key_row(1), key_row(2), key_row(3)],
            upserted: RefCell::new(vec![]),
            deleted: RefCell::new(vec![]),
        };
        let engine = SyncEngine::new(source, target, "SELECT 1", "T", 10, true);

        let report = engine.run(false).await.unwrap();
        assert_eq!(report.upserted, 2);
        assert_eq!(report.deleted, 1);
        assert_eq!(
            engine.target.deleted.borrow().as_slice(),
            &[vec![Value::Int64(3)]]
        );
    }

    /// The catastrophic case: an empty source (a typo'd WHERE, a renamed
    /// table) with prune on would delete the entire target. The engine must
    /// refuse — even under `--yes`, which gates the *prompt*, not this guard
    /// — and must leave the target untouched.
    #[tokio::test]
    async fn empty_source_prune_is_refused_and_deletes_nothing() {
        let source = StubSource { rows: vec![] };
        let target = StubTarget {
            schema: schema(),
            existing_keys: vec![key_row(1), key_row(2), key_row(3)],
            upserted: RefCell::new(vec![]),
            deleted: RefCell::new(vec![]),
        };
        let engine = SyncEngine::new(source, target, "SELECT 1", "T", 10, true);

        let err = engine.run(false).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("0 rows"), "message must explain: {msg}");
        // The override is labeled as a CLI flag: this same engine error is
        // shown verbatim by the desktop app, whose UI has no such flag — the
        // label keeps the message truthful there.
        assert!(
            msg.contains("(CLI: --prune-empty)"),
            "must name the override and mark it as CLI: {msg}"
        );
        assert!(engine.target.deleted.borrow().is_empty(), "nothing deleted");
        assert!(engine.target.upserted.borrow().is_empty());
    }

    /// A dry run predicts the real run, so it surfaces the same refusal.
    #[tokio::test]
    async fn empty_source_prune_refusal_fires_in_dry_run_too() {
        let source = StubSource { rows: vec![] };
        let target = StubTarget {
            schema: schema(),
            existing_keys: vec![key_row(1)],
            upserted: RefCell::new(vec![]),
            deleted: RefCell::new(vec![]),
        };
        let engine = SyncEngine::new(source, target, "SELECT 1", "T", 10, true);
        assert!(engine.run(true).await.is_err());
    }

    /// The explicit override exists for the rare intentional full wipe.
    #[tokio::test]
    async fn allow_empty_source_prune_overrides_the_guard() {
        let source = StubSource { rows: vec![] };
        let target = StubTarget {
            schema: schema(),
            existing_keys: vec![key_row(1), key_row(2)],
            upserted: RefCell::new(vec![]),
            deleted: RefCell::new(vec![]),
        };
        let engine = SyncEngine::new(source, target, "SELECT 1", "T", 10, true)
            .allow_empty_source_prune(true);
        let report = engine.run(false).await.unwrap();
        assert_eq!(report.deleted, 2);
    }

    /// Empty source + empty target + prune is a no-op, not an error — there
    /// is nothing the guard is protecting.
    #[tokio::test]
    async fn empty_source_with_empty_target_prunes_nothing_without_error() {
        let source = StubSource { rows: vec![] };
        let target = StubTarget {
            schema: schema(),
            existing_keys: vec![],
            upserted: RefCell::new(vec![]),
            deleted: RefCell::new(vec![]),
        };
        let engine = SyncEngine::new(source, target, "SELECT 1", "T", 10, true);
        let report = engine.run(false).await.unwrap();
        assert_eq!(report.deleted, 0);
    }

    #[tokio::test]
    async fn dry_run_skips_upsert_and_delete() {
        let source = StubSource {
            rows: vec![row(1, "a")],
        };
        let target = StubTarget {
            schema: schema(),
            existing_keys: vec![key_row(1), key_row(9)],
            upserted: RefCell::new(vec![]),
            deleted: RefCell::new(vec![]),
        };
        let engine = SyncEngine::new(source, target, "SELECT 1", "T", 10, true);

        let report = engine.run(true).await.unwrap();
        assert_eq!(report.fetched, 1);
        assert_eq!(report.upserted, 0);
        assert_eq!(report.deleted, 0);
        assert!(report.dry_run);
        assert!(engine.target.upserted.borrow().is_empty());
        assert!(engine.target.deleted.borrow().is_empty());
    }
}
