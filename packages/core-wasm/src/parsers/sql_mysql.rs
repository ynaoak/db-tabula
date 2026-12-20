use sqlparser::ast::{
    self, ColumnOption, ColumnOptionDef, DataType, GeneratedAs, GeneratedExpressionMode, Statement,
    UserDefinedTypeRepresentation,
};
use sqlparser::dialect::MySqlDialect;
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
    let dialect = MySqlDialect {};
    let statements =
        Parser::parse_sql(&dialect, sql).map_err(|e| format!("MySQL parse error: {e}"))?;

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
            // MySQL doesn't have CREATE TYPE, but some schemas use it for compatibility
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
    ct: sqlparser::ast::CreateTable, // not ref, moved from match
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
            // MySQL AUTO_INCREMENT comes as DialectSpecific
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
        // TINYINT(1) is MySQL's conventional BOOLEAN
        DataType::TinyInt(Some(1)) => (CanonicalType::Bool, "TINYINT(1)".into(), false),
        DataType::TinyInt(len) => {
            let native = len
                .map(|l| format!("TINYINT({l})"))
                .unwrap_or("TINYINT".into());
            (
                CanonicalType::Int {
                    size: IntSize::Small,
                    signed: true,
                },
                native,
                false,
            )
        }
        DataType::TinyIntUnsigned(Some(1)) => {
            (CanonicalType::Bool, "TINYINT(1) UNSIGNED".into(), false)
        }
        DataType::TinyIntUnsigned(len) => {
            let native = len
                .map(|l| format!("TINYINT({l}) UNSIGNED"))
                .unwrap_or("TINYINT UNSIGNED".into());
            (
                CanonicalType::Int {
                    size: IntSize::Small,
                    signed: false,
                },
                native,
                false,
            )
        }
        DataType::SmallInt(len) => {
            let native = len
                .map(|l| format!("SMALLINT({l})"))
                .unwrap_or("SMALLINT".into());
            (
                CanonicalType::Int {
                    size: IntSize::Small,
                    signed: true,
                },
                native,
                false,
            )
        }
        DataType::Int2Unsigned(len) | DataType::SmallIntUnsigned(len) => {
            let native = len
                .map(|l| format!("SMALLINT({l}) UNSIGNED"))
                .unwrap_or("SMALLINT UNSIGNED".into());
            (
                CanonicalType::Int {
                    size: IntSize::Small,
                    signed: false,
                },
                native,
                false,
            )
        }
        DataType::MediumInt(len) => {
            // MEDIUMINT (3 bytes) has no canonical → map to Regular with warning
            warnings.push(warn_unsupported(
                "MEDIUMINT has no canonical equivalent — mapped to INT",
                &loc,
            ));
            let native = len
                .map(|l| format!("MEDIUMINT({l})"))
                .unwrap_or("MEDIUMINT".into());
            (
                CanonicalType::Int {
                    size: IntSize::Regular,
                    signed: true,
                },
                native,
                false,
            )
        }
        DataType::MediumIntUnsigned(len) => {
            warnings.push(warn_unsupported(
                "MEDIUMINT UNSIGNED has no canonical equivalent — mapped to INT UNSIGNED",
                &loc,
            ));
            let native = len
                .map(|l| format!("MEDIUMINT({l}) UNSIGNED"))
                .unwrap_or("MEDIUMINT UNSIGNED".into());
            (
                CanonicalType::Int {
                    size: IntSize::Regular,
                    signed: false,
                },
                native,
                false,
            )
        }
        DataType::Int(len) | DataType::Integer(len) | DataType::Int4(len) => {
            let native = len.map(|l| format!("INT({l})")).unwrap_or("INT".into());
            (
                CanonicalType::Int {
                    size: IntSize::Regular,
                    signed: true,
                },
                native,
                false,
            )
        }
        DataType::IntUnsigned(len)
        | DataType::Int4Unsigned(len)
        | DataType::IntegerUnsigned(len) => {
            let native = len
                .map(|l| format!("INT({l}) UNSIGNED"))
                .unwrap_or("INT UNSIGNED".into());
            (
                CanonicalType::Int {
                    size: IntSize::Regular,
                    signed: false,
                },
                native,
                false,
            )
        }
        DataType::BigInt(len) => {
            let native = len
                .map(|l| format!("BIGINT({l})"))
                .unwrap_or("BIGINT".into());
            (
                CanonicalType::Int {
                    size: IntSize::Big,
                    signed: true,
                },
                native,
                false,
            )
        }
        DataType::BigIntUnsigned(len) | DataType::Int8Unsigned(len) => {
            let native = len
                .map(|l| format!("BIGINT({l}) UNSIGNED"))
                .unwrap_or("BIGINT UNSIGNED".into());
            (
                CanonicalType::Int {
                    size: IntSize::Big,
                    signed: false,
                },
                native,
                false,
            )
        }

        // ── Float family ───────────────────────────────────────────────────
        DataType::Float(len) => {
            let p = len.unwrap_or(0);
            if p <= 24 {
                (
                    CanonicalType::Float {
                        precision: FloatPrecision::Single,
                    },
                    if p == 0 {
                        "FLOAT".into()
                    } else {
                        format!("FLOAT({p})")
                    },
                    false,
                )
            } else {
                (
                    CanonicalType::Float {
                        precision: FloatPrecision::Double,
                    },
                    format!("FLOAT({p})"),
                    false,
                )
            }
        }
        DataType::Real | DataType::Float4 => (
            CanonicalType::Float {
                precision: FloatPrecision::Single,
            },
            "FLOAT".into(),
            false,
        ),
        DataType::Double(_) | DataType::DoublePrecision | DataType::Float8 => (
            CanonicalType::Float {
                precision: FloatPrecision::Double,
            },
            "DOUBLE".into(),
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
        DataType::Boolean | DataType::Bool => (CanonicalType::Bool, "TINYINT(1)".into(), false),

        // ── Text family ────────────────────────────────────────────────────
        DataType::Varchar(len) | DataType::CharVarying(len) | DataType::CharacterVarying(len) => {
            let max = char_len_to_u32(len.as_ref());
            let native = max
                .map(|m| format!("VARCHAR({m})"))
                .unwrap_or("VARCHAR(255)".into());
            (CanonicalType::Text { max }, native, false)
        }
        DataType::Char(len) | DataType::Character(len) => {
            let max = char_len_to_u32(len.as_ref());
            let native = max
                .map(|m| format!("CHAR({m})"))
                .unwrap_or("CHAR(1)".into());
            (CanonicalType::Text { max }, native, false)
        }
        DataType::Text => (CanonicalType::Text { max: None }, "TEXT".into(), false),
        DataType::TinyText => (
            CanonicalType::Text { max: Some(255) },
            "TINYTEXT".into(),
            false,
        ),
        DataType::MediumText => (
            CanonicalType::Text { max: None },
            "MEDIUMTEXT".into(),
            false,
        ),
        DataType::LongText => (CanonicalType::Text { max: None }, "LONGTEXT".into(), false),

        // ── Date / Time ────────────────────────────────────────────────────
        DataType::Date => (CanonicalType::Date, "DATE".into(), false),
        DataType::Datetime(p) => {
            let prec = p.unwrap_or(0) as u8;
            (
                CanonicalType::DateTime {
                    with_tz: false,
                    precision: prec,
                },
                "DATETIME".into(),
                false,
            )
        }
        DataType::Timestamp(p, _) => {
            // MySQL TIMESTAMP is not TZ-aware in the same sense as PostgreSQL
            let prec = p.unwrap_or(0) as u8;
            (
                CanonicalType::DateTime {
                    with_tz: false,
                    precision: prec,
                },
                "TIMESTAMP".into(),
                false,
            )
        }
        DataType::Time(p, _) => {
            let prec = p.unwrap_or(0) as u8;
            (
                CanonicalType::Time {
                    with_tz: false,
                    precision: prec,
                },
                "TIME".into(),
                false,
            )
        }

        // ── JSON ───────────────────────────────────────────────────────────
        DataType::JSON => (CanonicalType::Json, "JSON".into(), false),
        DataType::JSONB => (CanonicalType::Json, "JSON".into(), false),

        // ── Binary ─────────────────────────────────────────────────────────
        DataType::Bytea | DataType::TinyBlob => (
            CanonicalType::Binary { max: Some(255) },
            "TINYBLOB".into(),
            false,
        ),
        DataType::Blob(max) => (
            CanonicalType::Binary {
                max: max.map(|m| m as u32),
            },
            "BLOB".into(),
            false,
        ),
        DataType::MediumBlob => (
            CanonicalType::Binary { max: None },
            "MEDIUMBLOB".into(),
            false,
        ),
        DataType::LongBlob => (
            CanonicalType::Binary { max: None },
            "LONGBLOB".into(),
            false,
        ),

        // ── MySQL ENUM (inline) ────────────────────────────────────────────
        DataType::Enum(values, _) => {
            use sqlparser::ast::EnumMember;
            let vals = values
                .iter()
                .map(|v| match v {
                    EnumMember::Name(s) => format!("'{s}'"),
                    EnumMember::NamedValue(s, _) => format!("'{s}'"),
                })
                .collect::<Vec<_>>()
                .join(", ");
            let native = format!("ENUM({vals})");
            // Inline enum → Custom (no canonical IR for inline enums)
            (
                CanonicalType::Custom {
                    raw: native.clone(),
                },
                native,
                false,
            )
        }

        // ── Custom / UUID ──────────────────────────────────────────────────
        DataType::Uuid => (CanonicalType::Uuid, "CHAR(36)".into(), false),

        other => {
            let s = other.to_string();
            warnings.push(Warning {
                severity: crate::ir::Severity::Warning,
                category: WarningCategory::UnsupportedFeature,
                message: format!("Unmapped MySQL type '{s}' — kept as Custom"),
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
    fn parses_tinyint1_as_bool() {
        let sql = "CREATE TABLE t (flag TINYINT(1) NOT NULL DEFAULT 0);";
        let schema = parse(sql).expect("parse failed");
        let col = &schema.tables[0].columns[0];
        assert!(matches!(col.canonical_type, CanonicalType::Bool));
    }

    #[test]
    fn parses_auto_increment() {
        let sql =
            "CREATE TABLE users (id INT NOT NULL AUTO_INCREMENT PRIMARY KEY, name VARCHAR(100));";
        let schema = parse(sql).expect("parse failed");
        let id_col = &schema.tables[0].columns[0];
        assert!(id_col.is_auto_increment);
    }

    #[test]
    fn parses_foreign_key() {
        let sql = "
            CREATE TABLE orders (
                id INT AUTO_INCREMENT PRIMARY KEY,
                user_id INT NOT NULL,
                CONSTRAINT fk_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
            );
        ";
        let schema = parse(sql).expect("parse failed");
        assert_eq!(schema.tables[0].foreign_keys.len(), 1);
    }
}
