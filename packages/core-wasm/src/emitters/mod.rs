pub mod atlas_hcl;
pub mod casing;
pub mod code_cpp;
pub mod code_csharp;
pub mod code_dart;
pub mod code_elixir;
pub mod code_go;
pub mod code_graphql;
pub mod code_java;
pub mod code_kotlin;
pub mod code_moonbit;
pub mod code_openapi;
pub mod code_php;
pub mod code_prisma;
pub mod code_protobuf;
pub mod code_py;
pub mod code_ruby;
pub mod code_rust;
pub mod code_scala;
pub mod code_swift;
pub mod code_ts;
pub mod dbml;
pub mod json_schema;
pub mod markdown;
pub mod relations;
pub mod soft_refs;
pub mod sql_mssql;
pub mod sql_mysql;
pub mod sql_pg;
pub mod sql_sqlite;
pub mod tabula;
pub mod trigger;
pub mod yaml;

use crate::ir::{Schema, Warning};

pub fn dispatch(schema: &Schema, dialect: &str) -> Result<String, String> {
    match dialect {
        "postgres" | "postgresql" | "pg" => Ok(sql_pg::emit(schema)),
        "mysql" => {
            let (sql, _warnings) = sql_mysql::emit(schema);
            Ok(sql)
        }
        "sqlite" => {
            let (sql, _warnings) = sql_sqlite::emit(schema);
            Ok(sql)
        }
        "mssql" | "sqlserver" => {
            let (sql, _warnings) = sql_mssql::emit(schema);
            Ok(sql)
        }
        "dbml" => Ok(dbml::emit(schema)),
        "atlas" | "atlas-hcl" | "hcl" => Ok(atlas_hcl::emit(schema)),
        "tabula" | "tbl" => Ok(tabula::emit(schema)),
        "json-schema" | "jsonschema" => Ok(json_schema::emit(schema)),
        "markdown" | "md" => Ok(markdown::emit(schema)),
        "yaml" | "yml" => Ok(yaml::emit(schema)),
        "typescript" | "ts" => Ok(code_ts::emit(schema)),
        "go" | "golang" => Ok(code_go::emit(schema)),
        "python" | "py" => Ok(code_py::emit(schema)),
        "rust" | "rs" => Ok(code_rust::emit(schema)),
        "php" => Ok(code_php::emit(schema)),
        "ruby" | "rb" => Ok(code_ruby::emit(schema)),
        "moonbit" | "mbt" => Ok(code_moonbit::emit(schema)),
        "csharp" | "cs" | "c#" => Ok(code_csharp::emit(schema)),
        "java" => Ok(code_java::emit(schema)),
        "kotlin" | "kt" => Ok(code_kotlin::emit(schema)),
        "swift" => Ok(code_swift::emit(schema)),
        "dart" => Ok(code_dart::emit(schema)),
        "elixir" | "ex" => Ok(code_elixir::emit(schema)),
        "scala" => Ok(code_scala::emit(schema)),
        "cpp" | "c++" => Ok(code_cpp::emit(schema)),
        "protobuf" | "proto" => Ok(code_protobuf::emit(schema)),
        "graphql" | "gql" => Ok(code_graphql::emit(schema)),
        "prisma" => Ok(code_prisma::emit(schema)),
        "openapi" => Ok(code_openapi::emit(schema)),
        other => Err(format!("Unsupported dialect: {other}")),
    }
}

/// Emit SQL with warnings (used by lib.rs for the emit_sql_with_warnings export).
pub fn dispatch_with_warnings(
    schema: &Schema,
    dialect: &str,
) -> Result<(String, Vec<Warning>), String> {
    match dialect {
        "postgres" | "postgresql" | "pg" => Ok((sql_pg::emit(schema), vec![])),
        "mysql" => Ok(sql_mysql::emit(schema)),
        "sqlite" => Ok(sql_sqlite::emit(schema)),
        "mssql" | "sqlserver" => Ok(sql_mssql::emit(schema)),
        "dbml" => Ok((dbml::emit(schema), vec![])),
        "atlas" | "atlas-hcl" | "hcl" => Ok((atlas_hcl::emit(schema), vec![])),
        "tabula" | "tbl" => Ok((tabula::emit(schema), vec![])),
        "json-schema" | "jsonschema" => Ok((json_schema::emit(schema), vec![])),
        "markdown" | "md" => Ok((markdown::emit(schema), vec![])),
        "yaml" | "yml" => Ok((yaml::emit(schema), vec![])),
        "typescript" | "ts" => Ok((code_ts::emit(schema), vec![])),
        "go" | "golang" => Ok((code_go::emit(schema), vec![])),
        "python" | "py" => Ok((code_py::emit(schema), vec![])),
        "rust" | "rs" => Ok((code_rust::emit(schema), vec![])),
        "php" => Ok((code_php::emit(schema), vec![])),
        "ruby" | "rb" => Ok((code_ruby::emit(schema), vec![])),
        "moonbit" | "mbt" => Ok((code_moonbit::emit(schema), vec![])),
        "csharp" | "cs" | "c#" => Ok((code_csharp::emit(schema), vec![])),
        "java" => Ok((code_java::emit(schema), vec![])),
        "kotlin" | "kt" => Ok((code_kotlin::emit(schema), vec![])),
        "swift" => Ok((code_swift::emit(schema), vec![])),
        "dart" => Ok((code_dart::emit(schema), vec![])),
        "elixir" | "ex" => Ok((code_elixir::emit(schema), vec![])),
        "scala" => Ok((code_scala::emit(schema), vec![])),
        "cpp" | "c++" => Ok((code_cpp::emit(schema), vec![])),
        "protobuf" | "proto" => Ok((code_protobuf::emit(schema), vec![])),
        "graphql" | "gql" => Ok((code_graphql::emit(schema), vec![])),
        "prisma" => Ok((code_prisma::emit(schema), vec![])),
        "openapi" => Ok((code_openapi::emit(schema), vec![])),
        other => Err(format!("Unsupported dialect: {other}")),
    }
}
