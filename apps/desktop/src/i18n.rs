//! Internationalization: English/Japanese UI strings for the desktop GUI.
//!
//! Every piece of static UI *chrome* — button labels, headers, empty states,
//! hints, status-line templates, confirm-modal bodies — is declared once as
//! a field of [`Strings`] and instantiated twice ([`en::EN`], [`ja::JA`]), so
//! a missing translation is a compile error rather than a silently-English
//! label. This mirrors the web app's catalogue at
//! `apps/web/src/i18n/messages.ts`: one struct shape, filled in per locale.
//!
//! Deliberately **not** modeled here — and left exactly as produced at
//! runtime — is dynamic/derived content: SQL text, error messages surfaced
//! from database drivers, redacted secrets, raw file paths, table/column
//! identifiers, dialect names (proper nouns), and numeric values. Templates
//! that combine translated chrome with such content take the dynamic part as
//! a parameter (a `&str`/`usize`) rather than baking it into the string —
//! the same shape as the web catalogue's `parseError: (msg) => ...`.
//!
//! A handful of pluralized templates ("N table(s)", "N pending change(s)")
//! are modeled as `fn(usize) -> String` fields (or similar), rather than a
//! plain `&'static str`, since the count has to be interpolated.

mod en;
mod ja;

pub use en::EN;
pub use ja::JA;

/// The UI language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Ja,
}

impl Lang {
    /// Both languages, in the order the Settings screen offers them.
    pub fn all() -> [Lang; 2] {
        [Lang::En, Lang::Ja]
    }

    /// The value stored in `gui.toml`.
    pub fn as_str(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ja => "ja",
        }
    }

    /// Parse a stored `gui.toml` value (anything unrecognized is English).
    pub fn parse(s: &str) -> Lang {
        match s {
            "ja" => Lang::Ja,
            _ => Lang::En,
        }
    }
}

impl std::fmt::Display for Lang {
    /// The language's name, in itself (used as the Settings screen's option
    /// labels): "English" / "日本語".
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Lang::En => "English",
            Lang::Ja => "日本語",
        })
    }
}

/// Resolve the string catalogue for `lang`. Called once per render in
/// `App::view()` (mirroring how `theme::tokens` is resolved once from the
/// color mode) and passed down by reference — view state never caches
/// translated text, so a language switch is visible on the very next frame.
pub fn strings(lang: Lang) -> &'static Strings {
    match lang {
        Lang::En => &EN,
        Lang::Ja => &JA,
    }
}

/// The complete UI string catalogue, organized to mirror the view module
/// structure. `EN` is authoritative; `JA` is a structurally parallel literal
/// — adding a field to one without the other is a compile error.
#[derive(Debug, Clone, Copy)]
pub struct Strings {
    pub shell: Shell,
    pub studio: StudioStrings,
    pub database: DatabaseStrings,
    pub explorer: ExplorerStrings,
    pub history: HistoryStrings,
    pub grid: GridStrings,
    pub analyze: AnalyzeStrings,
    pub connections: ConnectionsStrings,
    pub settings: SettingsStrings,
    pub common: CommonStrings,
}

/// Strings shared across more than one view (confirm-modal buttons, "Error:"
/// prefixes, file-dialog outcome prefixes).
#[derive(Debug, Clone, Copy)]
pub struct CommonStrings {
    pub cancel: &'static str,
    pub confirm: &'static str,
    pub copy: &'static str,
    pub open_ellipsis: &'static str,
    pub save_ellipsis: &'static str,
    pub browse_ellipsis: &'static str,
    /// Prefix for a surfaced error: `format!("{} {msg}", error_prefix)`.
    pub error_prefix: &'static str,
    /// Prefix for a failed file read: the file name and OS error stay as-is.
    pub could_not_read: &'static str,
    /// Prefix for a failed file write.
    pub could_not_save: &'static str,
    /// Prefix for a file that was read but failed to parse.
    pub could_not_parse: &'static str,
}

