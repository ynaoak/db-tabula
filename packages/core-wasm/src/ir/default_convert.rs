//! Cross-dialect `DEFAULT` expression conversion.
//!
//! The IR keeps a column default as the raw source expression
//! ([`crate::ir::Column::default`]) so the originating dialect round-trips
//! byte-for-byte. Re-emitting that string verbatim into a *different* dialect,
//! however, produces DDL the target engine rejects: PostgreSQL's
//! `gen_random_uuid()` is not a MySQL function, `TRUE` is not a SQL Server BIT
//! literal, and SQLite has no UUID generator at all.
//!
//! This module recovers the *intent* behind a default expression from the way
//! the source dialect spelled it, then re-spells that intent for the target
//! dialect. Expressions whose intent cannot be recovered are passed through
//! unchanged with an informational warning; intents the target cannot express
//! at all are dropped with a warning.

use crate::ir::{CanonicalType, Severity, Warning, WarningCategory};

/// The SQL dialect a default expression is being emitted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Postgres,
    MySql,
    Sqlite,
    MsSql,
}

impl Target {
    /// Human-readable dialect name, for warning messages.
    fn label(self) -> &'static str {
        match self {
            Target::Postgres => "PostgreSQL",
            Target::MySql => "MySQL",
            Target::Sqlite => "SQLite",
            Target::MsSql => "SQL Server",
        }
    }
}

/// The semantic intent recovered from a `DEFAULT` expression.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Intent {
    /// A boolean constant, on a column whose canonical type is `Bool`.
    Bool(bool),
    /// "The current timestamp" (`now()`, `CURRENT_TIMESTAMP`, `GETDATE()`, …).
    CurrentTimestamp,
    /// "Today" (`CURRENT_DATE`, `CURDATE()`, …).
    CurrentDate,
    /// "The current time of day" (`CURRENT_TIME`, `CURTIME()`, …).
    CurrentTime,
    /// A freshly generated random UUID (`gen_random_uuid()`, `NEWID()`, …).
    RandomUuid,
    /// The next value of a sequence — modelled in the IR as auto-increment.
    SequenceNextVal,
    /// A constant, carrying its cast-stripped text.
    Literal(String),
    /// An expression whose intent we do not recognise.
    Opaque,
}

/// Convert a raw `DEFAULT` expression for `target`.
///
/// Returns `None` when the default has no representation in the target dialect
/// and must be dropped; a warning explaining the drop is pushed in that case.
/// `location` is the `table.column` path used for warning attribution.
pub fn convert(
    raw: &str,
    ct: &CanonicalType,
    target: Target,
    warnings: &mut Vec<Warning>,
    location: &str,
) -> Option<String> {
    let intent = classify(raw, ct);

    match intent {
        Intent::Bool(b) => Some(match target {
            Target::Postgres => if b { "TRUE" } else { "FALSE" }.to_string(),
            // MySQL stores Bool as TINYINT(1), SQLite as INTEGER and SQL Server
            // as BIT — all three take a numeric literal, and SQL Server rejects
            // the TRUE / FALSE keywords outright.
            _ => if b { "1" } else { "0" }.to_string(),
        }),

        Intent::CurrentTimestamp => Some(match target {
            Target::Postgres => "now()".to_string(),
            // MySQL requires the fractional-seconds precision of
            // CURRENT_TIMESTAMP(fsp) to match the column's own precision.
            Target::MySql => match mysql_datetime_precision(ct) {
                0 => "CURRENT_TIMESTAMP".to_string(),
                p => format!("CURRENT_TIMESTAMP({p})"),
            },
            Target::Sqlite => "CURRENT_TIMESTAMP".to_string(),
            Target::MsSql => match ct {
                CanonicalType::DateTime { with_tz: true, .. } => "SYSDATETIMEOFFSET()".to_string(),
                _ => "SYSDATETIME()".to_string(),
            },
        }),

        Intent::CurrentDate => Some(match target {
            Target::Postgres => "CURRENT_DATE".to_string(),
            // MySQL only accepts CURRENT_TIMESTAMP as a bare function default;
            // every other function needs the 8.0.13+ expression-default parens.
            Target::MySql => "(CURDATE())".to_string(),
            Target::Sqlite => "CURRENT_DATE".to_string(),
            Target::MsSql => "CAST(SYSDATETIME() AS DATE)".to_string(),
        }),

        Intent::CurrentTime => Some(match target {
            Target::Postgres => "CURRENT_TIME".to_string(),
            Target::MySql => "(CURTIME())".to_string(),
            Target::Sqlite => "CURRENT_TIME".to_string(),
            Target::MsSql => "CAST(SYSDATETIME() AS TIME)".to_string(),
        }),

        Intent::RandomUuid => match target {
            Target::Postgres => Some("gen_random_uuid()".to_string()),
            Target::MySql => {
                warnings.push(warn(
                    Severity::Info,
                    WarningCategory::LossyConversion,
                    "UUID default mapped to MySQL `DEFAULT (UUID())` — requires MySQL 8.0.13+ \
                     and produces a v1 (time-ordered) UUID, not a random v4",
                    location,
                ));
                Some("(UUID())".to_string())
            }
            Target::MsSql => Some("NEWID()".to_string()),
            Target::Sqlite => {
                warnings.push(warn(
                    Severity::Warning,
                    WarningCategory::UnsupportedFeature,
                    "SQLite has no UUID generator — the UUID default was dropped; \
                     generate the value in the application",
                    location,
                ));
                None
            }
        },

        Intent::SequenceNextVal => match target {
            Target::Postgres => Some(raw.trim().to_string()),
            _ => {
                warnings.push(warn(
                    Severity::Warning,
                    WarningCategory::UnsupportedFeature,
                    format!(
                        "sequence default `{}` has no {} equivalent — the default was dropped; \
                         use an auto-increment / IDENTITY column instead",
                        raw.trim(),
                        target.label()
                    ),
                    location,
                ));
                None
            }
        },

        // A constant is portable everywhere once any PostgreSQL `::type` cast
        // is removed — `'draft'::post_status` is a syntax error outside PG.
        Intent::Literal(text) => Some(text),

        // We do not understand the expression, so we do not touch it: emitting
        // it verbatim is the only choice that cannot silently change meaning.
        Intent::Opaque => {
            warnings.push(warn(
                Severity::Info,
                WarningCategory::UnsupportedFeature,
                format!(
                    "default expression `{}` was emitted unchanged — verify it is valid {}",
                    raw.trim(),
                    target.label()
                ),
                location,
            ));
            Some(raw.trim().to_string())
        }
    }
}

