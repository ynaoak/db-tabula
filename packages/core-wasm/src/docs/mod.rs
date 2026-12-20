//! A browsable static site for a schema.
//!
//! One page per table, an index that lists them, and the ER diagram as an SVG
//! whose boxes link to the pages. No JavaScript, no build step, no server: the
//! output can be committed to a repository, opened from a `file://` URL, or
//! dropped on any static host.
//!
//! The generator returns files rather than writing them, so the same code
//! serves the CLI (which writes a directory), the desktop app (which could
//! preview a page), and the browser (which has no filesystem at all).
//!
//! What a reader gets that a `CREATE TABLE` dump does not: every foreign key
//! is a link in both directions. "What references this table?" is the question
//! a schema dump cannot answer without a full-text search, and it is the one
//! most often asked before changing a table.

pub mod page;
pub mod svg;

use std::collections::BTreeMap;

use crate::ir::{Schema, Table};

use page::{escape, shell, slug};

/// One generated file.
#[derive(Debug, Clone)]
pub struct SiteFile {
    /// Path relative to the output directory, using `/` separators.
    pub path: String,
    pub content: String,
}

/// How to generate the site.
#[derive(Debug, Clone)]
pub struct DocsOptions {
    /// Shown in the header and page titles.
    pub project: String,
    /// Include the ER diagram on the index page.
    pub diagram: bool,
}

impl Default for DocsOptions {
    fn default() -> Self {
        DocsOptions {
            project: "Schema".into(),
            diagram: true,
        }
    }
}

/// Qualified table name.
fn qualify(table: &Table) -> String {
    match &table.schema {
        Some(s) => format!("{s}.{}", table.name),
        None => table.name.clone(),
    }
}

/// Where every table lives in the generated site, and how a name reaches it.
///
/// Resolution has to cope with the three ways a schema refers to a table:
/// qualified (`app.users`), bare (`users`), and in whatever case the author
/// typed. A foreign key written `REFERENCES Users(id)` inside schema `app`
/// means `app.users`, and getting that wrong does not error — it silently
/// drops the link, which is most of what this site is for.
struct Naming {
    /// One slug per table, positionally — *not* keyed by name, because two
    /// tables can share a qualified name in a schema assembled from more than
    /// one dump, and keying by name would make them the same page.
    slugs: Vec<String>,
    /// Lookup key (lowercased) to table index.
    index: BTreeMap<String, usize>,
}

impl Naming {
    fn build(schema: &Schema) -> Naming {
        let mut slugs = Vec::with_capacity(schema.tables.len());
        let mut used: BTreeMap<String, usize> = BTreeMap::new();
        for table in &schema.tables {
            let base = slug(&qualify(table));
            let n = used.entry(base.clone()).or_insert(0);
            *n += 1;
            slugs.push(if *n == 1 { base } else { format!("{base}-{n}") });
        }

        let mut index: BTreeMap<String, usize> = BTreeMap::new();
        // Qualified names are unambiguous, so they win outright.
        for (i, table) in schema.tables.iter().enumerate() {
            index
                .entry(qualify(table).to_ascii_lowercase())
                .or_insert(i);
        }
        // A bare name only resolves when exactly one table answers to it;
        // linking `users` to one of two `users` tables would be worse than
        // rendering it as text.
        let mut bare: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, table) in schema.tables.iter().enumerate() {
            bare.entry(table.name.to_ascii_lowercase())
                .or_default()
                .push(i);
        }
        for (name, hits) in bare {
            if hits.len() == 1 {
                index.entry(name).or_insert(hits[0]);
            }
        }
        Naming { slugs, index }
    }

    /// The table a name refers to, if the schema defines exactly one.
    fn resolve(&self, name: &str) -> Option<usize> {
        self.index.get(&name.to_ascii_lowercase()).copied()
    }

    /// The table a foreign key points at. An unqualified `ref_table` is read
    /// as living in the referencing table's own schema, which is what every
    /// engine does.
    fn resolve_fk(&self, from: &Table, fk: &crate::ir::ForeignKey) -> Option<usize> {
        let schema = fk.ref_schema.clone().or_else(|| from.schema.clone());
        if let Some(s) = schema {
            if let Some(i) = self.resolve(&format!("{s}.{}", fk.ref_table)) {
                return Some(i);
            }
        }
        self.resolve(&fk.ref_table)
    }

    /// An href to a table's page from `depth` directories down, or empty when
    /// the name does not resolve.
    fn href(&self, name: &str, depth: usize) -> String {
        match self.resolve(name) {
            Some(i) => format!("{}tables/{}.html", "../".repeat(depth), self.slugs[i]),
            None => String::new(),
        }
    }

    fn href_for(&self, index: usize, depth: usize) -> String {
        format!("{}tables/{}.html", "../".repeat(depth), self.slugs[index])
    }
}

