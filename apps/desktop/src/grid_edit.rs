//! Inline editing over the query-results grid — safety-gated writeback.
//!
//! Editing is available **only** for results produced by the object
//! explorer's Preview action, because that is the single case where the app
//! knows, with certainty, the source table and its primary key: the
//! introspected [`TableSchema`] is snapshotted into an [`EditContext`] when
//! the Preview launches and travels with the result. Ad-hoc query results
//! stay view-only.
//!
//! Edits never touch the database directly: they accumulate in
//! [`EditState::pending`] (keyed by *original* row index, so they survive
//! client-side re-sorting and filtering) until the user applies them, at
//! which point [`build_updates`] renders one `UPDATE` per dirty row —
//! identifiers through [`Dialect::quote_ident`], values through the shared
//! typed literal renderer `db_tabula::sqlvalue` — and the batch goes through
//! the same destructive-confirmation modal as migrate/sync.

use std::collections::HashMap;
use std::time::Instant;

use db_tabula::convert::coerce;
use db_tabula::gensql::table_ref;
use db_tabula::model::{DataType, Dialect, TableSchema, Value};
use db_tabula::sqlvalue::literal;

use crate::db_ops::GridData;

/// Two clicks on the same cell within this window count as a double-click
/// (opens the in-cell editor while edit mode is on).
const DOUBLE_CLICK_MS: u128 = 400;

/// The spelling that sets a cell to SQL `NULL` (documented in the pending
/// bar's caption), and the representation of an originally-NULL cell in the
/// editor.
pub const NULL_SPELLING: &str = "NULL";

/// Provenance of an editable grid: the table a Preview ran against, with its
/// introspected design (primary key + column types) and connection dialect,
/// snapshotted at launch time.
#[derive(Debug, Clone)]
pub struct EditContext {
    /// The table's schema qualifier (e.g. `public`), when the catalog has one.
    pub schema_name: Option<String>,
    /// The bare table name.
    pub table: String,
    /// The introspected design: ordered columns (with [`DataType`]s) and the
    /// primary key the `WHERE` clauses address rows by.
    pub schema: TableSchema,
    /// The connection's SQL dialect — drives identifier quoting and literal
    /// rendering.
    pub dialect: Dialect,
    /// The exact Preview SQL, kept so a successful Apply can re-run it and
    /// show fresh data.
    pub preview_sql: String,
}

impl EditContext {
    /// Whether this table can be edited at all: it needs a primary key to
    /// address rows by. PK-less previews stay view-only.
    pub fn can_edit(&self) -> bool {
        !self.schema.primary_key.is_empty()
    }

    /// The quoted, schema-qualified table reference for generated SQL.
    fn quoted_table(&self) -> String {
        table_ref(self.dialect, self.schema_name.as_deref(), &self.table)
    }

    /// The human-readable table name for status/confirmation copy.
    pub fn display_table(&self) -> String {
        match &self.schema_name {
            Some(s) => format!("{s}.{}", self.table),
            None => self.table.clone(),
        }
    }

    /// Per grid-column editability: a column is editable when it maps
    /// (case-insensitively) to an introspected column whose type can be
    /// round-tripped from a display string. Bytes and arrays can't (their
    /// display form is lossy), so they render read-only inside an otherwise
    /// editable grid; columns absent from the introspected design (e.g.
    /// computed) are read-only too.
    pub fn editable_columns(&self, grid: &GridData) -> Vec<bool> {
        grid.columns
            .iter()
            .map(|name| {
                self.schema
                    .column(name)
                    .is_some_and(|c| editable_type(&c.data_type))
            })
            .collect()
    }
}

/// Whether a column of this type can be safely round-tripped from the grid's
/// display strings back into a SQL literal.
fn editable_type(dt: &DataType) -> bool {
    !matches!(dt, DataType::Bytes | DataType::Array(_))
}

/// Client-side editing state layered over a Grid result. Pending values are
/// keyed by **original** row index + grid column index — the same stable
/// addressing the selection uses — so re-sorting or filtering the display
/// copy never detaches an edit from its row.
#[derive(Debug, Default)]
pub struct EditState {
    /// Whether the Edit toggle is on (double-click opens the cell editor).
    pub on: bool,
    /// Pending values: `(original row index, grid column index)` → new text.
    /// The literal `NULL` means SQL NULL (see [`NULL_SPELLING`]).
    pub pending: HashMap<(usize, usize), String>,
    /// The cell currently open in the in-cell editor, if any.
    pub editing: Option<(usize, usize)>,
    /// The in-flight text of the open cell editor.
    pub draft: String,
    /// The last cell click, for double-click detection.
    last_click: Option<((usize, usize), Instant)>,
}

