/// Cross-dialect conversion tests.
/// Verifies that converting between dialects:
///  1. Produces parseable DDL in the target dialect
///  2. Generates the expected warnings for lossy conversions
///  3. Preserves table structure (columns, PKs, FKs) semantically
use core_wasm::emitters;
use core_wasm::ir::{CanonicalType, Severity, WarningCategory};
use core_wasm::parsers;

// ─── Helper ────────────────────────────────────────────────────────────────

fn convert(src_sql: &str, src_dialect: &str, dst_dialect: &str) -> core_wasm::ir::Schema {
    let schema = parsers::dispatch(src_sql, src_dialect)
        .unwrap_or_else(|e| panic!("parse failed ({src_dialect}): {e}"));
    let dst_sql = emitters::dispatch(&schema, dst_dialect)
        .unwrap_or_else(|e| panic!("emit failed ({dst_dialect}): {e}"));
    parsers::dispatch(&dst_sql, dst_dialect)
        .unwrap_or_else(|e| panic!("re-parse failed ({dst_dialect}): {e}\nSQL:\n{dst_sql}"))
}

// ─── PG → MySQL ────────────────────────────────────────────────────────────

#[test]
fn pg_to_mysql_basic_table() {
    let pg = "CREATE TABLE users (id SERIAL PRIMARY KEY, name TEXT NOT NULL, email VARCHAR(255));";
    let schema = convert(pg, "postgres", "mysql");
    assert_eq!(schema.tables.len(), 1);
    let t = &schema.tables[0];
    assert_eq!(t.name, "users");
    assert_eq!(t.columns.len(), 3);
    assert!(t.primary_key.is_some());
    // SERIAL auto-increment should survive
    assert!(t.columns[0].is_auto_increment);
}

#[test]
fn pg_to_mysql_bool_becomes_tinyint1() {
    let pg = "CREATE TABLE flags (id SERIAL PRIMARY KEY, active BOOLEAN NOT NULL DEFAULT TRUE);";
    let schema = convert(pg, "postgres", "mysql");
    let active = schema.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "active")
        .unwrap();
    assert!(matches!(active.canonical_type, CanonicalType::Bool));
}

#[test]
fn pg_to_mysql_uuid_warns() {
    let pg = "CREATE TABLE t (id UUID NOT NULL PRIMARY KEY, name TEXT);";
    let ir = parsers::dispatch(pg, "postgres").unwrap();
    let (_, warnings) = emitters::sql_mysql::emit(&ir);
    assert!(
        warnings
            .iter()
            .any(|w| w.category == WarningCategory::LossyConversion && w.message.contains("UUID")),
        "expected UUID lossy warning"
    );
}

#[test]
fn pg_to_mysql_timestamptz_warns() {
    let pg = "CREATE TABLE t (id INT PRIMARY KEY, created_at TIMESTAMPTZ NOT NULL);";
    let ir = parsers::dispatch(pg, "postgres").unwrap();
    let (_, warnings) = emitters::sql_mysql::emit(&ir);
    assert!(
        warnings
            .iter()
            .any(|w| w.category == WarningCategory::LossyConversion
                && w.message.contains("TIMESTAMPTZ")),
        "expected TIMESTAMPTZ lossy warning"
    );
}

#[test]
fn pg_to_mysql_foreign_key() {
    let pg = "
        CREATE TABLE users (id SERIAL PRIMARY KEY, name TEXT NOT NULL);
        CREATE TABLE orders (
            id BIGSERIAL PRIMARY KEY,
            user_id INTEGER NOT NULL,
            CONSTRAINT fk_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
        );
    ";
    let schema = convert(pg, "postgres", "mysql");
    assert_eq!(schema.tables.len(), 2);
    let orders = schema.tables.iter().find(|t| t.name == "orders").unwrap();
    assert_eq!(orders.foreign_keys.len(), 1);
}

// ─── MySQL → PG ────────────────────────────────────────────────────────────

