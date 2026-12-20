use sqlparser::ast::{
    self, ColumnOption, ColumnOptionDef, DataType, GeneratedAs, GeneratedExpressionMode, Statement,
    UserDefinedTypeRepresentation,
};
use sqlparser::dialect::MsSqlDialect;
use sqlparser::parser::Parser;

use crate::ir::{
    CanonicalType, CheckConstraint, Column, EnumType, FloatPrecision, ForeignKey, GeneratedColumn,
    Index, IntSize, PrimaryKey, Reference, Schema, Severity, Table, Warning, WarningCategory,
};
use crate::parsers::shared::{
    char_len_to_u32, exact_number_info, is_auto_increment_option, last_ident,
    process_inline_column_options, process_table_constraints, schema_part, warn_unsupported,
};

// ─── Public entry point ────────────────────────────────────────────────────

pub fn parse(sql: &str) -> Result<Schema, String> {
    let dialect = MsSqlDialect {};
    let statements =
        Parser::parse_sql(&dialect, sql).map_err(|e| format!("SQL Server parse error: {e}"))?;

    // Cardinality the author wrote in a comment; sqlparser drops comments,
    // so it is read from the raw text (see `parsers::hints`).
    let mut schema = Schema {
        relation_hints: super::hints::scan(sql),
        ..Default::default()
    };

    for stmt in statements {
        match stmt {
            Statement::CreateTable(ct) => match convert_create_table(ct, &mut schema.warnings) {
                Ok(table) => {
                    for fk in &table.foreign_keys {
                        schema.references.push(Reference {
                            from_table: table.name.clone(),
                            from_schema: table.schema.clone(),
                            from_columns: fk.columns.clone(),
                            to_table: fk.ref_table.clone(),
                            to_schema: fk.ref_schema.clone(),
                            to_columns: fk.ref_columns.clone(),
                            on_delete: fk.on_delete.clone(),
                            on_update: fk.on_update.clone(),
                        });
                    }
                    schema.tables.push(table);
                }
                Err(e) => schema.warnings.push(Warning {
                    severity: Severity::Error,
                    category: WarningCategory::ParseError,
                    message: e,
                    location: None,
                }),
            },
            Statement::CreateType {
                name,
                representation: UserDefinedTypeRepresentation::Enum { labels },
            } => {
                schema.enums.push(EnumType {
                    name: last_ident(&name),
                    schema: schema_part(&name),
                    values: labels.iter().map(|i| i.value.clone()).collect(),
                });
            }
            Statement::CreateType { .. } => {}
            Statement::CreateIndex(ci) => {
                let table_name = last_ident(&ci.table_name);
                if let Some(table) = schema.tables.iter_mut().find(|t| t.name == table_name) {
                    table.indexes.push(Index {
                        name: ci.name.as_ref().map(last_ident),
                        columns: ci.columns.iter().map(|o| o.expr.to_string()).collect(),
                        unique: ci.unique,
                        partial_predicate: ci.predicate.as_ref().map(|e| e.to_string()),
                    });
                }
            }
            _ => {}
        }
    }

    // References written as `-- @ref` comments (see `parsers::hints`).
    super::hints::apply_refs(&mut schema, sql);
    Ok(schema)
}

// ─── CREATE TABLE → Table ──────────────────────────────────────────────────

fn convert_create_table(
    ct: sqlparser::ast::CreateTable,
    warnings: &mut Vec<Warning>,
) -> Result<Table, String> {
    let table_name = last_ident(&ct.name);
    let schema_name = schema_part(&ct.name);

    let mut columns: Vec<Column> = Vec::new();
    let mut primary_key: Option<PrimaryKey> = None;
    let mut indexes: Vec<Index> = Vec::new();
    let mut foreign_keys: Vec<ForeignKey> = Vec::new();
    let mut checks: Vec<CheckConstraint> = Vec::new();

    for col_def in &ct.columns {
        let col = convert_column(col_def, &table_name, warnings);
        process_inline_column_options(
            &col.name,
            &col_def.options,
            &mut primary_key,
            &mut foreign_keys,
            &mut indexes,
            &mut checks,
        );
        columns.push(col);
    }

    process_table_constraints(
        &ct.constraints,
        &mut primary_key,
        &mut indexes,
        &mut foreign_keys,
        &mut checks,
    );

    Ok(Table {
        name: table_name,
        schema: schema_name,
        columns,
        primary_key,
        indexes,
        foreign_keys,
        checks,
        comment: ct.comment.as_ref().map(|c| c.to_string()),
    })
}

// ─── Column ────────────────────────────────────────────────────────────────