/// PostgreSQL-targeted conversion, for the emitter that collects no warnings.
///
/// PostgreSQL can express every intent this module recognises, so the
/// conversion is infallible there.
pub fn to_postgres(raw: &str, ct: &CanonicalType) -> String {
    let mut discarded = Vec::new();
    convert(raw, ct, Target::Postgres, &mut discarded, "").unwrap_or_else(|| raw.trim().to_string())
}

// ─── Classification ────────────────────────────────────────────────────────

fn classify(raw: &str, ct: &CanonicalType) -> Intent {
    let stripped = strip_casts(strip_wrapping_parens(raw.trim())).trim();
    let lower = stripped.to_ascii_lowercase();
    let bare = lower.replace(' ', "");

    if matches!(ct, CanonicalType::Bool) {
        match bare.as_str() {
            "true" | "1" | "'1'" | "b'1'" => return Intent::Bool(true),
            "false" | "0" | "'0'" | "b'0'" => return Intent::Bool(false),
            _ => {}
        }
    }

    if is_current_timestamp(&bare) {
        return Intent::CurrentTimestamp;
    }
    if matches!(
        bare.as_str(),
        "current_date" | "current_date()" | "curdate()" | "date('now')" | "cast(getdate()asdate)"
    ) {
        return Intent::CurrentDate;
    }
    if matches!(
        bare.as_str(),
        "current_time" | "current_time()" | "curtime()" | "time('now')"
    ) {
        return Intent::CurrentTime;
    }
    if matches!(
        bare.as_str(),
        "gen_random_uuid()"
            | "uuid_generate_v4()"
            | "uuid_generate_v1()"
            | "random_uuid()"
            | "uuid()"
            | "newid()"
            | "newsequentialid()"
    ) {
        return Intent::RandomUuid;
    }
    if bare.starts_with("nextval(") {
        return Intent::SequenceNextVal;
    }

    if is_literal(stripped, &bare) {
        return Intent::Literal(stripped.to_string());
    }

    Intent::Opaque
}

/// Every spelling of "now" we have seen across the four dialects, with
/// whitespace already removed by the caller.
fn is_current_timestamp(bare: &str) -> bool {
    if matches!(
        bare,
        "now()"
            | "current_timestamp"
            | "current_timestamp()"
            | "localtimestamp"
            | "localtimestamp()"
            | "getdate()"
            | "getutcdate()"
            | "sysdatetime()"
            | "sysutcdatetime()"
            | "sysdatetimeoffset()"
            | "utc_timestamp"
            | "utc_timestamp()"
            | "transaction_timestamp()"
            | "statement_timestamp()"
            | "clock_timestamp()"
            | "datetime('now')"
            | "strftime('%y-%m-%d%h:%m:%f','now')"
    ) {
        return true;
    }
    // Precision-qualified forms: CURRENT_TIMESTAMP(6), LOCALTIMESTAMP(3).
    for prefix in ["current_timestamp(", "localtimestamp("] {
        if let Some(rest) = bare.strip_prefix(prefix) {
            if let Some(digits) = rest.strip_suffix(')') {
                return !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
            }
        }
    }
    false
}

