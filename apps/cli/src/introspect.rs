//! Read a live database back as a schema the design tools understand.
//!
//! Everything in this project that reasons about a *design* — the dialect
//! converters, the diff engine, the 11 lint rules, the ER layout, all 31
//! emitters — runs on `core_wasm::ir::Schema`. Until now the only way to
//! obtain one was to parse DDL **text**: `lint` and `schemadiff` are
//! documented as "offline, no database needed", and the web app asks the user
//! to paste `pg_dump` output. Meanwhile the live side spoke a much thinner
//! model ([`crate::model::TableSchema`]: columns, types, primary key) that
//! carries no foreign keys, no indexes, no enums, and no type detail beyond
//! ten coarse buckets.
//!
//! This module is the bridge between the two, and it deliberately builds
//! **DDL text** rather than assembling the IR field by field:
//!
//! * Two of the four engines will write the DDL for us and are exact about it
//!   — SQLite stores the original `CREATE TABLE` verbatim in `sqlite_master`,
//!   and MySQL renders one with `SHOW CREATE TABLE`. Hand-assembling an IR
//!   from catalog columns could only be less faithful than what the server
//!   itself says.
//! * PostgreSQL has no such statement, but `pg_get_constraintdef` and
//!   `pg_get_indexdef` render the hard parts, so the composition below is
//!   mostly the server's own text with a `CREATE TABLE` wrapper around it.
//! * The DDL is worth having on its own — "show me this database as DDL" is a
//!   thing people want — and going through the parser means the native-type
//!   mapping, the default-expression intents and the warning plumbing are the
//!   same code paths a parsed file gets. One behaviour, not two.
//!
//! The catch is inherited honestly: the parsers read `CREATE TABLE`,
//! `CREATE INDEX` and `CREATE TYPE … AS ENUM` and ignore everything else, so
//! views, sequences, triggers and functions do not survive the trip. That is a
//! parser limitation rather than one this module adds, and it is the same
//! limitation a `pg_dump` paste already has.

use crate::client::DbClient;
use crate::error::{Error, Result};
use crate::model::{Dialect, Row, Value};

/// Read `client`'s schema as DDL in its own dialect.
///
/// The result is intended to be handed to `core_wasm::parsers::dispatch` (see
/// [`schema`]), but is also directly useful as text.
pub async fn schema_ddl<C: DbClient>(client: &C) -> Result<String> {
    match client.dialect() {
        Dialect::Sqlite => sqlite_ddl(client).await,
        Dialect::MySql => mysql_ddl(client).await,
        Dialect::Postgres => postgres_ddl(client).await,
        _ => Err(Error::unsupported(client.name(), "schema introspection")),
    }
}

/// The dialect name `core_wasm::parsers::dispatch` expects for this client.
pub fn parser_dialect(dialect: Dialect) -> Option<&'static str> {
    match dialect {
        Dialect::Postgres => Some("postgres"),
        Dialect::MySql => Some("mysql"),
        Dialect::Sqlite => Some("sqlite"),
        Dialect::SqlServer => Some("mssql"),
        _ => None,
    }
}

/// Read `client`'s schema into the design IR, by way of [`schema_ddl`].
///
/// This is what lets a live database be linted, diffed against another
/// database or a design file, drawn as an ER diagram, or emitted as DBML,
/// Atlas HCL or model code — all of which already work, and only ever had a
/// file to work from.
pub async fn schema<C: DbClient>(client: &C) -> Result<core_wasm::ir::Schema> {
    let dialect = client.dialect();
    let name = parser_dialect(dialect)
        .ok_or_else(|| Error::unsupported(client.name(), "schema introspection"))?;
    let ddl = schema_ddl(client).await?;
    core_wasm::parsers::dispatch(&ddl, name).map_err(Error::schema)
}

// ─── helpers ───────────────────────────────────────────────────────────────

/// A row cell as text, or `None` for NULL/missing. Introspection catalogs
/// return names and rendered SQL, so everything of interest is textual.
fn text(row: &Row, column: &str) -> Option<String> {
    match row.get(column) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(other) => Some(crate::export::value_to_csv(other)),
    }
}

fn text_or_empty(row: &Row, column: &str) -> String {
    text(row, column).unwrap_or_default()
}

/// Terminate a statement with exactly one `;` and a newline.
fn statement(sql: &str) -> String {
    let trimmed = sql
        .trim()
        .trim_end_matches([';', ' ', '\t', '\n'])
        .trim_end();
    format!("{trimmed};\n")
}

