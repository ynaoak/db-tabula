//! Round-trip integration tests for Tabula DSL fixtures.
//! Each fixture is: parse → emit Tabula → re-parse (semantic equality), plus a
//! cross-format pass Tabula → SQL (PostgreSQL) → Tabula.
use core_wasm::emitters;
use core_wasm::parsers;
use std::path::PathBuf;

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/fixtures/tabula")
}

fn read_fixture(fixture: &str) -> String {
    let path = fixture_dir().join(fixture);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", path.display()))
}

fn roundtrip(fixture: &str) -> (core_wasm::Schema, core_wasm::Schema) {
    let src = read_fixture(fixture);
    let s1 = parsers::dispatch(&src, "tabula")
        .unwrap_or_else(|e| panic!("Parse 1 failed for {fixture}: {e}"));
    let emitted = emitters::dispatch(&s1, "tabula")
        .unwrap_or_else(|e| panic!("Emit failed for {fixture}: {e}"));
    let s2 = parsers::dispatch(&emitted, "tabula")
        .unwrap_or_else(|e| panic!("Re-parse failed for {fixture}:\n{emitted}\n--- error: {e}"));
    (s1, s2)
}

fn cross_format(fixture: &str) -> (core_wasm::Schema, core_wasm::Schema) {
    let src = read_fixture(fixture);
    let s1 = parsers::dispatch(&src, "tabula").expect("tabula parse");
    let sql = emitters::dispatch(&s1, "postgres").expect("sql emit");
    let via = parsers::dispatch(&sql, "postgres")
        .unwrap_or_else(|e| panic!("SQL re-parse failed for {fixture}:\n{sql}\n--- error: {e}"));
    let tbl2 = emitters::dispatch(&via, "tabula").expect("tabula re-emit");
    let s2 = parsers::dispatch(&tbl2, "tabula").expect("final tabula parse");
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
            .unwrap_or_else(|| panic!("{fixture}: table {} missing", t1.name));
        assert_eq!(
            t1.columns.len(),
            t2.columns.len(),
            "{fixture}: column count in {}",
            t1.name
        );
        for (c1, c2) in t1.columns.iter().zip(t2.columns.iter()) {
            assert_eq!(c1.name, c2.name, "{fixture}: column name in {}", t1.name);
            assert_eq!(
                c1.nullable, c2.nullable,
                "{fixture}: nullability of {}.{}",
                t1.name, c1.name
            );
        }
        assert_eq!(
            t1.primary_key.as_ref().map(|p| &p.columns),
            t2.primary_key.as_ref().map(|p| &p.columns),
            "{fixture}: PK in {}",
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

macro_rules! tbl_test {
    ($name:ident, $file:literal) => {
        #[test]
        fn $name() {
            let (s1, s2) = roundtrip($file);
            assert_semantic_eq($file, &s1, &s2);
            let (c1, c2) = cross_format($file);
            assert_semantic_eq(concat!($file, " (cross-format)"), &c1, &c2);
        }
    };
}

tbl_test!(rt_01_simple_types, "01_simple_types.tbl");
tbl_test!(rt_02_increment_pk, "02_increment_pk.tbl");
tbl_test!(rt_03_uuid_pk, "03_uuid_pk.tbl");
tbl_test!(rt_04_inline_fk, "04_inline_fk.tbl");
tbl_test!(rt_05_fk_actions, "05_fk_actions.tbl");
tbl_test!(rt_06_enum, "06_enum.tbl");
tbl_test!(rt_07_unique_indexes, "07_unique_indexes.tbl");
tbl_test!(rt_08_composite_pk, "08_composite_pk.tbl");
tbl_test!(rt_09_json_columns, "09_json_columns.tbl");
tbl_test!(rt_10_timestamps, "10_timestamps.tbl");
tbl_test!(rt_11_default_values, "11_default_values.tbl");
tbl_test!(rt_12_self_reference, "12_self_reference.tbl");
tbl_test!(rt_13_notes, "13_notes.tbl");
tbl_test!(rt_14_text_types, "14_text_types.tbl");
tbl_test!(rt_15_numeric_types, "15_numeric_types.tbl");
tbl_test!(rt_16_blog, "16_blog.tbl");
tbl_test!(rt_17_ecommerce, "17_ecommerce.tbl");
tbl_test!(rt_18_auth, "18_auth.tbl");
tbl_test!(rt_19_checks_indexes, "19_checks_indexes.tbl");
tbl_test!(rt_20_schema_namespace, "20_schema_namespace.tbl");