/// Generate the whole site.
pub fn generate(schema: &Schema, options: &DocsOptions) -> Vec<SiteFile> {
    let naming = Naming::build(schema);
    let mut files = vec![SiteFile {
        path: "style.css".into(),
        content: page::STYLE.into(),
    }];

    files.push(SiteFile {
        path: "index.html".into(),
        content: index_page(schema, options, &naming),
    });

    for (i, table) in schema.tables.iter().enumerate() {
        files.push(SiteFile {
            path: format!("tables/{}.html", naming.slugs[i]),
            content: table_page(schema, table, i, options, &naming),
        });
    }
    files
}

fn index_page(schema: &Schema, options: &DocsOptions, naming: &Naming) -> String {
    let mut body = format!("<h1>{}</h1>\n", escape(&options.project));
    body.push_str(&format!(
        "<p class=\"lede\">{} table(s){}.</p>\n",
        schema.tables.len(),
        if schema.enums.is_empty() {
            String::new()
        } else {
            format!(", {} enum type(s)", schema.enums.len())
        }
    ));

    if options.diagram && !schema.tables.is_empty() {
        let layout = crate::layout::layout(schema);
        body.push_str("<div class=\"diagram\">");
        body.push_str(&svg::render(&layout, |t| naming.href(t, 0)));
        body.push_str("</div>\n");
    }

    body.push_str("<h2>Tables</h2>\n");
    if schema.tables.is_empty() {
        body.push_str("<p class=\"empty\">This schema defines no tables.</p>\n");
    } else {
        body.push_str("<table><thead><tr><th>Table</th><th>Columns</th><th>Description</th></tr></thead><tbody>\n");
        for (i, table) in schema.tables.iter().enumerate() {
            let name = qualify(table);
            let link = naming.href_for(i, 0);
            let cell = if link.is_empty() {
                escape(&name)
            } else {
                format!("<a href=\"{}\">{}</a>", escape(&link), escape(&name))
            };
            body.push_str(&format!(
                "<tr><td>{cell}</td><td class=\"muted\">{}</td><td>{}</td></tr>\n",
                table.columns.len(),
                escape(table.comment.as_deref().unwrap_or(""))
            ));
        }
        body.push_str("</tbody></table>\n");
    }

    if !schema.enums.is_empty() {
        body.push_str(
            "<h2>Enums</h2>\n<table><thead><tr><th>Name</th><th>Values</th></tr></thead><tbody>\n",
        );
        for e in &schema.enums {
            body.push_str(&format!(
                "<tr><td><code>{}</code></td><td class=\"type\">{}</td></tr>\n",
                escape(&e.name),
                escape(&e.values.join(", "))
            ));
        }
        body.push_str("</tbody></table>\n");
    }

    shell(&options.project, &options.project, 0, &body)
}

