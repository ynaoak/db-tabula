//! Neutral table-schema description and target type model.

use std::fmt;

use crate::error::{Error, Result};

/// A SQL dialect, used when rendering DDL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// Cloud Spanner (GoogleSQL).
    Spanner,
    /// BigQuery standard SQL.
    BigQuery,
    /// PostgreSQL.
    Postgres,
    /// MySQL.
    MySql,
    /// Microsoft SQL Server (Transact-SQL).
    SqlServer,
    /// SQLite.
    Sqlite,
}

impl Dialect {
    /// Render `data_type` as this dialect's column type text.
    pub fn type_ddl(&self, data_type: &DataType) -> String {
        match self {
            Dialect::Spanner | Dialect::BigQuery => self.gsql_type_ddl(data_type),
            Dialect::Postgres => match data_type {
                DataType::Bool => "BOOLEAN".into(),
                DataType::Int64 => "BIGINT".into(),
                DataType::Float64 => "DOUBLE PRECISION".into(),
                DataType::Numeric => "NUMERIC".into(),
                DataType::String => "TEXT".into(),
                DataType::Bytes => "BYTEA".into(),
                DataType::Date => "DATE".into(),
                DataType::Timestamp => "TIMESTAMPTZ".into(),
                DataType::Json => "JSONB".into(),
                DataType::Array(inner) => format!("{}[]", self.type_ddl(inner)),
            },
            Dialect::MySql => match data_type {
                DataType::Bool => "TINYINT(1)".into(),
                DataType::Int64 => "BIGINT".into(),
                DataType::Float64 => "DOUBLE".into(),
                DataType::Numeric => "DECIMAL(65,30)".into(),
                DataType::String => "LONGTEXT".into(),
                DataType::Bytes => "LONGBLOB".into(),
                DataType::Date => "DATE".into(),
                DataType::Timestamp => "DATETIME".into(),
                // MySQL has no array type; arrays are stored as JSON.
                DataType::Json | DataType::Array(_) => "JSON".into(),
            },
            Dialect::SqlServer => match data_type {
                DataType::Bool => "BIT".into(),
                DataType::Int64 => "BIGINT".into(),
                DataType::Float64 => "FLOAT".into(),
                DataType::Numeric => "DECIMAL(38,10)".into(),
                DataType::String => "NVARCHAR(MAX)".into(),
                DataType::Bytes => "VARBINARY(MAX)".into(),
                DataType::Date => "DATE".into(),
                DataType::Timestamp => "DATETIMEOFFSET".into(),
                // SQL Server has no native JSON/array type; both are NVARCHAR.
                DataType::Json | DataType::Array(_) => "NVARCHAR(MAX)".into(),
            },
            // SQLite is dynamically typed: a column's declared type is not a
            // constraint, only a hint that gives the column one of five
            // *affinities* (see `DataType::parse_sqlite`).
            //
            // Each name below is chosen to satisfy two requirements at once:
            // the affinity it implies must suit the values the neutral type
            // holds, and `parse_sqlite` must map it back to the same neutral
            // type — otherwise a table this tool creates would read back as a
            // *different* design, and `diff` would report the same phantom
            // change on every run.
            //
            // `BOOLEAN`, `DATE`, and `DATETIME` are not SQLite keywords, but
            // they are the conventional declarations for those columns and
            // SQLite's affinity rules handle them correctly: BOOLEAN gets
            // INTEGER affinity (it contains "INT"), while DATE/DATETIME get
            // NUMERIC affinity, which leaves ISO-8601 text as TEXT because it
            // is not a well-formed numeric literal.
            //
            // JSON and arrays are the exception: SQLite has no declaration
            // for them, so they are stored as TEXT and read back as
            // `DataType::String` — the same lossy-by-necessity round trip
            // SQL Server's `NVARCHAR(MAX)` has.
            //
            // `NUMERIC` carries the tightest precision ceiling of any
            // backend's decimal type: SQLite has no exact-decimal storage, so
            // it converts decimal literals to REAL on insert and anything
            // beyond `f64` precision is rounded. Columns that need exact
            // decimals should be declared TEXT by hand.
            Dialect::Sqlite => match data_type {
                DataType::Bool => "BOOLEAN".into(),
                DataType::Int64 => "INTEGER".into(),
                DataType::Float64 => "REAL".into(),
                DataType::Numeric => "NUMERIC".into(),
                DataType::Bytes => "BLOB".into(),
                DataType::Date => "DATE".into(),
                DataType::Timestamp => "DATETIME".into(),
                DataType::String | DataType::Json | DataType::Array(_) => "TEXT".into(),
            },
        }
    }

