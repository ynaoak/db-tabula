//! Built-in design rules for the lint engine.
//!
//! Each rule is a [`Rule`] pairing static [`RuleMeta`] with a `run` function.
//! Rules read their options from the per-rule `options` JSON (already merged
//! with defaults by the caller) and push [`Finding`]s. Adding a rule means
//! writing a `fn` and registering it in [`registry`].

use super::{Finding, RuleMeta};
use crate::ir::{CanonicalType, Schema, Severity, Table};
use serde_json::{json, Value};

/// A built-in rule: its metadata plus the function that evaluates it.
pub struct Rule {
    pub meta: RuleMeta,
    pub run: fn(&Schema, &Value, &Severity, &str, &mut Vec<Finding>),
}

/// All built-in rules, in display order.
pub fn registry() -> Vec<Rule> {
    vec![
        Rule {
            meta: RuleMeta {
                id: "table-no-primary-key",
                title: "Table without a primary key",
                description: "Every table should declare a primary key for replication, tooling and row identity.",
                default_severity: Severity::Error,
                default_enabled: true,
                options_schema: Value::Null,
            },
            run: table_no_primary_key,
        },
        Rule {
            meta: RuleMeta {
                id: "naming-convention-table",
                title: "Table naming convention",
                description: "Table names should follow the chosen case convention.",
                default_severity: Severity::Warning,
                default_enabled: true,
                options_schema: json!([
                    { "name": "case", "type": "enum", "default": "snake",
                      "choices": ["snake", "camel", "pascal"] }
                ]),
            },
            run: naming_convention_table,
        },
        Rule {
            meta: RuleMeta {
                id: "naming-convention-column",
                title: "Column naming convention",
                description: "Column names should follow the chosen case convention.",
                default_severity: Severity::Warning,
                default_enabled: true,
                options_schema: json!([
                    { "name": "case", "type": "enum", "default": "snake",
                      "choices": ["snake", "camel", "pascal"] }
                ]),
            },
            run: naming_convention_column,
        },
        Rule {
            meta: RuleMeta {
                id: "reserved-word",
                title: "Reserved word as identifier",
                description: "Table or column names that are SQL reserved words require quoting and are error-prone.",
                default_severity: Severity::Warning,
                default_enabled: true,
                options_schema: Value::Null,
            },
            run: reserved_word,
        },
        Rule {
            meta: RuleMeta {
                id: "required-columns",
                title: "Required columns present",
                description: "Each table must contain the configured audit/bookkeeping columns (e.g. created_at, updated_at).",
                default_severity: Severity::Info,
                default_enabled: false,
                options_schema: json!([
                    { "name": "columns", "type": "stringList",
                      "default": ["created_at", "updated_at"] }
                ]),
            },
            run: required_columns,
        },
        Rule {
            meta: RuleMeta {
                id: "foreign-key-index",
                title: "Unindexed foreign key",
                description: "Foreign-key columns should be covered by an index to keep joins and cascades fast.",
                default_severity: Severity::Warning,
                default_enabled: true,
                options_schema: Value::Null,
            },
            run: foreign_key_index,
        },
        Rule {
            meta: RuleMeta {
                id: "boolean-naming",
                title: "Boolean column prefix",
                description: "Boolean columns should be named with an affirmative prefix (is_, has_, …).",
                default_severity: Severity::Info,
                default_enabled: false,
                options_schema: json!([
                    { "name": "prefixes", "type": "stringList",
                      "default": ["is_", "has_", "can_", "should_", "allow_"] }
                ]),
            },
            run: boolean_naming,
        },
        Rule {
            meta: RuleMeta {
                id: "unbounded-string",
                title: "Unbounded string column",
                description: "Variable-length text columns without an explicit max length can hide data-quality issues.",
                default_severity: Severity::Info,
                default_enabled: false,
                options_schema: Value::Null,
            },
            run: unbounded_string,
        },
        Rule {
            meta: RuleMeta {
                id: "nullable-foreign-key",
                title: "Nullable foreign key",
                description: "Nullable foreign-key columns often indicate an optional relationship that may be modelled better as a join table.",
                default_severity: Severity::Info,
                default_enabled: false,
                options_schema: Value::Null,
            },
            run: nullable_foreign_key,
        },
        Rule {
            meta: RuleMeta {
                id: "empty-enum",
                title: "Enum without values",
                description: "An enum type with no values cannot be used and is almost certainly a mistake.",
                default_severity: Severity::Warning,
                default_enabled: true,
                options_schema: Value::Null,
            },
            run: empty_enum,
        },
        Rule {
            meta: RuleMeta {
                id: "redundant-index",
                title: "Redundant index",
                description: "Indexes that duplicate the primary key or another index waste storage and write throughput.",
                default_severity: Severity::Warning,
                default_enabled: true,
                options_schema: Value::Null,
            },
            run: redundant_index,
        },
    ]
}

