//! Shared `CREATE TRIGGER` formatting for the SQL emitters.
//!
//! Triggers vary across dialects; the structured timing/events/level/`when` are
//! rendered per dialect and the `action` clause is emitted verbatim (it is
//! inherently dialect-specific — `EXECUTE FUNCTION f()`, a `BEGIN … END` body,
//! or T-SQL).

use crate::ir::{Function, Schema, Trigger, TriggerEvent, TriggerForEach, TriggerTiming};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Postgres,
    Mysql,
    Sqlite,
    Mssql,
}

/// Render every trigger in the schema for the given dialect.
pub fn emit_all(schema: &Schema, style: Style) -> Vec<String> {
    schema.triggers.iter().map(|t| emit_one(t, style)).collect()
}

/// Render every stored function in the schema for the given dialect. Emitted
/// before triggers (which may reference them). SQLite has no `CREATE FUNCTION`,
/// so a note is emitted instead.
pub fn emit_functions(schema: &Schema, style: Style) -> Vec<String> {
    schema
        .functions
        .iter()
        .map(|f| emit_function(f, style))
        .collect()
}

fn emit_function(f: &Function, style: Style) -> String {
    let params = f.params.as_deref().unwrap_or("");
    let returns = f
        .returns
        .as_deref()
        .map(|r| format!(" RETURNS {r}"))
        .unwrap_or_default();
    match style {
        Style::Postgres => {
            let lang = f
                .language
                .as_deref()
                .map(|l| format!(" LANGUAGE {l}"))
                .unwrap_or_default();
            format!(
                "CREATE FUNCTION {}({params}){returns}{lang} AS $$\n{}\n$$;",
                f.name, f.body
            )
        }
        Style::Mysql => format!("CREATE FUNCTION {}({params}){returns}\n{};", f.name, f.body),
        Style::Mssql => format!(
            "CREATE FUNCTION {}({params}){returns} AS\n{};",
            f.name, f.body
        ),
        Style::Sqlite => format!(
            "-- SQLite has no CREATE FUNCTION; define `{}` as an application function.",
            f.name
        ),
    }
}

fn emit_one(t: &Trigger, style: Style) -> String {
    match style {
        Style::Mssql => emit_mssql(t),
        _ => emit_standard(t, style),
    }
}

/// PostgreSQL / SQLite / MySQL share the `CREATE TRIGGER <timing> <events> ON
/// <table> [FOR EACH …] [WHEN …] <action>` shape (MySQL drops WHEN, UPDATE OF,
/// and statement-level).
fn emit_standard(t: &Trigger, style: Style) -> String {
    let timing = match t.timing {
        TriggerTiming::Before => "BEFORE",
        TriggerTiming::After => "AFTER",
        TriggerTiming::InsteadOf => "INSTEAD OF",
    };
    let events = events_str(&t.events, style);

    let mut s = format!("CREATE TRIGGER {} {timing} {events} ON {}", t.name, t.table);

    if style == Style::Mysql {
        // MySQL is always row-level and has no WHEN clause.
        s.push_str("\n  FOR EACH ROW");
    } else {
        let each = match t.for_each {
            TriggerForEach::Row => "ROW",
            TriggerForEach::Statement => "STATEMENT",
        };
        s.push_str(&format!("\n  FOR EACH {each}"));
        if let Some(w) = &t.when {
            s.push_str(&format!("\n  WHEN ({w})"));
        }
    }

    s.push_str(&format!("\n  {};", t.action));
    s
}

/// SQL Server: `CREATE TRIGGER <name> ON <table> {AFTER|INSTEAD OF} <events> AS
/// <action>`. There is no `BEFORE`; it is approximated as `AFTER` with a note.
fn emit_mssql(t: &Trigger) -> String {
    let (kind, note) = match t.timing {
        TriggerTiming::Before => (
            "AFTER",
            " -- note: SQL Server has no BEFORE; emitted as AFTER",
        ),
        TriggerTiming::After => ("AFTER", ""),
        TriggerTiming::InsteadOf => ("INSTEAD OF", ""),
    };
    let events = events_str(&t.events, Style::Mssql);
    format!(
        "CREATE TRIGGER {} ON {}{note}\n  {kind} {events}\nAS\n  {};",
        t.name, t.table, t.action
    )
}

fn events_str(events: &[TriggerEvent], style: Style) -> String {
    let parts: Vec<String> = events
        .iter()
        .map(|e| match e {
            TriggerEvent::Insert => "INSERT".to_string(),
            TriggerEvent::Delete => "DELETE".to_string(),
            TriggerEvent::Truncate => "TRUNCATE".to_string(),
            TriggerEvent::Update { columns } => {
                // `UPDATE OF a, b` (Postgres/SQLite only).
                if columns.is_empty() || matches!(style, Style::Mysql | Style::Mssql) {
                    "UPDATE".to_string()
                } else {
                    format!("UPDATE OF {}", columns.join(", "))
                }
            }
        })
        .collect();
    let sep = match style {
        // MySQL allows only one event; take the first.
        Style::Mysql => return parts.into_iter().next().unwrap_or_default(),
        Style::Mssql => ", ",
        _ => " OR ",
    };
    parts.join(sep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Trigger, TriggerEvent, TriggerForEach, TriggerTiming};

    fn sample() -> Schema {
        Schema {
            triggers: vec![Trigger {
                name: "set_updated".into(),
                table: "users".into(),
                timing: TriggerTiming::Before,
                events: vec![
                    TriggerEvent::Update { columns: vec![] },
                    TriggerEvent::Insert,
                ],
                for_each: TriggerForEach::Row,
                when: Some("NEW.active".into()),
                action: "EXECUTE FUNCTION set_updated_at()".into(),
            }],
            ..Default::default()
        }
    }

    #[test]
    fn postgres_form() {
        let out = emit_all(&sample(), Style::Postgres).join("\n");
        assert!(out.contains("CREATE TRIGGER set_updated BEFORE UPDATE OR INSERT ON users"));
        assert!(out.contains("FOR EACH ROW"));
        assert!(out.contains("WHEN (NEW.active)"));
        assert!(out.contains("EXECUTE FUNCTION set_updated_at();"));
    }

    #[test]
    fn mysql_single_event_no_when() {
        let out = emit_all(&sample(), Style::Mysql).join("\n");
        assert!(out.contains("BEFORE UPDATE ON users"));
        assert!(!out.contains("OR INSERT"));
        assert!(!out.contains("WHEN"));
    }

    #[test]
    fn mssql_after_as() {
        let out = emit_all(&sample(), Style::Mssql).join("\n");
        assert!(out.contains("CREATE TRIGGER set_updated ON users"));
        assert!(out.contains("AFTER UPDATE, INSERT"));
        assert!(out.contains("\nAS\n"));
    }
}
