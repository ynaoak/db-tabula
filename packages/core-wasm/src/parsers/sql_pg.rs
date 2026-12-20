use sqlparser::ast::{
    self, ArrayElemTypeDef, CharacterLength, ColumnOption, ColumnOptionDef, CommentObject,
    DataType, ExactNumberInfo, GeneratedAs, GeneratedExpressionMode, ObjectName, ObjectNamePart,
    ReferentialAction as SqlRefAction, Statement, TableConstraint, TimezoneInfo,
    UserDefinedTypeRepresentation,
};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;

use crate::ir::{
    CanonicalType, CheckConstraint, Column, EnumType, FloatPrecision, ForeignKey, GeneratedColumn,
    Index, IntSize, PrimaryKey, Reference, ReferentialAction, Schema, Severity, Table, Warning,
    WarningCategory,
};

// ─── Public entry point ────────────────────────────────────────────────────

pub fn parse(sql: &str) -> Result<Schema, String> {
    let dialect = PostgreSqlDialect {};
    let statements = Parser::parse_sql(&dialect, sql).map_err(|e| format!("Parse error: {e}"))?;

    // Cardinality the author wrote in a comment; sqlparser drops comments,
    // so it is read from the raw text (see `parsers::hints`).
    let mut schema = Schema {
        relation_hints: super::hints::scan(sql),
        ..Default::default()
    };

    for stmt in statements {
        match stmt {
            // In sqlparser 0.55, CreateTable is NOT boxed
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
            // In sqlparser 0.55 Enum labels are Vec<Ident>, not Vec<StringOrIdent>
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
            // COMMENT ON TABLE "t" IS '...' / COMMENT ON COLUMN "t"."c" IS '...'
            Statement::Comment {
                object_type,
                object_name,
                comment,
                ..
            } => match object_type {
                CommentObject::Table => {
                    let name = last_ident(&object_name);
                    if let Some(table) = schema.tables.iter_mut().find(|t| t.name == name) {
                        table.comment = comment;
                    }
                }
                CommentObject::Column => {
                    // object_name = [table_name, col_name] or [schema, table, col]
                    let col_name = last_ident(&object_name);
                    // second-to-last part is the table name
                    let table_name = object_name
                        .0
                        .get(object_name.0.len().saturating_sub(2))
                        .and_then(ObjectNamePart::as_ident)
                        .map(|i| i.value.clone())
                        .unwrap_or_default();
                    if let Some(table) = schema.tables.iter_mut().find(|t| t.name == table_name) {
                        if let Some(col) = table.columns.iter_mut().find(|c| c.name == col_name) {
                            col.comment = comment;
                        }
                    }
                }
                _ => {}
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

    // ── Columns ────────────────────────────────────────────────────────────
    for col_def in &ct.columns {
        let col = convert_column(col_def, &table_name, warnings);

        for opt in &col_def.options {
            match &opt.option {
                ColumnOption::Unique {
                    is_primary: true, ..
                } => {
                    if primary_key.is_none() {
                        primary_key = Some(PrimaryKey {
                            columns: vec![col.name.clone()],
                            name: opt.name.as_ref().map(|n| n.value.clone()),
                        });
                    }
                }
                // See the note in `shared::process_inline_column_options`:
                // a column-level UNIQUE was dropped entirely.
                ColumnOption::Unique {
                    is_primary: false, ..
                } => {
                    indexes.push(Index {
                        name: opt.name.as_ref().map(|n| n.value.clone()),
                        columns: vec![col.name.clone()],
                        unique: true,
                        partial_predicate: None,
                    });
                }
                ColumnOption::ForeignKey {
                    foreign_table,
                    referred_columns,
                    on_delete,
                    on_update,
                    ..
                } => {
                    foreign_keys.push(ForeignKey {
                        name: opt.name.as_ref().map(|n| n.value.clone()),
                        columns: vec![col.name.clone()],
                        ref_table: last_ident(foreign_table),
                        ref_schema: schema_part(foreign_table),
                        ref_columns: referred_columns.iter().map(|i| i.value.clone()).collect(),
                        on_delete: on_delete.as_ref().map(convert_ref_action),
                        on_update: on_update.as_ref().map(convert_ref_action),
                        enforced: true,
                    });
                }
                // Column-level CHECK, dropped for the same reason the
                // UNIQUE above was: `n INT CHECK (n > 0)` is ordinary DDL,
                // and losing it means `convert` silently emits a weaker
                // schema than the one it read.
                ColumnOption::Check(expr) => {
                    checks.push(CheckConstraint {
                        name: opt.name.as_ref().map(|n| n.value.clone()),
                        expression: expr.to_string(),
                    });
                }
                _ => {}
            }
        }

        columns.push(col);
    }

    // ── Table constraints ──────────────────────────────────────────────────
    for constraint in &ct.constraints {
        match constraint {
            TableConstraint::PrimaryKey {
                name,
                columns: pk_cols,
                ..
            } => {
                primary_key = Some(PrimaryKey {
                    columns: pk_cols.iter().map(|c| c.value.clone()).collect(),
                    name: name.as_ref().map(|n| n.value.clone()),
                });
            }
            TableConstraint::Unique {
                name,
                columns: u_cols,
                ..
            } => {
                indexes.push(Index {
                    name: name.as_ref().map(|n| n.value.clone()),
                    columns: u_cols.iter().map(|c| c.value.clone()).collect(),
                    unique: true,
                    partial_predicate: None,
                });
            }
            TableConstraint::ForeignKey {
                name,
                columns,
                foreign_table,
                referred_columns,
                on_delete,
                on_update,
                ..
            } => {
                foreign_keys.push(ForeignKey {
                    name: name.as_ref().map(|n| n.value.clone()),
                    columns: columns.iter().map(|c| c.value.clone()).collect(),
                    ref_table: last_ident(foreign_table),
                    ref_schema: schema_part(foreign_table),
                    ref_columns: referred_columns.iter().map(|c| c.value.clone()).collect(),
                    on_delete: on_delete.as_ref().map(convert_ref_action),
                    on_update: on_update.as_ref().map(convert_ref_action),
                    enforced: true,
                });
            }
            TableConstraint::Check { name, expr } => {
                checks.push(CheckConstraint {
                    name: name.as_ref().map(|n| n.value.clone()),
                    expression: expr.to_string(),
                });
            }
            _ => {}
        }
    }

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

// ─── Column definition → Column ────────────────────────────────────────────

fn convert_column(
    col_def: &ast::ColumnDef,
    table_name: &str,
    warnings: &mut Vec<Warning>,
) -> Column {
    let name = col_def.name.value.clone();
    let (canonical_type, native_type, is_auto_increment) =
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

// ─── DataType → (CanonicalType, native_type_str, is_auto_increment) ────────

fn convert_data_type(
    data_type: &DataType,
    col_name: &str,
    table_name: &str,
    warnings: &mut Vec<Warning>,
) -> (CanonicalType, String, bool) {
    let location = format!("{table_name}.{col_name}");

    match data_type {
        // ── Integer family ─────────────────────────────────────────────────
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
            "INTEGER".into(),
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
        // In 0.55, Double takes ExactNumberInfo but we ignore it (maps to DOUBLE PRECISION)
        DataType::Double(_) | DataType::DoublePrecision | DataType::Float8 => (
            CanonicalType::Float {
                precision: FloatPrecision::Double,
            },
            "DOUBLE PRECISION".into(),
            false,
        ),
        DataType::Float(Some(p)) if *p <= 24 => (
            CanonicalType::Float {
                precision: FloatPrecision::Single,
            },
            format!("FLOAT({p})"),
            false,
        ),
        DataType::Float(_) => (
            CanonicalType::Float {
                precision: FloatPrecision::Double,
            },
            "FLOAT".into(),
            false,
        ),

        // ── Decimal / Numeric ──────────────────────────────────────────────
        DataType::Numeric(info) | DataType::Decimal(info) => {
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
        DataType::Boolean | DataType::Bool => (CanonicalType::Bool, "BOOLEAN".into(), false),

        // ── Text family ────────────────────────────────────────────────────
        DataType::Text => (CanonicalType::Text { max: None }, "TEXT".into(), false),
        DataType::Varchar(len) | DataType::CharVarying(len) | DataType::CharacterVarying(len) => {
            let max = char_len_to_u32(len.as_ref());
            let native = max
                .map(|m| format!("VARCHAR({m})"))
                .unwrap_or("VARCHAR".into());
            (CanonicalType::Text { max }, native, false)
        }
        DataType::Char(len) | DataType::Character(len) => {
            let max = char_len_to_u32(len.as_ref());
            let native = max.map(|m| format!("CHAR({m})")).unwrap_or("CHAR".into());
            (CanonicalType::Text { max }, native, false)
        }

        // ── Date / Time ────────────────────────────────────────────────────
        DataType::Date => (CanonicalType::Date, "DATE".into(), false),
        DataType::Timestamp(precision, tz) => {
            let with_tz = matches!(tz, TimezoneInfo::WithTimeZone | TimezoneInfo::Tz);
            let p = precision.unwrap_or(6) as u8;
            let native = if with_tz {
                "TIMESTAMPTZ".into()
            } else {
                "TIMESTAMP".into()
            };
            (
                CanonicalType::DateTime {
                    with_tz,
                    precision: p,
                },
                native,
                false,
            )
        }
        DataType::Time(precision, tz) => {
            let with_tz = matches!(tz, TimezoneInfo::WithTimeZone | TimezoneInfo::Tz);
            let p = precision.unwrap_or(6) as u8;
            let native = if with_tz {
                "TIMETZ".into()
            } else {
                "TIME".into()
            };
            (
                CanonicalType::Time {
                    with_tz,
                    precision: p,
                },
                native,
                false,
            )
        }

        // ── JSON ───────────────────────────────────────────────────────────
        DataType::JSON => (CanonicalType::Json, "JSON".into(), false),
        DataType::JSONB => (CanonicalType::Json, "JSONB".into(), false),

        // ── UUID ───────────────────────────────────────────────────────────
        DataType::Uuid => (CanonicalType::Uuid, "UUID".into(), false),

        // ── Binary ─────────────────────────────────────────────────────────
        DataType::Bytea => (CanonicalType::Binary { max: None }, "BYTEA".into(), false),

        // ── Arrays ─────────────────────────────────────────────────────────
        DataType::Array(elem) => {
            let inner = match elem {
                ArrayElemTypeDef::AngleBracket(inner)
                | ArrayElemTypeDef::SquareBracket(inner, _)
                | ArrayElemTypeDef::Parenthesis(inner) => inner.as_ref(),
                ArrayElemTypeDef::None => {
                    warnings.push(Warning {
                        severity: Severity::Warning,
                        category: WarningCategory::AmbiguousType,
                        message: "Array without element type — mapped to Custom".into(),
                        location: Some(location),
                    });
                    return (
                        CanonicalType::Custom {
                            raw: "ARRAY".into(),
                        },
                        "ARRAY".into(),
                        false,
                    );
                }
            };
            let (inner_canonical, inner_native, _) =
                convert_data_type(inner, col_name, table_name, warnings);
            (
                CanonicalType::Array {
                    element: Box::new(inner_canonical),
                },
                format!("{inner_native}[]"),
                false,
            )
        }

        // ── Custom types (SERIAL, user-defined enums) ──────────────────────
        DataType::Custom(name, _) => {
            let type_str = name
                .0
                .iter()
                .filter_map(|p| p.as_ident())
                .map(|i| i.value.to_uppercase())
                .collect::<Vec<_>>()
                .join(".");
            match type_str.as_str() {
                "SERIAL" | "SERIAL4" => (
                    CanonicalType::Int {
                        size: IntSize::Regular,
                        signed: true,
                    },
                    "SERIAL".into(),
                    true,
                ),
                "SMALLSERIAL" | "SERIAL2" => (
                    CanonicalType::Int {
                        size: IntSize::Small,
                        signed: true,
                    },
                    "SMALLSERIAL".into(),
                    true,
                ),
                "BIGSERIAL" | "SERIAL8" => (
                    CanonicalType::Int {
                        size: IntSize::Big,
                        signed: true,
                    },
                    "BIGSERIAL".into(),
                    true,
                ),
                other => (
                    CanonicalType::Enum {
                        name: other.to_string(),
                    },
                    other.to_string(),
                    false,
                ),
            }
        }

        other => {
            let s = other.to_string();
            warnings.push(Warning {
                severity: Severity::Warning,
                category: WarningCategory::UnsupportedFeature,
                message: format!("Unmapped type '{s}' — kept as Custom"),
                location: Some(location),
            });
            (CanonicalType::Custom { raw: s.clone() }, s, false)
        }
    }
}

// ─── Helpers ───────────────────────────────────────────────────────────────

fn last_ident(name: &ObjectName) -> String {
    name.0
        .last()
        .and_then(ObjectNamePart::as_ident)
        .map(|i| i.value.clone())
        .unwrap_or_default()
}

fn schema_part(name: &ObjectName) -> Option<String> {
    if name.0.len() > 1 {
        name.0[name.0.len() - 2].as_ident().map(|i| i.value.clone())
    } else {
        None
    }
}

fn exact_number_info(info: &ExactNumberInfo) -> (u8, u8) {
    match info {
        ExactNumberInfo::PrecisionAndScale(p, s) => (*p as u8, *s as u8),
        ExactNumberInfo::Precision(p) => (*p as u8, 0),
        ExactNumberInfo::None => (0, 0),
    }
}

fn char_len_to_u32(len: Option<&CharacterLength>) -> Option<u32> {
    len.map(|l| match l {
        CharacterLength::IntegerLength { length, .. } => *length as u32,
        CharacterLength::Max => u32::MAX,
    })
}

fn convert_ref_action(action: &SqlRefAction) -> ReferentialAction {
    match action {
        SqlRefAction::Cascade => ReferentialAction::Cascade,
        SqlRefAction::SetNull => ReferentialAction::SetNull,
        SqlRefAction::SetDefault => ReferentialAction::SetDefault,
        SqlRefAction::Restrict => ReferentialAction::Restrict,
        SqlRefAction::NoAction => ReferentialAction::NoAction,
    }
}

// ─── Unit tests ────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {

    /// A column-level CHECK is ordinary DDL and was silently dropped, so
    /// `convert` emitted a weaker schema than the one it read.
    #[test]
    fn inline_column_check_is_captured() {
        let schema = super::super::dispatch(
            "CREATE TABLE t (id BIGINT PRIMARY KEY, n INT CHECK (n > 100));",
            "postgres",
        )
        .expect("parse");
        assert_eq!(schema.tables[0].checks.len(), 1);
        assert!(schema.tables[0].checks[0].expression.contains("100"));
    }

    /// The same omission existed in every SQL parser, not just this one.
    #[test]
    fn inline_column_check_is_captured_in_every_dialect() {
        for dialect in ["postgres", "mysql", "sqlite", "mssql"] {
            let schema =
                super::super::dispatch("CREATE TABLE t (id INT, n INT CHECK (n > 0));", dialect)
                    .unwrap_or_else(|e| panic!("{dialect}: {e}"));
            assert_eq!(
                schema.tables[0].checks.len(),
                1,
                "{dialect} dropped the inline CHECK"
            );
        }
    }
    use super::*;

    #[test]
    fn parses_simple_table() {
        let sql = "CREATE TABLE users (id SERIAL PRIMARY KEY, name TEXT NOT NULL);";
        let schema = parse(sql).expect("parse failed");
        assert_eq!(schema.tables.len(), 1);
        let table = &schema.tables[0];
        assert_eq!(table.name, "users");
        assert_eq!(table.columns.len(), 2);
        assert!(table.primary_key.is_some());
        let pk = table.primary_key.as_ref().unwrap();
        assert_eq!(pk.columns, vec!["id"]);
    }

    #[test]
    fn parses_foreign_key() {
        let sql = "
            CREATE TABLE orders (
                id BIGSERIAL PRIMARY KEY,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE
            );
        ";
        let schema = parse(sql).expect("parse failed");
        let table = &schema.tables[0];
        assert_eq!(table.foreign_keys.len(), 1);
        let fk = &table.foreign_keys[0];
        assert_eq!(fk.ref_table, "users");
        assert!(matches!(fk.on_delete, Some(ReferentialAction::Cascade)));
    }

    #[test]
    fn parses_enum_type() {
        let sql = "CREATE TYPE status AS ENUM ('active', 'inactive', 'pending');";
        let schema = parse(sql).expect("parse failed");
        assert_eq!(schema.enums.len(), 1);
        assert_eq!(schema.enums[0].name, "status");
        assert_eq!(schema.enums[0].values.len(), 3);
    }

    /// `col INT UNIQUE` is ordinary DDL, and it used to parse to a table with
    /// no unique index at all — the inline arm only handled the PRIMARY KEY
    /// half. Everything downstream that reads uniqueness (diff, the
    /// redundant-index lint, the emitters, the crow's-foot derivation) lost it.
    #[test]
    fn inline_column_unique_becomes_a_unique_index() {
        let schema =
            parse("CREATE TABLE t (id INT PRIMARY KEY, email TEXT UNIQUE);").expect("parse");
        let t = &schema.tables[0];
        assert_eq!(t.primary_key.as_ref().unwrap().columns, vec!["id"]);
        let ix = t
            .indexes
            .iter()
            .find(|i| i.columns == vec!["email".to_string()])
            .expect("unique index on email");
        assert!(ix.unique);
    }

    #[test]
    fn inline_unique_survives_a_round_trip_to_ddl() {
        let schema =
            parse("CREATE TABLE t (id INT PRIMARY KEY, email TEXT UNIQUE);").expect("parse");
        let sql = crate::emitters::dispatch(&schema, "postgres").expect("emit");
        assert!(sql.to_uppercase().contains("UNIQUE"), "{sql}");
    }
}
