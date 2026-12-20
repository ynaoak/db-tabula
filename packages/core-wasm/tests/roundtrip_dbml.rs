//! Round-trip integration tests for DBML fixtures.
//! Each fixture is: parse → emit DBML → re-parse, then semantic equality is
//! checked. A second pass verifies DBML → SQL (PostgreSQL) → DBML preserves
//! structure across formats.
use core_wasm::emitters;
use core_wasm::parsers;
use std::path::PathBuf;

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/fixtures/dbml")
}

fn read_fixture(fixture: &str) -> String {
    let path = fixture_dir().join(fixture);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", path.display()))
}

/// parse → emit DBML → re-parse.
fn roundtrip_dbml(fixture: &str) -> (core_wasm::Schema, core_wasm::Schema) {
    let dbml = read_fixture(fixture);
    let s1 = parsers::dispatch(&dbml, "dbml")
        .unwrap_or_else(|e| panic!("Parse 1 failed for {fixture}: {e}"));
    let emitted = emitters::dispatch(&s1, "dbml")
        .unwrap_or_else(|e| panic!("Emit failed for {fixture}: {e}"));
    let s2 = parsers::dispatch(&emitted, "dbml")
        .unwrap_or_else(|e| panic!("Re-parse failed for {fixture}:\n{emitted}\n--- error: {e}"));
    (s1, s2)
}

/// DBML → SQL (postgres) → DBML.
fn cross_format(fixture: &str) -> (core_wasm::Schema, core_wasm::Schema) {
    let dbml = read_fixture(fixture);
    let s1 = parsers::dispatch(&dbml, "dbml")
        .unwrap_or_else(|e| panic!("DBML parse failed for {fixture}: {e}"));
    let sql = emitters::dispatch(&s1, "postgres")
        .unwrap_or_else(|e| panic!("SQL emit failed for {fixture}: {e}"));
    let via_sql = parsers::dispatch(&sql, "postgres")
        .unwrap_or_else(|e| panic!("SQL re-parse failed for {fixture}:\n{sql}\n--- error: {e}"));
    let dbml2 = emitters::dispatch(&via_sql, "dbml")
        .unwrap_or_else(|e| panic!("DBML re-emit failed for {fixture}: {e}"));
    let s2 = parsers::dispatch(&dbml2, "dbml")
        .unwrap_or_else(|e| panic!("Final DBML parse failed for {fixture}: {e}"));
    (s1, s2)
}

fn assert_semantic_eq(fixture: &str, s1: &core_wasm::Schema, s2: &core_wasm::Schema) {
    assert_eq!(s1.tables.len(), s2.tables.len(), "{fixture}: table count");
    assert_eq!(s1.enums.len(), s2.enums.len(), "{fixture}: enum count");
    for t1 in &s1.tables {
        let t2 = s2
            .tables
            .iter()
            .find(|t| t.name == t1.name)
            .unwrap_or_else(|| panic!("{fixture}: table {} missing after roundtrip", t1.name));
        assert_eq!(
            t1.columns.len(),
            t2.columns.len(),
            "{fixture}: column count in {}",
            t1.name
        );
        for (c1, c2) in t1.columns.iter().zip(t2.columns.iter()) {
            assert_eq!(c1.name, c2.name, "{fixture}: column name in {}", t1.name);
        }
        assert_eq!(
            t1.primary_key.as_ref().map(|p| &p.columns),
            t2.primary_key.as_ref().map(|p| &p.columns),
            "{fixture}: PK columns in {}",
            t1.name
        );
        assert_eq!(
            t1.foreign_keys.len(),
            t2.foreign_keys.len(),
            "{fixture}: FK count in {}",
            t1.name
        );
    }
}

macro_rules! dbml_test {
    ($name:ident, $file:literal) => {
        #[test]
        fn $name() {
            let (s1, s2) = roundtrip_dbml($file);
            assert_semantic_eq($file, &s1, &s2);
            let (c1, c2) = cross_format($file);
            assert_semantic_eq(concat!($file, " (cross-format)"), &c1, &c2);
        }
    };
}