/// The app shell: sidebar nav, per-view content header, status bar chrome.
#[derive(Debug, Clone, Copy)]
pub struct Shell {
    pub nav_studio: &'static str,
    pub nav_database: &'static str,
    pub nav_analyze: &'static str,
    pub nav_connections: &'static str,
    pub nav_settings: &'static str,
    pub theme_dark: &'static str,
    pub theme_light: &'static str,
    /// "Rust core · N dialects" footer caption.
    pub footer_dialects: fn(usize) -> String,
    pub studio_title: &'static str,
    pub studio_subtitle: &'static str,
    pub database_title: &'static str,
    pub database_subtitle: &'static str,
    pub analyze_title: &'static str,
    pub analyze_subtitle: &'static str,
    /// Status-bar shortcut hint verbs: "{mod}+Enter {verb}".
    pub hint_parse: &'static str,
    pub hint_run: &'static str,
    pub hint_analyze: &'static str,
    /// The Database Query op's status-bar shortcut hint — a full templated
    /// string (not a verb fragment like [`Self::hint_run`]) since it also
    /// advertises the new-tab shortcut: "{mod}+Enter Run · {mod}+T tab".
    pub hint_run_query: fn(&str) -> String,
    /// Studio status-bar "stale results" suffix.
    pub edited_suffix: &'static str,
    /// The window title: "db-tabula — {view}" (app name stays untranslated).
    pub window_title: fn(&str) -> String,
}

/// The Studio view (`studio.rs`, `studio_cards.rs`).
#[derive(Debug, Clone, Copy)]
pub struct StudioStrings {
    pub status_ready: &'static str,
    pub status_parsing: &'static str,
    pub status_converting: &'static str,
    pub status_formatting: &'static str,
    pub status_formatted: &'static str,
    pub status_copied_output: &'static str,
    pub status_opened: fn(&str) -> String,
    pub status_opened_lossy: fn(&str) -> String,
    pub status_nothing_to_save: &'static str,
    pub status_saved: fn(&str) -> String,
    pub status_parse_error_prefix: &'static str,
    pub status_emit_error_prefix: &'static str,
    /// "{tables} table(s) · {enums} enum(s) · {warnings} warning(s) ·
    /// {ms}ms" (Parse).
    pub status_parse_stats: fn(usize, usize, usize, f64) -> String,
    /// Same, without the elapsed-time segment (Convert).
    pub status_convert_stats: fn(usize, usize, usize) -> String,
    /// "N table(s)" — used inside the status-bar context string.
    pub table_count: fn(usize) -> String,
    pub label_from: &'static str,
    pub label_to: &'static str,
    pub button_parse: &'static str,
    pub button_format: &'static str,
    pub button_convert: &'static str,
    pub tab_tables: &'static str,
    pub tab_diagram: &'static str,
    pub tab_output: &'static str,
    /// "Warnings ({n})".
    pub tab_warnings: fn(usize) -> String,
    pub button_fit: &'static str,
    /// Diagram toolbar: lay each subject area out as its own block.
    pub button_areas: &'static str,
    pub empty_diagram: &'static str,
    /// "Parse your DDL ({mod}+Enter) to browse tables here." — takes the
    /// platform modifier string.
    pub empty_tables: fn(&str) -> String,
    pub empty_no_tables: &'static str,
    pub empty_output: &'static str,
    pub empty_warnings: &'static str,
    /// "{n} col(s)" on a table card header.
    pub col_count: fn(usize) -> String,
}