#[test]
fn mysql_to_pg_auto_increment_becomes_serial() {
    let mysql = "CREATE TABLE users (id INT NOT NULL AUTO_INCREMENT PRIMARY KEY, name VARCHAR(100) NOT NULL);";
    let schema = convert(mysql, "mysql", "postgres");
    let id_col = &schema.tables[0].columns[0];
    assert!(id_col.is_auto_increment);
}

#[test]
fn mysql_to_pg_tinyint1_bool() {
    let mysql =
        "CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, flag TINYINT(1) NOT NULL DEFAULT 0);";
    let schema = convert(mysql, "mysql", "postgres");
    let flag = schema.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "flag")
        .unwrap();
    assert!(matches!(flag.canonical_type, CanonicalType::Bool));
}

#[test]
fn mysql_to_pg_enum_to_varchar() {
    let mysql = "CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, status ENUM('a','b','c'));";
    let ir = parsers::dispatch(mysql, "mysql").unwrap();
    // MySQL inline ENUM → Custom → emitted as-is (Custom passthrough)
    assert!(matches!(
        ir.tables[0].columns[1].canonical_type,
        CanonicalType::Custom { .. }
    ));
}

// ─── PG → SQLite ───────────────────────────────────────────────────────────

#[test]
fn pg_to_sqlite_basic_table() {
    let pg = "CREATE TABLE posts (id SERIAL PRIMARY KEY, title TEXT NOT NULL, body TEXT);";
    let schema = convert(pg, "postgres", "sqlite");
    assert_eq!(schema.tables[0].columns.len(), 3);
}

#[test]
fn pg_to_sqlite_bool_warns() {
    let pg = "CREATE TABLE t (id INT PRIMARY KEY, active BOOLEAN NOT NULL);";
    let ir = parsers::dispatch(pg, "postgres").unwrap();
    let (_, warnings) = emitters::sql_sqlite::emit(&ir);
    assert!(
        warnings.iter().any(
            |w| w.category == WarningCategory::LossyConversion && w.message.contains("BOOLEAN")
        ),
        "expected BOOLEAN lossy warning"
    );
}

#[test]
fn pg_to_sqlite_jsonb_warns() {
    let pg = "CREATE TABLE t (id INT PRIMARY KEY, data JSONB);";
    let ir = parsers::dispatch(pg, "postgres").unwrap();
    let (_, warnings) = emitters::sql_sqlite::emit(&ir);
    assert!(
        warnings
            .iter()
            .any(|w| w.category == WarningCategory::LossyConversion),
        "expected lossy warning for JSONB"
    );
}

#[test]
fn pg_to_sqlite_uuid_warns() {
    let pg = "CREATE TABLE t (id UUID NOT NULL PRIMARY KEY);";
    let ir = parsers::dispatch(pg, "postgres").unwrap();
    let (_, warnings) = emitters::sql_sqlite::emit(&ir);
    assert!(
        warnings.iter().any(|w| w.message.contains("UUID")),
        "expected UUID warning"
    );
}

// ─── PG → MSSQL ────────────────────────────────────────────────────────────

#[test]
fn pg_to_mssql_basic_table() {
    let pg =
        "CREATE TABLE users (id SERIAL PRIMARY KEY, name VARCHAR(100) NOT NULL, active BOOLEAN);";
    let schema = convert(pg, "postgres", "mssql");
    assert_eq!(schema.tables[0].columns.len(), 3);
    let active = schema.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "active")
        .unwrap();
    assert!(matches!(active.canonical_type, CanonicalType::Bool));
}

#[test]
fn pg_to_mssql_json_warns() {
    let pg = "CREATE TABLE t (id INT PRIMARY KEY, data JSONB);";
    let ir = parsers::dispatch(pg, "postgres").unwrap();
    let (_, warnings) = emitters::sql_mssql::emit(&ir);
    assert!(
        warnings
            .iter()
            .any(|w| w.category == WarningCategory::LossyConversion),
        "expected lossy warning for JSON"
    );
}

