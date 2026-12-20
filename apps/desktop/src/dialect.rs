//! `Dia`: the set of schema dialects selectable in the Studio, as a
//! source (parseable) or a target (emittable).

/// A dialect selectable in the Studio, as a source or a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dia {
    Postgres,
    Mysql,
    Sqlite,
    Mssql,
    Dbml,
    Tabula,
    Atlas,
}

impl Dia {
    /// The engine's dialect code, as accepted by `core_wasm::{parsers,emitters}::dispatch`.
    pub fn code(self) -> &'static str {
        match self {
            Dia::Postgres => "postgres",
            Dia::Mysql => "mysql",
            Dia::Sqlite => "sqlite",
            Dia::Mssql => "mssql",
            Dia::Dbml => "dbml",
            Dia::Tabula => "tabula",
            Dia::Atlas => "atlas",
        }
    }

    /// The conventional file extension for a "Save As" default file name.
    pub fn extension(self) -> &'static str {
        match self {
            Dia::Postgres | Dia::Mysql | Dia::Sqlite | Dia::Mssql => "sql",
            Dia::Dbml => "dbml",
            Dia::Tabula => "tabula",
            Dia::Atlas => "hcl",
        }
    }

    /// Whether this is one of the four SQL dialects (safe to run through a
    /// SQL formatter — DBML/Tabula/HCL would be mangled by one).
    pub fn is_sql(self) -> bool {
        matches!(self, Dia::Postgres | Dia::Mysql | Dia::Sqlite | Dia::Mssql)
    }

    /// Dialects that can be parsed (used as the source).
    pub fn sources() -> Vec<Dia> {
        vec![
            Dia::Postgres,
            Dia::Mysql,
            Dia::Sqlite,
            Dia::Mssql,
            Dia::Dbml,
            Dia::Tabula,
        ]
    }

    /// Dialects that can be emitted (used as the target).
    pub fn targets() -> Vec<Dia> {
        vec![
            Dia::Postgres,
            Dia::Mysql,
            Dia::Sqlite,
            Dia::Mssql,
            Dia::Dbml,
            Dia::Tabula,
            Dia::Atlas,
        ]
    }

    /// The source dialect matching a file extension, if recognized (used by
    /// "Open…" to auto-switch the source pick-list for `.dbml` files).
    pub fn from_extension(ext: &str) -> Option<Dia> {
        match ext.to_ascii_lowercase().as_str() {
            "dbml" => Some(Dia::Dbml),
            "tabula" => Some(Dia::Tabula),
            _ => None,
        }
    }
}

impl std::fmt::Display for Dia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = match self {
            Dia::Postgres => "PostgreSQL",
            Dia::Mysql => "MySQL",
            Dia::Sqlite => "SQLite",
            Dia::Mssql => "SQL Server",
            Dia::Dbml => "DBML",
            Dia::Tabula => "Tabula DSL",
            Dia::Atlas => "Atlas HCL",
        };
        f.write_str(label)
    }
}