    /// GoogleSQL (Spanner/BigQuery) type rendering.
    fn gsql_type_ddl(&self, data_type: &DataType) -> String {
        match data_type {
            DataType::Bool => "BOOL".into(),
            DataType::Int64 => "INT64".into(),
            DataType::Float64 => "FLOAT64".into(),
            DataType::Numeric => "NUMERIC".into(),
            // Spanner requires a length for STRING/BYTES; we emit MAX since the
            // neutral model does not carry one. BigQuery uses unparameterized
            // STRING/BYTES.
            DataType::String => match self {
                Dialect::Spanner => "STRING(MAX)".into(),
                _ => "STRING".into(),
            },
            DataType::Bytes => match self {
                Dialect::Spanner => "BYTES(MAX)".into(),
                _ => "BYTES".into(),
            },
            DataType::Date => "DATE".into(),
            DataType::Timestamp => "TIMESTAMP".into(),
            DataType::Json => "JSON".into(),
            DataType::Array(inner) => format!("ARRAY<{}>", self.gsql_type_ddl(inner)),
        }
    }

    /// Quote an identifier for this dialect: GoogleSQL `` `x` `` for
    /// Spanner/BigQuery (escaping an embedded backtick as `` \` ``, per
    /// GoogleSQL lexical rules for quoted identifiers), PostgreSQL/SQLite
    /// `"x"`, MySQL `` `x` ``, SQL Server `[x]`.
    pub fn quote_ident(&self, ident: &str) -> String {
        match self {
            Dialect::Spanner | Dialect::BigQuery => {
                format!("`{}`", ident.replace('`', "\\`"))
            }
            Dialect::Postgres | Dialect::Sqlite => format!("\"{}\"", ident.replace('"', "\"\"")),
            Dialect::MySql => format!("`{}`", ident.replace('`', "``")),
            Dialect::SqlServer => format!("[{}]", ident.replace(']', "]]")),
        }
    }

    /// Render the positional/value placeholder for the `n`-th bind parameter
    /// (1-based). PostgreSQL uses `$n`, SQL Server `@Pn`, MySQL/SQLite `?`.
    pub fn placeholder(&self, n: usize) -> String {
        match self {
            Dialect::Postgres => format!("${n}"),
            Dialect::SqlServer => format!("@P{n}"),
            _ => "?".to_string(),
        }
    }
}

/// The logical type of a target column.
///
/// This is the set of types Spanner exposes; other clients added later can
/// reuse the same enum or extend it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataType {
    Bool,
    Int64,
    Float64,
    Numeric,
    String,
    Bytes,
    Date,
    Timestamp,
    Json,
    Array(Box<DataType>),
}