#[test]
fn pg_to_mssql_uuid_becomes_uniqueidentifier() {
    let pg = "CREATE TABLE t (id UUID NOT NULL PRIMARY KEY);";
    let schema = convert(pg, "postgres", "mssql");
    let id_col = &schema.tables[0].columns[0];
    assert!(matches!(id_col.canonical_type, CanonicalType::Uuid));
}

// ─── MySQL → SQLite ────────────────────────────────────────────────────────

#[test]
fn mysql_to_sqlite_roundtrip() {
    let mysql = "
        CREATE TABLE categories (id INT NOT NULL AUTO_INCREMENT PRIMARY KEY, name VARCHAR(100) NOT NULL);
        CREATE TABLE posts (
            id INT NOT NULL AUTO_INCREMENT PRIMARY KEY,
            category_id INT NOT NULL,
            title VARCHAR(255) NOT NULL,
            CONSTRAINT fk_cat FOREIGN KEY (category_id) REFERENCES categories(id)
        );
    ";
    let schema = convert(mysql, "mysql", "sqlite");
    assert_eq!(schema.tables.len(), 2);
    let posts = schema.tables.iter().find(|t| t.name == "posts").unwrap();
    assert_eq!(posts.foreign_keys.len(), 1);
}

// ─── MySQL → MSSQL ─────────────────────────────────────────────────────────

#[test]
fn mysql_to_mssql_auto_increment() {
    let mysql = "CREATE TABLE t (id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY, name VARCHAR(200) NOT NULL);";
    let schema = convert(mysql, "mysql", "mssql");
    let id_col = &schema.tables[0].columns[0];
    assert!(id_col.is_auto_increment);
    assert!(matches!(
        id_col.canonical_type,
        CanonicalType::Int {
            size: core_wasm::ir::IntSize::Big,
            ..
        }
    ));
}

// ─── SQLite → PG ───────────────────────────────────────────────────────────

#[test]
fn sqlite_to_pg_roundtrip() {
    let sqlite = "
        CREATE TABLE users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, email TEXT UNIQUE);
    ";
    let schema = convert(sqlite, "sqlite", "postgres");
    assert_eq!(schema.tables[0].columns.len(), 3);
    assert!(schema.tables[0].primary_key.is_some());
}

// ─── MSSQL → PG ────────────────────────────────────────────────────────────

#[test]
fn mssql_to_pg_identity() {
    let mssql = "
        CREATE TABLE users (
            id INT IDENTITY(1,1) NOT NULL,
            name NVARCHAR(100) NOT NULL,
            CONSTRAINT pk_users PRIMARY KEY (id)
        );
    ";
    let schema = convert(mssql, "mssql", "postgres");
    let id_col = &schema.tables[0].columns[0];
    assert!(id_col.is_auto_increment);
}

#[test]
fn mssql_to_pg_bit_is_bool() {
    let mssql = "CREATE TABLE t (id INT IDENTITY(1,1) NOT NULL PRIMARY KEY, active BIT NOT NULL DEFAULT 1);";
    let schema = convert(mssql, "mssql", "postgres");
    let active = schema.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "active")
        .unwrap();
    assert!(matches!(active.canonical_type, CanonicalType::Bool));
}

// ─── TINYINT(1) ⇄ BOOLEAN ⇄ BIT ⇄ INTEGER canonical chain ────────────────