impl EditState {
    /// Clear everything except the Edit toggle — called when a new result
    /// lands (the rows the pending edits addressed are gone).
    pub fn reset_for_new_result(&mut self) {
        self.pending.clear();
        self.editing = None;
        self.draft.clear();
        self.last_click = None;
    }

    /// Record a click on `cell`, reporting whether it completes a
    /// double-click (same cell, within [`DOUBLE_CLICK_MS`]).
    pub fn register_click(&mut self, cell: (usize, usize)) -> bool {
        let now = Instant::now();
        let double = matches!(
            self.last_click,
            Some((last, at)) if last == cell && now.duration_since(at).as_millis() <= DOUBLE_CLICK_MS
        );
        // A completed double-click resets the tracker so a triple click
        // doesn't immediately re-open the editor it just opened.
        self.last_click = if double { None } else { Some((cell, now)) };
        double
    }

    /// Open the in-cell editor on `cell` with `initial` text.
    pub fn begin(&mut self, cell: (usize, usize), initial: String) {
        self.editing = Some(cell);
        self.draft = initial;
    }

    /// Close the in-cell editor without committing (Escape).
    pub fn cancel_editing(&mut self) {
        self.editing = None;
        self.draft.clear();
    }
}

/// What the grid renderer needs to draw the editing layer: the edit state
/// (open editor, draft, dirty cells) plus per-column editability under the
/// current [`EditContext`].
pub struct Overlay<'a> {
    /// The Database view's edit state.
    pub state: &'a EditState,
    /// Per grid-column editability (see [`EditContext::editable_columns`]).
    pub editable: Vec<bool>,
}

/// Build one `UPDATE` statement per dirty row from `pending` edits over
/// `grid`, addressed by `ctx`'s primary key.
///
/// Set values are coerced from their display strings to the column's
/// [`DataType`] (so a bad value fails here, before anything reaches the
/// database) and rendered through the shared typed literal renderer; `WHERE`
/// values come from the **original** fetched cells, so editing a PK cell
/// still addresses the row by its old key. Refuses (with a display-ready
/// error) when a PK column is missing from the result set, a dirty row's PK
/// contains NULL, or a value can't be coerced.
pub fn build_updates(
    ctx: &EditContext,
    grid: &GridData,
    pending: &HashMap<(usize, usize), String>,
) -> Result<Vec<String>, String> {
    if !ctx.can_edit() {
        return Err(format!(
            "Cannot apply: table {} has no primary key.",
            ctx.display_table()
        ));
    }
    let d = ctx.dialect;
    let table = ctx.quoted_table();

    // Resolve each PK column to its grid column index up front.
    let pk_cols: Vec<(&str, usize, &DataType)> =
        ctx.schema
            .primary_key
            .iter()
            .map(|pk| {
                let idx = grid
                    .columns
                    .iter()
                    .position(|c| c.eq_ignore_ascii_case(pk))
                    .ok_or_else(|| {
                        format!("Cannot apply: primary key column `{pk}` is not in the result set.")
                    })?;
                let col = ctx.schema.column(pk).ok_or_else(|| {
                    format!("Cannot apply: primary key column `{pk}` is undefined.")
                })?;
                Ok((pk.as_str(), idx, &col.data_type))
            })
            .collect::<Result<_, String>>()?;

    // Group pending edits by row; BTreeMaps keep statement and SET order
    // deterministic (row order, then column order).
    let mut by_row: std::collections::BTreeMap<usize, std::collections::BTreeMap<usize, &String>> =
        std::collections::BTreeMap::new();
    for (&(row, col), value) in pending {
        by_row.entry(row).or_default().insert(col, value);
    }

    let mut statements = Vec::with_capacity(by_row.len());
    for (row_idx, cells) in by_row {
        let row = grid
            .rows
            .get(row_idx)
            .ok_or_else(|| "Cannot apply: an edited row is no longer present.".to_string())?;

        let mut sets = Vec::with_capacity(cells.len());
        for (col_idx, raw) in cells {
            let name = grid.columns.get(col_idx).ok_or_else(|| {
                "Cannot apply: an edited column is no longer present.".to_string()
            })?;
            let col = ctx.schema.column(name).ok_or_else(|| {
                format!(
                    "Cannot apply: column `{name}` is not part of {}.",
                    ctx.display_table()
                )
            })?;
            if !editable_type(&col.data_type) {
                return Err(format!("Cannot apply: column `{name}` is read-only."));
            }
            let value = if raw == NULL_SPELLING {
                if !col.nullable {
                    return Err(format!("Cannot apply: column `{name}` is NOT NULL."));
                }
                Value::Null
            } else {
                typed_value(name, raw, &col.data_type)?
            };
            sets.push(format!("{} = {}", d.quote_ident(name), literal(d, &value)));
        }

        let mut wheres = Vec::with_capacity(pk_cols.len());
        for (pk_name, pk_idx, pk_type) in &pk_cols {
            // Address the row by its ORIGINAL fetched key values — never by a
            // pending edit — so an edited PK cell updates the right row.
            let original = row.get(*pk_idx).and_then(|c| c.as_deref());
            let Some(text) = original else {
                return Err(format!(
                    "Cannot apply: a dirty row's primary key `{pk_name}` is NULL — \
                     the row cannot be addressed."
                ));
            };
            let value = typed_value(pk_name, text, pk_type)?;
            wheres.push(format!(
                "{} = {}",
                d.quote_ident(pk_name),
                literal(d, &value)
            ));
        }

        statements.push(format!(
            "UPDATE {table} SET {} WHERE {}",
            sets.join(", "),
            wheres.join(" AND ")
        ));
    }
    Ok(statements)
}

