use core_wasm::emitters::sql_sqlite as emit_sqlite;
use core_wasm::ir::{CanonicalType, Schema};
/// SQLite round-trip tests: parse → emit → parse, check semantic equality.
use core_wasm::parsers::sql_sqlite;

fn roundtrip(sql: &str) -> Schema {
    let schema = sql_sqlite::parse(sql).expect("first parse failed");
    let (emitted, _warnings) = emit_sqlite::emit(&schema);
    sql_sqlite::parse(&emitted).expect("second parse failed")
}

macro_rules! rt_test {
    ($name:ident, $file:expr, $check:expr) => {
        #[test]
        fn $name() {
            let sql = include_str!(concat!("../../../tests/fixtures/sqlite/", $file));
            let schema = roundtrip(sql);
            let check: fn(&Schema) = $check;
            check(&schema);
        }
    };
}

rt_test!(sqlite_01_integer_pk, "01_integer_pk.sql", |s| {
    let id_col = &s.tables[0].columns[0];
    assert!(id_col.is_auto_increment);
    assert!(matches!(id_col.canonical_type, CanonicalType::Int { .. }));
});

rt_test!(sqlite_02_text_affinity, "02_text_affinity.sql", |s| {
    let title = &s.tables[0].columns[1];
    assert!(matches!(title.canonical_type, CanonicalType::Text { .. }));
});

rt_test!(sqlite_03_real_numeric, "03_real_numeric.sql", |s| {
    assert_eq!(s.tables[0].columns.len(), 4);
});

rt_test!(sqlite_04_blob_storage, "04_blob_storage.sql", |s| {
    let content = s.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "content")
        .expect("no content");
    assert!(matches!(
        content.canonical_type,
        CanonicalType::Binary { .. }
    ));
});

rt_test!(sqlite_05_without_rowid, "05_without_rowid.sql", |s| {
    let pk = s.tables[0].primary_key.as_ref().expect("no PK");
    assert_eq!(pk.columns[0], "key");
});

rt_test!(sqlite_06_foreign_keys, "06_foreign_keys.sql", |s| {
    let items = s
        .tables
        .iter()
        .find(|t| t.name == "items")
        .expect("no items");
    assert_eq!(items.foreign_keys.len(), 1);
});

rt_test!(
    sqlite_07_check_constraints,
    "07_check_constraints.sql",
    |s| {
        assert_eq!(s.tables[0].checks.len(), 2);
    }
);

rt_test!(sqlite_08_default_values, "08_default_values.sql", |s| {
    let id_col = &s.tables[0].columns[0];
    // TEXT type for session id
    assert!(matches!(id_col.canonical_type, CanonicalType::Text { .. }));
});

rt_test!(sqlite_09_indexes, "09_indexes.sql", |s| {
    let events = &s.tables[0];
    assert!(events.indexes.len() >= 2);
});

rt_test!(sqlite_10_composite_pk, "10_composite_pk.sql", |s| {
    let pk = s.tables[0].primary_key.as_ref().expect("no PK");
    assert_eq!(pk.columns.len(), 2);
});

rt_test!(sqlite_11_nullable_columns, "11_nullable_columns.sql", |s| {
    let email = s.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "email")
        .expect("no email");
    assert!(email.nullable);
});

rt_test!(sqlite_12_varchar_compat, "12_varchar_compat.sql", |s| {
    // VARCHAR maps to Text in SQLite
    let code = s.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "code")
        .expect("no code");
    assert!(matches!(code.canonical_type, CanonicalType::Text { .. }));
});

rt_test!(
    sqlite_13_unique_constraints,
    "13_unique_constraints.sql",
    |s| {
        let unique_count = s.tables[0].indexes.iter().filter(|i| i.unique).count();
        assert!(unique_count >= 2);
    }
);

rt_test!(
    sqlite_14_generated_columns,
    "14_generated_columns.sql",
    |s| {
        let total = s.tables[0]
            .columns
            .iter()
            .find(|c| c.name == "total")
            .expect("no total");
        assert!(total.generated.is_some());
    }
);

rt_test!(
    sqlite_15_self_referential_fk,
    "15_self_referential_fk.sql",
    |s| {
        let emp = &s.tables[0];
        assert_eq!(emp.foreign_keys.len(), 1);
        assert_eq!(emp.foreign_keys[0].ref_table, "employees");
    }
);

rt_test!(
    sqlite_16_multi_table_schema,
    "16_multi_table_schema.sql",
    |s| {
        assert_eq!(s.tables.len(), 3);
    }
);

rt_test!(sqlite_17_date_time_text, "17_date_time_text.sql", |s| {
    assert_eq!(s.tables[0].columns.len(), 6);
});