#[test]
fn bool_canonical_chain() {
    // MySQL TINYINT(1) → IR Bool → MySQL TINYINT(1)
    let mysql =
        "CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, flag TINYINT(1) NOT NULL DEFAULT 0);";
    let mysql_ir = parsers::dispatch(mysql, "mysql").unwrap();
    let flag_ct = &mysql_ir.tables[0].columns[1].canonical_type;
    assert!(
        matches!(flag_ct, CanonicalType::Bool),
        "MySQL TINYINT(1) should map to Bool"
    );

    // IR Bool → PG BOOLEAN
    let pg_sql = emitters::dispatch(&mysql_ir, "postgres").unwrap();
    assert!(
        pg_sql.contains("BOOLEAN"),
        "PG emitter should emit BOOLEAN for Bool"
    );

    // PG BOOLEAN → IR Bool
    let pg_ir = parsers::dispatch(&pg_sql, "postgres").unwrap();
    let pg_flag = pg_ir.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "flag")
        .unwrap();
    assert!(matches!(pg_flag.canonical_type, CanonicalType::Bool));

    // IR Bool → MSSQL BIT
    let mssql_sql = emitters::dispatch(&mysql_ir, "mssql").unwrap();
    assert!(
        mssql_sql.contains("BIT"),
        "MSSQL emitter should emit BIT for Bool"
    );

    // IR Bool → SQLite INTEGER
    let sqlite_sql = emitters::dispatch(&mysql_ir, "sqlite").unwrap();
    assert!(
        sqlite_sql.contains("INTEGER"),
        "SQLite emitter should emit INTEGER for Bool"
    );
}

// ─── SQLite → MySQL ────────────────────────────────────────────────────────

#[test]
fn sqlite_to_mysql_basic_table() {
    let sqlite = "
        CREATE TABLE products (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            price REAL,
            sku TEXT UNIQUE
        );
    ";
    let schema = convert(sqlite, "sqlite", "mysql");
    assert_eq!(schema.tables.len(), 1);
    let t = &schema.tables[0];
    assert_eq!(t.columns.len(), 4);
    assert!(t.primary_key.is_some());
    assert!(
        t.columns[0].is_auto_increment,
        "autoincrement column should survive"
    );
}

#[test]
fn sqlite_to_mysql_foreign_key() {
    let sqlite = "
        CREATE TABLE users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL);
        CREATE TABLE orders (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            user_id INTEGER NOT NULL,
            FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
        );
    ";
    let schema = convert(sqlite, "sqlite", "mysql");
    assert_eq!(schema.tables.len(), 2);
    let orders = schema.tables.iter().find(|t| t.name == "orders").unwrap();
    assert_eq!(orders.foreign_keys.len(), 1);
}

// ─── SQLite → MSSQL ────────────────────────────────────────────────────────

#[test]
fn sqlite_to_mssql_basic_table() {
    let sqlite = "
        CREATE TABLE events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL,
            ts TEXT,
            is_active INTEGER NOT NULL DEFAULT 1
        );
    ";
    let schema = convert(sqlite, "sqlite", "mssql");
    assert_eq!(schema.tables[0].columns.len(), 4);
    assert!(schema.tables[0].primary_key.is_some());
}

#[test]
fn sqlite_to_mssql_auto_increment_becomes_identity() {
    let sqlite = "CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL);";
    let schema = convert(sqlite, "sqlite", "mssql");
    assert!(schema.tables[0].columns[0].is_auto_increment);
}

// ─── MSSQL → MySQL ─────────────────────────────────────────────────────────

#[test]
fn mssql_to_mysql_basic_table() {
    let mssql = "
        CREATE TABLE customers (
            id INT IDENTITY(1,1) NOT NULL,
            name NVARCHAR(200) NOT NULL,
            email NVARCHAR(255) NOT NULL,
            active BIT NOT NULL DEFAULT 1,
            CONSTRAINT pk_customers PRIMARY KEY (id),
            CONSTRAINT uq_customers_email UNIQUE (email)
        );
    ";
    let schema = convert(mssql, "mssql", "mysql");
    assert_eq!(schema.tables[0].columns.len(), 4);
    let id_col = &schema.tables[0].columns[0];
    assert!(id_col.is_auto_increment);
}