impl DataType {
    /// Parse a Spanner `INFORMATION_SCHEMA` `SPANNER_TYPE` string, e.g.
    /// `STRING(MAX)`, `INT64`, `ARRAY<STRING(100)>`, `NUMERIC`.
    pub fn parse_spanner(spanner_type: &str) -> Result<DataType> {
        let t = spanner_type.trim();
        let upper = t.to_ascii_uppercase();

        if let Some(inner) = upper
            .strip_prefix("ARRAY<")
            .and_then(|s| s.strip_suffix('>'))
        {
            return Ok(DataType::Array(Box::new(DataType::parse_spanner(inner)?)));
        }

        // Strip any length/precision suffix: `STRING(MAX)` -> `STRING`.
        let base = upper.split('(').next().unwrap_or("").trim();
        let dt = match base {
            "BOOL" => DataType::Bool,
            "INT64" => DataType::Int64,
            "FLOAT64" | "FLOAT32" => DataType::Float64,
            "NUMERIC" => DataType::Numeric,
            "STRING" => DataType::String,
            "BYTES" => DataType::Bytes,
            "DATE" => DataType::Date,
            "TIMESTAMP" => DataType::Timestamp,
            "JSON" => DataType::Json,
            other => {
                return Err(Error::schema(format!(
                    "unsupported Spanner type `{other}` (from `{spanner_type}`)"
                )))
            }
        };
        Ok(dt)
    }

    /// Map a PostgreSQL `information_schema` / `pg_type` type name (or the type
    /// returned by sqlx, e.g. `INT8`, `VARCHAR`, `TIMESTAMPTZ`, `_INT4`) to a
    /// neutral [`DataType`].
    pub fn parse_postgres(pg_type: &str) -> Result<DataType> {
        let t = pg_type.trim();
        let upper = t.to_ascii_uppercase();

        // Array forms: `INTEGER[]`, `_INT4` (internal array name).
        if let Some(inner) = upper.strip_suffix("[]") {
            return Ok(DataType::Array(Box::new(DataType::parse_postgres(inner)?)));
        }
        if let Some(inner) = upper.strip_prefix('_') {
            return Ok(DataType::Array(Box::new(DataType::parse_postgres(inner)?)));
        }

        let base = upper.split('(').next().unwrap_or("").trim();
        let dt = match base {
            "BOOL" | "BOOLEAN" => DataType::Bool,
            "INT2" | "SMALLINT" | "INT4" | "INT" | "INTEGER" | "INT8" | "BIGINT" | "SERIAL"
            | "BIGSERIAL" => DataType::Int64,
            "FLOAT4" | "REAL" | "FLOAT8" | "DOUBLE PRECISION" => DataType::Float64,
            "NUMERIC" | "DECIMAL" | "MONEY" => DataType::Numeric,
            "TEXT" | "VARCHAR" | "CHARACTER VARYING" | "CHAR" | "CHARACTER" | "BPCHAR" | "NAME"
            | "UUID" | "CITEXT" => DataType::String,
            "BYTEA" => DataType::Bytes,
            "DATE" => DataType::Date,
            "TIMESTAMP"
            | "TIMESTAMPTZ"
            | "TIMESTAMP WITHOUT TIME ZONE"
            | "TIMESTAMP WITH TIME ZONE"
            | "TIMETZ"
            | "TIME" => DataType::Timestamp,
            "JSON" | "JSONB" => DataType::Json,
            other => {
                return Err(Error::schema(format!(
                    "unsupported PostgreSQL type `{other}` (from `{pg_type}`)"
                )))
            }
        };
        Ok(dt)
    }

    /// Map a MySQL `information_schema.DATA_TYPE` (or sqlx type name, e.g.
    /// `BIGINT`, `VARCHAR`, `DATETIME`, `LONGBLOB`) to a neutral [`DataType`].
    pub fn parse_mysql(mysql_type: &str) -> Result<DataType> {
        let upper = mysql_type.trim().to_ascii_uppercase();
        let base = upper
            .split('(')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim();
        let dt = match base {
            "BOOL" | "BOOLEAN" | "TINYINT" => DataType::Bool,
            "SMALLINT" | "MEDIUMINT" | "INT" | "INTEGER" | "BIGINT" | "YEAR" => DataType::Int64,
            "FLOAT" | "DOUBLE" | "REAL" => DataType::Float64,
            "DECIMAL" | "DEC" | "NUMERIC" | "FIXED" => DataType::Numeric,
            "CHAR" | "VARCHAR" | "TINYTEXT" | "TEXT" | "MEDIUMTEXT" | "LONGTEXT" | "ENUM"
            | "SET" => DataType::String,
            "BINARY" | "VARBINARY" | "TINYBLOB" | "BLOB" | "MEDIUMBLOB" | "LONGBLOB" => {
                DataType::Bytes
            }
            "DATE" => DataType::Date,
            "DATETIME" | "TIMESTAMP" | "TIME" => DataType::Timestamp,
            "JSON" => DataType::Json,
            other => {
                return Err(Error::schema(format!(
                    "unsupported MySQL type `{other}` (from `{mysql_type}`)"
                )))
            }
        };
        Ok(dt)
    }

