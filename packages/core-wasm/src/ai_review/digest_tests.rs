use super::digest::*;
use super::testkit::*;
use crate::ir::{CanonicalType as C, EnumType, FloatPrecision, IntSize, PrimaryKey, Reference};

fn fixture() -> crate::ir::Schema {
    let mut users = with_id(
        "users",
        vec![
            nn("email", text(Some(255))),
            nn("org_id", int()),
            nn(
                "created_at",
                C::DateTime {
                    with_tz: true,
                    precision: 6,
                },
            ),
        ],
    );
    users.comment = Some("user accounts".into());
    users.indexes = vec![
        index(&["email"], true),
        index(&["org_id", "created_at"], false),
        index(&["org_id", "email"], true),
    ];
    users.foreign_keys = vec![fk("org_id", "orgs", "id", true)];
    let orgs = with_id("orgs", vec![nn("name", text(None))]);
    let mut s = schema(vec![users, orgs]);
    s.enums = vec![EnumType {
        name: "status".into(),
        schema: None,
        values: vec!["active".into(), "inactive".into()],
    }];
    s
}

#[test]
fn renders_fixture_exactly() {
    let lint = [finding("foreign-key-index", Some("users"), Some("org_id"))];
    let text = render(&build_digest(&fixture(), &lint, None));
    let expected = "\
T users \"user accounts\"
  id int PK AI
  email text(255) NN UQ
  org_id int NN >orgs.id
  created_at tstz NN
  IDX(org_id,created_at)
  UQ(org_id,email)
T orgs
  id int PK AI
  name text NN
E status: active|inactive
L foreign-key-index users.org_id";
    assert_eq!(text, expected);
}

#[test]
fn labels_every_canonical_type() {
    let cases: Vec<(C, &str)> = vec![
        (
            C::Int {
                size: IntSize::Small,
                signed: true,
            },
            "smallint",
        ),
        (
            C::Int {
                size: IntSize::Regular,
                signed: true,
            },
            "int",
        ),
        (
            C::Int {
                size: IntSize::Big,
                signed: true,
            },
            "bigint",
        ),
        (
            C::Int {
                size: IntSize::Small,
                signed: false,
            },
            "usmallint",
        ),
        (
            C::Int {
                size: IntSize::Regular,
                signed: false,
            },
            "uint",
        ),
        (
            C::Int {
                size: IntSize::Big,
                signed: false,
            },
            "ubigint",
        ),
        (
            C::Float {
                precision: FloatPrecision::Single,
            },
            "float",
        ),
        (
            C::Float {
                precision: FloatPrecision::Double,
            },
            "double",
        ),
        (
            C::Decimal {
                precision: 10,
                scale: 2,
            },
            "dec(10,2)",
        ),
        (C::Text { max: None }, "text"),
        (C::Text { max: Some(40) }, "text(40)"),
        (C::Bool, "bool"),
        (
            C::DateTime {
                with_tz: false,
                precision: 0,
            },
            "ts",
        ),
        (
            C::DateTime {
                with_tz: true,
                precision: 6,
            },
            "tstz",
        ),
        (C::Date, "date"),
        (
            C::Time {
                with_tz: false,
                precision: 0,
            },
            "time",
        ),
        (
            C::Time {
                with_tz: true,
                precision: 0,
            },
            "timetz",
        ),
        (C::Json, "json"),
        (C::Uuid, "uuid"),
        (C::Binary { max: None }, "bin"),
        (C::Binary { max: Some(16) }, "bin(16)"),
        (
            C::Enum {
                name: "status".into(),
            },
            "enum:status",
        ),
        (
            C::Array {
                element: Box::new(C::Uuid),
            },
            "array<uuid>",
        ),
        (
            C::Array {
                element: Box::new(C::Array {
                    element: Box::new(C::Bool),
                }),
            },
            "array<array<bool>>",
        ),
    ];
    for (ty, want) in cases {
        assert_eq!(type_label(&ty, "ignored"), want);
    }
    let custom = C::Custom {
        raw: "raw_t".into(),
    };
    assert_eq!(
        type_label(&custom, "double precision"),
        "custom:double_precision"
    );
    assert_eq!(type_label(&custom, ""), "custom:raw_t");
}

#[test]
fn composite_keys_and_defaults() {
    let mut t = table(
        "m",
        vec![nn("a", int()), nn("b", int()), nn("c", text(None))],
    );
    t.primary_key = Some(PrimaryKey {
        columns: vec!["a".into(), "b".into()],
        name: None,
    });
    t.columns[2].default = Some("'a very long default value here'".into());
    t.indexes = vec![index(&["c"], false), index(&["a", "c"], true)];
    let text = render(&build_digest(&schema(vec![t]), &[], None));
    let expected = "\
T m
  a int
  b int
  c text NN DEF='a very long defaul…
  PK(a,b)
  IDX(c)
  UQ(a,c)";
    assert_eq!(text, expected);
}

#[test]
fn soft_references_are_marked() {
    let mut a = with_id("a", vec![col("b_id", int()), col("c_id", int())]);
    a.foreign_keys = vec![fk("b_id", "b", "id", false)];
    let b = with_id("b", vec![]);
    let c = with_id("c", vec![]);
    let mut s = schema(vec![a, b, c]);
    s.references = vec![Reference {
        from_table: "a".into(),
        from_schema: None,
        from_columns: vec!["c_id".into()],
        to_table: "c".into(),
        to_schema: None,
        to_columns: vec!["id".into()],
        on_delete: None,
        on_update: None,
    }];
    let text = render(&build_digest(&s, &[], None));
    assert!(text.contains("  b_id int ~>b.id"), "{text}");
    assert!(text.contains("  c_id int ~>c.id"), "{text}");
}

#[test]
fn truncates_enums_comments_and_issue_list() {
    let mut s = schema(vec![]);
    s.enums = vec![EnumType {
        name: "e".into(),
        schema: None,
        values: (1..=10).map(|i| format!("v{i}")).collect(),
    }];
    let mut t = table("t", vec![]);
    t.comment = Some("x".repeat(100));
    s.tables.push(t);
    let lint: Vec<_> = (0..40)
        .map(|i| finding("r", Some("t"), Some(&format!("c{i}"))))
        .collect();
    let d = build_digest(&s, &lint, None);
    assert_eq!(d.known_issues.len(), KNOWN_ISSUES_MAX);
    let text = render(&d);
    assert!(text.contains("E e: v1|v2|v3|v4|v5|v6|v7|v8|…"), "{text}");
    let first = text.lines().next().unwrap_or_default();
    assert_eq!(
        first.chars().count(),
        "T t \"\"".chars().count() + COMMENT_MAX
    );
}

#[test]
fn estimates_tokens_ascii_vs_non_ascii() {
    assert_eq!(estimate_tokens(""), 0);
    assert_eq!(estimate_tokens("abcdefg"), 2); // 7 / 3.5
    assert_eq!(estimate_tokens("abcdefgh"), 3); // rounds up
    assert_eq!(estimate_tokens("日本語"), 3); // 1 per char
    assert_eq!(estimate_tokens("abcdefg日本"), 4);
}

#[test]
fn digest_serialises_with_spec_keys() {
    let v = serde_json::to_value(build_digest(&fixture(), &[], None)).expect("serialise");
    assert_eq!(v["tables"][0]["columns"][2]["ref"], "orgs.id");
    assert_eq!(v["tables"][0]["columns"][0]["type"], "int");
    assert_eq!(v["tables"][0]["contextOnly"], false);
    assert!(v["knownIssues"].is_array());
}