/// A constant: a quoted string, a number, or `NULL` / `TRUE` / `FALSE`.
fn is_literal(stripped: &str, bare: &str) -> bool {
    if matches!(bare, "null" | "true" | "false") {
        return true;
    }
    let mut chars = stripped.chars();
    match chars.next() {
        Some('\'') => stripped.len() >= 2 && stripped.ends_with('\''),
        Some('"') => stripped.len() >= 2 && stripped.ends_with('"'),
        Some(c) if c.is_ascii_digit() || c == '-' || c == '+' || c == '.' => stripped
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E')),
        _ => false,
    }
}

// ─── Text helpers ──────────────────────────────────────────────────────────

/// Remove parentheses that wrap the *whole* expression, e.g. SQLite's
/// `(datetime('now'))` or MySQL's expression-default `(UUID())`. Repeated to
/// handle `((0))`, which is how SQL Server reports introspected defaults.
fn strip_wrapping_parens(expr: &str) -> &str {
    let mut s = expr.trim();
    while s.starts_with('(') && s.ends_with(')') {
        let inner = &s[1..s.len() - 1];
        if !wraps_whole_expression(inner) {
            break;
        }
        s = inner.trim();
    }
    s
}

/// True when `inner` — the text between a candidate outer pair of parentheses —
/// never closes more parens than it opens, i.e. the outer pair really did wrap
/// the entire expression rather than two adjacent groups as in `(a) + (b)`.
fn wraps_whole_expression(inner: &str) -> bool {
    let mut depth = 0i32;
    let mut in_string = false;
    for c in inner.chars() {
        match c {
            '\'' => in_string = !in_string,
            '(' if !in_string => depth += 1,
            ')' if !in_string => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0 && !in_string
}

/// Strip trailing PostgreSQL `::type` casts — `'draft'::post_status`,
/// `'{}'::jsonb`, `nextval('s'::regclass)::bigint` — which are a syntax error
/// in every other dialect. Applied repeatedly for chained casts.
fn strip_casts(expr: &str) -> &str {
    let mut s = expr.trim();
    while let Some(idx) = last_top_level_cast(s) {
        let suffix = &s[idx + 2..];
        if suffix.is_empty() || !is_type_name(suffix) {
            break;
        }
        s = s[..idx].trim();
    }
    s
}

/// Byte index of the last `::` that sits outside any string literal and at
/// parenthesis depth zero, i.e. one that casts the whole expression.
fn last_top_level_cast(expr: &str) -> Option<usize> {
    let bytes = expr.as_bytes();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut found = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => in_string = !in_string,
            b'(' if !in_string => depth += 1,
            b')' if !in_string => depth -= 1,
            b':' if !in_string && depth == 0 && bytes.get(i + 1) == Some(&b':') => {
                found = Some(i);
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    found
}

/// A trailing cast target such as `jsonb`, `character varying(10)` or `text[]`.
fn is_type_name(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | ' ' | '(' | ')' | ',' | '[' | ']'))
}

/// The fractional-seconds precision MySQL will carry on the emitted column
/// type, which a `CURRENT_TIMESTAMP(fsp)` default has to match exactly.
fn mysql_datetime_precision(ct: &CanonicalType) -> u8 {
    match ct {
        // `to_mysql` folds TIMESTAMPTZ down to a plain DATETIME, dropping the
        // precision along with the time zone.
        CanonicalType::DateTime { with_tz: true, .. } => 0,
        CanonicalType::DateTime { precision, .. } => *precision,
        _ => 0,
    }
}

fn warn(
    severity: Severity,
    category: WarningCategory,
    message: impl Into<String>,
    location: &str,
) -> Warning {
    Warning {
        severity,
        category,
        message: message.into(),
        location: (!location.is_empty()).then(|| location.to_string()),
    }
}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn conv(raw: &str, ct: &CanonicalType, target: Target) -> (Option<String>, Vec<Warning>) {
        let mut warnings = Vec::new();
        let out = convert(raw, ct, target, &mut warnings, "t.c");
        (out, warnings)
    }

    const TS: CanonicalType = CanonicalType::DateTime {
        with_tz: true,
        precision: 6,
    };

    #[test]
    fn pg_uuid_default_becomes_mysql_expression_default() {
        let (out, warnings) = conv("gen_random_uuid()", &CanonicalType::Uuid, Target::MySql);
        assert_eq!(out.as_deref(), Some("(UUID())"));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].severity, Severity::Info);
    }

    #[test]
    fn pg_uuid_default_becomes_mssql_newid() {
        let (out, _) = conv("gen_random_uuid()", &CanonicalType::Uuid, Target::MsSql);
        assert_eq!(out.as_deref(), Some("NEWID()"));
    }

    #[test]
    fn pg_uuid_default_is_dropped_for_sqlite_with_a_warning() {
        let (out, warnings) = conv("gen_random_uuid()", &CanonicalType::Uuid, Target::Sqlite);
        assert_eq!(out, None);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].category, WarningCategory::UnsupportedFeature);
    }

    #[test]
    fn mysql_uuid_default_round_trips_through_mysql() {
        let (out, _) = conv("(UUID())", &CanonicalType::Uuid, Target::MySql);
        assert_eq!(out.as_deref(), Some("(UUID())"));
    }

    #[test]
    fn now_is_respelled_per_dialect() {
        assert_eq!(
            conv("now()", &TS, Target::Postgres).0.as_deref(),
            Some("now()")
        );
        assert_eq!(
            conv("now()", &TS, Target::MySql).0.as_deref(),
            Some("CURRENT_TIMESTAMP")
        );
        assert_eq!(
            conv("now()", &TS, Target::Sqlite).0.as_deref(),
            Some("CURRENT_TIMESTAMP")
        );
        assert_eq!(
            conv("now()", &TS, Target::MsSql).0.as_deref(),
            Some("SYSDATETIMEOFFSET()")
        );
    }

    #[test]
    fn mssql_getutcdate_becomes_now_in_postgres() {
        assert_eq!(
            conv("GETUTCDATE()", &TS, Target::Postgres).0.as_deref(),
            Some("now()")
        );
    }

    #[test]
    fn sqlite_datetime_now_is_recognised_through_its_parens() {
        assert_eq!(
            conv("(datetime('now'))", &TS, Target::MySql).0.as_deref(),
            Some("CURRENT_TIMESTAMP")
        );
    }

    #[test]
    fn mysql_current_timestamp_precision_matches_the_column() {
        let ct = CanonicalType::DateTime {
            with_tz: false,
            precision: 6,
        };
        assert_eq!(
            conv("now()", &ct, Target::MySql).0.as_deref(),
            Some("CURRENT_TIMESTAMP(6)")
        );
    }

    #[test]
    fn bool_literals_are_respelled_for_each_storage_type() {
        assert_eq!(
            conv("TRUE", &CanonicalType::Bool, Target::MsSql)
                .0
                .as_deref(),
            Some("1")
        );
        assert_eq!(
            conv("0", &CanonicalType::Bool, Target::Postgres)
                .0
                .as_deref(),
            Some("FALSE")
        );
        assert_eq!(
            conv("1", &CanonicalType::Bool, Target::MySql).0.as_deref(),
            Some("1")
        );
    }

    #[test]
    fn non_bool_columns_keep_their_numeric_defaults() {
        let ct = CanonicalType::Int {
            size: crate::ir::IntSize::Regular,
            signed: true,
        };
        assert_eq!(conv("0", &ct, Target::Postgres).0.as_deref(), Some("0"));
    }

    #[test]
    fn pg_casts_are_stripped_for_other_dialects() {
        let ct = CanonicalType::Enum {
            name: "post_status".into(),
        };
        assert_eq!(
            conv("'draft'::post_status", &ct, Target::MySql)
                .0
                .as_deref(),
            Some("'draft'")
        );
        let ct = CanonicalType::Json;
        assert_eq!(
            conv("'{}'::jsonb", &ct, Target::MySql).0.as_deref(),
            Some("'{}'")
        );
    }

    #[test]
    fn nextval_is_dropped_outside_postgres() {
        let ct = CanonicalType::Int {
            size: crate::ir::IntSize::Big,
            signed: true,
        };
        let (out, warnings) = conv("nextval('s'::regclass)", &ct, Target::MySql);
        assert_eq!(out, None);
        assert_eq!(warnings[0].severity, Severity::Warning);
    }

    #[test]
    fn unrecognised_expressions_pass_through_verbatim_with_a_note() {
        let ct = CanonicalType::Text { max: None };
        let (out, warnings) = conv("encode(gen_random_bytes(32), 'hex')", &ct, Target::MySql);
        assert_eq!(out.as_deref(), Some("encode(gen_random_bytes(32), 'hex')"));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].severity, Severity::Info);
    }

    #[test]
    fn adjacent_paren_groups_are_not_mistaken_for_a_wrapper() {
        assert_eq!(strip_wrapping_parens("(a) + (b)"), "(a) + (b)");
        assert_eq!(strip_wrapping_parens("((0))"), "0");
        assert_eq!(
            strip_wrapping_parens("(now() + INTERVAL '1 day')"),
            "now() + INTERVAL '1 day'"
        );
    }

    #[test]
    fn casts_inside_string_literals_are_left_alone() {
        assert_eq!(strip_casts("'a::b'"), "'a::b'");
        assert_eq!(strip_casts("'x'::text::varchar"), "'x'");
    }
}
