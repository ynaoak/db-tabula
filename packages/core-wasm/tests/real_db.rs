/// Real-database integration tests.
///
/// These tests apply emitter-generated DDL to live PostgreSQL / MySQL databases
/// and verify the SQL is accepted without errors.  They are **skipped
/// automatically** when the connection env-vars are absent, so a plain
/// `cargo test` works without any databases.
///
/// Set these to run locally (or they are injected by the CI workflow):
///   DB_TABULA_PG_URL=postgres://dbt:dbt@localhost:5432/e2e
///   DB_TABULA_MY_URL=mysql://root:root@localhost:3306/e2e
use core_wasm::{emitters, parsers};
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

// Monotonic counter so each test gets a unique schema / database name.
static COUNTER: AtomicU32 = AtomicU32::new(0);

const FIXTURES_PG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/postgres");
const FIXTURES_MY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/mysql");

// ─── env helpers ─────────────────────────────────────────────────────────────

fn pg_url() -> Option<String> {
    std::env::var("DB_TABULA_PG_URL").ok()
}

fn my_url() -> Option<String> {
    std::env::var("DB_TABULA_MY_URL").ok()
}

/// Parse `mysql://user:pass@host:port/db` into (host, port, user, pass, db).
fn parse_mysql_url(url: &str) -> (&str, &str, &str, &str, &str) {
    let s = url.strip_prefix("mysql://").unwrap_or(url);
    let (userinfo, hostdb) = s.split_once('@').expect("mysql URL missing @");
    let (user, pass) = userinfo.split_once(':').unwrap_or((userinfo, ""));
    let (hostport, db) = hostdb.split_once('/').expect("mysql URL missing /db");
    let (host, port) = hostport.split_once(':').unwrap_or((hostport, "3306"));
    (host, port, user, pass, db)
}

// ─── DB executors ─────────────────────────────────────────────────────────────