// ─── helpers ─────────────────────────────────────────────────────────────────

fn finding(
    rule: &str,
    severity: &Severity,
    table: Option<&str>,
    column: Option<&str>,
    message: String,
    hint: Option<String>,
) -> Finding {
    Finding {
        rule: rule.to_string(),
        severity: severity.clone(),
        message,
        table: table.map(str::to_string),
        column: column.map(str::to_string),
        hint,
    }
}

fn opt_str<'a>(options: &'a Value, key: &str, default: &'a str) -> &'a str {
    options.get(key).and_then(|v| v.as_str()).unwrap_or(default)
}

fn opt_string_list(options: &Value, key: &str) -> Vec<String> {
    options
        .get(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `name` matches the named case convention. Unknown conventions and
/// names containing non-identifier characters are treated as conforming (we
/// only flag clear violations).
fn matches_case(name: &str, convention: &str) -> bool {
    if name.is_empty() {
        return true;
    }
    let has_underscore = name.contains('_');
    let has_upper = name.chars().any(|c| c.is_ascii_uppercase());
    let has_lower = name.chars().any(|c| c.is_ascii_lowercase());
    let first = name.chars().next().unwrap();
    match convention {
        // snake_case: lowercase letters/digits, words joined by single `_`.
        "snake" => {
            !has_upper
                && first.is_ascii_lowercase()
                && !name.starts_with('_')
                && !name.ends_with('_')
                && !name.contains("__")
        }
        // camelCase: starts lowercase, no underscores, has internal capitals
        // (or is a single all-lowercase word).
        "camel" => !has_underscore && first.is_ascii_lowercase() && (has_lower || !has_upper),
        // PascalCase: starts uppercase, no underscores.
        "pascal" => !has_underscore && first.is_ascii_uppercase(),
        _ => true,
    }
}

fn case_label(convention: &str) -> &'static str {
    match convention {
        "snake" => "snake_case",
        "camel" => "camelCase",
        "pascal" => "PascalCase",
        _ => "the configured case",
    }
}

/// Columns referenced by every foreign key declared on a table.
fn fk_column_sets(table: &Table) -> Vec<Vec<String>> {
    table
        .foreign_keys
        .iter()
        .map(|fk| fk.columns.clone())
        .collect()
}

/// Does `index_cols` cover `fk_cols` as a prefix (the column order that an
/// index can serve a FK lookup with)?
fn index_covers(index_cols: &[String], fk_cols: &[String]) -> bool {
    fk_cols.len() <= index_cols.len()
        && fk_cols
            .iter()
            .zip(index_cols.iter())
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

// ─── rules ───────────────────────────────────────────────────────────────────

fn table_no_primary_key(
    schema: &Schema,
    _options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    for table in &schema.tables {
        let has_pk = table
            .primary_key
            .as_ref()
            .map(|pk| !pk.columns.is_empty())
            .unwrap_or(false);
        if !has_pk {
            out.push(finding(
                id,
                severity,
                Some(&table.name),
                None,
                format!("Table `{}` has no primary key.", table.name),
                Some("Add a primary key (e.g. an `id` column) or a composite key.".into()),
            ));
        }
    }
}

fn naming_convention_table(
    schema: &Schema,
    options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    let case = opt_str(options, "case", "snake");
    for table in &schema.tables {
        if !matches_case(&table.name, case) {
            out.push(finding(
                id,
                severity,
                Some(&table.name),
                None,
                format!(
                    "Table `{}` does not match {}.",
                    table.name,
                    case_label(case)
                ),
                None,
            ));
        }
    }
}

fn naming_convention_column(
    schema: &Schema,
    options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    let case = opt_str(options, "case", "snake");
    for table in &schema.tables {
        for col in &table.columns {
            if !matches_case(&col.name, case) {
                out.push(finding(
                    id,
                    severity,
                    Some(&table.name),
                    Some(&col.name),
                    format!(
                        "Column `{}.{}` does not match {}.",
                        table.name,
                        col.name,
                        case_label(case)
                    ),
                    None,
                ));
            }
        }
    }
}

fn reserved_word(
    schema: &Schema,
    _options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    for table in &schema.tables {
        if is_reserved(&table.name) {
            out.push(finding(
                id,
                severity,
                Some(&table.name),
                None,
                format!("Table name `{}` is a SQL reserved word.", table.name),
                Some("Rename it or always quote it.".into()),
            ));
        }
        for col in &table.columns {
            if is_reserved(&col.name) {
                out.push(finding(
                    id,
                    severity,
                    Some(&table.name),
                    Some(&col.name),
                    format!(
                        "Column name `{}.{}` is a SQL reserved word.",
                        table.name, col.name
                    ),
                    Some("Rename it or always quote it.".into()),
                ));
            }
        }
    }
}

fn required_columns(
    schema: &Schema,
    options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    let required = opt_string_list(options, "columns");
    if required.is_empty() {
        return;
    }
    for table in &schema.tables {
        for req in &required {
            let present = table
                .columns
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(req));
            if !present {
                out.push(finding(
                    id,
                    severity,
                    Some(&table.name),
                    None,
                    format!(
                        "Table `{}` is missing required column `{}`.",
                        table.name, req
                    ),
                    None,
                ));
            }
        }
    }
}

fn foreign_key_index(
    schema: &Schema,
    _options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    for table in &schema.tables {
        for fk in &table.foreign_keys {
            if fk.columns.is_empty() {
                continue;
            }
            let pk_covers = table
                .primary_key
                .as_ref()
                .map(|pk| index_covers(&pk.columns, &fk.columns))
                .unwrap_or(false);
            let index_covers_fk = table
                .indexes
                .iter()
                .any(|idx| index_covers(&idx.columns, &fk.columns));
            if !pk_covers && !index_covers_fk {
                out.push(finding(
                    id,
                    severity,
                    Some(&table.name),
                    Some(&fk.columns.join(", ")),
                    format!(
                        "Foreign key on `{}({})` is not covered by an index.",
                        table.name,
                        fk.columns.join(", ")
                    ),
                    Some("Add an index on the FK column(s).".into()),
                ));
            }
        }
    }
}

fn boolean_naming(
    schema: &Schema,
    options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    let prefixes = opt_string_list(options, "prefixes");
    if prefixes.is_empty() {
        return;
    }
    for table in &schema.tables {
        for col in &table.columns {
            if !matches!(col.canonical_type, CanonicalType::Bool) {
                continue;
            }
            let lower = col.name.to_ascii_lowercase();
            let ok = prefixes
                .iter()
                .any(|p| lower.starts_with(&p.to_ascii_lowercase()));
            if !ok {
                out.push(finding(
                    id,
                    severity,
                    Some(&table.name),
                    Some(&col.name),
                    format!(
                        "Boolean column `{}.{}` lacks an affirmative prefix ({}).",
                        table.name,
                        col.name,
                        prefixes.join(", ")
                    ),
                    None,
                ));
            }
        }
    }
}

fn unbounded_string(
    schema: &Schema,
    _options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    for table in &schema.tables {
        for col in &table.columns {
            if let CanonicalType::Text { max: None } = col.canonical_type {
                out.push(finding(
                    id,
                    severity,
                    Some(&table.name),
                    Some(&col.name),
                    format!(
                        "Column `{}.{}` is an unbounded string ({}).",
                        table.name, col.name, col.native_type
                    ),
                    Some(
                        "Consider an explicit length, or confirm unbounded text is intended."
                            .into(),
                    ),
                ));
            }
        }
    }
}

fn nullable_foreign_key(
    schema: &Schema,
    _options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    for table in &schema.tables {
        let fk_cols: std::collections::BTreeSet<String> = fk_column_sets(table)
            .into_iter()
            .flatten()
            .map(|c| c.to_ascii_lowercase())
            .collect();
        for col in &table.columns {
            if col.nullable && fk_cols.contains(&col.name.to_ascii_lowercase()) {
                out.push(finding(
                    id,
                    severity,
                    Some(&table.name),
                    Some(&col.name),
                    format!(
                        "Foreign-key column `{}.{}` is nullable.",
                        table.name, col.name
                    ),
                    None,
                ));
            }
        }
    }
}

fn empty_enum(
    schema: &Schema,
    _options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    for e in &schema.enums {
        if e.values.is_empty() {
            out.push(finding(
                id,
                severity,
                None,
                None,
                format!("Enum `{}` has no values.", e.name),
                None,
            ));
        }
    }
}

fn redundant_index(
    schema: &Schema,
    _options: &Value,
    severity: &Severity,
    id: &str,
    out: &mut Vec<Finding>,
) {
    for table in &schema.tables {
        // Index that exactly duplicates the primary key's columns (in order).
        if let Some(pk) = &table.primary_key {
            for idx in &table.indexes {
                if same_columns(&idx.columns, &pk.columns) {
                    out.push(finding(
                        id,
                        severity,
                        Some(&table.name),
                        Some(&idx.columns.join(", ")),
                        format!(
                            "Index on `{}({})` duplicates the primary key.",
                            table.name,
                            idx.columns.join(", ")
                        ),
                        Some("Drop the redundant index.".into()),
                    ));
                }
            }
        }
        // Two indexes covering the same column set.
        for i in 0..table.indexes.len() {
            for j in (i + 1)..table.indexes.len() {
                if same_columns(&table.indexes[i].columns, &table.indexes[j].columns) {
                    out.push(finding(
                        id,
                        severity,
                        Some(&table.name),
                        Some(&table.indexes[j].columns.join(", ")),
                        format!(
                            "Index on `{}({})` duplicates another index on the same columns.",
                            table.name,
                            table.indexes[j].columns.join(", ")
                        ),
                        Some("Drop one of the duplicate indexes.".into()),
                    ));
                }
            }
        }
    }
}

fn same_columns(a: &[String], b: &[String]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
}

/// A pragmatic union of reserved words across PostgreSQL / MySQL / SQLite /
/// SQL Server that commonly bites people when used unquoted.
fn is_reserved(name: &str) -> bool {
    const RESERVED: &[&str] = &[
        "select",
        "from",
        "where",
        "table",
        "column",
        "order",
        "group",
        "by",
        "index",
        "key",
        "primary",
        "foreign",
        "references",
        "default",
        "null",
        "not",
        "and",
        "or",
        "insert",
        "update",
        "delete",
        "create",
        "drop",
        "alter",
        "join",
        "inner",
        "outer",
        "left",
        "right",
        "on",
        "as",
        "distinct",
        "having",
        "limit",
        "offset",
        "union",
        "all",
        "into",
        "values",
        "set",
        "case",
        "when",
        "then",
        "else",
        "end",
        "between",
        "like",
        "in",
        "exists",
        "is",
        "constraint",
        "unique",
        "check",
        "user",
        "grant",
        "revoke",
        "view",
        "trigger",
        "function",
        "procedure",
        "begin",
        "commit",
        "rollback",
        "transaction",
        "desc",
        "asc",
        "count",
        "sum",
        "avg",
        "min",
        "max",
        "to",
        "with",
        "using",
        "natural",
        "cross",
        "full",
        "current_date",
        "current_time",
        "current_timestamp",
        "timestamp",
        "date",
        "time",
        "year",
        "level",
    ];
    let lower = name.to_ascii_lowercase();
    RESERVED.contains(&lower.as_str())
}

#[cfg(test)]
mod tests {
    use super::super::{default_config, lint, LintConfig};
    use crate::ir::*;

    fn col(name: &str, ty: CanonicalType, nullable: bool) -> Column {
        Column {
            name: name.into(),
            canonical_type: ty,
            native_type: "x".into(),
            nullable,
            default: None,
            is_auto_increment: false,
            generated: None,
            comment: None,
        }
    }

    fn table(name: &str, columns: Vec<Column>) -> Table {
        Table {
            name: name.into(),
            schema: None,
            columns,
            primary_key: None,
            indexes: vec![],
            foreign_keys: vec![],
            checks: vec![],
            comment: None,
        }
    }

    fn schema_with(tables: Vec<Table>) -> Schema {
        Schema {
            name: "s".into(),
            tables,
            enums: vec![],
            references: vec![],
            functions: vec![],
            triggers: vec![],
            subject_areas: vec![],
            relation_hints: vec![],
            warnings: vec![],
        }
    }

    #[test]
    fn flags_missing_primary_key() {
        let s = schema_with(vec![table(
            "users",
            vec![col(
                "id",
                CanonicalType::Int {
                    size: IntSize::Big,
                    signed: true,
                },
                false,
            )],
        )]);
        let findings = lint(&s, &default_config());
        assert!(findings.iter().any(|f| f.rule == "table-no-primary-key"));
    }

    #[test]
    fn no_pk_finding_when_present() {
        let mut t = table(
            "users",
            vec![col(
                "id",
                CanonicalType::Int {
                    size: IntSize::Big,
                    signed: true,
                },
                false,
            )],
        );
        t.primary_key = Some(PrimaryKey {
            columns: vec!["id".into()],
            name: None,
        });
        let s = schema_with(vec![t]);
        let findings = lint(&s, &default_config());
        assert!(!findings.iter().any(|f| f.rule == "table-no-primary-key"));
    }

    #[test]
    fn flags_camel_case_column_under_snake_default() {
        let s = schema_with(vec![table(
            "users",
            vec![col("createdAt", CanonicalType::Date, false)],
        )]);
        let findings = lint(&s, &default_config());
        assert!(findings
            .iter()
            .any(|f| f.rule == "naming-convention-column"
                && f.column.as_deref() == Some("createdAt")));
    }

    #[test]
    fn snake_case_column_passes() {
        let s = schema_with(vec![table(
            "users",
            vec![col("created_at", CanonicalType::Date, false)],
        )]);
        let findings = lint(&s, &default_config());
        assert!(!findings
            .iter()
            .any(|f| f.rule == "naming-convention-column"));
    }

    #[test]
    fn flags_reserved_word() {
        let s = schema_with(vec![table(
            "users",
            vec![col(
                "order",
                CanonicalType::Int {
                    size: IntSize::Regular,
                    signed: true,
                },
                false,
            )],
        )]);
        let findings = lint(&s, &default_config());
        assert!(findings.iter().any(|f| f.rule == "reserved-word"));
    }

    #[test]
    fn unindexed_fk_flagged_indexed_fk_clean() {
        let mut t = table(
            "posts",
            vec![
                col(
                    "id",
                    CanonicalType::Int {
                        size: IntSize::Big,
                        signed: true,
                    },
                    false,
                ),
                col(
                    "user_id",
                    CanonicalType::Int {
                        size: IntSize::Big,
                        signed: true,
                    },
                    false,
                ),
            ],
        );
        t.primary_key = Some(PrimaryKey {
            columns: vec!["id".into()],
            name: None,
        });
        t.foreign_keys = vec![ForeignKey {
            name: None,
            columns: vec!["user_id".into()],
            ref_table: "users".into(),
            ref_schema: None,
            ref_columns: vec!["id".into()],
            on_delete: None,
            on_update: None,
            enforced: true,
        }];
        let s = schema_with(vec![t.clone()]);
        assert!(lint(&s, &default_config())
            .iter()
            .any(|f| f.rule == "foreign-key-index"));

        // Now add a covering index.
        t.indexes = vec![Index {
            name: Some("idx_posts_user".into()),
            columns: vec!["user_id".into()],
            unique: false,
            partial_predicate: None,
        }];
        let s2 = schema_with(vec![t]);
        assert!(!lint(&s2, &default_config())
            .iter()
            .any(|f| f.rule == "foreign-key-index"));
    }

    #[test]
    fn required_columns_opt_in() {
        let s = schema_with(vec![table(
            "users",
            vec![col(
                "id",
                CanonicalType::Int {
                    size: IntSize::Big,
                    signed: true,
                },
                false,
            )],
        )]);
        // Off by default.
        assert!(!lint(&s, &LintConfig::default())
            .iter()
            .any(|f| f.rule == "required-columns"));
        // Enabled via default_config (which ships created_at/updated_at).
        let findings = lint(&s, &default_config());
        let reqs: Vec<_> = findings
            .iter()
            .filter(|f| f.rule == "required-columns")
            .collect();
        // default_config enables the rule? It's default_enabled=false, so still off.
        assert!(reqs.is_empty());
    }

    #[test]
    fn redundant_index_duplicating_pk() {
        let mut t = table(
            "users",
            vec![col(
                "id",
                CanonicalType::Int {
                    size: IntSize::Big,
                    signed: true,
                },
                false,
            )],
        );
        t.primary_key = Some(PrimaryKey {
            columns: vec!["id".into()],
            name: None,
        });
        t.indexes = vec![Index {
            name: Some("idx_users_id".into()),
            columns: vec!["id".into()],
            unique: false,
            partial_predicate: None,
        }];
        let s = schema_with(vec![t]);
        assert!(lint(&s, &default_config())
            .iter()
            .any(|f| f.rule == "redundant-index"));
    }

    #[test]
    fn empty_config_uses_builtin_defaults() {
        // With an empty config, default_enabled rules still run.
        let s = schema_with(vec![table(
            "users",
            vec![col("id", CanonicalType::Uuid, false)],
        )]);
        let findings = lint(&s, &LintConfig::default());
        assert!(findings.iter().any(|f| f.rule == "table-no-primary-key"));
    }
}