fn convert_column(
    col_def: &ast::ColumnDef,
    table_name: &str,
    warnings: &mut Vec<Warning>,
) -> Column {
    let name = col_def.name.value.clone();
    let (canonical_type, native_type, mut is_auto_increment) =
        convert_data_type(&col_def.data_type, &name, table_name, warnings);

    let mut nullable = true;
    let mut default: Option<String> = None;
    let mut generated: Option<GeneratedColumn> = None;
    let mut comment: Option<String> = None;

    for ColumnOptionDef { option, .. } in &col_def.options {
        match option {
            ColumnOption::NotNull => nullable = false,
            ColumnOption::Null => nullable = true,
            ColumnOption::Default(expr) => default = Some(expr.to_string()),
            ColumnOption::Generated {
                generated_as,
                generation_expr,
                generation_expr_mode,
                ..
            } => {
                if matches!(generated_as, GeneratedAs::ExpStored | GeneratedAs::Always) {
                    let stored =
                        !matches!(generation_expr_mode, Some(GeneratedExpressionMode::Virtual));
                    generated = Some(GeneratedColumn {
                        expression: generation_expr
                            .as_ref()
                            .map(|e| e.to_string())
                            .unwrap_or_default(),
                        stored,
                    });
                }
            }
            ColumnOption::Comment(c) => comment = Some(c.clone()),
            // MSSQL IDENTITY column option
            ColumnOption::Identity(_) => {
                is_auto_increment = true;
                nullable = false;
            }
            // Fallback for DialectSpecific tokens (covers edge cases)
            ColumnOption::DialectSpecific(tokens) if is_auto_increment_option(tokens) => {
                is_auto_increment = true;
                nullable = false;
            }
            _ => {}
        }
    }

    if is_auto_increment {
        nullable = false;
    }

    Column {
        name,
        canonical_type,
        native_type,
        nullable,
        default,
        is_auto_increment,
        generated,
        comment,
    }
}

// ─── DataType → CanonicalType ──────────────────────────────────────────────

fn convert_data_type(
    data_type: &DataType,
    col_name: &str,
    table_name: &str,
    warnings: &mut Vec<Warning>,
) -> (CanonicalType, String, bool) {
    let loc = format!("{table_name}.{col_name}");

    match data_type {
        // ── Integer family ─────────────────────────────────────────────────
        DataType::TinyInt(_) => {
            // MSSQL TINYINT = 0..255 (unsigned byte) — map to Small
            (
                CanonicalType::Int {
                    size: IntSize::Small,
                    signed: false,
                },
                "TINYINT".into(),
                false,
            )
        }
        DataType::SmallInt(_) | DataType::Int2(_) => (
            CanonicalType::Int {
                size: IntSize::Small,
                signed: true,
            },
            "SMALLINT".into(),
            false,
        ),
        DataType::Int(_) | DataType::Integer(_) | DataType::Int4(_) => (
            CanonicalType::Int {
                size: IntSize::Regular,
                signed: true,
            },
            "INT".into(),
            false,
        ),
        DataType::BigInt(_) | DataType::Int8(_) => (
            CanonicalType::Int {
                size: IntSize::Big,
                signed: true,
            },
            "BIGINT".into(),
            false,
        ),

        // ── Float family ───────────────────────────────────────────────────
        DataType::Real | DataType::Float4 => (
            CanonicalType::Float {
                precision: FloatPrecision::Single,
            },
            "REAL".into(),
            false,
        ),
        DataType::Float(p) => {
            let prec = p.unwrap_or(53);
            if prec <= 24 {
                (
                    CanonicalType::Float {
                        precision: FloatPrecision::Single,
                    },
                    format!("FLOAT({prec})"),
                    false,
                )
            } else {
                (
                    CanonicalType::Float {
                        precision: FloatPrecision::Double,
                    },
                    format!("FLOAT({prec})"),
                    false,
                )
            }
        }
        DataType::Double(_) | DataType::DoublePrecision | DataType::Float8 => (
            CanonicalType::Float {
                precision: FloatPrecision::Double,
            },
            "FLOAT".into(),
            false,
        ),

        // ── Decimal ────────────────────────────────────────────────────────
        DataType::Decimal(info) | DataType::Numeric(info) => {
            let (p, s) = exact_number_info(info);
            let native = if p > 0 {
                format!("DECIMAL({p}, {s})")
            } else {
                "DECIMAL".into()
            };
            (
                CanonicalType::Decimal {
                    precision: p,
                    scale: s,
                },
                native,
                false,
            )
        }

        // ── Boolean ────────────────────────────────────────────────────────
        DataType::Boolean | DataType::Bool => (CanonicalType::Bool, "BIT".into(), false),

        // ── Text family ────────────────────────────────────────────────────
        // MSSQL uses NVARCHAR for unicode text (the preferred type)
        DataType::Varchar(len) | DataType::CharVarying(len) | DataType::CharacterVarying(len) => {
            let max = char_len_to_u32(len.as_ref());
            let native = match max {
                None => "NVARCHAR(MAX)".into(),
                Some(u32::MAX) => "NVARCHAR(MAX)".into(),
                Some(m) => format!("NVARCHAR({m})"),
            };
            (CanonicalType::Text { max }, native, false)
        }
        DataType::Char(len) | DataType::Character(len) => {
            let max = char_len_to_u32(len.as_ref());
            let native = max
                .map(|m| format!("NCHAR({m})"))
                .unwrap_or("NCHAR(1)".into());
            (CanonicalType::Text { max }, native, false)
        }
        DataType::Text => (
            CanonicalType::Text { max: None },
            "NVARCHAR(MAX)".into(),
            false,
        ),
        DataType::Clob(_) => (
            CanonicalType::Text { max: None },
            "NVARCHAR(MAX)".into(),
            false,
        ),

        // ── Date / Time ────────────────────────────────────────────────────
        DataType::Date => (CanonicalType::Date, "DATE".into(), false),
        DataType::Datetime(_) => (
            CanonicalType::DateTime {
                with_tz: false,
                precision: 3,
            },
            "DATETIME".into(),
            false,
        ),
        DataType::Timestamp(p, _) => {
            let prec = p.unwrap_or(7) as u8;
            (
                CanonicalType::DateTime {
                    with_tz: false,
                    precision: prec,
                },
                format!("DATETIME2({prec})"),
                false,
            )
        }
        DataType::Time(p, _) => {
            let prec = p.unwrap_or(7) as u8;
            (
                CanonicalType::Time {
                    with_tz: false,
                    precision: prec,
                },
                format!("TIME({prec})"),
                false,
            )
        }

        // ── JSON ───────────────────────────────────────────────────────────
        DataType::JSON | DataType::JSONB => {
            warnings.push(warn_unsupported(
                "JSON stored as NVARCHAR(MAX) in SQL Server",
                &loc,
            ));
            (CanonicalType::Json, "NVARCHAR(MAX)".into(), false)
        }

        // ── Binary ─────────────────────────────────────────────────────────
        DataType::Varbinary(size) => {
            let max = size.as_ref().and_then(|s| match s {
                sqlparser::ast::BinaryLength::Max => None,
                sqlparser::ast::BinaryLength::IntegerLength { length, .. } => Some(*length as u32),
            });
            let native = match max {
                None => "VARBINARY(MAX)".into(),
                Some(m) => format!("VARBINARY({m})"),
            };
            (CanonicalType::Binary { max }, native, false)
        }
        DataType::Bytea
        | DataType::Blob(_)
        | DataType::TinyBlob
        | DataType::MediumBlob
        | DataType::LongBlob => (
            CanonicalType::Binary { max: None },
            "VARBINARY(MAX)".into(),
            false,
        ),

        // ── UUID ───────────────────────────────────────────────────────────
        DataType::Uuid => (CanonicalType::Uuid, "UNIQUEIDENTIFIER".into(), false),

        other => {
            let s = other.to_string();
            // Check for common MSSQL custom type names
            let upper = s.to_uppercase();
            if upper.starts_with("NVARCHAR") {
                let max = if upper.contains("MAX") {
                    None
                } else {
                    // try to parse length from NVARCHAR(n)
                    None
                };
                return (CanonicalType::Text { max }, s, false);
            }
            if upper == "BIT" {
                return (CanonicalType::Bool, "BIT".into(), false);
            }
            if upper == "UNIQUEIDENTIFIER" {
                return (CanonicalType::Uuid, "UNIQUEIDENTIFIER".into(), false);
            }
            if upper.starts_with("DATETIME2") {
                return (
                    CanonicalType::DateTime {
                        with_tz: false,
                        precision: 7,
                    },
                    s,
                    false,
                );
            }
            if upper.starts_with("DATETIMEOFFSET") {
                return (
                    CanonicalType::DateTime {
                        with_tz: true,
                        precision: 7,
                    },
                    s,
                    false,
                );
            }
            warnings.push(Warning {
                severity: crate::ir::Severity::Warning,
                category: WarningCategory::UnsupportedFeature,
                message: format!("Unmapped SQL Server type '{s}' — kept as Custom"),
                location: Some(loc),
            });
            (CanonicalType::Custom { raw: s.clone() }, s, false)
        }
    }
}