// ─── SQLite ────────────────────────────────────────────────────────────────

/// SQLite keeps the original text of every `CREATE` in `sqlite_master`, so
/// this is the source schema itself rather than a reconstruction of it.
/// Internal objects (`sqlite_autoindex_*`, the sequence table) have a NULL
/// `sql` or an `sqlite_` prefix and are excluded — they are the engine's
/// bookkeeping, not the user's design.
async fn sqlite_ddl<C: DbClient>(client: &C) -> Result<String> {
    let rows = client
        .query(
            "SELECT sql FROM sqlite_master \
             WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' \
               AND type IN ('table', 'index') \
             ORDER BY CASE type WHEN 'table' THEN 0 ELSE 1 END, name",
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| text(r, "sql"))
        .map(|sql| statement(&sql))
        .collect())
}

// ─── MySQL ─────────────────────────────────────────────────────────────────

/// `SHOW CREATE TABLE` per table. MySQL renders the full definition —
/// columns, keys, foreign keys and table options — so, as with SQLite, this
/// is the server's own account of the schema.
async fn mysql_ddl<C: DbClient>(client: &C) -> Result<String> {
    let mut out = String::new();
    for table in client.list_tables().await? {
        let quoted = Dialect::MySql.quote_ident(&table.name);
        let rows = client.query(&format!("SHOW CREATE TABLE {quoted}")).await?;
        // The second column is the DDL; its name is "Create Table".
        let Some(row) = rows.first() else { continue };
        let ddl = text(row, "Create Table")
            .or_else(|| row.columns().nth(1).and_then(|c| text(row, c)))
            .ok_or_else(|| {
                Error::schema(format!("SHOW CREATE TABLE {quoted} returned no definition"))
            })?;
        out.push_str(&statement(&ddl));
    }
    Ok(out)
}

// ─── PostgreSQL ────────────────────────────────────────────────────────────

/// Columns of every ordinary table in a user schema, with the type rendered
/// by `format_type` (which spells out `character varying(255)`, `numeric(10,2)`
/// and array suffixes the way the parser expects) and the default rendered by
/// `pg_get_expr`.
const PG_COLUMNS: &str = "\
    SELECT n.nspname AS schema_name, c.relname AS table_name, a.attname AS column_name, \
           format_type(a.atttypid, a.atttypmod) AS type_name, \
           a.attnotnull AS not_null, \
           pg_get_expr(d.adbin, d.adrelid) AS default_expr \
      FROM pg_attribute a \
      JOIN pg_class c ON c.oid = a.attrelid \
      JOIN pg_namespace n ON n.oid = c.relnamespace \
      LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
     WHERE c.relkind = 'r' AND a.attnum > 0 AND NOT a.attisdropped \
       AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
     ORDER BY n.nspname, c.relname, a.attnum";

/// Table constraints, already rendered as SQL by the server. This is what
/// makes composing PostgreSQL DDL tractable: primary keys, foreign keys with
/// their referential actions, uniques and checks all arrive as the exact text
/// that would appear in a `CREATE TABLE`.
const PG_CONSTRAINTS: &str = "\
    SELECT n.nspname AS schema_name, c.relname AS table_name, \
           con.conname AS constraint_name, \
           pg_get_constraintdef(con.oid) AS definition \
      FROM pg_constraint con \
      JOIN pg_class c ON c.oid = con.conrelid \
      JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE con.contype IN ('p', 'f', 'u', 'c') \
       AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
     ORDER BY n.nspname, c.relname, \
              CASE con.contype WHEN 'p' THEN 0 WHEN 'u' THEN 1 \
                               WHEN 'f' THEN 2 ELSE 3 END, con.conname";

/// Indexes that are not already implied by a constraint — a unique constraint
/// owns its index, and emitting both would duplicate it.
const PG_INDEXES: &str = "\
    SELECT pg_get_indexdef(i.indexrelid) AS definition \
      FROM pg_index i \
      JOIN pg_class c ON c.oid = i.indrelid \
      JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE NOT i.indisprimary \
       AND NOT EXISTS (SELECT 1 FROM pg_constraint con WHERE con.conindid = i.indexrelid) \
       AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
     ORDER BY c.relname";

