//! The schema-review knowledge store: Markdown guides embedded at build time
//! from `mcp/knowledge/*.md`, exposed as MCP resources, through the
//! `get_review_knowledge` tool and inside the `review_schema_design` prompt.
//!
//! Each file starts with front matter (`title`, `topic`, `summary` as simple
//! `key: value` lines between `---` fences). Rules are `### <ID> <name>`
//! headings (`NORM-001`, `DIA-PG-001`, …); a rule's section runs from its
//! heading to the next `###` / `##` / `#` heading.

use serde::{Deserialize, Serialize};

/// URI prefix of every knowledge resource (`db-tabula://knowledge/<topic>`).
pub const URI_PREFIX: &str = "db-tabula://knowledge/";

/// MIME type of every knowledge resource.
pub const MIME_TYPE: &str = "text/markdown";

/// The embedded documents, as `(topic, markdown)`, in presentation order.
const DOCUMENTS: &[(&str, &str)] = &[
    ("normalization", include_str!("knowledge/normalization.md")),
    ("indexing", include_str!("knowledge/indexing.md")),
    ("scaling", include_str!("knowledge/scaling.md")),
    (
        "fault-tolerance",
        include_str!("knowledge/fault-tolerance.md"),
    ),
    (
        "data-integrity",
        include_str!("knowledge/data-integrity.md"),
    ),
    ("dialect-notes", include_str!("knowledge/dialect-notes.md")),
    ("anti-patterns", include_str!("knowledge/anti-patterns.md")),
    (
        "review-checklist",
        include_str!("knowledge/review-checklist.md"),
    ),
];

/// One knowledge document.
#[derive(Debug, Clone, Copy)]
pub struct Document {
    /// The topic id (file name without `.md`).
    pub topic: &'static str,
    /// The whole file, front matter included.
    pub markdown: &'static str,
}

/// A rule heading and the section under it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    /// Rule id as written (`NORM-001`).
    pub id: String,
    /// The rest of the heading.
    pub name: String,
    /// Topic of the document the rule is in.
    pub topic: String,
    /// The section text, heading included.
    pub text: String,
}

impl Document {
    /// The resource URI of this document.
    pub fn uri(&self) -> String {
        format!("{URI_PREFIX}{}", self.topic)
    }

    /// A front-matter value, or `None` when absent.
    pub fn meta(&self, key: &str) -> Option<String> {
        front_matter(self.markdown)
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| unquote(v.trim()).to_string())
            .filter(|v| !v.is_empty())
    }

    /// The title from front matter, falling back to the topic id.
    pub fn title(&self) -> String {
        self.meta("title").unwrap_or_else(|| self.topic.to_string())
    }

    /// The summary from front matter (empty when absent).
    pub fn summary(&self) -> String {
        self.meta("summary").unwrap_or_default()
    }

    /// Every `### <ID> <name>` rule in the document, in order.
    pub fn rules(&self) -> Vec<Rule> {
        let lines: Vec<&str> = self.markdown.lines().collect();
        let breaks = section_breaks(&lines);
        let mut rules = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            if !breaks[i] {
                continue;
            }
            let Some((id, name)) = rule_heading(line) else {
                continue;
            };
            let end = breaks[i + 1..]
                .iter()
                .position(|b| *b)
                .map_or(lines.len(), |p| i + 1 + p);
            rules.push(Rule {
                id: id.to_string(),
                name: name.to_string(),
                topic: self.topic.to_string(),
                text: lines[i..end].join("\n").trim_end().to_string(),
            });
        }
        rules
    }
}

/// For each line, whether it is a `#`/`##`/`###` heading outside a fenced
/// code block — the lines a rule section ends at. `####` subheadings belong
/// to the rule above them, and a `# comment` inside a code fence is not a
/// heading.
fn section_breaks(lines: &[&str]) -> Vec<bool> {
    let mut in_fence = false;
    lines
        .iter()
        .map(|line| {
            if line.trim_start().starts_with("```") {
                in_fence = !in_fence;
                return false;
            }
            let level = line.chars().take_while(|c| *c == '#').count();
            !in_fence && (1..=3).contains(&level) && line[level..].starts_with(' ')
        })
        .collect()
}

/// Every document, in presentation order.
pub fn documents() -> impl Iterator<Item = Document> {
    DOCUMENTS
        .iter()
        .map(|&(topic, markdown)| Document { topic, markdown })
}

/// The document for `topic` (case-insensitive), if any.
pub fn by_topic(topic: &str) -> Option<Document> {
    documents().find(|d| d.topic.eq_ignore_ascii_case(topic.trim()))
}

/// The document a `db-tabula://knowledge/<topic>` URI names, if any.
pub fn by_uri(uri: &str) -> Option<Document> {
    uri.strip_prefix(URI_PREFIX).and_then(by_topic)
}

/// Every rule across all documents.
pub fn all_rules() -> Vec<Rule> {
    documents().flat_map(|d| d.rules()).collect()
}

/// The text between the opening and closing `---` fences (empty if none).
fn front_matter(markdown: &str) -> &str {
    let body = markdown.trim_start_matches('\u{feff}');
    let Some(rest) = body
        .strip_prefix("---\n")
        .or_else(|| body.strip_prefix("---\r\n"))
    else {
        return "";
    };
    match rest.find("\n---") {
        Some(end) => &rest[..end],
        None => "",
    }
}

fn unquote(v: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(inner) = v.strip_prefix(q).and_then(|s| s.strip_suffix(q)) {
            return inner;
        }
    }
    v
}

/// `### NORM-001 Name` → `("NORM-001", "Name")`. The id must be upper-case
/// letters, digits and hyphens, contain a hyphen and end in a digit.
fn rule_heading(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("### ")?.trim();
    let (id, name) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let valid = id.contains('-')
        && id.ends_with(|c: char| c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-');
    valid.then(|| (id, name.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "---\ntitle: \"Sample\"\ntopic: sample\nsummary: A test.\n---\n\
        # Sample\n\n## Rules\n\n### NORM-001 First rule\nBody one.\n\n\
        #### Detail\nStill one.\n```sh\n# not a heading\n```\n\n\
        ### NORM-002 Second\nBody two.\n## Next\n### Not a rule\n";

    #[test]
    fn parses_front_matter_and_rule_sections() {
        let d = Document {
            topic: "sample",
            markdown: SAMPLE,
        };
        assert_eq!(d.title(), "Sample");
        assert_eq!(d.summary(), "A test.");
        let rules = d.rules();
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].id, "NORM-001");
        assert_eq!(rules[0].name, "First rule");
        assert!(rules[0].text.contains("Body one.") && !rules[0].text.contains("Body two."));
        assert!(rules[0].text.contains("Still one.") && rules[0].text.contains("# not a heading"));
        assert!(!rules[1].text.contains("## Next"));
    }

    #[test]
    fn every_embedded_document_resolves_by_uri() {
        for d in documents() {
            assert_eq!(by_uri(&d.uri()).map(|x| x.topic), Some(d.topic));
            assert!(!d.title().is_empty());
        }
        assert!(by_uri("db-tabula://knowledge/nope").is_none());
        assert!(by_uri("file:///etc/passwd").is_none());
    }
}