// ─── Unit tests ────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_identity_column() {
        let sql = "CREATE TABLE users (id INT IDENTITY(1,1) NOT NULL PRIMARY KEY, name NVARCHAR(100) NOT NULL);";
        let schema = parse(sql).expect("parse failed");
        let id_col = &schema.tables[0].columns[0];
        assert!(id_col.is_auto_increment);
        assert!(matches!(id_col.canonical_type, CanonicalType::Int { .. }));
    }

    #[test]
    fn parses_bit_as_bool() {
        let sql = "CREATE TABLE t (active BIT NOT NULL DEFAULT 1);";
        let schema = parse(sql).expect("parse failed");
        let col = &schema.tables[0].columns[0];
        assert!(matches!(col.canonical_type, CanonicalType::Bool));
    }

    #[test]
    fn parses_uniqueidentifier() {
        let sql = "CREATE TABLE t (id UNIQUEIDENTIFIER NOT NULL DEFAULT NEWID());";
        let schema = parse(sql).expect("parse failed");
        let col = &schema.tables[0].columns[0];
        assert!(matches!(col.canonical_type, CanonicalType::Uuid));
    }

    #[test]
    fn parses_foreign_key() {
        let sql = "
            CREATE TABLE orders (
                id INT IDENTITY(1,1) NOT NULL PRIMARY KEY,
                user_id INT NOT NULL,
                CONSTRAINT fk_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
            );
        ";
        let schema = parse(sql).expect("parse failed");
        assert_eq!(schema.tables[0].foreign_keys.len(), 1);
    }
}