const PG_ENUMS: &str = "\
    SELECT t.typname AS enum_name, e.enumlabel AS label \
      FROM pg_type t \
      JOIN pg_enum e ON e.enumtypid = t.oid \
      JOIN pg_namespace n ON n.oid = t.typnamespace \
     WHERE n.nspname NOT IN ('pg_catalog', 'information_schema') \
     ORDER BY t.typname, e.enumsortorder";

async fn postgres_ddl<C: DbClient>(client: &C) -> Result<String> {
    let mut out = String::new();

    // Enums first: a column can reference one, so the type has to exist by
    // the time the parser reads the table that uses it.
    let mut current: Option<(String, Vec<String>)> = None;
    for row in client.query(PG_ENUMS).await? {
        let name = text_or_empty(&row, "enum_name");
        let label = text_or_empty(&row, "label");
        match &mut current {
            Some((n, labels)) if *n == name => labels.push(label),
            _ => {
                if let Some((n, labels)) = current.take() {
                    out.push_str(&enum_ddl(&n, &labels));
                }
                current = Some((name, vec![label]));
            }
        }
    }
    if let Some((n, labels)) = current {
        out.push_str(&enum_ddl(&n, &labels));
    }

    // Constraints, grouped by their table so they can be inlined.
    let mut constraints: Vec<(String, String)> = Vec::new();
    for row in client.query(PG_CONSTRAINTS).await? {
        let key = qualified(
            &text_or_empty(&row, "schema_name"),
            &text_or_empty(&row, "table_name"),
        );
        let name = text_or_empty(&row, "constraint_name");
        let def = text_or_empty(&row, "definition");
        constraints.push((
            key,
            format!(
                "CONSTRAINT {} {}",
                Dialect::Postgres.quote_ident(&name),
                def
            ),
        ));
    }

    // Columns, grouped the same way, emitted in attribute order.
    let mut table: Option<(String, Vec<String>)> = None;
    let flush = |table: &mut Option<(String, Vec<String>)>, out: &mut String| {
        if let Some((key, columns)) = table.take() {
            out.push_str(&table_ddl(&key, &columns, &constraints));
        }
    };
    for row in client.query(PG_COLUMNS).await? {
        let key = qualified(
            &text_or_empty(&row, "schema_name"),
            &text_or_empty(&row, "table_name"),
        );
        let column = column_ddl(&row);
        match &mut table {
            Some((k, columns)) if *k == key => columns.push(column),
            _ => {
                flush(&mut table, &mut out);
                table = Some((key, vec![column]));
            }
        }
    }
    flush(&mut table, &mut out);

    for row in client.query(PG_INDEXES).await? {
        if let Some(def) = text(&row, "definition") {
            out.push_str(&statement(&def));
        }
    }
    Ok(out)
}

/// `schema.table`, with `public` left unqualified so the common case reads
/// the way a hand-written file would.
fn qualified(schema: &str, table: &str) -> String {
    let table = Dialect::Postgres.quote_ident(table);
    if schema.is_empty() || schema == "public" {
        table
    } else {
        format!("{}.{table}", Dialect::Postgres.quote_ident(schema))
    }
}

