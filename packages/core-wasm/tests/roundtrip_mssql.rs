use core_wasm::emitters::sql_mssql as emit_mssql;
use core_wasm::ir::{CanonicalType, Schema};
/// SQL Server round-trip tests: parse → emit → parse, check semantic equality.
use core_wasm::parsers::sql_mssql;

fn roundtrip(sql: &str) -> Schema {
    let schema = sql_mssql::parse(sql).expect("first parse failed");
    let (emitted, _warnings) = emit_mssql::emit(&schema);
    sql_mssql::parse(&emitted).expect("second parse failed")
}

macro_rules! rt_test {
    ($name:ident, $file:expr, $check:expr) => {
        #[test]
        fn $name() {
            let sql = include_str!(concat!("../../../tests/fixtures/mssql/", $file));
            let schema = roundtrip(sql);
            let check: fn(&Schema) = $check;
            check(&schema);
        }
    };
}

rt_test!(mssql_01_identity_pk, "01_identity_pk.sql", |s| {
    let id_col = &s.tables[0].columns[0];
    assert!(id_col.is_auto_increment);
    assert!(s.tables[0].primary_key.is_some());
});

rt_test!(mssql_02_nvarchar_types, "02_nvarchar_types.sql", |s| {
    let title = &s.tables[0].columns[1];
    assert!(matches!(title.canonical_type, CanonicalType::Text { .. }));
});

rt_test!(mssql_03_numeric_types, "03_numeric_types.sql", |s| {
    let amount = &s.tables[0].columns[1];
    assert!(matches!(
        amount.canonical_type,
        CanonicalType::Decimal { .. }
    ));
});

rt_test!(mssql_04_datetime_types, "04_datetime_types.sql", |s| {
    assert_eq!(s.tables[0].columns.len(), 5);
    let event_date = s.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "event_date")
        .expect("no event_date");
    assert!(matches!(event_date.canonical_type, CanonicalType::Date));
});

rt_test!(
    mssql_05_bit_uniqueidentifier,
    "05_bit_uniqueidentifier.sql",
    |s| {
        let id_col = &s.tables[0].columns[0];
        assert!(matches!(id_col.canonical_type, CanonicalType::Uuid));
        let is_enabled = s.tables[0]
            .columns
            .iter()
            .find(|c| c.name == "is_enabled")
            .expect("no is_enabled");
        assert!(matches!(is_enabled.canonical_type, CanonicalType::Bool));
    }
);

rt_test!(mssql_06_foreign_key, "06_foreign_key.sql", |s| {
    assert_eq!(s.tables.len(), 2);
    let employees = s
        .tables
        .iter()
        .find(|t| t.name == "employees")
        .expect("no employees");
    assert_eq!(employees.foreign_keys.len(), 1);
});

rt_test!(
    mssql_07_unique_constraints,
    "07_unique_constraints.sql",
    |s| {
        let unique_count = s.tables[0].indexes.iter().filter(|i| i.unique).count();
        assert!(unique_count >= 2);
    }
);

rt_test!(
    mssql_08_check_constraints,
    "08_check_constraints.sql",
    |s| {
        assert_eq!(s.tables[0].checks.len(), 2);
    }
);

rt_test!(mssql_09_varbinary, "09_varbinary.sql", |s| {
    let data = s.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "data")
        .expect("no data");
    assert!(matches!(data.canonical_type, CanonicalType::Binary { .. }));
});

rt_test!(mssql_10_composite_pk, "10_composite_pk.sql", |s| {
    let pk = s.tables[0].primary_key.as_ref().expect("no PK");
    assert_eq!(pk.columns.len(), 2);
});

rt_test!(mssql_11_nullable_columns, "11_nullable_columns.sql", |s| {
    let bio = s.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "bio")
        .expect("no bio");
    assert!(bio.nullable);
});

rt_test!(mssql_12_bigint_identity, "12_bigint_identity.sql", |s| {
    let id_col = &s.tables[0].columns[0];
    assert!(id_col.is_auto_increment);
    assert!(matches!(
        id_col.canonical_type,
        CanonicalType::Int {
            size: core_wasm::ir::IntSize::Big,
            ..
        }
    ));
});

rt_test!(mssql_13_multi_table, "13_multi_table.sql", |s| {
    assert_eq!(s.tables.len(), 2);
    let articles = s
        .tables
        .iter()
        .find(|t| t.name == "articles")
        .expect("no articles");
    assert_eq!(articles.foreign_keys.len(), 1);
});

rt_test!(mssql_14_standalone_index, "14_standalone_index.sql", |s| {
    let logs = &s.tables[0];
    assert!(logs.indexes.len() >= 2);
});

rt_test!(mssql_15_schema_qualified, "15_schema_qualified.sql", |s| {
    assert_eq!(s.tables[0].name, "inventory");
});

rt_test!(mssql_17_smallint_tinyint, "17_smallint_tinyint.sql", |s| {
    let level = s.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "level")
        .expect("no level");
    assert!(matches!(
        level.canonical_type,
        CanonicalType::Int {
            size: core_wasm::ir::IntSize::Small,
            ..
        }
    ));
});

rt_test!(mssql_19_default_values, "19_default_values.sql", |s| {
    let status = s.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "status")
        .expect("no status");
    assert!(status.default.is_some());
});

rt_test!(mssql_20_many_fk, "20_many_fk.sql", |s| {
    let orders = &s.tables[0];
    assert_eq!(orders.foreign_keys.len(), 3);
});