/// The Database view (`database.rs`, `database_view.rs`, plus the
/// per-operation labels surfaced from `db_ops::Op`).
#[derive(Debug, Clone, Copy)]
pub struct DatabaseStrings {
    pub status_default: &'static str,
    pub op_query_desc: &'static str,
    pub op_schema_desc: &'static str,
    pub op_check_desc: &'static str,
    pub op_diff_desc: &'static str,
    pub op_migrate_desc: &'static str,
    pub op_sync_desc: &'static str,
    pub op_relations_desc: &'static str,
    /// The Database view's two top-level segments: the always-tabbed
    /// query console, and the schema tools (schema/check/diff/migrate/sync).
    pub segment_query: &'static str,
    pub segment_tools: &'static str,
    pub toggle_explorer: &'static str,
    pub toggle_history: &'static str,
    pub label_connection: &'static str,
    pub no_target: &'static str,
    /// "{n} tables" — status-bar context suffix once the explorer has a
    /// table listing loaded.
    pub context_table_count: fn(usize) -> String,
    /// "conn: {name}".
    pub target_summary_conn: fn(&str) -> String,
    /// "config: {file} → {backend}".
    pub target_summary_config: fn(&str, &str) -> String,
    pub label_conn: &'static str,
    pub label_on: &'static str,
    pub label_options: &'static str,
    pub options_table_required_note: &'static str,
    pub label_table: &'static str,
    pub placeholder_table_required: &'static str,
    pub placeholder_table_default: &'static str,
    pub checkbox_as_ddl: &'static str,
    pub checkbox_apply_execute_ddl: &'static str,
    pub checkbox_allow_destructive: &'static str,
    pub checkbox_write_apply: &'static str,
    pub checkbox_prune: &'static str,
    pub checkbox_rel_verify: &'static str,
    pub checkbox_rel_discover: &'static str,
    pub checkbox_rel_migration: &'static str,
    /// Query: run the script as one transaction instead of one by one.
    pub checkbox_atomic: &'static str,
    pub run_label_query: &'static str,
    pub run_label_schema: &'static str,
    pub run_label_check: &'static str,
    pub run_label_diff: &'static str,
    pub run_label_relations: &'static str,
    pub run_label_migrate_apply: &'static str,
    pub run_label_migrate_plan: &'static str,
    pub run_label_sync_write: &'static str,
    pub run_label_sync_dry: &'static str,
    pub run_label_running: &'static str,
    /// The Run button's label while an op is in flight (it becomes Cancel).
    pub button_cancel_run: &'static str,
    pub button_explain: &'static str,
    pub label_format: &'static str,
    pub label_limit: &'static str,
    /// "Run an operation ({mod}+Enter) to see results here."
    pub results_empty_hint: fn(&str) -> String,
    pub filter_rows_placeholder: &'static str,
    pub edit_toggle: &'static str,
    pub editing_unavailable_no_pk: &'static str,
    pub editing_available_for_previews: &'static str,
    pub button_copy_cell: &'static str,
    pub button_copy_row: &'static str,
    /// "{n} pending change(s)".
    pub pending_changes: fn(usize) -> String,
    pub pending_hint: &'static str,
    pub button_discard: &'static str,
    pub button_apply_ellipsis: &'static str,
    pub confirm_apply_title: &'static str,
    pub confirm_destructive_title: &'static str,
    /// "Applies {n} UPDATE statement(s) to {table} on {target}."
    pub confirm_apply_body: fn(usize, &str, &str) -> String,
    pub confirm_migrate_body: &'static str,
    pub confirm_sync_body: &'static str,
    pub confirm_generic_body: &'static str,
    pub fallback_the_table: &'static str,
    pub fallback_current_target: &'static str,
    pub status_explaining: &'static str,
    pub status_cancelled: &'static str,
    /// "Done — showing first {n} row(s) (limited)."
    pub status_done_limited: fn(usize) -> String,
    pub status_done: &'static str,
    pub status_sql_template_generated: &'static str,
    pub status_set_config_or_conn: &'static str,
    pub status_history_loaded: &'static str,
    pub status_copied_sql: &'static str,
    /// "Discarded {n} pending change(s)."
    pub status_discarded: fn(usize) -> String,
    /// "Applying {n} update(s)…"
    pub status_applying: fn(usize) -> String,
    /// "Applied {n} update(s) — refreshing…"
    pub status_applied_refreshing: fn(usize) -> String,
    /// "Applied {n} update(s)."
    pub status_applied: fn(usize) -> String,
    /// A new query tab's default title: "Query {n}".
    pub tab_title_default: fn(u64) -> String,
    /// Shown next to the `+` tab button once the tab cap is reached.
    pub tab_cap_reached: &'static str,
    pub confirm_close_tab_title: &'static str,
    /// "Close tab with {n} pending change(s)? Unapplied edits will be lost."
    pub confirm_close_tab_body: fn(usize) -> String,
    /// Shown when a Query/EXPLAIN result lands after its originating tab was
    /// closed.
    pub status_result_discarded_tab_closed: &'static str,
}

/// The object-explorer panel (`explorer.rs`).
#[derive(Debug, Clone, Copy)]
pub struct ExplorerStrings {
    pub header_title: &'static str,
    pub load_tables: &'static str,
    pub reload: &'static str,
    pub loading_tables: &'static str,
    pub filter_placeholder: &'static str,
    /// "Load tables to browse {target}."
    pub hint_load_to_browse: fn(&str) -> String,
    pub hint_configure_connection: &'static str,
    pub no_matching_tables: &'static str,
    pub introspecting: &'static str,
    pub action_preview: &'static str,
    /// "Loaded {n} table(s)."
    pub status_loaded_tables: fn(usize) -> String,
    pub fallback_this_connection: &'static str,
}

/// The query-history panel (`history_view.rs`).
#[derive(Debug, Clone, Copy)]
pub struct HistoryStrings {
    pub header_title: &'static str,
    pub button_clear: &'static str,
    pub filter_placeholder: &'static str,
    pub empty_no_history: &'static str,
    pub no_matching_entries: &'static str,
    pub action_use: &'static str,
    pub action_run: &'static str,
    pub action_copy: &'static str,
    pub status_cleared: &'static str,
    pub clear_confirm_title: &'static str,
    pub clear_confirm_body: &'static str,
    /// "{n} row(s)", or the em dash placeholder when no count is known.
    pub row_count: fn(Option<u64>) -> String,
}