fn enum_ddl(name: &str, labels: &[String]) -> String {
    let values = labels
        .iter()
        .map(|l| format!("'{}'", l.replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(", ");
    statement(&format!(
        "CREATE TYPE {} AS ENUM ({values})",
        Dialect::Postgres.quote_ident(name)
    ))
}

fn column_ddl(row: &Row) -> String {
    let name = Dialect::Postgres.quote_ident(&text_or_empty(row, "column_name"));
    let ty = text_or_empty(row, "type_name");
    let mut out = format!("{name} {ty}");
    // `not_null` comes back as a bool; `text` renders it as "true"/"false".
    if text_or_empty(row, "not_null").eq_ignore_ascii_case("true") {
        out.push_str(" NOT NULL");
    }
    if let Some(default) = text(row, "default_expr") {
        out.push_str(&format!(" DEFAULT {default}"));
    }
    out
}

fn table_ddl(key: &str, columns: &[String], constraints: &[(String, String)]) -> String {
    let mut parts: Vec<String> = columns.to_vec();
    parts.extend(
        constraints
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, def)| def.clone()),
    );
    let body = parts
        .iter()
        .map(|p| format!("  {p}"))
        .collect::<Vec<_>>()
        .join(",\n");
    format!("CREATE TABLE {key} (\n{body}\n);\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pairs: &[(&str, &str)]) -> Row {
        let mut r = Row::new();
        for (k, v) in pairs {
            r.insert(*k, Value::String((*v).to_string()));
        }
        r
    }

    #[test]
    fn a_column_carries_its_rendered_type_nullability_and_default() {
        let r = row(&[
            ("column_name", "email"),
            ("type_name", "character varying(255)"),
            ("not_null", "true"),
            ("default_expr", "'none'::text"),
        ]);
        assert_eq!(
            column_ddl(&r),
            "\"email\" character varying(255) NOT NULL DEFAULT 'none'::text"
        );
    }

    #[test]
    fn a_nullable_column_without_a_default_is_just_name_and_type() {
        let mut r = Row::new();
        r.insert("column_name", Value::String("bio".into()));
        r.insert("type_name", Value::String("text".into()));
        r.insert("not_null", Value::Null);
        r.insert("default_expr", Value::Null);
        assert_eq!(column_ddl(&r), "\"bio\" text");
    }

    #[test]
    fn public_is_left_unqualified_and_other_schemas_are_not() {
        assert_eq!(qualified("public", "users"), "\"users\"");
        assert_eq!(qualified("", "users"), "\"users\"");
        assert_eq!(qualified("app", "users"), "\"app\".\"users\"");
    }

    #[test]
    fn enum_labels_are_quoted_and_embedded_quotes_doubled() {
        assert_eq!(
            enum_ddl("mood", &["ok".into(), "it's fine".into()]),
            "CREATE TYPE \"mood\" AS ENUM ('ok', 'it''s fine');\n"
        );
    }

    #[test]
    fn constraints_are_inlined_into_their_own_table_only() {
        let constraints = vec![
            (
                "\"users\"".to_string(),
                "CONSTRAINT \"users_pkey\" PRIMARY KEY (id)".to_string(),
            ),
            (
                "\"teams\"".to_string(),
                "CONSTRAINT \"teams_pkey\" PRIMARY KEY (id)".to_string(),
            ),
        ];
        let ddl = table_ddl("\"users\"", &["\"id\" integer".to_string()], &constraints);
        assert!(ddl.contains("users_pkey"), "{ddl}");
        assert!(!ddl.contains("teams_pkey"), "{ddl}");
        assert!(ddl.starts_with("CREATE TABLE \"users\" (\n"), "{ddl}");
    }

    #[test]
    fn statements_end_with_exactly_one_semicolon() {
        assert_eq!(statement("SELECT 1"), "SELECT 1;\n");
        assert_eq!(statement("SELECT 1;"), "SELECT 1;\n");
        assert_eq!(statement("  SELECT 1 ;;  "), "SELECT 1;\n");
    }

    /// The composed DDL has to survive the parser it is built for — this is
    /// the property the whole module exists to provide.
    #[test]
    fn composed_postgres_ddl_parses_into_the_ir() {
        let mut ddl = enum_ddl("mood", &["ok".into(), "bad".into()]);
        ddl.push_str(&table_ddl(
            "\"users\"",
            &[
                "\"id\" integer NOT NULL".to_string(),
                "\"email\" character varying(255) NOT NULL".to_string(),
                "\"team_id\" integer".to_string(),
                "\"feeling\" mood".to_string(),
            ],
            &[
                (
                    "\"users\"".to_string(),
                    "CONSTRAINT \"users_pkey\" PRIMARY KEY (id)".to_string(),
                ),
                (
                    "\"users\"".to_string(),
                    "CONSTRAINT \"users_team_fkey\" FOREIGN KEY (team_id) REFERENCES teams(id) ON DELETE CASCADE"
                        .to_string(),
                ),
            ],
        ));
        ddl.push_str(&statement(
            "CREATE UNIQUE INDEX users_email_idx ON public.users USING btree (email)",
        ));

        let schema = core_wasm::parsers::dispatch(&ddl, "postgres")
            .unwrap_or_else(|e| panic!("composed DDL must parse: {e}\n---\n{ddl}"));

        let users = schema
            .tables
            .iter()
            .find(|t| t.name == "users")
            .expect("users table");
        assert_eq!(users.columns.len(), 4);
        assert!(users.primary_key.is_some(), "primary key survived");
        assert_eq!(users.foreign_keys.len(), 1, "foreign key survived");
        assert_eq!(users.indexes.len(), 1, "index survived");
        assert_eq!(schema.enums.len(), 1, "enum survived");
    }
}