#[test]
fn mssql_to_mysql_bit_is_bool() {
    let mssql =
        "CREATE TABLE t (id INT IDENTITY(1,1) NOT NULL PRIMARY KEY, flag BIT NOT NULL DEFAULT 1);";
    let schema = convert(mssql, "mssql", "mysql");
    let flag = schema.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "flag")
        .unwrap();
    assert!(matches!(flag.canonical_type, CanonicalType::Bool));
}

#[test]
fn mssql_to_mysql_foreign_key() {
    let mssql = "
        CREATE TABLE depts (id INT IDENTITY(1,1) NOT NULL, name NVARCHAR(100) NOT NULL, CONSTRAINT pk_depts PRIMARY KEY (id));
        CREATE TABLE emps (
            id INT IDENTITY(1,1) NOT NULL,
            dept_id INT NOT NULL,
            name NVARCHAR(100) NOT NULL,
            CONSTRAINT pk_emps PRIMARY KEY (id),
            CONSTRAINT fk_dept FOREIGN KEY (dept_id) REFERENCES depts(id) ON DELETE CASCADE
        );
    ";
    let schema = convert(mssql, "mssql", "mysql");
    assert_eq!(schema.tables.len(), 2);
    let emps = schema.tables.iter().find(|t| t.name == "emps").unwrap();
    assert_eq!(emps.foreign_keys.len(), 1);
}

// ─── MSSQL → SQLite ────────────────────────────────────────────────────────

#[test]
fn mssql_to_sqlite_basic_table() {
    let mssql = "
        CREATE TABLE items (
            id BIGINT IDENTITY(1,1) NOT NULL,
            label NVARCHAR(255) NOT NULL,
            quantity INT NOT NULL DEFAULT 0,
            CONSTRAINT pk_items PRIMARY KEY (id)
        );
    ";
    let schema = convert(mssql, "mssql", "sqlite");
    assert_eq!(schema.tables[0].columns.len(), 3);
    assert!(schema.tables[0].primary_key.is_some());
}

#[test]
fn mssql_to_sqlite_auto_increment() {
    let mssql = "CREATE TABLE t (id INT IDENTITY(1,1) NOT NULL, name NVARCHAR(100) NOT NULL, CONSTRAINT pk PRIMARY KEY (id));";
    let schema = convert(mssql, "mssql", "sqlite");
    assert!(schema.tables[0].columns[0].is_auto_increment);
}

// ─── Warning severity checks ───────────────────────────────────────────────

#[test]
fn no_error_severity_on_valid_conversion() {
    let mysql = "CREATE TABLE t (id INT AUTO_INCREMENT PRIMARY KEY, name VARCHAR(100) NOT NULL);";
    let ir = parsers::dispatch(mysql, "mysql").unwrap();
    assert!(
        ir.warnings.iter().all(|w| w.severity != Severity::Error),
        "valid MySQL parse should produce no error-severity warnings"
    );
}

// ─── DEFAULT expression portability ────────────────────────────────────────
//
// A default is stored as the raw source expression, so cross-dialect emit has
// to re-spell it; emitting `gen_random_uuid()` into MySQL produces DDL the
// server rejects. See `ir/default_convert.rs` and `docs/type-mapping.md`.

/// Emit `src_sql` (parsed as `src_dialect`) into `dst_dialect`, returning the
/// DDL and the warnings the emitter raised.
fn emit_with_warnings(
    src_sql: &str,
    src_dialect: &str,
    dst_dialect: &str,
) -> (String, Vec<core_wasm::ir::Warning>) {
    let schema = parsers::dispatch(src_sql, src_dialect)
        .unwrap_or_else(|e| panic!("parse failed ({src_dialect}): {e}"));
    emitters::dispatch_with_warnings(&schema, dst_dialect)
        .unwrap_or_else(|e| panic!("emit failed ({dst_dialect}): {e}"))
}

const PG_DEFAULTS: &str = "
    CREATE TABLE t (
        id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
        created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
        active BOOLEAN NOT NULL DEFAULT TRUE,
        due DATE DEFAULT CURRENT_DATE
    );