fn table_page(
    schema: &Schema,
    table: &Table,
    self_index: usize,
    options: &DocsOptions,
    naming: &Naming,
) -> String {
    let name = qualify(table);
    let mut body = format!("<h1>{}</h1>\n", escape(&name));
    if let Some(comment) = &table.comment {
        body.push_str(&format!("<p class=\"lede\">{}</p>\n", escape(comment)));
    }

    // ── Columns ────────────────────────────────────────────────────────────
    body.push_str("<h2>Columns</h2>\n<table><thead><tr><th>Column</th><th>Type</th><th>Null</th><th>Default</th><th></th><th>Description</th></tr></thead><tbody>\n");
    let pk: Vec<&str> = table
        .primary_key
        .as_ref()
        .map(|p| p.columns.iter().map(String::as_str).collect())
        .unwrap_or_default();

    for column in &table.columns {
        let mut badges = Vec::new();
        if pk.iter().any(|c| c.eq_ignore_ascii_case(&column.name)) {
            badges.push("<span class=\"badge key\">PK</span>".to_string());
        }
        if table.indexes.iter().any(|i| {
            i.unique && i.columns.len() == 1 && i.columns[0].eq_ignore_ascii_case(&column.name)
        }) {
            badges.push("<span class=\"badge\">unique</span>".to_string());
        }
        for fk in &table.foreign_keys {
            if fk
                .columns
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&column.name))
            {
                let link = naming
                    .resolve_fk(table, fk)
                    .map(|i| naming.href_for(i, 1))
                    .unwrap_or_default();
                let target = if link.is_empty() {
                    escape(&fk.ref_table)
                } else {
                    format!(
                        "<a href=\"{}\">{}</a>",
                        escape(&link),
                        escape(&fk.ref_table)
                    )
                };
                badges.push(format!("<span class=\"badge\">→ {target}</span>"));
            }
        }
        if column.is_auto_increment {
            badges.push("<span class=\"badge\">auto</span>".to_string());
        }
        if let Some(g) = &column.generated {
            badges.push(format!(
                "<span class=\"badge\">generated: {}</span>",
                escape(&g.expression)
            ));
        }

        body.push_str(&format!(
            "<tr><td><code>{}</code></td><td class=\"type\">{}</td><td class=\"muted\">{}</td>\
             <td class=\"type muted\">{}</td><td>{}</td><td>{}</td></tr>\n",
            escape(&column.name),
            escape(&column.native_type),
            if column.nullable { "yes" } else { "no" },
            escape(column.default.as_deref().unwrap_or("")),
            badges.join(" "),
            escape(column.comment.as_deref().unwrap_or(""))
        ));
    }
    body.push_str("</tbody></table>\n");

    // ── Indexes ────────────────────────────────────────────────────────────
    if !table.indexes.is_empty() {
        body.push_str("<h2>Indexes</h2>\n<table><thead><tr><th>Name</th><th>Columns</th><th>Unique</th></tr></thead><tbody>\n");
        for index in &table.indexes {
            body.push_str(&format!(
                "<tr><td><code>{}</code></td><td class=\"type\">{}</td><td class=\"muted\">{}</td></tr>\n",
                escape(index.name.as_deref().unwrap_or("—")),
                escape(&index.columns.join(", ")),
                if index.unique { "yes" } else { "no" }
            ));
        }
        body.push_str("</tbody></table>\n");
    }

    // ── References out ─────────────────────────────────────────────────────
    if !table.foreign_keys.is_empty() {
        body.push_str("<h2>References</h2>\n<table><thead><tr><th>Columns</th><th>Target</th><th>On delete</th></tr></thead><tbody>\n");
        for fk in &table.foreign_keys {
            let link = naming
                .resolve_fk(table, fk)
                .map(|i| naming.href_for(i, 1))
                .unwrap_or_default();
            let target = format!("{}({})", fk.ref_table, fk.ref_columns.join(", "));
            let cell = if link.is_empty() {
                escape(&target)
            } else {
                format!("<a href=\"{}\">{}</a>", escape(&link), escape(&target))
            };
            body.push_str(&format!(
                "<tr><td class=\"type\">{}</td><td class=\"type\">{cell}</td><td class=\"muted\">{}</td></tr>\n",
                escape(&fk.columns.join(", ")),
                escape(
                    &fk.on_delete
                        .as_ref()
                        .map(|a| format!("{a:?}"))
                        .unwrap_or_default()
                )
            ));
        }
        body.push_str("</tbody></table>\n");
    }

    // ── References in ──────────────────────────────────────────────────────
    //
    // The question a schema dump cannot answer: what breaks if I change this?
    // Resolved, not name-matched: `audit.users` and `public.users` are
    // different tables, and reporting one as referenced by the other's children
    // gets the single question this section exists to answer wrong.
    let incoming: Vec<(usize, String, String)> = schema
        .tables
        .iter()
        .enumerate()
        .flat_map(|(other_index, other)| {
            other
                .foreign_keys
                .iter()
                .filter(move |fk| naming.resolve_fk(other, fk) == Some(self_index))
                .map(move |fk| {
                    (
                        other_index,
                        fk.columns.join(", "),
                        fk.ref_columns.join(", "),
                    )
                })
        })
        .collect();
    if !incoming.is_empty() {
        body.push_str("<h2>Referenced by</h2>\n<table><thead><tr><th>Table</th><th>Columns</th><th>Target columns</th></tr></thead><tbody>\n");
        for (other_index, columns, targets) in incoming {
            let other = qualify(&schema.tables[other_index]);
            let link = naming.href_for(other_index, 1);
            let cell = format!("<a href=\"{}\">{}</a>", escape(&link), escape(&other));
            body.push_str(&format!(
                "<tr><td>{cell}</td><td class=\"type\">{}</td><td class=\"type muted\">{}</td></tr>\n",
                escape(&columns),
                escape(&targets)
            ));
        }
        body.push_str("</tbody></table>\n");
    }

    // ── Checks ─────────────────────────────────────────────────────────────
    if !table.checks.is_empty() {
        body.push_str("<h2>Checks</h2>\n<table><thead><tr><th>Name</th><th>Expression</th></tr></thead><tbody>\n");
        for check in &table.checks {
            body.push_str(&format!(
                "<tr><td><code>{}</code></td><td class=\"type\">{}</td></tr>\n",
                escape(check.name.as_deref().unwrap_or("—")),
                escape(&check.expression)
            ));
        }
        body.push_str("</tbody></table>\n");
    }

    shell(&name, &options.project, 1, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOG: &str = "
        CREATE TABLE users (
          id BIGINT PRIMARY KEY,
          email VARCHAR(120) UNIQUE NOT NULL,
          created_at TIMESTAMP DEFAULT now()
        );
        CREATE TABLE posts (
          id BIGINT PRIMARY KEY,
          author_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
          title TEXT NOT NULL,
          CONSTRAINT title_len CHECK (length(title) > 0)
        );";

    fn site(sql: &str) -> Vec<SiteFile> {
        let schema = crate::parsers::dispatch(sql, "postgres").expect("parse");
        generate(&schema, &DocsOptions::default())
    }

    fn file<'a>(files: &'a [SiteFile], path: &str) -> &'a SiteFile {
        files.iter().find(|f| f.path == path).expect(path)
    }

    #[test]
    fn writes_an_index_a_stylesheet_and_a_page_per_table() {
        let files = site(BLOG);
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert!(paths.contains(&"index.html"), "{paths:?}");
        assert!(paths.contains(&"style.css"), "{paths:?}");
        assert!(paths.contains(&"tables/users.html"), "{paths:?}");
        assert!(paths.contains(&"tables/posts.html"), "{paths:?}");
        assert_eq!(files.len(), 4);
    }

    #[test]
    fn the_index_lists_and_links_every_table() {
        let files = site(BLOG);
        let index = &file(&files, "index.html").content;
        assert!(index.contains("href=\"tables/users.html\""), "{index}");
        assert!(index.contains("href=\"tables/posts.html\""), "{index}");
    }

    /// The question a schema dump cannot answer without a full-text search.
    #[test]
    fn a_table_page_lists_what_references_it() {
        let files = site(BLOG);
        let users = &file(&files, "tables/users.html").content;
        assert!(users.contains("Referenced by"), "{users}");
        assert!(users.contains("href=\"../tables/posts.html\""), "{users}");
    }

    #[test]
    fn a_table_page_lists_what_it_references() {
        let files = site(BLOG);
        let posts = &file(&files, "tables/posts.html").content;
        assert!(posts.contains("<h2>References</h2>"), "{posts}");
        assert!(posts.contains("users(id)"), "{posts}");
        assert!(posts.contains("Cascade"), "{posts}");
    }

    #[test]
    fn columns_carry_their_key_and_uniqueness_badges() {
        let files = site(BLOG);
        let users = &file(&files, "tables/users.html").content;
        assert!(users.contains("badge key\">PK"), "{users}");
        assert!(users.contains("badge\">unique"), "{users}");
        assert!(users.contains("now()"), "defaults are shown: {users}");
    }

    #[test]
    fn checks_are_documented() {
        let files = site(BLOG);
        let posts = &file(&files, "tables/posts.html").content;
        assert!(posts.contains("<h2>Checks</h2>"), "{posts}");
        assert!(posts.contains("title_len"), "{posts}");
    }

    /// A schema is user input, and a comment is a perfectly ordinary place to
    /// find a `<`.
    #[test]
    fn schema_content_is_escaped_everywhere() {
        let files = site(
            "CREATE TABLE t (id INT);
             COMMENT ON TABLE t IS '<script>alert(1)</script>';",
        );
        for f in &files {
            assert!(
                !f.content.contains("<script>alert"),
                "unescaped in {}",
                f.path
            );
        }
    }

    /// A qualified schema must keep its links: a bare `ref_table` means the
    /// referencing table's own schema, and looking it up as written finds
    /// nothing.
    #[test]
    fn a_schema_qualified_database_keeps_its_navigation() {
        let files = site(
            "CREATE TABLE app.users (id BIGINT PRIMARY KEY);
             CREATE TABLE app.posts (
               id BIGINT PRIMARY KEY,
               author_id BIGINT REFERENCES users(id)
             );",
        );
        let posts = &file(&files, "tables/app-posts.html").content;
        assert!(
            posts.contains("href=\"../tables/app-users.html\""),
            "{posts}"
        );
        let users = &file(&files, "tables/app-users.html").content;
        assert!(users.contains("Referenced by"), "{users}");
        assert!(
            users.contains("href=\"../tables/app-posts.html\""),
            "{users}"
        );
        // ...and the diagram links too, rather than emitting an empty href.
        let index = &file(&files, "index.html").content;
        assert!(!index.contains("href=\"\""), "{index}");
    }

    /// References are resolved, not name-matched: two schemas can each hold a
    /// `users`, and only one of them is referenced.
    #[test]
    fn referenced_by_does_not_confuse_same_named_tables_in_two_schemas() {
        let files = site(
            "CREATE TABLE audit.users (id BIGINT PRIMARY KEY);
             CREATE TABLE app.users (id BIGINT PRIMARY KEY);
             CREATE TABLE app.posts (
               id BIGINT PRIMARY KEY,
               author_id BIGINT REFERENCES app.users(id)
             );",
        );
        let audit = &file(&files, "tables/audit-users.html").content;
        assert!(
            !audit.contains("Referenced by"),
            "audit.users is not referenced by anything:\n{audit}"
        );
        let app = &file(&files, "tables/app-users.html").content;
        assert!(app.contains("Referenced by"), "{app}");
    }

    /// Identifier case must not decide whether a link exists.
    #[test]
    fn links_survive_a_case_difference() {
        let files = site(
            "CREATE TABLE \"Users\" (id BIGINT PRIMARY KEY);
             CREATE TABLE posts (id BIGINT PRIMARY KEY, u BIGINT REFERENCES users(id));",
        );
        let posts = &file(&files, "tables/posts.html").content;
        assert!(posts.contains("tables/users.html"), "{posts}");
    }

    /// `Users` and `users` are one file on a case-insensitive filesystem.
    #[test]
    fn colliding_slugs_get_distinct_paths() {
        let files = site("CREATE TABLE \"Users\" (id INT); CREATE TABLE users (id INT);");
        let pages: Vec<&str> = files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| p.starts_with("tables/"))
            .collect();
        assert_eq!(pages.len(), 2);
        assert_ne!(pages[0], pages[1], "two tables wrote to one path");
    }

    /// Two tables with the same qualified name must still get two pages; the
    /// dedup counted collisions but stored them under one key, so both wrote
    /// to the same path and one was lost.
    #[test]
    fn duplicate_table_names_still_get_a_page_each() {
        let files = site("CREATE TABLE t (id INT); CREATE TABLE t (id INT, extra INT);");
        let pages: Vec<&str> = files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| p.starts_with("tables/"))
            .collect();
        assert_eq!(pages.len(), 2, "{pages:?}");
        assert_ne!(pages[0], pages[1], "two tables wrote to one path");
    }

    /// A foreign key can name a table this schema does not define.
    #[test]
    fn a_reference_to_an_unknown_table_is_text_not_a_broken_link() {
        let files = site("CREATE TABLE a (id INT, b_id INT REFERENCES elsewhere(id));");
        let page = &file(&files, "tables/a.html").content;
        assert!(page.contains("elsewhere"), "{page}");
        assert!(
            !page.contains("href=\"../tables/elsewhere.html\""),
            "{page}"
        );
    }

    #[test]
    fn an_empty_schema_produces_a_usable_index() {
        let files = site("-- nothing here");
        let index = &file(&files, "index.html").content;
        assert!(index.contains("defines no tables"), "{index}");
        assert_eq!(files.len(), 2, "index and stylesheet only");
    }

    #[test]
    fn the_diagram_can_be_turned_off() {
        let schema = crate::parsers::dispatch(BLOG, "postgres").unwrap();
        let with = generate(&schema, &DocsOptions::default());
        let without = generate(
            &schema,
            &DocsOptions {
                diagram: false,
                ..DocsOptions::default()
            },
        );
        assert!(file(&with, "index.html").content.contains("<svg"));
        assert!(!file(&without, "index.html").content.contains("<svg"));
    }

    #[test]
    fn enums_are_documented() {
        let files = site("CREATE TYPE mood AS ENUM ('happy', 'sad'); CREATE TABLE t (m mood);");
        let index = &file(&files, "index.html").content;
        assert!(index.contains("<h2>Enums</h2>"), "{index}");
        assert!(index.contains("happy, sad"), "{index}");
    }
}
