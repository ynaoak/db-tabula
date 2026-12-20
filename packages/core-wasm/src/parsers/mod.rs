pub mod dbml;
pub mod hints;
pub mod shared;
pub mod sql_mssql;
pub mod sql_mysql;
pub mod sql_pg;
pub mod sql_sqlite;
pub mod tabula;

use crate::ir::Schema;

pub fn dispatch(input: &str, dialect: &str) -> Result<Schema, String> {
    match dialect {
        "postgres" | "postgresql" | "pg" => sql_pg::parse(input),
        "mysql" => sql_mysql::parse(input),
        "sqlite" => sql_sqlite::parse(input),
        "mssql" | "sqlserver" => sql_mssql::parse(input),
        "dbml" => dbml::parse(input),
        "tabula" | "tbl" => tabula::parse(input),
        other => Err(format!("Unsupported dialect: {other}")),
    }
}