/// The shared query-results grid (`grid.rs`).
#[derive(Debug, Clone, Copy)]
pub struct GridStrings {
    pub no_rows: &'static str,
    pub no_rows_match_filter: &'static str,
    /// "{shown} of {total} row(s)".
    pub footer_of_total: fn(usize, usize) -> String,
    /// "{total} row(s)".
    pub footer_total: fn(usize) -> String,
    /// " · showing first {total} row(s) (limited)".
    pub footer_limited_suffix: fn(usize) -> String,
}

/// The Analyze view (`analyze.rs`).
#[derive(Debug, Clone, Copy)]
pub struct AnalyzeStrings {
    pub button_open_log: &'static str,
    pub button_open_schema: &'static str,
    pub label_dialect: &'static str,
    pub button_analyze: &'static str,
    pub schema_prefix: &'static str,
    /// "from file: {name}".
    pub schema_from_file: fn(&str) -> String,
    pub schema_from_studio: &'static str,
    pub schema_none: &'static str,
    /// Status-bar context: "{groups} group(s) · {suggestions} suggestion(s)".
    pub context_groups_suggestions: fn(usize, usize) -> String,
    pub status_default: &'static str,
    pub status_need_log_first: &'static str,
    pub status_analyzing: &'static str,
    pub status_opened: fn(&str) -> String,
    pub status_opened_lossy: fn(&str) -> String,
    /// "Loaded schema {name} ({tables} table(s))."
    pub status_loaded_schema: fn(&str, usize) -> String,
    pub status_loaded_schema_lossy: fn(&str, usize) -> String,
    /// "{entries} quer(y/ies) · {groups} group(s) · {suggestions}
    /// suggestion(s)".
    pub status_summary: fn(usize, usize, usize) -> String,
    pub status_no_durations_suffix: &'static str,
    pub status_copied_cell: &'static str,
    /// "Exported {n} row(s) to {name}."
    pub status_exported: fn(usize, &str) -> String,
    pub status_copied_create_index: &'static str,
    pub tab_digest: &'static str,
    pub tab_index_check_plain: &'static str,
    /// "Index check ({n})".
    pub tab_index_check_count: fn(usize) -> String,
    /// "Loaded from {name}".
    pub loaded_from: fn(&str) -> String,
    /// "Open a query log to see the digest here — {mod}+Enter re-runs
    /// Analyze."
    pub digest_empty: fn(&str) -> String,
    pub digest_no_statements: &'static str,
    pub filter_groups_placeholder: &'static str,
    pub index_check_need_schema: &'static str,
    pub index_check_need_analyze: &'static str,
    pub index_check_no_suggestions: &'static str,
    /// "{missing} missing · {unused} unused".
    pub missing_unused_summary: fn(usize, usize) -> String,
    pub section_missing_indexes: &'static str,
    pub section_unused_indexes: &'static str,
    pub unnamed_index: &'static str,
    /// "{n} statement(s) not analyzed".
    pub skipped_statements: fn(usize) -> String,
    /// "{n} call(s)".
    pub calls_suffix: fn(usize) -> String,
    pub button_copy_create_index: &'static str,
    pub col_calls: &'static str,
    pub col_total_ms: &'static str,
    pub col_mean_ms: &'static str,
    pub col_max_ms: &'static str,
    pub col_pct_time: &'static str,
    pub col_query: &'static str,
}

