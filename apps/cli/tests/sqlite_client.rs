//! End-to-end tests for the SQLite client against a real database.
//!
//! SQLite is the only backend whose real client path can be exercised
//! hermetically: the engine is linked into the binary, so these run anywhere
//! `cargo test` runs — no Docker, no server, no credentials. Everything below
//! goes through the public [`DbClient`] surface against an actual database
//! file, which is what makes them worth having: the introspection query, the
//! decode table, and the generated UPSERT/DELETE are all validated against
//! SQLite itself rather than against our idea of it.

use db_tabula::client::{DbClient, SqliteClient};
use db_tabula::model::{DataType, Dialect, Value};

/// A temp database file that deletes itself on drop. Named per-process and
/// per-test so concurrently-running tests never share one.
struct TempDb(std::path::PathBuf);

impl TempDb {
    fn new(tag: &str) -> TempDb {
        let path = std::env::temp_dir().join(format!(
            "db-tabula-sqlite-test-{}-{tag}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        // The client deliberately refuses to create a database file (see
        // `SqliteClient::connect`), so the test creates an empty one itself —
        // which is also what a user would do.
        std::fs::File::create(&path).expect("create temp db file");
        TempDb(path)
    }

    fn path(&self) -> &str {
        self.0.to_str().expect("temp path is UTF-8")
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Open `db` and create a `users` table with one row.
async fn seeded(db: &TempDb) -> SqliteClient {
    let client = SqliteClient::connect(db.path(), 4)
        .await
        .expect("connect to temp db");
    client
        .execute(&[
            "CREATE TABLE users (\
               id INTEGER NOT NULL, \
               name TEXT, \
               score REAL, \
               active BOOLEAN, \
               created_at DATETIME, \
               payload BLOB, \
               PRIMARY KEY (id))"
                .to_string(),
            "INSERT INTO users (id, name, score, active, created_at, payload) \
             VALUES (1, 'ada', 9.5, 1, '2024-03-01T00:00:00+00:00', X'DEADBEEF')"
                .to_string(),
        ])
        .await
        .expect("create + seed");
    client
}

#[tokio::test]
async fn connect_refuses_a_path_that_does_not_exist() {
    let missing =
        std::env::temp_dir().join(format!("db-tabula-sqlite-absent-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&missing);

    // `SqliteClient` is not `Debug` (it holds a pool), so unwrap the error by
    // hand rather than via `expect_err`.
    let err = match SqliteClient::connect(missing.to_str().unwrap(), 1).await {
        Ok(_) => panic!("a nonexistent file must not be silently created"),
        Err(e) => e,
    };
    assert!(
        err.to_string().contains("does not exist"),
        "unhelpful error: {err}"
    );
    // The critical part: connecting must not have created the file.
    assert!(
        !missing.exists(),
        "connect() created a database file it was only asked to open"
    );
}

#[tokio::test]
async fn reads_back_a_table_design_including_key_order() {
    let db = TempDb::new("schema");
    let client = SqliteClient::connect(db.path(), 2).await.unwrap();
    client
        .execute(&["CREATE TABLE events (\
             b TEXT NOT NULL, \
             a INTEGER NOT NULL, \
             note TEXT, \
             PRIMARY KEY (a, b))"
            .to_string()])
        .await
        .unwrap();

    let schema = client.read_schema("events").await.unwrap();
    // Columns keep table order…
    assert_eq!(schema.column_names(), vec!["b", "a", "note"]);
    // …while the primary key keeps *key* order, which differs from it here.
    assert_eq!(schema.primary_key, vec!["a", "b"]);
    assert_eq!(schema.column("a").unwrap().data_type, DataType::Int64);
    assert_eq!(schema.column("note").unwrap().data_type, DataType::String);
    assert!(schema.column("note").unwrap().nullable);
    assert!(!schema.column("b").unwrap().nullable);
}

#[tokio::test]
async fn read_schema_reports_a_missing_table_as_not_found() {
    let db = TempDb::new("missing-table");
    let client = seeded(&db).await;
    let err = client.read_schema("no_such_table").await.unwrap_err();
    assert!(
        matches!(err, db_tabula::Error::TableNotFound { .. }),
        "expected TableNotFound, got: {err}"
    );
}

#[tokio::test]
async fn lists_user_tables_and_hides_sqlite_internals() {
    let db = TempDb::new("list");
    let client = seeded(&db).await;
    // AUTOINCREMENT forces SQLite to create the internal `sqlite_sequence`
    // table, so this asserts the exclusion against a real one.
    client
        .execute(&[
            "CREATE TABLE counters (id INTEGER PRIMARY KEY AUTOINCREMENT, n INTEGER)".to_string(),
            "INSERT INTO counters (n) VALUES (1)".to_string(),
            "CREATE VIEW active_users AS SELECT * FROM users".to_string(),
        ])
        .await
        .unwrap();

    let names: Vec<String> = client
        .list_tables()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(names, vec!["counters", "users"]);
}

/// The decode table, checked against what SQLite actually stores. This is the
/// test that would catch a wrong type name in `decode_sqlite`.
#[tokio::test]
async fn decodes_each_storage_class() {
    let db = TempDb::new("decode");
    let client = seeded(&db).await;

    let rows = client.query("SELECT * FROM users").await.unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];

    assert_eq!(row.get("id"), Some(&Value::Int64(1)));
    assert_eq!(row.get("name"), Some(&Value::String("ada".into())));
    assert_eq!(row.get("score"), Some(&Value::Float64(9.5)));
    assert_eq!(
        row.get("payload"),
        Some(&Value::Bytes(vec![0xDE, 0xAD, 0xBE, 0xEF]))
    );
    // A BOOLEAN-declared column round-trips as a bool, not as 0/1.
    assert_eq!(row.get("active"), Some(&Value::Bool(true)));
    // Timestamps have no SQLite storage class of their own: they come back as
    // the TEXT they were written as, for `convert::coerce` to narrow.
    assert_eq!(
        row.get("created_at"),
        Some(&Value::String("2024-03-01T00:00:00+00:00".into()))
    );

    // NULL wins over the column's declared type.
    client
        .execute(&["INSERT INTO users (id) VALUES (2)".to_string()])
        .await
        .unwrap();
    let rows = client
        .query("SELECT name, score, payload FROM users WHERE id = 2")
        .await
        .unwrap();
    assert_eq!(rows[0].get("name"), Some(&Value::Null));
    assert_eq!(rows[0].get("score"), Some(&Value::Null));
    assert_eq!(rows[0].get("payload"), Some(&Value::Null));
}

/// UPSERT must insert new keys and update existing ones in the same
/// statement — the behavior `sync` depends on.
#[tokio::test]
async fn upsert_inserts_then_updates_on_the_same_key() {
    let db = TempDb::new("upsert");
    let client = seeded(&db).await;
    let schema = client.read_schema("users").await.unwrap();

    // Row 1 already exists (name 'ada'); row 3 does not.
    let rows = vec![
        vec![
            Value::Int64(1),
            Value::String("ada lovelace".into()),
            Value::Float64(10.0),
            Value::Bool(false),
            Value::Timestamp("2024-03-02T00:00:00+00:00".into()),
            Value::Bytes(vec![0x01]),
        ],
        vec![
            Value::Int64(3),
            Value::String("grace".into()),
            Value::Float64(8.0),
            Value::Bool(true),
            Value::Timestamp("2024-03-03T00:00:00+00:00".into()),
            Value::Null,
        ],
    ];
    let written = client.upsert(&schema, &rows, 10).await.unwrap();
    assert_eq!(written, 2);

    let out = client
        .query("SELECT id, name, active FROM users ORDER BY id")
        .await
        .unwrap();
    assert_eq!(out.len(), 2);
    // The existing key was updated, not duplicated.
    assert_eq!(
        out[0].get("name"),
        Some(&Value::String("ada lovelace".into()))
    );
    assert_eq!(out[0].get("active"), Some(&Value::Bool(false)));
    // The new key was inserted.
    assert_eq!(out[1].get("id"), Some(&Value::Int64(3)));
    assert_eq!(out[1].get("name"), Some(&Value::String("grace".into())));
}

/// A composite key exercises the row-value `IN ((?,?),(?,?))` form that
/// `delete_sql` emits for SQLite.
#[tokio::test]
async fn deletes_by_composite_primary_key() {
    let db = TempDb::new("delete");
    let client = SqliteClient::connect(db.path(), 2).await.unwrap();
    client
        .execute(&[
            "CREATE TABLE pairs (a INTEGER NOT NULL, b TEXT NOT NULL, v TEXT, PRIMARY KEY (a, b))"
                .to_string(),
            "INSERT INTO pairs VALUES (1,'x','keep'),(1,'y','drop'),(2,'z','drop')".to_string(),
        ])
        .await
        .unwrap();
    let schema = client.read_schema("pairs").await.unwrap();

    let deleted = client
        .delete(
            &schema,
            &[
                vec![Value::Int64(1), Value::String("y".into())],
                vec![Value::Int64(2), Value::String("z".into())],
            ],
            10,
        )
        .await
        .unwrap();
    assert_eq!(deleted, 2);

    let left = client.query("SELECT v FROM pairs").await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].get("v"), Some(&Value::String("keep".into())));
}

#[tokio::test]
async fn explain_plans_without_executing_the_statement() {
    let db = TempDb::new("explain");
    let client = seeded(&db).await;

    let plan = client
        .explain("SELECT * FROM users WHERE id = 1")
        .await
        .unwrap();
    assert!(
        plan.to_ascii_uppercase().contains("USERS"),
        "plan does not mention the scanned table: {plan}"
    );

    // A planned DELETE must not actually delete anything.
    let _ = client.explain("DELETE FROM users").await.unwrap();
    let rows = client.query("SELECT id FROM users").await.unwrap();
    assert_eq!(rows.len(), 1, "EXPLAIN executed the statement");
}

#[tokio::test]
async fn explain_rejects_a_smuggled_second_statement() {
    let db = TempDb::new("explain-multi");
    let client = seeded(&db).await;
    assert!(client.explain("SELECT 1; DROP TABLE users").await.is_err());
    // The table is still there.
    assert!(client.read_schema("users").await.is_ok());
}

/// The convergence guarantee, end to end against SQLite itself: DDL rendered
/// from a design must introspect back as *that same design*. The unit tests
/// check `type_ddl`/`parse_sqlite` agree with each other; this checks they
/// also agree with SQLite, which is the one that decides what a declaration
/// actually means.
#[tokio::test]
async fn a_created_table_introspects_back_as_the_same_design() {
    use db_tabula::model::{Column, TableSchema};

    let db = TempDb::new("converge");
    let client = SqliteClient::connect(db.path(), 2).await.unwrap();

    // Every neutral type that SQLite has a declaration for. Json/Array are
    // left out: they are knowingly stored as TEXT and read back as String.
    let designed = TableSchema {
        table: "widgets".into(),
        columns: vec![
            Column {
                name: "id".into(),
                data_type: DataType::Int64,
                nullable: false,
            },
            Column {
                name: "flag".into(),
                data_type: DataType::Bool,
                nullable: false,
            },
            Column {
                name: "ratio".into(),
                data_type: DataType::Float64,
                nullable: true,
            },
            Column {
                name: "amount".into(),
                data_type: DataType::Numeric,
                nullable: true,
            },
            Column {
                name: "label".into(),
                data_type: DataType::String,
                nullable: true,
            },
            Column {
                name: "blob".into(),
                data_type: DataType::Bytes,
                nullable: true,
            },
            Column {
                name: "day".into(),
                data_type: DataType::Date,
                nullable: true,
            },
            Column {
                name: "at".into(),
                data_type: DataType::Timestamp,
                nullable: true,
            },
        ],
        primary_key: vec!["id".into()],
    };

    client
        .execute(&[designed.create_ddl(Dialect::Sqlite)])
        .await
        .expect("generated CREATE TABLE must be valid SQLite");

    let introspected = client.read_schema("widgets").await.unwrap();
    assert_eq!(
        introspected, designed,
        "a table created from this design did not read back as it"
    );
}

/// Pins SQLite's actual (lossy) handling of exact decimals, so the limitation
/// stays a documented, tested fact rather than a surprise.
///
/// A NUMERIC-affinity column converts any well-formed decimal *literal* to a
/// REAL at insert time — SQLite has no exact-decimal storage class at all — so
/// precision beyond an `f64` is lost before this client ever reads the value
/// back. Every backend has a decimal precision ceiling (SQL Server's
/// `DECIMAL(38,10)`, MySQL's `DECIMAL(65,30)`); SQLite's is just far lower.
/// Store exact decimals as TEXT if that matters for a given table.
#[tokio::test]
async fn numeric_columns_round_decimals_beyond_float_precision() {
    let db = TempDb::new("numeric");
    let client = SqliteClient::connect(db.path(), 2).await.unwrap();
    client
        .execute(&[
            "CREATE TABLE m (id INTEGER PRIMARY KEY, amount NUMERIC, exact TEXT)".to_string(),
            "INSERT INTO m VALUES (1, '12345678901234567890.123456789', \
             '12345678901234567890.123456789')"
                .to_string(),
        ])
        .await
        .unwrap();

    let rows = client.query("SELECT amount, exact FROM m").await.unwrap();
    // NUMERIC affinity: converted to a float, precision gone.
    assert_eq!(
        rows[0].get("amount"),
        Some(&Value::Float64(12345678901234567890.123456789))
    );
    // TEXT affinity: preserved exactly. This is the escape hatch.
    assert_eq!(
        rows[0].get("exact"),
        Some(&Value::String("12345678901234567890.123456789".into()))
    );
}

#[tokio::test]
async fn reports_its_dialect_as_sqlite() {
    let db = TempDb::new("dialect");
    let client = SqliteClient::connect(db.path(), 1).await.unwrap();
    assert_eq!(client.dialect(), Dialect::Sqlite);
    assert!(client.name().contains("Sqlite"));
    client.connect().await.expect("connectivity check");
}

#[tokio::test]
async fn in_memory_databases_are_usable_across_pool_checkouts() {
    // Each connection to `:memory:` gets its own private database, so a
    // multi-connection pool would hand back an empty one at random.
    // `SqliteClient` pins in-memory pools to a single connection; this proves
    // it, by writing and reading across separate checkouts.
    let client = SqliteClient::connect(":memory:", 8).await.unwrap();
    client
        .execute(&["CREATE TABLE t (id INTEGER PRIMARY KEY)".to_string()])
        .await
        .unwrap();
    client
        .execute(&["INSERT INTO t VALUES (1)".to_string()])
        .await
        .unwrap();
    let rows = client.query("SELECT id FROM t").await.unwrap();
    assert_eq!(rows.len(), 1);
}

/// The contract `query --limit` depends on: when a sink aborts the stream,
/// the client stops reading — it must not keep fetching (let alone deliver)
/// the rest of the result set. Chunks must also respect the requested size,
/// or a small limit would stall waiting for a big chunk to fill.
#[tokio::test]
async fn stream_query_stops_fetching_when_the_sink_aborts() {
    use db_tabula::model::Row;

    struct StopAfter {
        chunks: Vec<usize>,
        stop_at: usize,
    }
    impl db_tabula::client::RowSink for StopAfter {
        async fn receive(&mut self, rows: Vec<Row>) -> db_tabula::Result<()> {
            self.chunks.push(rows.len());
            if self.chunks.len() >= self.stop_at {
                return Err(db_tabula::Error::EarlyStop);
            }
            Ok(())
        }
    }

    let db = TempDb::new("stream-abort");
    let client = SqliteClient::connect(db.path(), 2).await.unwrap();
    client
        .execute(&["CREATE TABLE big (n INTEGER PRIMARY KEY)".to_string()])
        .await
        .unwrap();
    let values: Vec<String> = (0..1000).map(|i| format!("({i})")).collect();
    client
        .execute(&[format!("INSERT INTO big VALUES {}", values.join(","))])
        .await
        .unwrap();

    let mut sink = StopAfter {
        chunks: Vec::new(),
        stop_at: 3,
    };
    let err = client
        .stream_query("SELECT n FROM big ORDER BY n", 10, &mut sink)
        .await
        .unwrap_err();
    assert!(
        matches!(err, db_tabula::Error::EarlyStop),
        "abort must surface as the sentinel, got: {err}"
    );
    // Exactly 3 chunks of the requested size were delivered — the remaining
    // 970 rows were never handed to the sink.
    assert_eq!(sink.chunks, vec![10, 10, 10]);
}

/// `table_details` against real SQLite: composite index order, unique flags,
/// origin notes (pk / unique constraint / partial), expression terms, and
/// composite + implicit-PK foreign keys — the whole `\d`-style surface.
#[tokio::test]
async fn table_details_reports_indexes_and_foreign_keys() {
    use db_tabula::model::{ForeignKeyInfo, IndexInfo};

    let db = TempDb::new("details");
    let client = SqliteClient::connect(db.path(), 2).await.unwrap();
    client
        .execute(&[
            "CREATE TABLE teams (id INTEGER PRIMARY KEY, region TEXT, code TEXT, \
             UNIQUE (region, code))"
                .to_string(),
            // Composite FK (explicit columns) + single FK with implicit PK
            // reference; TEXT pk so the autoindex exists.
            "CREATE TABLE members (\
               id INTEGER NOT NULL PRIMARY KEY, \
               team_region TEXT, team_code TEXT, mentor_id INTEGER, \
               email TEXT, joined DATE, \
               FOREIGN KEY (team_region, team_code) REFERENCES teams (region, code), \
               FOREIGN KEY (mentor_id) REFERENCES members)"
                .to_string(),
            "CREATE UNIQUE INDEX idx_members_email ON members (email)".to_string(),
            // Composite, order matters (joined before email).
            "CREATE INDEX idx_members_joined ON members (joined, email)".to_string(),
            // Partial index.
            "CREATE INDEX idx_members_recent ON members (joined) WHERE joined > '2024-01-01'"
                .to_string(),
            // Expression index: no column name to report.
            "CREATE INDEX idx_members_email_lower ON members (lower(email))".to_string(),
        ])
        .await
        .unwrap();

    let details = client.table_details("members").await.unwrap();

    let by_name = |name: &str| -> &IndexInfo {
        details
            .indexes
            .iter()
            .find(|i| i.name == name)
            .unwrap_or_else(|| panic!("index {name} missing: {:?}", details.indexes))
    };
    let email = by_name("idx_members_email");
    assert!(email.unique);
    assert_eq!(email.columns, vec!["email"]);
    assert_eq!(email.note, None);

    let joined = by_name("idx_members_joined");
    assert!(!joined.unique);
    // Key order preserved, not alphabetical.
    assert_eq!(joined.columns, vec!["joined", "email"]);

    let recent = by_name("idx_members_recent");
    assert_eq!(recent.note.as_deref(), Some("partial"));

    let expr = by_name("idx_members_email_lower");
    assert_eq!(expr.columns, vec!["(expression)"]);

    // FKs: pragma lists them newest-first; order-insensitive assert.
    assert_eq!(details.foreign_keys.len(), 2);
    assert!(
        details.foreign_keys.contains(&ForeignKeyInfo {
            name: None,
            columns: vec!["team_region".into(), "team_code".into()],
            ref_table: "teams".into(),
            ref_columns: vec!["region".into(), "code".into()],
        }),
        "composite FK missing or misordered: {:?}",
        details.foreign_keys
    );
    // Implicit reference to the target PK: no ref columns reported.
    assert!(
        details.foreign_keys.contains(&ForeignKeyInfo {
            name: None,
            columns: vec!["mentor_id".into()],
            ref_table: "members".into(),
            ref_columns: vec![],
        }),
        "self/implicit FK missing: {:?}",
        details.foreign_keys
    );

    // The UNIQUE constraint on teams surfaces as a unique-constraint index.
    let teams = client.table_details("teams").await.unwrap();
    let uc = teams
        .indexes
        .iter()
        .find(|i| i.note.as_deref() == Some("unique constraint"))
        .expect("teams UNIQUE constraint index");
    assert!(uc.unique);
    assert_eq!(uc.columns, vec!["region", "code"]);

    // A table with no indexes/FKs reports empty, not an error.
    client
        .execute(&["CREATE TABLE bare (x INTEGER PRIMARY KEY)".to_string()])
        .await
        .unwrap();
    let bare = client.table_details("bare").await.unwrap();
    // INTEGER PRIMARY KEY is the rowid — no separate index exists.
    assert!(bare.is_empty(), "{bare:?}");

    // A missing table is also just "nothing" for pragmas — acceptable: the
    // schema command always resolves the table via read_schema first.
    let missing = client.table_details("no_such").await.unwrap();
    assert!(missing.is_empty());
}

/// The property `execute_atomic` exists for: a batch the user confirmed as one
/// action must not half-apply. `execute` deliberately does not promise this,
/// so both halves are asserted here — otherwise a future refactor could
/// collapse the two and nothing would notice.
#[tokio::test]
async fn execute_atomic_rolls_the_whole_batch_back() {
    let db = TempDb::new("atomic");
    let client = seeded(&db).await;

    async fn name(c: &SqliteClient) -> String {
        let rows = c
            .query("SELECT name FROM users WHERE id = 1")
            .await
            .unwrap();
        match rows[0].get("name") {
            Some(Value::String(s)) => s.clone(),
            other => panic!("expected text, got {other:?}"),
        }
    }
    assert_eq!(name(&client).await, "ada");

    // Second statement fails: `nope` is not a column. The first would have
    // committed under `execute`.
    let batch = vec![
        "UPDATE users SET name = 'grace' WHERE id = 1".to_string(),
        "UPDATE users SET nope = 1 WHERE id = 1".to_string(),
    ];

    let err = client.execute_atomic(&batch).await;
    assert!(err.is_err(), "the bad statement should fail the batch");
    assert_eq!(
        name(&client).await,
        "ada",
        "a failed atomic batch must leave the row untouched"
    );

    // And the same batch through `execute` does leave the first one applied —
    // the behaviour that made the grid editor unsafe.
    let _ = client.execute(&batch).await;
    assert_eq!(name(&client).await, "grace");

    // A batch that succeeds end to end still commits.
    client
        .execute_atomic(&[
            "UPDATE users SET name = 'hopper' WHERE id = 1".to_string(),
            "UPDATE users SET score = 10.0 WHERE id = 1".to_string(),
        ])
        .await
        .expect("clean batch commits");
    assert_eq!(name(&client).await, "hopper");
}

/// The bridge this project was missing: a *live database* read back as the
/// design IR that lint, diff, the ER layout and every emitter already speak.
/// Before this existed those tools could only ever be pointed at a file.
#[tokio::test]
async fn a_live_database_reads_back_as_the_design_ir() {
    let db = TempDb::new("introspect");
    let client = SqliteClient::connect(db.path(), 2).await.unwrap();
    client
        .execute(&[
            "CREATE TABLE teams (\
               id INTEGER PRIMARY KEY, \
               name TEXT NOT NULL)"
                .to_string(),
            "CREATE TABLE members (\
               id INTEGER PRIMARY KEY, \
               team_id INTEGER NOT NULL REFERENCES teams(id), \
               email TEXT NOT NULL, \
               nickname TEXT)"
                .to_string(),
            "CREATE UNIQUE INDEX members_email_idx ON members (email)".to_string(),
        ])
        .await
        .unwrap();

    let schema = db_tabula::introspect::schema(&client)
        .await
        .expect("introspect a live database into the IR");

    let names: Vec<&str> = schema.tables.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"teams"), "{names:?}");
    assert!(names.contains(&"members"), "{names:?}");

    let members = schema
        .tables
        .iter()
        .find(|t| t.name == "members")
        .expect("members table");

    // The detail the thin runtime model could not carry: relations, indexes
    // and per-column nullability.
    assert_eq!(members.foreign_keys.len(), 1, "{:?}", members.foreign_keys);
    assert_eq!(members.foreign_keys[0].ref_table, "teams");
    assert!(
        members.indexes.iter().any(|i| i.unique),
        "the unique index survived: {:?}",
        members.indexes
    );
    assert!(members.primary_key.is_some());
    let nickname = members
        .columns
        .iter()
        .find(|c| c.name == "nickname")
        .expect("nickname column");
    assert!(nickname.nullable);

    // And the payoff: the design tools now run against a real database.
    let findings = core_wasm::lint::lint(&schema, &core_wasm::lint::default_config());
    let _ = findings; // rule set is configurable; the point is that it runs.

    let dbml = core_wasm::emitters::dispatch(&schema, "dbml").expect("emit DBML from a live DB");
    assert!(dbml.contains("Table members"), "{dbml}");
    assert!(dbml.contains("Ref:"), "the relation reaches DBML: {dbml}");
}

/// `preview_write` has one job and it is a safety job: report the blast
/// radius of a write *without* writing. Both halves are asserted, because a
/// preview that silently committed would be worse than no preview at all.
#[tokio::test]
async fn preview_write_reports_the_row_count_and_writes_nothing() {
    let db = TempDb::new("preview");
    let client = seeded(&db).await;
    client
        .execute(&["INSERT INTO users (id, name) VALUES (2, 'grace'), (3, 'hopper')".to_string()])
        .await
        .unwrap();

    async fn count(c: &SqliteClient) -> i64 {
        match c.query("SELECT COUNT(*) AS n FROM users").await.unwrap()[0].get("n") {
            Some(Value::Int64(n)) => *n,
            other => panic!("expected a count, got {other:?}"),
        }
    }
    assert_eq!(count(&client).await, 3);

    // The unguarded DELETE every client eventually meets.
    let affected = client
        .preview_write(&["DELETE FROM users".to_string()])
        .await
        .expect("preview runs");
    assert_eq!(affected, 3, "the count is the database's own");
    assert_eq!(count(&client).await, 3, "preview must not write");

    // A targeted write reports only its own rows.
    let affected = client
        .preview_write(&["UPDATE users SET name = 'x' WHERE id = 1".to_string()])
        .await
        .unwrap();
    assert_eq!(affected, 1);

    // Multiple statements are previewed as one transaction and summed.
    let affected = client
        .preview_write(&[
            "UPDATE users SET name = 'a' WHERE id = 1".to_string(),
            "DELETE FROM users WHERE id >= 2".to_string(),
        ])
        .await
        .unwrap();
    assert_eq!(affected, 3);
    assert_eq!(count(&client).await, 3, "still nothing written");

    // A failing statement rolls back and surfaces the error rather than
    // reporting a partial count.
    assert!(client
        .preview_write(&["UPDATE users SET nope = 1".to_string()])
        .await
        .is_err());
    assert_eq!(count(&client).await, 3);
}
