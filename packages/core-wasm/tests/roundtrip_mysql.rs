use core_wasm::emitters::sql_mysql as emit_mysql;
use core_wasm::ir::{CanonicalType, Schema};
/// MySQL round-trip tests: parse → emit → parse, check semantic equality.
use core_wasm::parsers::sql_mysql;

fn roundtrip(sql: &str) -> Schema {
    let schema = sql_mysql::parse(sql).expect("first parse failed");
    let (emitted, _warnings) = emit_mysql::emit(&schema);
    sql_mysql::parse(&emitted).expect("second parse failed")
}

macro_rules! rt_test {
    ($name:ident, $file:expr, $check:expr) => {
        #[test]
        fn $name() {
            let sql = include_str!(concat!("../../../tests/fixtures/mysql/", $file));
            let schema = roundtrip(sql);
            let check: fn(&Schema) = $check;
            check(&schema);
        }
    };
}

rt_test!(mysql_01_simple_integers, "01_simple_integers.sql", |s| {
    assert_eq!(s.tables.len(), 1);
    assert_eq!(s.tables[0].columns.len(), 6);
    // TINYINT(1) → Bool
    assert!(matches!(
        s.tables[0].columns[0].canonical_type,
        CanonicalType::Bool
    ));
});

rt_test!(mysql_02_auto_increment, "02_auto_increment.sql", |s| {
    let col = &s.tables[0].columns[0];
    assert!(col.is_auto_increment);
    assert!(!col.nullable);
});

rt_test!(mysql_03_varchar_text, "03_varchar_text.sql", |s| {
    assert_eq!(s.tables[0].columns.len(), 6);
});

rt_test!(mysql_04_float_decimal, "04_float_decimal.sql", |s| {
    assert_eq!(s.tables[0].columns.len(), 4);
    let price = &s.tables[0].columns[1];
    assert!(matches!(
        price.canonical_type,
        CanonicalType::Decimal { .. }
    ));
});

rt_test!(mysql_05_datetime, "05_datetime.sql", |s| {
    assert_eq!(s.tables[0].columns.len(), 5);
    assert!(matches!(
        s.tables[0].columns[3].canonical_type,
        CanonicalType::Date
    ));
});

rt_test!(
    mysql_06_foreign_key_cascade,
    "06_foreign_key_cascade.sql",
    |s| {
        assert_eq!(s.tables.len(), 2);
        let articles = &s.tables[1];
        assert_eq!(articles.foreign_keys.len(), 1);
        assert_eq!(articles.foreign_keys[0].ref_table, "categories");
    }
);

rt_test!(mysql_07_unique_index, "07_unique_index.sql", |s| {
    let t = &s.tables[0];
    let unique_count = t.indexes.iter().filter(|i| i.unique).count()
        + t.primary_key.as_ref().map(|_| 0).unwrap_or(0);
    assert!(unique_count >= 2);
});

rt_test!(mysql_08_composite_pk, "08_composite_pk.sql", |s| {
    let pk = s.tables[0].primary_key.as_ref().expect("no PK");
    assert_eq!(pk.columns.len(), 2);
});

rt_test!(mysql_09_boolean_json, "09_boolean_json.sql", |s| {
    let cols = &s.tables[0].columns;
    assert!(matches!(cols[1].canonical_type, CanonicalType::Bool));
});

rt_test!(mysql_10_binary_blob, "10_binary_blob.sql", |s| {
    assert_eq!(s.tables[0].columns.len(), 5);
});

rt_test!(mysql_11_char_types, "11_char_types.sql", |s| {
    assert_eq!(s.tables[0].columns.len(), 4);
});

rt_test!(
    mysql_12_unsigned_integers,
    "12_unsigned_integers.sql",
    |s| {
        let id_col = &s.tables[0].columns[0];
        if let CanonicalType::Int { signed, .. } = &id_col.canonical_type {
            assert!(!signed); // UNSIGNED
        } else {
            panic!("expected Int type");
        }
    }
);

rt_test!(mysql_13_check_constraint, "13_check_constraint.sql", |s| {
    assert_eq!(s.tables[0].checks.len(), 2);
});

rt_test!(mysql_14_generated_column, "14_generated_column.sql", |s| {
    let area_col = s.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "area")
        .expect("no area col");
    assert!(area_col.generated.is_some());
    assert!(area_col.generated.as_ref().unwrap().stored);
});

rt_test!(mysql_15_table_comment, "15_table_comment.sql", |s| {
    assert_eq!(s.tables[0].name, "audit_log");
});

rt_test!(mysql_16_multi_fk, "16_multi_fk.sql", |s| {
    let join_table = s
        .tables
        .iter()
        .find(|t| t.name == "post_tags")
        .expect("no post_tags");
    assert_eq!(join_table.foreign_keys.len(), 2);
});

rt_test!(mysql_17_inline_enum, "17_inline_enum.sql", |s| {
    let cols = &s.tables[0].columns;
    // ENUM maps to Custom
    assert!(matches!(
        cols[1].canonical_type,
        CanonicalType::Custom { .. }
    ));
});

rt_test!(
    mysql_18_nullable_defaults,
    "18_nullable_defaults.sql",
    |s| {
        let bio = s.tables[0]
            .columns
            .iter()
            .find(|c| c.name == "bio")
            .expect("no bio");
        assert!(bio.nullable);
    }
);

rt_test!(
    mysql_19_stand_alone_index,
    "19_stand_alone_index.sql",
    |s| {
        let logs = &s.tables[0];
        assert!(logs.indexes.iter().any(|i| !i.unique));
    }
);

rt_test!(mysql_20_schema_qualified, "20_schema_qualified.sql", |s| {
    assert_eq!(s.tables[0].name, "inventory");
});