/// Coerce a display string to `dt`, producing a typed [`Value`] safe to
/// render as a literal. On top of the shared coercion rules, `Numeric` is
/// validated strictly here — its literal renders **unquoted**, so anything
/// that isn't a plain decimal number must be rejected.
fn typed_value(column: &str, text: &str, dt: &DataType) -> Result<Value, String> {
    if *dt == DataType::Numeric && !valid_numeric(text) {
        return Err(format!(
            "Cannot apply: `{text}` is not a valid number for column `{column}`."
        ));
    }
    coerce(column, Value::String(text.to_string()), dt).map_err(|e| format!("Cannot apply: {e}"))
}

/// Whether `s` is a plain decimal number (optional sign, digits, optional
/// fraction, optional exponent). Stricter than `f64::parse` — no `inf`/`NaN`,
/// no surrounding junk — because `Numeric` literals are emitted unquoted.
fn valid_numeric(s: &str) -> bool {
    let s = s.trim();
    let s = s.strip_prefix(['+', '-']).unwrap_or(s);
    let (mantissa, exponent) = match s.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e)),
        None => (s, None),
    };
    let (int, frac) = match mantissa.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (mantissa, None),
    };
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let mantissa_ok = match frac {
        // ".5" and "5." are fine; "." alone is not.
        Some(f) => {
            (digits(int) || int.is_empty())
                && (digits(f) || f.is_empty())
                && !(int.is_empty() && f.is_empty())
        }
        None => digits(int),
    };
    let exponent_ok = match exponent {
        Some(e) => digits(e.strip_prefix(['+', '-']).unwrap_or(e)),
        None => true,
    };
    mantissa_ok && exponent_ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use db_tabula::model::Column;

    fn col(name: &str, dt: DataType, nullable: bool) -> Column {
        Column {
            name: name.to_string(),
            data_type: dt,
            nullable,
        }
    }

    fn users_ctx(dialect: Dialect) -> EditContext {
        EditContext {
            schema_name: Some("public".into()),
            table: "users".into(),
            schema: TableSchema {
                table: "users".into(),
                columns: vec![
                    col("id", DataType::Int64, false),
                    col("name", DataType::String, true),
                    col("active", DataType::Bool, false),
                    col("avatar", DataType::Bytes, true),
                ],
                primary_key: vec!["id".into()],
            },
            dialect,
            preview_sql: "SELECT * FROM public.users LIMIT 100;".into(),
        }
    }

    fn users_grid() -> GridData {
        let rows: Vec<Vec<Option<String>>> = vec![
            vec![
                Some("1".into()),
                Some("Alice".into()),
                Some("true".into()),
                None,
            ],
            vec![Some("2".into()), None, Some("false".into()), None],
            vec![
                Some("3".into()),
                Some("O'Brien".into()),
                Some("true".into()),
                None,
            ],
        ];
        GridData {
            columns: vec!["id".into(), "name".into(), "active".into(), "avatar".into()],
            row_count: rows.len(),
            rows,
            limited: false,
        }
    }

    fn pending(cells: &[((usize, usize), &str)]) -> HashMap<(usize, usize), String> {
        cells.iter().map(|&(k, v)| (k, v.to_string())).collect()
    }

    #[test]
    fn single_pk_update_with_typed_literals() {
        let ctx = users_ctx(Dialect::Postgres);
        let stmts = build_updates(
            &ctx,
            &users_grid(),
            &pending(&[((0, 1), "Bob"), ((0, 2), "false")]),
        )
        .expect("build");
        assert_eq!(
            stmts,
            vec![
                "UPDATE \"public\".\"users\" SET \"name\" = 'Bob', \"active\" = FALSE \
                 WHERE \"id\" = 1"
            ]
        );
    }

    #[test]
    fn null_spelling_sets_sql_null_and_respects_not_null() {
        let ctx = users_ctx(Dialect::Postgres);
        let stmts = build_updates(&ctx, &users_grid(), &pending(&[((0, 1), "NULL")]))
            .expect("nullable column accepts NULL");
        assert_eq!(
            stmts,
            vec!["UPDATE \"public\".\"users\" SET \"name\" = NULL WHERE \"id\" = 1"]
        );
        let err = build_updates(&ctx, &users_grid(), &pending(&[((0, 2), "NULL")]))
            .expect_err("NOT NULL column refuses NULL");
        assert!(err.contains("NOT NULL"), "{err}");
    }

    #[test]
    fn embedded_quotes_escape_in_values_and_pk() {
        let mut ctx = users_ctx(Dialect::Postgres);
        // Re-key the table on the name column so the WHERE side carries the
        // quote-laden value too.
        ctx.schema.primary_key = vec!["name".into()];
        let stmts =
            build_updates(&ctx, &users_grid(), &pending(&[((2, 1), "O'Malley's")])).expect("build");
        assert_eq!(
            stmts,
            vec![
                "UPDATE \"public\".\"users\" SET \"name\" = 'O''Malley''s' \
                 WHERE \"name\" = 'O''Brien'"
            ]
        );
    }

    #[test]
    fn composite_pk_and_per_dialect_quoting() {
        let ctx = EditContext {
            schema_name: None,
            table: "order_items".into(),
            schema: TableSchema {
                table: "order_items".into(),
                columns: vec![
                    col("order_id", DataType::Int64, false),
                    col("line_no", DataType::Int64, false),
                    col("quantity", DataType::Int64, false),
                ],
                primary_key: vec!["order_id".into(), "line_no".into()],
            },
            dialect: Dialect::SqlServer,
            preview_sql: String::new(),
        };
        let grid = GridData {
            columns: vec!["order_id".into(), "line_no".into(), "quantity".into()],
            rows: vec![vec![Some("7".into()), Some("2".into()), Some("1".into())]],
            row_count: 1,
            limited: false,
        };
        let stmts = build_updates(&ctx, &grid, &pending(&[((0, 2), "5")])).expect("build");
        assert_eq!(
            stmts,
            vec!["UPDATE [order_items] SET [quantity] = 5 WHERE [order_id] = 7 AND [line_no] = 2"]
        );
    }

    #[test]
    fn mysql_quoting_and_backslash_escaping() {
        let ctx = EditContext {
            schema_name: None,
            ..users_ctx(Dialect::MySql)
        };
        let stmts =
            build_updates(&ctx, &users_grid(), &pending(&[((0, 1), r"a\b")])).expect("build");
        assert_eq!(
            stmts,
            vec!["UPDATE `users` SET `name` = 'a\\\\b' WHERE `id` = 1"]
        );
    }

    #[test]
    fn multiple_dirty_rows_emit_deterministic_statements() {
        let ctx = users_ctx(Dialect::Postgres);
        let stmts = build_updates(
            &ctx,
            &users_grid(),
            &pending(&[((2, 1), "Zed"), ((0, 1), "Amy")]),
        )
        .expect("build");
        assert_eq!(stmts.len(), 2);
        assert!(stmts[0].contains("WHERE \"id\" = 1"));
        assert!(stmts[1].contains("WHERE \"id\" = 3"));
    }

    #[test]
    fn refuses_null_pk_in_original_data() {
        let ctx = users_ctx(Dialect::Postgres);
        let mut grid = users_grid();
        grid.rows[1][0] = None; // row 1's id is NULL
        let err = build_updates(&ctx, &grid, &pending(&[((1, 1), "x")]))
            .expect_err("NULL PK must refuse");
        assert!(err.contains("primary key `id` is NULL"), "{err}");
    }

    #[test]
    fn refuses_missing_pk_column_and_unknown_column() {
        let ctx = users_ctx(Dialect::Postgres);
        let mut grid = users_grid();
        grid.columns[0] = "not_id".into();
        let err = build_updates(&ctx, &grid, &pending(&[((0, 1), "x")]))
            .expect_err("missing PK column must refuse");
        assert!(err.contains("`id` is not in the result set"), "{err}");

        let mut grid = users_grid();
        grid.columns[1] = "mystery".into();
        let err = build_updates(&ctx, &grid, &pending(&[((0, 1), "x")]))
            .expect_err("unknown column must refuse");
        assert!(err.contains("`mystery`"), "{err}");
    }

    #[test]
    fn refuses_uncoercible_and_injected_values() {
        let ctx = users_ctx(Dialect::Postgres);
        // "abc" into the Int64 PK column (editable — WHERE still uses the
        // original value, but the SET side must coerce).
        assert!(build_updates(&ctx, &users_grid(), &pending(&[((0, 0), "abc")])).is_err());

        // Numeric columns render unquoted, so a non-numeric string must be
        // rejected, not passed through.
        let mut ctx = ctx;
        ctx.schema.columns[1] = col("name", DataType::Numeric, true);
        let err = build_updates(
            &ctx,
            &users_grid(),
            &pending(&[((0, 1), "1; DROP TABLE users")]),
        )
        .expect_err("injection into Numeric must refuse");
        assert!(err.contains("not a valid number"), "{err}");
        // A real number still passes.
        let stmts =
            build_updates(&ctx, &users_grid(), &pending(&[((0, 1), "-12.5e3")])).expect("build");
        assert!(stmts[0].contains("\"name\" = -12.5e3"), "{}", stmts[0]);
    }

    #[test]
    fn bytes_and_unknown_columns_are_read_only() {
        let ctx = users_ctx(Dialect::Postgres);
        let grid = users_grid();
        assert_eq!(ctx.editable_columns(&grid), vec![true, true, true, false]);

        let err = build_updates(&ctx, &grid, &pending(&[((0, 3), "TVo=")]))
            .expect_err("bytes column must refuse");
        assert!(err.contains("read-only"), "{err}");
    }

    #[test]
    fn pk_less_context_cannot_edit() {
        let mut ctx = users_ctx(Dialect::Postgres);
        ctx.schema.primary_key.clear();
        assert!(!ctx.can_edit());
        assert!(build_updates(&ctx, &users_grid(), &pending(&[((0, 1), "x")])).is_err());
    }

    #[test]
    fn pending_edits_survive_sort_and_filter() {
        use crate::grid_model::GridView;
        // The pending map is keyed by ORIGINAL row index; sorting/filtering
        // only permutes the display order, so the dirty cell must keep
        // following its logical row.
        let grid = users_grid();
        let pending = pending(&[((2, 1), "edited")]);

        let mut view = GridView::default();
        view.toggle_sort(0); // asc
        view.toggle_sort(0); // desc — original row 2 (id=3) displays first
        let order = view.indices(&grid);
        assert_eq!(order[0], 2);
        assert_eq!(
            pending.get(&(order[0], 1)).map(String::as_str),
            Some("edited")
        );

        view.filter = "O'Brien".into(); // only original row 2 remains
        let order = view.indices(&grid);
        assert_eq!(order, vec![2]);
        assert_eq!(
            pending.get(&(order[0], 1)).map(String::as_str),
            Some("edited")
        );
    }

    #[test]
    fn double_click_detection_requires_same_cell_in_window() {
        let mut s = EditState::default();
        assert!(!s.register_click((0, 0)));
        assert!(s.register_click((0, 0)), "second click on same cell");
        // The completed double-click resets the tracker.
        assert!(!s.register_click((0, 0)));
        // A different cell restarts the sequence.
        assert!(!s.register_click((1, 0)));
        assert!(!s.register_click((2, 0)));
        assert!(s.register_click((2, 0)));
    }

    #[test]
    fn valid_numeric_accepts_numbers_and_rejects_junk() {
        for ok in ["1", "-1", "+2.5", ".5", "5.", "1e9", "-12.5E-3", " 7 "] {
            assert!(valid_numeric(ok), "{ok} should be valid");
        }
        for bad in ["", ".", "abc", "1;2", "inf", "NaN", "1 2", "0x10", "1e"] {
            assert!(!valid_numeric(bad), "{bad} should be invalid");
        }
    }
}
