//! Integration tests for the language code emitters.
//! Parses each Tabula fixture and emits every target language, asserting the
//! output is non-empty and contains the expected top-level constructs.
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

fn all_fixtures() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(fixture_dir())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|x| x == "tbl").unwrap_or(false))
        .collect();
    v.sort();
    v
}

fn parse(path: &PathBuf) -> core_wasm::Schema {
    let src = std::fs::read_to_string(path).unwrap();
    parsers::dispatch(&src, "tabula")
        .unwrap_or_else(|e| panic!("parse {} failed: {e}", path.display()))
}

#[test]
fn every_language_emits_for_all_fixtures() {
    let langs = [
        "typescript",
        "go",
        "python",
        "rust",
        "php",
        "ruby",
        "moonbit",
        "csharp",
        "java",
        "kotlin",
        "swift",
        "dart",
        "elixir",
        "scala",
        "cpp",
        "protobuf",
        "graphql",
        "prisma",
        "openapi",
    ];
    for path in all_fixtures() {
        let schema = parse(&path);
        for lang in langs {
            let out = emitters::dispatch(&schema, lang)
                .unwrap_or_else(|e| panic!("{lang} emit failed for {}: {e}", path.display()));
            assert!(
                !out.trim().is_empty(),
                "{lang} produced empty output for {}",
                path.display()
            );
            // Every fixture has at least one table → a top-level type per table.
            for t in &schema.tables {
                let type_name = pascal(&t.name);
                assert!(
                    out.contains(&type_name),
                    "{lang} output for {} is missing type {type_name}",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn aliases_resolve() {
    let schema = parse(&fixture_dir().join("01_simple_types.tbl"));
    for (a, b) in [
        ("typescript", "ts"),
        ("go", "golang"),
        ("python", "py"),
        ("rust", "rs"),
        ("ruby", "rb"),
        ("moonbit", "mbt"),
        ("csharp", "cs"),
        ("kotlin", "kt"),
        ("elixir", "ex"),
        ("cpp", "c++"),
        ("protobuf", "proto"),
        ("graphql", "gql"),
    ] {
        let x = emitters::dispatch(&schema, a).unwrap();
        let y = emitters::dispatch(&schema, b).unwrap();
        assert_eq!(x, y, "alias {b} should match {a}");
    }
}

/// Mirror of the emitter's PascalCase for assertions.
fn pascal(s: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in s.chars() {
        if c == '_' || c == '-' || c == ' ' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}