rt_test!(sqlite_18_many_columns, "18_many_columns.sql", |s| {
    assert_eq!(s.tables[0].columns.len(), 8);
});

rt_test!(
    sqlite_19_multicolumn_index,
    "19_multicolumn_index.sql",
    |s| {
        let orders = &s.tables[0];
        assert!(orders.indexes.len() >= 2);
    }
);

rt_test!(sqlite_20_partial_index, "20_partial_index.sql", |s| {
    let tasks = &s.tables[0];
    let partial = tasks.indexes.iter().find(|i| i.partial_predicate.is_some());
    assert!(partial.is_some());
});

// ─── Fixtures 21-30 ────────────────────────────────────────────────────────

rt_test!(
    sqlite_21_named_constraints,
    "21_named_constraints.sql",
    |s| {
        let t = &s.tables[0];
        let named_unique = t
            .indexes
            .iter()
            .filter(|i| i.unique && i.name.is_some())
            .count();
        assert!(named_unique >= 2);
        let named_check = t.checks.iter().filter(|c| c.name.is_some()).count();
        assert!(named_check >= 1);
    }
);

rt_test!(sqlite_22_multi_fk_table, "22_multi_fk_table.sql", |s| {
    let order_items = s
        .tables
        .iter()
        .find(|t| t.name == "order_items")
        .expect("no order_items");
    assert_eq!(order_items.foreign_keys.len(), 3);
});

rt_test!(
    sqlite_23_integer_affinity_variants,
    "23_integer_affinity_variants.sql",
    |s| {
        // All integer-affinity columns map to CanonicalType::Int
        let non_int = s.tables[0]
            .columns
            .iter()
            .skip(1)
            .filter(|c| !matches!(c.canonical_type, CanonicalType::Int { .. }))
            .count();
        assert_eq!(non_int, 0, "all affinity variants should map to Int");
    }
);

rt_test!(
    sqlite_24_stored_generated_column,
    "24_stored_generated_column.sql",
    |s| {
        let stored = s.tables[0]
            .columns
            .iter()
            .filter(|c| c.generated.as_ref().is_some_and(|g| g.stored))
            .count();
        assert_eq!(stored, 2);
    }
);

rt_test!(sqlite_25_unique_index, "25_unique_index.sql", |s| {
    let unique_count = s.tables[0].indexes.iter().filter(|i| i.unique).count();
    assert!(unique_count >= 2);
    let non_unique = s.tables[0].indexes.iter().filter(|i| !i.unique).count();
    assert!(non_unique >= 1);
});

rt_test!(sqlite_26_fk_on_update, "26_fk_on_update.sql", |s| {
    use core_wasm::ir::ReferentialAction;
    let staff = s
        .tables
        .iter()
        .find(|t| t.name == "staff")
        .expect("no staff");
    assert_eq!(staff.foreign_keys.len(), 2);
    let dept_fk = staff
        .foreign_keys
        .iter()
        .find(|fk| fk.ref_table == "departments")
        .expect("no dept fk");
    assert!(matches!(
        dept_fk.on_update,
        Some(ReferentialAction::Cascade)
    ));
});

rt_test!(sqlite_27_ecommerce_schema, "27_ecommerce_schema.sql", |s| {
    assert_eq!(s.tables.len(), 5);
    let order_lines = s
        .tables
        .iter()
        .find(|t| t.name == "order_lines")
        .expect("no order_lines");
    assert_eq!(order_lines.foreign_keys.len(), 2);
    let pk = order_lines.primary_key.as_ref().expect("no pk");
    assert_eq!(pk.columns.len(), 2);
});

rt_test!(sqlite_28_boolean_integer, "28_boolean_integer.sql", |s| {
    assert_eq!(s.tables[0].checks.len(), 3);
    let enabled = s.tables[0]
        .columns
        .iter()
        .find(|c| c.name == "enabled")
        .expect("no enabled");
    assert!(matches!(enabled.canonical_type, CanonicalType::Int { .. }));
});

rt_test!(
    sqlite_29_named_composite_pk,
    "29_named_composite_pk.sql",
    |s| {
        let pk = s.tables[0].primary_key.as_ref().expect("no pk");
        assert_eq!(pk.columns.len(), 2);
        assert!(pk.name.is_some(), "pk should have a name");
        assert_eq!(s.tables[0].checks.len(), 1);
    }
);

rt_test!(sqlite_30_audit_log, "30_audit_log.sql", |s| {
    assert_eq!(s.tables.len(), 3);
    let audit = s
        .tables
        .iter()
        .find(|t| t.name == "audit_log")
        .expect("no audit_log");
    assert_eq!(audit.foreign_keys.len(), 2);
    assert_eq!(audit.checks.len(), 1);
    assert!(audit.indexes.len() >= 3);
});