    /// Map a SQL Server `sys.types`/`INFORMATION_SCHEMA` data-type name (e.g.
    /// `bigint`, `nvarchar`, `datetime2`, `varbinary`) to a neutral
    /// [`DataType`].
    pub fn parse_sqlserver(ss_type: &str) -> Result<DataType> {
        let upper = ss_type.trim().to_ascii_uppercase();
        let base = upper.split('(').next().unwrap_or("").trim();
        let dt = match base {
            "BIT" => DataType::Bool,
            "TINYINT" | "SMALLINT" | "INT" | "INTEGER" | "BIGINT" => DataType::Int64,
            "REAL" | "FLOAT" => DataType::Float64,
            "DECIMAL" | "NUMERIC" | "MONEY" | "SMALLMONEY" => DataType::Numeric,
            "CHAR" | "VARCHAR" | "NCHAR" | "NVARCHAR" | "TEXT" | "NTEXT" | "XML"
            | "UNIQUEIDENTIFIER" => DataType::String,
            "BINARY" | "VARBINARY" | "IMAGE" | "ROWVERSION" | "TIMESTAMP" => DataType::Bytes,
            "DATE" => DataType::Date,
            "DATETIME" | "DATETIME2" | "SMALLDATETIME" | "DATETIMEOFFSET" | "TIME" => {
                DataType::Timestamp
            }
            other => {
                return Err(Error::schema(format!(
                    "unsupported SQL Server type `{other}` (from `{ss_type}`)"
                )))
            }
        };
        Ok(dt)
    }

    /// Map a SQLite declared column type (`PRAGMA table_info`'s `type`) to a
    /// neutral [`DataType`].
    ///
    /// SQLite is dynamically typed: a declared type is not a constraint, only
    /// a hint that gives the column one of five *affinities*, chosen by
    /// substring rules (SQLite docs §3.1, "Determination Of Column Affinity").
    /// Those rules are followed here, so unrecognized-but-legal declarations
    /// (`VARYING CHARACTER(255)`, `UNSIGNED BIG INT`, or a bare `""`) resolve
    /// the same way SQLite itself resolves them — this parse never fails.
    ///
    /// Two refinements sit *above* the affinity rules, matching what
    /// [`Dialect::Sqlite`]'s `type_ddl` emits and what other dialects'
    /// parsers do with the same declarations:
    /// - `BOOLEAN`/`BOOL` → [`DataType::Bool`] (INTEGER affinity in SQLite).
    /// - `DATE` → [`DataType::Date`], `DATETIME`/`TIMESTAMP` →
    ///   [`DataType::Timestamp`] (all NUMERIC affinity in SQLite), and `JSON`
    ///   → [`DataType::Json`] (BLOB/"none" affinity).
    ///
    /// The affinity rules are applied in SQLite's documented order, which is
    /// significant: `"INT"` is tested first, so `POINT` resolves as
    /// [`DataType::Int64`] (it contains `INT`) rather than falling through to
    /// a later rule — exactly as SQLite itself resolves it.
    pub fn parse_sqlite(sqlite_type: &str) -> DataType {
        let upper = sqlite_type.trim().to_ascii_uppercase();
        // Refinements above the affinity rules — checked on the base name so
        // `DECIMAL(10,2)`-style parameters don't defeat the match.
        let base = upper.split('(').next().unwrap_or("").trim();
        match base {
            "BOOL" | "BOOLEAN" => return DataType::Bool,
            "DATE" => return DataType::Date,
            "DATETIME" | "TIMESTAMP" => return DataType::Timestamp,
            "JSON" | "JSONB" => return DataType::Json,
            _ => {}
        }
        // SQLite's affinity rules, in order.
        if upper.contains("INT") {
            DataType::Int64
        } else if upper.contains("CHAR") || upper.contains("CLOB") || upper.contains("TEXT") {
            DataType::String
        } else if upper.contains("BLOB") || upper.is_empty() {
            DataType::Bytes
        } else if upper.contains("REAL") || upper.contains("FLOA") || upper.contains("DOUB") {
            DataType::Float64
        } else {
            // Rule 5: everything else gets NUMERIC affinity.
            DataType::Numeric
        }
    }
}

