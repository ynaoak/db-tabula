//! End-to-end tests for the interactive shell, driving the real compiled
//! binary (`CARGO_BIN_EXE_db-tabula`) with piped stdin against a real SQLite
//! database — the same non-TTY path a scripted `db-tabula repl < script.sql`
//! takes. No terminal emulation involved: on a pipe the shell reads plain
//! lines, which is exactly what makes it scriptable and testable.

use std::io::Write;
use std::process::{Command, Stdio};

/// A temp SQLite database seeded with a small `users` table.
struct ReplDb {
    db: std::path::PathBuf,
    conns: std::path::PathBuf,
}

impl ReplDb {
    fn new(tag: &str) -> ReplDb {
        let dir = std::env::temp_dir();
        let db = dir.join(format!("db-tabula-repl-{}-{tag}.db", std::process::id()));
        let conns = dir.join(format!(
            "db-tabula-repl-conns-{}-{tag}.toml",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&db);
        std::fs::File::create(&db).expect("create db file");
        std::fs::write(
            &conns,
            format!("[t]\ntype = \"sqlite\"\npath = {:?}\n", db.display()),
        )
        .expect("write connections file");
        let s = ReplDb { db, conns };
        s.run_sql(
            "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT);\n\
             INSERT INTO users VALUES (1,'ada'),(2,'grace');\n",
        );
        s
    }

    /// Run `script` through the shell; return (stdout, stderr).
    fn repl(&self, script: &str) -> (String, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_db-tabula"))
            .args(["repl", "-C", "t"])
            .env("DB_TABULA_CONNECTIONS", &self.conns)
            // Keep query-history / readline-history writes away from the
            // real config dir.
            .env("XDG_CONFIG_HOME", std::env::temp_dir().join("dbt-repl-xdg"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn db-tabula repl");
        child
            .stdin
            .as_mut()
            .expect("stdin")
            .write_all(script.as_bytes())
            .expect("write script");
        let out = child.wait_with_output().expect("wait");
        assert!(
            out.status.success(),
            "repl exited nonzero: {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn run_sql(&self, sql: &str) {
        let (_, err) = self.repl(&format!("{sql}\\q\n"));
        assert!(!err.contains("error:"), "seed failed: {err}");
    }
}

impl Drop for ReplDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.db);
        let _ = std::fs::remove_file(&self.conns);
    }
}

#[test]
fn multiline_statement_executes_on_semicolon() {
    let db = ReplDb::new("multiline");
    let (out, _) = db.repl("SELECT count(*) AS n\nFROM users;\n\\q\n");
    assert!(out.contains("n\n─\n2\n"), "missing result: {out}");
}

#[test]
fn semicolon_inside_string_does_not_execute_early() {
    let db = ReplDb::new("string");
    let (out, err) = db.repl("SELECT 'a;\nb' AS s;\n\\q\n");
    assert!(out.contains("a;\nb") || out.contains("a;␊b"), "{out}");
    assert!(!err.contains("error:"), "{err}");
}

#[test]
fn errors_keep_the_session_alive() {
    let db = ReplDb::new("errors");
    let (out, err) = db.repl("SELECT * FROM no_such;\nSELECT 'alive' AS ok;\n\\q\n");
    assert!(err.contains("no such table"), "expected the error: {err}");
    assert!(out.contains("alive"), "session died after the error: {out}");
}

/// The headline guarantee: one pooled connection means a transaction typed
/// across separate inputs is real. ROLLBACK must actually undo the insert.
#[test]
fn transactions_span_inputs_on_the_single_connection() {
    let db = ReplDb::new("txn");
    let (out, err) = db.repl(
        "BEGIN;\n\
         INSERT INTO users VALUES (99,'temp');\n\
         SELECT count(*) AS during FROM users;\n\
         ROLLBACK;\n\
         SELECT count(*) AS after FROM users;\n\
         \\q\n",
    );
    assert!(!err.contains("error:"), "{err}");
    assert!(
        out.contains("during\n──────\n3"),
        "insert not visible in txn: {out}"
    );
    assert!(
        out.contains("after\n─────\n2"),
        "rollback did not undo: {out}"
    );
}

/// A one-line `BEGIN; …; COMMIT;` batch is allowed in the shell (single
/// connection — no pool-split hazard), unlike the pooled `query` command.
#[test]
fn one_line_transaction_batches_are_allowed() {
    let db = ReplDb::new("txn-batch");
    let (out, err) = db.repl(
        "BEGIN; INSERT INTO users VALUES (98,'x'); ROLLBACK; SELECT count(*) AS n FROM users;\n\\q\n",
    );
    assert!(
        !err.contains("transaction control"),
        "guard misfired in the shell: {err}"
    );
    assert!(out.contains("n\n─\n2"), "rollback not effective: {out}");
}

#[test]
fn meta_commands_work_in_scripts() {
    let db = ReplDb::new("meta");
    let (out, err) = db.repl("\\dt\n\\d users\n\\x\nSELECT id FROM users WHERE id=1;\n\\q\n");
    assert!(out.contains("users"), "\\dt missing: {out}");
    assert!(out.contains("primary key (id)"), "\\d missing: {out}");
    assert!(out.contains("-[ RECORD 1 ]-"), "\\x not applied: {out}");
    assert!(!err.contains("error:"), "{err}");
}

#[test]
fn limit_caps_fetches_until_turned_off() {
    let db = ReplDb::new("limit");
    let (out, err) = db.repl(
        "\\limit 1\nSELECT id FROM users;\n\\limit off\nSELECT count(*) AS n FROM users;\n\\q\n",
    );
    assert!(err.contains("limit reached"), "no limit note: {err}");
    assert!(out.contains("n\n─\n2"), "{out}");
}

#[test]
fn unknown_meta_warns_and_continues() {
    let db = ReplDb::new("badmeta");
    let (out, err) = db.repl("\\bogus\nSELECT 'ok' AS s;\n\\q\n");
    assert!(err.contains("unknown command"), "{err}");
    assert!(out.contains("ok"), "{out}");
}

#[test]
fn eof_without_quit_exits_cleanly() {
    let db = ReplDb::new("eof");
    let (out, _) = db.repl("SELECT 1 AS x;\n");
    assert!(out.contains("x\n─\n1\n"), "{out}");
}
