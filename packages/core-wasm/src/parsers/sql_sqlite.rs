use sqlparser::ast::{
    self, ColumnOption, ColumnOptionDef, DataType, GeneratedAs, GeneratedExpressionMode, Statement,
};
use sqlparser::dialect::SQLiteDialect;
use sqlparser::parser::Parser;

use crate::ir::{
    CanonicalType, CheckConstraint, Column, EnumType, FloatPrecision, ForeignKey, GeneratedColumn,
    Index, IntSize, PrimaryKey, Reference, Schema, Severity, Table, Warning, WarningCategory,
};
use crate::parsers::shared::{
    char_len_to_u32, exact_number_info, is_auto_increment_option, last_ident,
    process_inline_column_options, process_table_constraints, schema_part,
};

// ─── Public entry point ────────────────────────────────────────────────────

pub fn parse(sql: &str) -> Result<Schema, String> {
    let dialect = SQLiteDialect {};
    let statements =
        Parser::parse_sql(&dialect, sql).map_err(|e| format!("SQLite parse error: {e}"))?;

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
            // SQLite has no CREATE TYPE, but include enum stub for compatibility
            Statement::CreateType {
                name,
                representation,
            } => {
                use sqlparser::ast::UserDefinedTypeRepresentation;
                if let UserDefinedTypeRepresentation::Enum { labels } = representation {
                    schema.enums.push(EnumType {
                        name: last_ident(&name),
                        schema: schema_part(&name),
                        values: labels.iter().map(|i| i.value.clone()).collect(),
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
            // SQLite AUTOINCREMENT comes as DialectSpecific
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
// SQLite uses type affinity: any type string maps to one of TEXT/NUMERIC/INTEGER/REAL/BLOB.
// We map common type names to canonical types and preserve native_type for fidelity.

fn convert_data_type(
    data_type: &DataType,
    col_name: &str,
    table_name: &str,
    warnings: &mut Vec<Warning>,
) -> (CanonicalType, String, bool) {
    let loc = format!("{table_name}.{col_name}");

    match data_type {
        // ── Integer family ─────────────────────────────────────────────────
        DataType::TinyInt(_) => (
            CanonicalType::Int {
                size: IntSize::Small,
                signed: true,
            },
            "INTEGER".into(),
            false,
        ),
        DataType::SmallInt(_) | DataType::Int2(_) => (
            CanonicalType::Int {
                size: IntSize::Small,
                signed: true,
            },
            "INTEGER".into(),
            false,
        ),
        DataType::Int(_) | DataType::Integer(_) | DataType::Int4(_) | DataType::MediumInt(_) => (
            CanonicalType::Int {
                size: IntSize::Regular,
                signed: true,
            },
            "INTEGER".into(),
            false,
        ),
        DataType::BigInt(_) | DataType::Int8(_) => (
            CanonicalType::Int {
                size: IntSize::Big,
                signed: true,
            },
            "INTEGER".into(),
            false,
        ),
        DataType::TinyIntUnsigned(_)
        | DataType::Int2Unsigned(_)
        | DataType::SmallIntUnsigned(_)
        | DataType::MediumIntUnsigned(_)
        | DataType::IntUnsigned(_)
        | DataType::Int4Unsigned(_)
        | DataType::IntegerUnsigned(_)
        | DataType::BigIntUnsigned(_)
        | DataType::Int8Unsigned(_) => {
            // SQLite has no unsigned; treat as signed integer
            (
                CanonicalType::Int {
                    size: IntSize::Regular,
                    signed: true,
                },
                "INTEGER".into(),
                false,
            )
        }

        // ── Float family ───────────────────────────────────────────────────
        DataType::Float(_) | DataType::Real | DataType::Float4 => (
            CanonicalType::Float {
                precision: FloatPrecision::Single,
            },
            "REAL".into(),
            false,
        ),
        DataType::Double(_) | DataType::DoublePrecision | DataType::Float8 => (
            CanonicalType::Float {
                precision: FloatPrecision::Double,
            },
            "REAL".into(),
            false,
        ),

        // ── Decimal ────────────────────────────────────────────────────────
        DataType::Decimal(info) | DataType::Numeric(info) => {
            let (p, s) = exact_number_info(info);
            let native = if p > 0 {
                format!("NUMERIC({p}, {s})")
            } else {
                "NUMERIC".into()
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
        DataType::Boolean | DataType::Bool => (CanonicalType::Bool, "INTEGER".into(), false),

        // ── Text family ────────────────────────────────────────────────────
        DataType::Varchar(len) | DataType::CharVarying(len) | DataType::CharacterVarying(len) => {
            let max = char_len_to_u32(len.as_ref());
            let native = max
                .map(|m| format!("VARCHAR({m})"))
                .unwrap_or("TEXT".into());
            (CanonicalType::Text { max }, native, false)
        }
        DataType::Char(len) | DataType::Character(len) => {
            let max = char_len_to_u32(len.as_ref());
            let native = max.map(|m| format!("CHAR({m})")).unwrap_or("TEXT".into());
            (CanonicalType::Text { max }, native, false)
        }
        DataType::Text | DataType::TinyText | DataType::MediumText | DataType::LongText => {
            (CanonicalType::Text { max: None }, "TEXT".into(), false)
        }
        DataType::Clob(_) => (CanonicalType::Text { max: None }, "TEXT".into(), false),

        // ── Date / Time ────────────────────────────────────────────────────
        DataType::Date => (CanonicalType::Date, "TEXT".into(), false),
        DataType::Datetime(p) | DataType::Timestamp(p, _) => {
            let prec = p.unwrap_or(0) as u8;
            (
                CanonicalType::DateTime {
                    with_tz: false,
                    precision: prec,
                },
                "TEXT".into(),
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
                "TEXT".into(),
                false,
            )
        }

        // ── JSON ───────────────────────────────────────────────────────────
        DataType::JSON | DataType::JSONB => (CanonicalType::Json, "TEXT".into(), false),

        // ── Binary ─────────────────────────────────────────────────────────
        DataType::Bytea
        | DataType::TinyBlob
        | DataType::Blob(_)
        | DataType::MediumBlob
        | DataType::LongBlob => (CanonicalType::Binary { max: None }, "BLOB".into(), false),

        // ── UUID ───────────────────────────────────────────────────────────
        DataType::Uuid => (CanonicalType::Uuid, "TEXT".into(), false),

        other => {
            let s = other.to_string();
            warnings.push(Warning {
                severity: crate::ir::Severity::Warning,
                category: WarningCategory::UnsupportedFeature,
                message: format!("Unmapped SQLite type '{s}' — kept as Custom"),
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
    fn parses_integer_primary_key() {
        let sql = "CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL);";
        let schema = parse(sql).expect("parse failed");
        let id_col = &schema.tables[0].columns[0];
        assert!(matches!(id_col.canonical_type, CanonicalType::Int { .. }));
        assert!(id_col.is_auto_increment);
    }

    #[test]
    fn parses_various_affinities() {
        let sql = "CREATE TABLE t (a TEXT, b INTEGER, c REAL, d BLOB, e NUMERIC(10,2));";
        let schema = parse(sql).expect("parse failed");
        let cols = &schema.tables[0].columns;
        assert!(matches!(cols[0].canonical_type, CanonicalType::Text { .. }));
        assert!(matches!(cols[1].canonical_type, CanonicalType::Int { .. }));
        assert!(matches!(
            cols[2].canonical_type,
            CanonicalType::Float { .. }
        ));
        assert!(matches!(
            cols[3].canonical_type,
            CanonicalType::Binary { .. }
        ));
        assert!(matches!(
            cols[4].canonical_type,
            CanonicalType::Decimal { .. }
        ));
    }

    #[test]
    fn parses_foreign_key() {
        let sql = "
            CREATE TABLE orders (
                id INTEGER PRIMARY KEY,
                user_id INTEGER NOT NULL,
                FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
            );
        ";
        let schema = parse(sql).expect("parse failed");
        assert_eq!(schema.tables[0].foreign_keys.len(), 1);
    }
}