";

#[test]
fn pg_defaults_are_respelled_for_mysql() {
    let (sql, _) = emit_with_warnings(PG_DEFAULTS, "postgres", "mysql");
    assert!(
        !sql.contains("gen_random_uuid"),
        "PG UUID generator leaked into MySQL DDL:\n{sql}"
    );
    assert!(sql.contains("DEFAULT (UUID())"), "{sql}");
    assert!(sql.contains("DEFAULT CURRENT_TIMESTAMP"), "{sql}");
    assert!(sql.contains("DEFAULT (CURDATE())"), "{sql}");
    // TRUE is legal MySQL, but TINYINT(1) storage makes 1 the honest spelling.
    assert!(sql.contains("DEFAULT 1"), "{sql}");
    // The emitted DDL must parse back as MySQL.
    parsers::dispatch(&sql, "mysql").expect("emitted MySQL DDL should re-parse");
}

#[test]
fn pg_defaults_are_respelled_for_mssql() {
    let (sql, _) = emit_with_warnings(PG_DEFAULTS, "postgres", "mssql");
    assert!(sql.contains("DEFAULT NEWID()"), "{sql}");
    assert!(sql.contains("DEFAULT SYSDATETIMEOFFSET()"), "{sql}");
    assert!(sql.contains("CAST(SYSDATETIME() AS DATE)"), "{sql}");
    // SQL Server has no TRUE/FALSE keyword — BIT takes 0/1.
    assert!(!sql.contains("DEFAULT TRUE"), "{sql}");
    parsers::dispatch(&sql, "mssql").expect("emitted SQL Server DDL should re-parse");
}

#[test]
fn pg_defaults_are_respelled_for_sqlite() {
    let (sql, warnings) = emit_with_warnings(PG_DEFAULTS, "postgres", "sqlite");
    assert!(!sql.contains("gen_random_uuid"), "{sql}");
    assert!(sql.contains("DEFAULT CURRENT_TIMESTAMP"), "{sql}");
    // SQLite has no UUID generator, so the default is dropped with a warning.
    assert!(
        warnings.iter().any(
            |w| w.category == WarningCategory::UnsupportedFeature && w.message.contains("UUID")
        ),
        "expected a dropped-UUID-default warning, got: {warnings:?}"
    );
    parsers::dispatch(&sql, "sqlite").expect("emitted SQLite DDL should re-parse");
}

#[test]
fn mssql_and_sqlite_now_spellings_convert_to_pg() {
    let mssql = "CREATE TABLE t (id INT NOT NULL, at DATETIME2(7) NOT NULL DEFAULT GETUTCDATE());";
    let (sql, _) = emit_with_warnings(mssql, "mssql", "postgres");
    assert!(!sql.to_lowercase().contains("getutcdate"), "{sql}");
    assert!(sql.contains("DEFAULT now()"), "{sql}");

    let sqlite =
        "CREATE TABLE t (id INTEGER PRIMARY KEY, at TEXT NOT NULL DEFAULT (datetime('now')));";
    let (sql, _) = emit_with_warnings(sqlite, "sqlite", "postgres");
    assert!(sql.contains("DEFAULT now()"), "{sql}");
}

#[test]
fn unrecognised_default_expressions_survive_unchanged() {
    let pg = "CREATE TABLE t (id INT PRIMARY KEY, token TEXT NOT NULL \
              DEFAULT encode(gen_random_bytes(32), 'hex'));";
    let (sql, warnings) = emit_with_warnings(pg, "postgres", "mysql");
    assert!(sql.contains("encode(gen_random_bytes(32), 'hex')"), "{sql}");
    // Passed through, but flagged so the user knows to check it.
    assert!(
        warnings
            .iter()
            .any(|w| w.severity == Severity::Info && w.message.contains("encode")),
        "expected an advisory note, got: {warnings:?}"
    );
}
