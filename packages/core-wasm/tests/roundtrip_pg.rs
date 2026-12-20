/// Round-trip integration tests for PostgreSQL fixtures.
/// Each fixture is: parse → emit → re-parse, then semantic equality is checked.
use core_wasm::emitters;
use core_wasm::parsers;
use std::path::PathBuf;

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/fixtures/postgres")
}

fn roundtrip(fixture: &str) -> (core_wasm::Schema, core_wasm::Schema) {
    let path = fixture_dir().join(fixture);
    let sql = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", path.display()));

    let schema1 = parsers::dispatch(&sql, "postgres")
        .unwrap_or_else(|e| panic!("Parse 1 failed for {fixture}: {e}"));
    let emitted = emitters::dispatch(&schema1, "postgres")
        .unwrap_or_else(|e| panic!("Emit failed for {fixture}: {e}"));
    let schema2 = parsers::dispatch(&emitted, "postgres")
        .unwrap_or_else(|e| panic!("Re-parse failed for {fixture}: {e}"));
    (schema1, schema2)
}

/// Semantic equality: table names + column counts + PK presence.
fn assert_semantic_eq(fixture: &str, s1: &core_wasm::Schema, s2: &core_wasm::Schema) {
    assert_eq!(
        s1.tables.len(),
        s2.tables.len(),
        "{fixture}: table count mismatch"
    );
    for (t1, t2) in s1.tables.iter().zip(s2.tables.iter()) {
        assert_eq!(t1.name, t2.name, "{fixture}: table name mismatch");
        assert_eq!(
            t1.columns.len(),
            t2.columns.len(),
            "{fixture}: column count mismatch in {}",
            t1.name
        );
        assert_eq!(
            t1.primary_key.is_some(),
            t2.primary_key.is_some(),
            "{fixture}: PK presence mismatch in {}",
            t1.name
        );
        if let (Some(pk1), Some(pk2)) = (&t1.primary_key, &t2.primary_key) {
            assert_eq!(
                pk1.columns, pk2.columns,
                "{fixture}: PK columns mismatch in {}",
                t1.name
            );
        }
        assert_eq!(
            t1.foreign_keys.len(),
            t2.foreign_keys.len(),
            "{fixture}: FK count mismatch in {}",
            t1.name
        );
    }
    assert_eq!(
        s1.enums.len(),
        s2.enums.len(),
        "{fixture}: enum count mismatch"
    );
}

macro_rules! roundtrip_test {
    ($name:ident, $file:literal) => {
        #[test]
        fn $name() {
            let (s1, s2) = roundtrip($file);
            assert_semantic_eq($file, &s1, &s2);
        }
    };
}

roundtrip_test!(rt_01_simple_types, "01_simple_types.sql");
roundtrip_test!(rt_02_serial_pk, "02_serial_pk.sql");
roundtrip_test!(rt_03_uuid_pk, "03_uuid_pk.sql");
roundtrip_test!(rt_04_foreign_keys, "04_foreign_keys.sql");
roundtrip_test!(rt_05_indexes, "05_indexes.sql");
roundtrip_test!(rt_06_enum_types, "06_enum_types.sql");
roundtrip_test!(rt_07_timestamps, "07_timestamps.sql");
roundtrip_test!(rt_08_json_columns, "08_json_columns.sql");
roundtrip_test!(rt_09_arrays, "09_arrays.sql");
roundtrip_test!(rt_10_composite_pk, "10_composite_pk.sql");
roundtrip_test!(rt_11_check_constraints, "11_check_constraints.sql");
roundtrip_test!(rt_12_unique_constraints, "12_unique_constraints.sql");
roundtrip_test!(rt_13_default_values, "13_default_values.sql");
roundtrip_test!(rt_14_text_types, "14_text_types.sql");
roundtrip_test!(rt_15_numeric_types, "15_numeric_types.sql");
roundtrip_test!(rt_16_ecommerce, "16_ecommerce.sql");
roundtrip_test!(rt_17_blog, "17_blog.sql");
roundtrip_test!(rt_18_auth, "18_auth.sql");
roundtrip_test!(rt_19_named_constraints, "19_named_constraints.sql");
roundtrip_test!(rt_20_multi_schema, "20_multi_schema.sql");