impl fmt::Display for DataType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DataType::Bool => f.write_str("BOOL"),
            DataType::Int64 => f.write_str("INT64"),
            DataType::Float64 => f.write_str("FLOAT64"),
            DataType::Numeric => f.write_str("NUMERIC"),
            DataType::String => f.write_str("STRING"),
            DataType::Bytes => f.write_str("BYTES"),
            DataType::Date => f.write_str("DATE"),
            DataType::Timestamp => f.write_str("TIMESTAMP"),
            DataType::Json => f.write_str("JSON"),
            DataType::Array(inner) => write!(f, "ARRAY<{inner}>"),
        }
    }
}

/// A single target column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub data_type: DataType,
    pub nullable: bool,
}

/// The structure of a target table: ordered columns plus the primary key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSchema {
    pub table: String,
    pub columns: Vec<Column>,
    /// Primary key column names, in key order. UPSERT matching is keyed on
    /// these.
    pub primary_key: Vec<String>,
}

impl TableSchema {
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn column_names(&self) -> Vec<String> {
        self.columns.iter().map(|c| c.name.clone()).collect()
    }

    /// Validate that the schema is usable for keyed upserts.
    pub fn validate(&self) -> Result<()> {
        if self.columns.is_empty() {
            return Err(Error::schema(format!(
                "target table `{}` has no columns",
                self.table
            )));
        }
        if self.primary_key.is_empty() {
            return Err(Error::schema(format!(
                "target table `{}` has no primary key; UPSERT requires one",
                self.table
            )));
        }
        for key in &self.primary_key {
            if self.column(key).is_none() {
                return Err(Error::schema(format!(
                    "primary key column `{key}` is not present in table `{}`",
                    self.table
                )));
            }
        }
        Ok(())
    }

    /// `true` if `column` is part of the primary key (case-insensitive).
    pub fn is_primary_key(&self, column: &str) -> bool {
        self.primary_key
            .iter()
            .any(|k| k.eq_ignore_ascii_case(column))
    }

    /// Render the `CREATE TABLE` DDL for this design in `dialect`.
    pub fn create_ddl(&self, dialect: Dialect) -> String {
        let cols = self
            .columns
            .iter()
            .map(|c| format!("  {}", c.column_ddl(dialect)))
            .collect::<Vec<_>>()
            .join(",\n");
        let table = dialect.quote_ident(&self.table);
        let pk = self
            .primary_key
            .iter()
            .map(|k| dialect.quote_ident(k))
            .collect::<Vec<_>>()
            .join(", ");
        match dialect {
            Dialect::Spanner => {
                format!("CREATE TABLE {table} (\n{cols}\n) PRIMARY KEY ({pk})")
            }
            // BigQuery declares the primary key inside the column list and it is
            // informational (NOT ENFORCED).
            Dialect::BigQuery => {
                format!("CREATE TABLE {table} (\n{cols},\n  PRIMARY KEY ({pk}) NOT ENFORCED\n)")
            }
            // PostgreSQL / MySQL / SQL Server / SQLite declare the key inline.
            Dialect::Postgres | Dialect::MySql | Dialect::SqlServer | Dialect::Sqlite => {
                format!("CREATE TABLE {table} (\n{cols},\n  PRIMARY KEY ({pk})\n)")
            }
        }
    }

