/// Atlas HCL emitter round-trip tests.
///
/// Each test:
///  1. Parses a PostgreSQL DDL string into a Schema IR.
///  2. Emits it as Atlas HCL (`emitters::atlas_hcl::emit`).
///  3. Verifies the HCL output is structurally valid: required blocks and
///     attributes are present, cross-table references are correct, and the
///     HCL can be re-imported by the JS-side importer (checked structurally
///     here by regex since we only have a Rust emitter, not a Rust parser).
use core_wasm::emitters::atlas_hcl;
use core_wasm::parsers::sql_pg;

// ─── Helper ─────────────────────────────────────────────────────────────────

fn emit_hcl(pg_sql: &str) -> String {
    let schema = sql_pg::parse(pg_sql).expect("parse PG DDL");
    atlas_hcl::emit(&schema)
}

fn assert_contains(hcl: &str, needle: &str) {
    assert!(
        hcl.contains(needle),
        "HCL missing {needle:?}\nFull output:\n{hcl}"
    );
}

// ─── Schema block ────────────────────────────────────────────────────────────

#[test]
fn emits_schema_block() {
    let hcl = emit_hcl("CREATE TABLE t (id INT PRIMARY KEY);");
    assert!(
        hcl.contains("schema \"public\" {"),
        "Expected schema block:\n{hcl}"
    );
}

// ─── Column types ────────────────────────────────────────────────────────────

#[test]
fn integer_columns_emit_correct_type_tokens() {
    let hcl = emit_hcl(
        "CREATE TABLE t (
          a SMALLINT,
          b INTEGER,
          c BIGINT,
          d SERIAL PRIMARY KEY,
          e BIGSERIAL
        );",
    );
    assert_contains(&hcl, "type = smallint");
    assert_contains(&hcl, "type = int");
    assert_contains(&hcl, "type = bigint");
    assert_contains(&hcl, "auto_increment = true");
}

#[test]
fn text_and_varchar_columns() {
    let hcl = emit_hcl(
        "CREATE TABLE t (
           a TEXT,
           b VARCHAR(255),
           c CHAR(10)
         );",
    );
    assert_contains(&hcl, "type = text");
    assert_contains(&hcl, "type = varchar(255)");
}

#[test]
fn bool_column() {
    let hcl =
        emit_hcl("CREATE TABLE t (id INT PRIMARY KEY, active BOOLEAN NOT NULL DEFAULT TRUE);");
    assert_contains(&hcl, "type = boolean");
    assert_contains(&hcl, "default = true");
}

#[test]
fn decimal_column_with_precision_and_scale() {
    let hcl = emit_hcl("CREATE TABLE t (id INT PRIMARY KEY, price NUMERIC(10,2));");
    assert_contains(&hcl, "type = decimal(10,2)");
}

#[test]
fn timestamp_and_date_columns() {
    let hcl = emit_hcl(
        "CREATE TABLE t (
           id INT PRIMARY KEY,
           created_at TIMESTAMPTZ NOT NULL,
           updated_at TIMESTAMP,
           birth_date DATE
         );",
    );
    assert_contains(&hcl, "type = timestamptz");
    assert_contains(&hcl, "type = timestamp");
    assert_contains(&hcl, "type = date");
}

#[test]
fn uuid_column() {
    let hcl = emit_hcl("CREATE TABLE t (id UUID NOT NULL PRIMARY KEY);");
    assert_contains(&hcl, "type = uuid");
}

#[test]
fn json_column() {
    let hcl = emit_hcl("CREATE TABLE t (id INT PRIMARY KEY, data JSONB);");
    // JSONB/JSON both map to the JSON canonical type.
    assert_contains(&hcl, "type = json");
}

// ─── NULL / NOT NULL ─────────────────────────────────────────────────────────

#[test]
fn nullable_columns_emit_null_true() {
    let hcl = emit_hcl("CREATE TABLE t (id INT NOT NULL PRIMARY KEY, notes TEXT);");
    // `notes` is nullable.
    assert_contains(&hcl, "null = true");
    // `id` (PK) must be null = false.
    assert_contains(&hcl, "null = false");
}

// ─── Primary key ─────────────────────────────────────────────────────────────

#[test]
fn single_column_pk() {
    let hcl = emit_hcl("CREATE TABLE t (id SERIAL PRIMARY KEY, name TEXT);");
    assert_contains(&hcl, "primary_key {");
    assert_contains(&hcl, "columns = [column.id]");
}

#[test]
fn composite_pk() {
    let hcl = emit_hcl("CREATE TABLE t (a INT, b INT, v TEXT, PRIMARY KEY (a, b));");
    assert_contains(&hcl, "columns = [column.a, column.b]");
}

// ─── Indexes ─────────────────────────────────────────────────────────────────

#[test]
fn unique_index() {
    let hcl = emit_hcl(
        "CREATE TABLE users (id SERIAL PRIMARY KEY, email VARCHAR(255) NOT NULL UNIQUE);
         CREATE UNIQUE INDEX users_email_idx ON users (email);",
    );
    assert_contains(&hcl, "unique  = true");
    assert_contains(&hcl, "columns = [column.email]");
}