/// Stream `sql` to `psql` via stdin (supports multi-statement DDL and
/// semicolons freely; avoids shell quoting issues).
fn psql_exec(url: &str, sql: &str) -> Result<(), String> {
    let mut child = Command::new("psql")
        .args([url, "--no-psqlrc", "-v", "ON_ERROR_STOP=1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("psql spawn: {e}"))?;

    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(sql.as_bytes())
        .map_err(|e| format!("psql stdin: {e}"))?;

    let out = child
        .wait_with_output()
        .map_err(|e| format!("psql wait: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "psql exited {:?}\n{}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

/// Stream `sql` to the `mysql` CLI via stdin.
fn mysql_exec(url: &str, sql: &str) -> Result<(), String> {
    let (host, port, user, pass, db) = parse_mysql_url(url);

    let mut child = Command::new("mysql")
        .args([
            &format!("-h{host}"),
            &format!("-P{port}"),
            &format!("-u{user}"),
            &format!("-p{pass}"),
            "--default-character-set=utf8mb4",
            db,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("mysql spawn: {e}"))?;

    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(sql.as_bytes())
        .map_err(|e| format!("mysql stdin: {e}"))?;

    let out = child
        .wait_with_output()
        .map_err(|e| format!("mysql wait: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "mysql exited {:?}\n{}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

// ─── Isolation helpers ────────────────────────────────────────────────────────

/// Return a unique schema name for this call.
fn next_pg_schema() -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("_rdb_{n}")
}

/// Return a unique database name for this call.
fn next_mysql_db() -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("_rdb_{n}")
}

/// Wrap `ddl` in a disposable PostgreSQL schema created inside a transaction,
/// so that the schema and all tables are rolled back on completion regardless
/// of success or failure.
fn pg_with_schema(url: &str, schema: &str, ddl: &str) -> Result<(), String> {
    let sql = format!(
        "BEGIN;\n\
         CREATE SCHEMA {schema};\n\
         SET LOCAL search_path TO {schema};\n\
         {ddl}\n\
         ROLLBACK;"
    );
    psql_exec(url, &sql)
}

/// Run `ddl` inside a fresh MySQL database, then drop it even on failure.
fn mysql_with_db(url: &str, db_name: &str, ddl: &str) -> Result<(), String> {
    let (host, port, user, pass, _root_db) = parse_mysql_url(url);

    // Create the scratch database using the root connection.
    let create_sql = format!("CREATE DATABASE IF NOT EXISTS `{db_name}`;");
    mysql_exec(
        &format!("mysql://{user}:{pass}@{host}:{port}/mysql"),
        &create_sql,
    )?;

    // Apply the DDL inside the scratch database.
    let result = mysql_exec(
        &format!("mysql://{user}:{pass}@{host}:{port}/{db_name}"),
        ddl,
    );

    // Always drop the scratch database.
    let drop_sql = format!("DROP DATABASE IF EXISTS `{db_name}`;");
    let _ = mysql_exec(
        &format!("mysql://{user}:{pass}@{host}:{port}/mysql"),
        &drop_sql,
    );

    result
}

// ─── Fixture helpers ─────────────────────────────────────────────────────────

fn fixture_files(dir: &str) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .expect("fixtures dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "sql"))
        .collect();
    files.sort();
    files
}

fn parse_and_emit(src: &str, src_dialect: &str, dst_dialect: &str) -> String {
    let schema =
        parsers::dispatch(src, src_dialect).unwrap_or_else(|e| panic!("parse({src_dialect}): {e}"));
    emitters::dispatch(&schema, dst_dialect).unwrap_or_else(|e| panic!("emit({dst_dialect}): {e}"))
}

// ─── Tests ────────────────────────────────────────────────────────────────────

/// Apply every PostgreSQL fixture to a live PG instance.
#[test]
fn pg_fixtures_apply_to_postgres() {
    let url = match pg_url() {
        Some(u) => u,
        None => return,
    };
    let files = fixture_files(FIXTURES_PG);
    let total = files.len();
    for (i, path) in files.iter().enumerate() {
        let src = fs::read_to_string(path).expect("read fixture");
        let ddl = parse_and_emit(&src, "postgres", "postgres");
        let schema = next_pg_schema();
        pg_with_schema(&url, &schema, &ddl).unwrap_or_else(|e| {
            panic!(
                "[{}/{total}] PG fixture '{}' failed: {e}\nEmitted DDL:\n{ddl}",
                i + 1,
                path.file_name().unwrap().to_string_lossy()
            )
        });
    }
    eprintln!("pg_fixtures_apply_to_postgres: {total} fixtures OK");
}

/// Apply every MySQL fixture to a live MySQL instance.
#[test]
fn mysql_fixtures_apply_to_mysql() {
    let url = match my_url() {
        Some(u) => u,
        None => return,
    };
    let files = fixture_files(FIXTURES_MY);
    let total = files.len();
    for (i, path) in files.iter().enumerate() {
        let src = fs::read_to_string(path).expect("read fixture");
        let ddl = parse_and_emit(&src, "mysql", "mysql");
        let db_name = next_mysql_db();
        mysql_with_db(&url, &db_name, &ddl).unwrap_or_else(|e| {
            panic!(
                "[{}/{total}] MySQL fixture '{}' failed: {e}\nEmitted DDL:\n{ddl}",
                i + 1,
                path.file_name().unwrap().to_string_lossy()
            )
        });
    }
    eprintln!("mysql_fixtures_apply_to_mysql: {total} fixtures OK");
}

/// Convert PostgreSQL fixtures to MySQL DDL and apply to a live MySQL instance.
#[test]
fn pg_to_mysql_cross_apply() {
    let url = match my_url() {
        Some(u) => u,
        None => return,
    };
    // Use a representative subset (avoids PG-only types with no MySQL mapping).
    let files: Vec<PathBuf> = fixture_files(FIXTURES_PG)
        .into_iter()
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            // Skip fixtures with PG-specific types that cannot be applied to MySQL:
            // arrays, certain enum usages, partial indexes, etc.
            !matches!(name.as_ref(), "09_arrays.sql" | "20_multi_schema.sql")
        })
        .collect();

    let total = files.len();
    for (i, path) in files.iter().enumerate() {
        let src = fs::read_to_string(path).expect("read fixture");
        let ddl = parse_and_emit(&src, "postgres", "mysql");
        let db_name = next_mysql_db();
        mysql_with_db(&url, &db_name, &ddl).unwrap_or_else(|e| {
            panic!(
                "[{}/{total}] PG→MySQL '{}' failed: {e}\nEmitted DDL:\n{ddl}",
                i + 1,
                path.file_name().unwrap().to_string_lossy()
            )
        });
    }
    eprintln!("pg_to_mysql_cross_apply: {total} fixtures OK");
}

/// Convert MySQL fixtures to PostgreSQL DDL and apply to a live PG instance.
#[test]
fn mysql_to_pg_cross_apply() {
    let url = match pg_url() {
        Some(u) => u,
        None => return,
    };
    // Skip fixtures with MySQL-only features (binary blobs, generated columns)
    // that our emitter marks as warnings / falls back to TEXT.
    let files: Vec<PathBuf> = fixture_files(FIXTURES_MY)
        .into_iter()
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            !matches!(
                name.as_ref(),
                "10_binary_blob.sql" | "14_generated_column.sql" | "20_schema_qualified.sql"
            )
        })
        .collect();

    let total = files.len();
    for (i, path) in files.iter().enumerate() {
        let src = fs::read_to_string(path).expect("read fixture");
        let ddl = parse_and_emit(&src, "mysql", "postgres");
        let schema = next_pg_schema();
        pg_with_schema(&url, &schema, &ddl).unwrap_or_else(|e| {
            panic!(
                "[{}/{total}] MySQL→PG '{}' failed: {e}\nEmitted DDL:\n{ddl}",
                i + 1,
                path.file_name().unwrap().to_string_lossy()
            )
        });
    }
    eprintln!("mysql_to_pg_cross_apply: {total} fixtures OK");
}