dbml_test!(rt_01_simple_types, "01_simple_types.dbml");
dbml_test!(rt_02_increment_pk, "02_increment_pk.dbml");
dbml_test!(rt_03_uuid_pk, "03_uuid_pk.dbml");
dbml_test!(rt_04_short_ref, "04_short_ref.dbml");
dbml_test!(rt_05_ref_with_actions, "05_ref_with_actions.dbml");
dbml_test!(rt_06_enum, "06_enum.dbml");
dbml_test!(rt_07_unique_indexes, "07_unique_indexes.dbml");
dbml_test!(rt_08_composite_pk, "08_composite_pk.dbml");
dbml_test!(rt_09_json_columns, "09_json_columns.dbml");
dbml_test!(rt_10_timestamps, "10_timestamps.dbml");
dbml_test!(rt_11_default_values, "11_default_values.dbml");
dbml_test!(rt_12_inline_ref, "12_inline_ref.dbml");
dbml_test!(rt_13_notes, "13_notes.dbml");
dbml_test!(rt_14_text_types, "14_text_types.dbml");
dbml_test!(rt_15_numeric_types, "15_numeric_types.dbml");
dbml_test!(rt_16_blog, "16_blog.dbml");
dbml_test!(rt_17_ecommerce, "17_ecommerce.dbml");
dbml_test!(rt_18_auth, "18_auth.dbml");
dbml_test!(rt_19_self_reference, "19_self_reference.dbml");
dbml_test!(rt_20_project_and_schema, "20_project_and_schema.dbml");

// ─── Comment / Note round-trip tests ──────────────────────────────────────────
// These specifically verify DBML → SQL (PG) → DBML preserves notes, which
// previously failed because the PG emitter did not emit COMMENT ON statements.

fn cross_format_checked(fixture: &str) -> (core_wasm::Schema, core_wasm::Schema) {
    let dbml = read_fixture(fixture);
    let s1 = parsers::dispatch(&dbml, "dbml").expect("dbml parse");
    let sql = emitters::dispatch(&s1, "postgres").expect("sql emit");
    let via = parsers::dispatch(&sql, "postgres").expect("sql parse");
    let dbml2 = emitters::dispatch(&via, "dbml").expect("dbml2 emit");
    let s2 = parsers::dispatch(&dbml2, "dbml").expect("dbml2 parse");
    (s1, s2)
}

#[test]
fn column_note_survives_sql_roundtrip() {
    // DBML [note:] → COMMENT ON COLUMN → parsed back → [note:] in DBML output.
    let dbml = "Table t {\n  id int [pk]\n  balance decimal(10,2) [note: 'in minor units']\n}";
    let s1 = parsers::dispatch(dbml, "dbml").expect("parse");
    let sql = emitters::dispatch(&s1, "postgres").expect("emit sql");
    assert!(
        sql.contains("COMMENT ON COLUMN"),
        "PG emitter must emit COMMENT ON COLUMN\nSQL:\n{sql}"
    );
    let via = parsers::dispatch(&sql, "postgres").expect("reparse");
    let col = via.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "balance")
        .unwrap();
    assert_eq!(
        col.comment.as_deref(),
        Some("in minor units"),
        "Column note lost after SQL round-trip"
    );
    let dbml2 = emitters::dispatch(&via, "dbml").expect("emit dbml2");
    assert!(
        dbml2.contains("in minor units"),
        "Column note must appear in re-emitted DBML:\n{dbml2}"
    );
}

#[test]
fn table_note_survives_sql_roundtrip() {
    // DBML table-level Note: → COMMENT ON TABLE → parsed back → Note: in DBML.
    let dbml = "Table accounts {\n  id int [pk]\n  Note: 'Customer accounts'\n}";
    let s1 = parsers::dispatch(dbml, "dbml").expect("parse");
    let sql = emitters::dispatch(&s1, "postgres").expect("emit sql");
    assert!(
        sql.contains("COMMENT ON TABLE"),
        "PG emitter must emit COMMENT ON TABLE\nSQL:\n{sql}"
    );
    let via = parsers::dispatch(&sql, "postgres").expect("reparse");
    assert_eq!(
        via.tables[0].comment.as_deref(),
        Some("Customer accounts"),
        "Table note lost after SQL round-trip"
    );
    let dbml2 = emitters::dispatch(&via, "dbml").expect("emit dbml2");
    assert!(
        dbml2.contains("Customer accounts"),
        "Table Note must appear in re-emitted DBML:\n{dbml2}"
    );
}

#[test]
fn fixture_notes_cross_format_preserves_comments() {
    // Full cross-format test on the 13_notes fixture.
    let (s1, s2) = cross_format_checked("13_notes.dbml");
    assert_semantic_eq("13_notes.dbml (cross)", &s1, &s2);

    let t1 = &s1.tables[0];
    let t2 = &s2.tables[0];

    assert_eq!(
        t1.comment, t2.comment,
        "Table note must survive DBML → SQL → DBML"
    );
    for c1 in &t1.columns {
        if let Some(note) = &c1.comment {
            let c2 = t2.columns.iter().find(|c| c.name == c1.name).unwrap();
            assert_eq!(
                c2.comment.as_deref(),
                Some(note.as_str()),
                "Column '{}' note must survive DBML → SQL → DBML",
                c1.name
            );
        }
    }
}