#[test]
fn non_unique_index() {
    let hcl = emit_hcl(
        "CREATE TABLE posts (id SERIAL PRIMARY KEY, user_id INTEGER NOT NULL);
         CREATE INDEX posts_user_idx ON posts (user_id);",
    );
    // A non-unique index block must still be emitted, but without `unique = true`.
    assert_contains(&hcl, "index");
    assert_contains(&hcl, "columns = [column.user_id]");
    // Must NOT falsely emit unique = true for a non-unique index.
    let idx_block_start = hcl.find("index \"posts_user_idx\"").expect("index block");
    let after = &hcl[idx_block_start..];
    let block_end = after.find('}').expect("closing }");
    let block = &after[..block_end];
    assert!(
        !block.contains("unique"),
        "Non-unique index must not have 'unique' attribute:\n{block}"
    );
}

// ─── Foreign keys ─────────────────────────────────────────────────────────────

#[test]
fn foreign_key_with_on_delete_cascade() {
    let hcl = emit_hcl(
        "CREATE TABLE users (id SERIAL PRIMARY KEY);
         CREATE TABLE posts (
           id SERIAL PRIMARY KEY,
           user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE
         );",
    );
    assert_contains(&hcl, "foreign_key");
    assert_contains(&hcl, "ref_columns = [table.users.column.id]");
    assert_contains(&hcl, "on_delete   = CASCADE");
}

#[test]
fn foreign_key_with_named_constraint() {
    let hcl = emit_hcl(
        "CREATE TABLE a (id SERIAL PRIMARY KEY);
         CREATE TABLE b (
           id SERIAL PRIMARY KEY,
           a_id INTEGER,
           CONSTRAINT fk_b_a FOREIGN KEY (a_id) REFERENCES a(id) ON UPDATE NO ACTION
         );",
    );
    assert_contains(&hcl, "foreign_key \"fk_b_a\"");
    assert_contains(&hcl, "columns     = [column.a_id]");
    assert_contains(&hcl, "on_update   = NO_ACTION");
}

// ─── Check constraints ────────────────────────────────────────────────────────

#[test]
fn check_constraint_emits_expr() {
    let hcl = emit_hcl(
        "CREATE TABLE products (
           id SERIAL PRIMARY KEY,
           price NUMERIC(10,2),
           CONSTRAINT positive_price CHECK (price > 0)
         );",
    );
    assert_contains(&hcl, "check \"positive_price\"");
    assert_contains(&hcl, "expr =");
}

// ─── Enums ────────────────────────────────────────────────────────────────────

#[test]
fn enum_type_block_and_column_reference() {
    let hcl = emit_hcl(
        "CREATE TYPE status AS ENUM ('active', 'inactive', 'banned');
         CREATE TABLE users (id SERIAL PRIMARY KEY, s status NOT NULL);",
    );
    assert_contains(&hcl, "enum \"status\"");
    assert_contains(&hcl, "values = [\"active\", \"inactive\", \"banned\"]");
    // Column type must reference the enum block, not a raw string.
    assert_contains(&hcl, "type = enum.status");
}

// ─── Table comment ───────────────────────────────────────────────────────────

#[test]
fn table_comment_is_emitted() {
    let mut schema = sql_pg::parse("CREATE TABLE logs (id INT PRIMARY KEY);").expect("parse");
    schema.tables[0].comment = Some("application audit log".to_string());
    let hcl = atlas_hcl::emit(&schema);
    assert_contains(&hcl, "comment = \"application audit log\"");
}

// ─── Multi-table schema ───────────────────────────────────────────────────────

#[test]
fn multi_table_emits_all_tables() {
    let hcl = emit_hcl(
        "CREATE TABLE a (id SERIAL PRIMARY KEY);
         CREATE TABLE b (id SERIAL PRIMARY KEY, a_id INTEGER REFERENCES a(id));
         CREATE TABLE c (id SERIAL PRIMARY KEY, label TEXT NOT NULL);",
    );
    assert_contains(&hcl, "table \"a\"");
    assert_contains(&hcl, "table \"b\"");
    assert_contains(&hcl, "table \"c\"");
    // Only one schema block (all tables share the default schema).
    let schema_count = hcl.matches("schema \"public\"").count();
    assert_eq!(schema_count, 1, "Expected exactly one schema block");
}

// ─── Column default ───────────────────────────────────────────────────────────

#[test]
fn string_default_value() {
    let hcl = emit_hcl(
        "CREATE TABLE settings (
           id INT PRIMARY KEY,
           theme VARCHAR(50) NOT NULL DEFAULT 'dark'
         );",
    );
    // SQL string literal 'dark' → Atlas string "dark".
    assert_contains(&hcl, "default = \"dark\"");
}

#[test]
fn numeric_default_value() {
    let hcl = emit_hcl(
        "CREATE TABLE counters (
           id INT PRIMARY KEY,
           count INT NOT NULL DEFAULT 0
         );",
    );
    assert_contains(&hcl, "default = 0");
}