/// The Connections view (`connections.rs`, `connections_view.rs`): the saved
/// connection manager (list, grouping, add/edit form, SSH tunnel section,
/// test-before-save).
#[derive(Debug, Clone, Copy)]
pub struct ConnectionsStrings {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub button_add: &'static str,
    pub group_ungrouped: &'static str,
    pub empty_state: &'static str,
    /// In place of `empty_state` until the file has been read, which may wait
    /// for the user to unlock the OS keychain.
    pub loading: &'static str,
    /// "Saved passwords are not encrypted: {why}".
    pub not_encrypted: fn(&str) -> String,
    /// In the form of a connection whose saved password cannot be decrypted.
    pub password_unreadable: &'static str,
    pub ssh_badge: &'static str,
    pub action_edit: &'static str,
    pub action_test: &'static str,
    pub action_remove: &'static str,
    pub testing_ellipsis: &'static str,
    pub test_ok: &'static str,
    /// "Connected (warning: {warning})".
    pub test_ok_with_warning: fn(&str) -> String,
    /// "Connection failed: {err}".
    pub test_failed: fn(&str) -> String,
    /// "{n} connection(s)" — status-bar context.
    pub context_count: fn(usize) -> String,
    pub remove_confirm_title: &'static str,
    /// "Remove connection \"{name}\"? This cannot be undone."
    pub remove_confirm_body: fn(&str) -> String,
    /// "Added connection {name}."
    pub status_added: fn(&str) -> String,
    /// "Updated connection {name}."
    pub status_updated: fn(&str) -> String,
    /// "Removed connection {name}."
    pub status_removed: fn(&str) -> String,
    pub form_title_add: &'static str,
    pub form_title_edit: &'static str,
    pub label_name: &'static str,
    pub placeholder_name: &'static str,
    pub label_backend: &'static str,
    pub label_url: &'static str,
    pub placeholder_url: &'static str,
    /// Label for the SQLite database-file path field.
    pub label_path: &'static str,
    pub placeholder_path: &'static str,
    /// Optional-field placeholder shared by port/user/password/database on
    /// the PostgreSQL/MySQL discrete-field form.
    pub placeholder_optional: &'static str,
    pub label_project_id: &'static str,
    pub label_location: &'static str,
    pub placeholder_location_optional: &'static str,
    pub label_instance: &'static str,
    pub label_database: &'static str,
    /// Cloudflare D1 fields.
    pub label_account_id: &'static str,
    pub label_database_id: &'static str,
    pub placeholder_database_id: &'static str,
    pub label_api_token: &'static str,
    /// Says that an empty token falls back to `$CLOUDFLARE_API_TOKEN`.
    pub placeholder_api_token: &'static str,
    pub label_group: &'static str,
    pub placeholder_group_optional: &'static str,
    pub toggle_ssh: &'static str,
    /// "Hop {n}".
    pub hop_label: fn(usize) -> String,
    pub button_add_hop: &'static str,
    pub button_remove_hop: &'static str,
    pub label_host: &'static str,
    pub label_port: &'static str,
    pub label_user: &'static str,
    pub auth_keyfile: &'static str,
    pub auth_password: &'static str,
    pub label_key_path: &'static str,
    pub placeholder_key_path: &'static str,
    pub label_passphrase_optional: &'static str,
    pub label_password: &'static str,
    pub button_test_connection: &'static str,
    /// The Test button's label while a test is in flight (it becomes Cancel).
    pub button_cancel_test: &'static str,
    pub button_save: &'static str,
    pub button_cancel: &'static str,
    pub error_name_required: &'static str,
    pub error_name_taken: &'static str,
    pub error_url_required: &'static str,
    pub error_path_required: &'static str,
    pub error_host_required: &'static str,
    pub error_port_invalid: &'static str,
    pub error_project_id_required: &'static str,
    pub error_instance_required: &'static str,
    pub error_database_required: &'static str,
    pub error_account_id_required: &'static str,
    pub error_ssh_needs_hop: &'static str,
    /// "Hop {n}: host and user are required."
    pub error_hop_incomplete: fn(usize) -> String,
    /// "Hop {n}: enter a valid port."
    pub error_hop_port_invalid: fn(usize) -> String,
    /// "Hop {n}: provide a key file path or a password."
    pub error_hop_auth_incomplete: fn(usize) -> String,
}

/// The Settings view (`settings.rs`).
#[derive(Debug, Clone, Copy)]
pub struct SettingsStrings {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub section_language: &'static str,
    pub section_theme: &'static str,
    /// The "About" section holding the version and engine line.
    pub section_about: &'static str,
    pub about_version: fn(&str) -> String,
    /// The "Updates" section.
    pub section_updates: &'static str,
    /// How this copy was distributed, e.g. "Installed from the Microsoft
    /// Store" — the line that explains why the controls below it differ.
    pub channel_source: &'static str,
    pub channel_direct: &'static str,
    pub channel_msstore: &'static str,
    pub channel_appstore: &'static str,
    /// Shown instead of the check controls on a store build.
    pub updates_store_managed: &'static str,
    /// The label of the manual check button.
    pub updates_check_now: &'static str,
    /// The automatic-check toggle's label, and its two options.
    pub updates_auto: &'static str,
    pub updates_auto_on: &'static str,
    pub updates_auto_off: &'static str,
    /// What the check is doing / found.
    pub updates_checking: &'static str,
    pub updates_up_to_date: &'static str,
    /// "Version {v} is available."
    pub updates_available: fn(&str) -> String,
    /// The button opening the release page in a browser.
    pub updates_open_release: &'static str,
    /// "Last checked {timestamp}."
    pub updates_last_checked: fn(&str) -> String,
    /// What the automatic check actually does, stated where it is switched —
    /// a network request deserves to be described, not just toggled.
    pub updates_privacy: &'static str,
}