    /// Render the `ALTER TABLE ... ADD COLUMN` DDL for `column` in `dialect`.
    pub fn add_column_ddl(&self, column: &Column, dialect: Dialect) -> String {
        // SQL Server's syntax is `ALTER TABLE t ADD col …` (no COLUMN keyword).
        let add = match dialect {
            Dialect::SqlServer => "ADD",
            _ => "ADD COLUMN",
        };
        format!(
            "ALTER TABLE {} {add} {}",
            dialect.quote_ident(&self.table),
            column.column_ddl(dialect)
        )
    }
}

impl Column {
    /// Render this column's `name type [NOT NULL]` fragment in `dialect`.
    pub fn column_ddl(&self, dialect: Dialect) -> String {
        let mut s = format!(
            "{} {}",
            dialect.quote_ident(&self.name),
            dialect.type_ddl(&self.data_type)
        );
        if !self.nullable {
            s.push_str(" NOT NULL");
        }
        s
    }
}

impl fmt::Display for TableSchema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "table {} (", self.table)?;
        for col in &self.columns {
            let null = if col.nullable { "NULL" } else { "NOT NULL" };
            let pk = if self.is_primary_key(&col.name) {
                "  [PK]"
            } else {
                ""
            };
            writeln!(f, "    {} {} {}{}", col.name, col.data_type, null, pk)?;
        }
        write!(f, ") primary key ({})", self.primary_key.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_spanner_column_types() {
        let d = Dialect::Spanner;
        assert_eq!(d.type_ddl(&DataType::String), "STRING(MAX)");
        assert_eq!(d.type_ddl(&DataType::Bytes), "BYTES(MAX)");
        assert_eq!(d.type_ddl(&DataType::Int64), "INT64");
        assert_eq!(
            d.type_ddl(&DataType::Array(Box::new(DataType::Int64))),
            "ARRAY<INT64>"
        );
    }

    #[test]
    fn renders_postgres_and_mysql_column_types() {
        assert_eq!(Dialect::Postgres.type_ddl(&DataType::Int64), "BIGINT");
        assert_eq!(Dialect::Postgres.type_ddl(&DataType::String), "TEXT");
        assert_eq!(Dialect::Postgres.type_ddl(&DataType::Bytes), "BYTEA");
        assert_eq!(
            Dialect::Postgres.type_ddl(&DataType::Array(Box::new(DataType::Int64))),
            "BIGINT[]"
        );
        assert_eq!(Dialect::MySql.type_ddl(&DataType::Bool), "TINYINT(1)");
        assert_eq!(Dialect::MySql.type_ddl(&DataType::String), "LONGTEXT");
        assert_eq!(Dialect::MySql.type_ddl(&DataType::Timestamp), "DATETIME");
    }

    #[test]
    fn renders_sqlite_column_types_by_affinity() {
        let d = Dialect::Sqlite;
        assert_eq!(d.type_ddl(&DataType::Bool), "BOOLEAN");
        assert_eq!(d.type_ddl(&DataType::Int64), "INTEGER");
        assert_eq!(d.type_ddl(&DataType::Float64), "REAL");
        assert_eq!(d.type_ddl(&DataType::Numeric), "NUMERIC");
        assert_eq!(d.type_ddl(&DataType::Bytes), "BLOB");
        assert_eq!(d.type_ddl(&DataType::String), "TEXT");
        assert_eq!(d.type_ddl(&DataType::Date), "DATE");
        assert_eq!(d.type_ddl(&DataType::Timestamp), "DATETIME");
        // No SQLite declaration exists for these — stored as TEXT.
        assert_eq!(d.type_ddl(&DataType::Json), "TEXT");
        assert_eq!(
            d.type_ddl(&DataType::Array(Box::new(DataType::Int64))),
            "TEXT"
        );
    }

    /// Every type this dialect emits a declaration for must read back as the
    /// type it was emitted for. Without this, a table `migrate` creates would
    /// introspect as a *different* design and `diff` would report the same
    /// phantom change forever.
    ///
    /// JSON and arrays are excluded because SQLite has no declaration for
    /// them: both are emitted as `TEXT` and knowingly read back as
    /// [`DataType::String`] (see [`Dialect::type_ddl`]).
    #[test]
    fn sqlite_declared_types_round_trip_through_parse() {
        for dt in [
            DataType::Bool,
            DataType::Int64,
            DataType::Float64,
            DataType::Numeric,
            DataType::String,
            DataType::Bytes,
            DataType::Date,
            DataType::Timestamp,
        ] {
            let declared = Dialect::Sqlite.type_ddl(&dt);
            assert_eq!(
                DataType::parse_sqlite(&declared),
                dt,
                "`{declared}` did not parse back to {dt:?}"
            );
        }
    }

    #[test]
    fn parses_sqlite_types_by_affinity_rules() {
        // Rule order: "INT" is tested first.
        assert_eq!(DataType::parse_sqlite("INTEGER"), DataType::Int64);
        assert_eq!(DataType::parse_sqlite("UNSIGNED BIG INT"), DataType::Int64);
        // CHAR / CLOB / TEXT -> TEXT affinity.
        assert_eq!(
            DataType::parse_sqlite("VARYING CHARACTER(255)"),
            DataType::String
        );
        assert_eq!(DataType::parse_sqlite("CLOB"), DataType::String);
        // BLOB, and an absent declaration, get no affinity.
        assert_eq!(DataType::parse_sqlite("BLOB"), DataType::Bytes);
        assert_eq!(DataType::parse_sqlite(""), DataType::Bytes);
        // REAL / FLOA / DOUB.
        assert_eq!(
            DataType::parse_sqlite("DOUBLE PRECISION"),
            DataType::Float64
        );
        assert_eq!(DataType::parse_sqlite("FLOAT"), DataType::Float64);
        // Everything else falls to NUMERIC.
        assert_eq!(DataType::parse_sqlite("DECIMAL(10,5)"), DataType::Numeric);
        // Refinements that sit above the affinity rules.
        assert_eq!(DataType::parse_sqlite("BOOLEAN"), DataType::Bool);
        assert_eq!(DataType::parse_sqlite("date"), DataType::Date);
        assert_eq!(DataType::parse_sqlite("DATETIME"), DataType::Timestamp);
        assert_eq!(DataType::parse_sqlite("JSON"), DataType::Json);
    }

    #[test]
    fn sqlite_quotes_identifiers_like_postgres() {
        assert_eq!(Dialect::Sqlite.quote_ident("Id"), "\"Id\"");
        assert_eq!(Dialect::Sqlite.quote_ident("a\"b"), "\"a\"\"b\"");
        assert_eq!(Dialect::Sqlite.placeholder(3), "?");
    }

    #[test]
    fn renders_sqlserver_column_types() {
        assert_eq!(Dialect::SqlServer.type_ddl(&DataType::Bool), "BIT");
        assert_eq!(Dialect::SqlServer.type_ddl(&DataType::Int64), "BIGINT");
        assert_eq!(
            Dialect::SqlServer.type_ddl(&DataType::String),
            "NVARCHAR(MAX)"
        );
        assert_eq!(
            Dialect::SqlServer.type_ddl(&DataType::Bytes),
            "VARBINARY(MAX)"
        );
        assert_eq!(
            Dialect::SqlServer.type_ddl(&DataType::Timestamp),
            "DATETIMEOFFSET"
        );
    }

    #[test]
    fn quotes_and_placeholders_per_dialect() {
        assert_eq!(Dialect::Spanner.quote_ident("Id"), "`Id`");
        assert_eq!(Dialect::BigQuery.quote_ident("Id"), "`Id`");
        assert_eq!(Dialect::Postgres.quote_ident("Id"), "\"Id\"");
        assert_eq!(Dialect::MySql.quote_ident("Id"), "`Id`");
        assert_eq!(Dialect::SqlServer.quote_ident("Id"), "[Id]");
        assert_eq!(Dialect::Postgres.placeholder(3), "$3");
        assert_eq!(Dialect::MySql.placeholder(3), "?");
        assert_eq!(Dialect::SqlServer.placeholder(3), "@P3");
    }

    #[test]
    fn quote_ident_escapes_embedded_backtick_googlesql_style() {
        // GoogleSQL escapes a backtick inside a quoted identifier as `\``.
        assert_eq!(Dialect::Spanner.quote_ident("a`b"), "`a\\`b`");
        assert_eq!(Dialect::BigQuery.quote_ident("a`b"), "`a\\`b`");
    }

    #[test]
    fn parses_sqlserver_types() {
        assert_eq!(
            DataType::parse_sqlserver("bigint").unwrap(),
            DataType::Int64
        );
        assert_eq!(
            DataType::parse_sqlserver("nvarchar(255)").unwrap(),
            DataType::String
        );
        assert_eq!(
            DataType::parse_sqlserver("datetime2").unwrap(),
            DataType::Timestamp
        );
        assert_eq!(DataType::parse_sqlserver("bit").unwrap(), DataType::Bool);
        assert_eq!(
            DataType::parse_sqlserver("varbinary(max)").unwrap(),
            DataType::Bytes
        );
    }

    fn sample() -> TableSchema {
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

    #[test]
    fn create_ddl_has_columns_and_pk() {
        let ddl = sample().create_ddl(Dialect::Spanner);
        assert_eq!(
            ddl,
            "CREATE TABLE `T` (\n  `Id` INT64 NOT NULL,\n  `Name` STRING(MAX)\n) PRIMARY KEY (`Id`)"
        );
    }

    #[test]
    fn create_ddl_postgres_quotes_and_inlines_pk() {
        let ddl = sample().create_ddl(Dialect::Postgres);
        assert_eq!(
            ddl,
            "CREATE TABLE \"T\" (\n  \"Id\" BIGINT NOT NULL,\n  \"Name\" TEXT,\n  PRIMARY KEY (\"Id\")\n)"
        );
    }

    #[test]
    fn parses_postgres_types() {
        assert_eq!(DataType::parse_postgres("int8").unwrap(), DataType::Int64);
        assert_eq!(
            DataType::parse_postgres("character varying").unwrap(),
            DataType::String
        );
        assert_eq!(
            DataType::parse_postgres("timestamptz").unwrap(),
            DataType::Timestamp
        );
        assert_eq!(
            DataType::parse_postgres("integer[]").unwrap(),
            DataType::Array(Box::new(DataType::Int64))
        );
        assert_eq!(
            DataType::parse_postgres("_int4").unwrap(),
            DataType::Array(Box::new(DataType::Int64))
        );
        assert!(DataType::parse_postgres("geometry").is_err());
    }

    #[test]
    fn parses_mysql_types() {
        assert_eq!(DataType::parse_mysql("BIGINT").unwrap(), DataType::Int64);
        assert_eq!(DataType::parse_mysql("tinyint(1)").unwrap(), DataType::Bool);
        assert_eq!(
            DataType::parse_mysql("varchar(255)").unwrap(),
            DataType::String
        );
        assert_eq!(
            DataType::parse_mysql("datetime").unwrap(),
            DataType::Timestamp
        );
        assert_eq!(DataType::parse_mysql("longblob").unwrap(), DataType::Bytes);
    }
}
