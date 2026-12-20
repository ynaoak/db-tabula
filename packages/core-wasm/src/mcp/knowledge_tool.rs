//! The `get_review_knowledge` tool: the knowledge store for clients that only
//! use tools (ChatGPT, mainly) rather than MCP resources.

use serde_json::{json, Map, Value};

use super::knowledge::{self, Rule};
use super::tools::{object, opt_str, tool, ToolOutput};

type Args = Map<String, Value>;

/// At most this many sections are returned for a `query`.
pub const QUERY_MAX_SECTIONS: usize = 15;

/// At most this many entries are accepted in `topics` / `rule_ids`.
const LIST_MAX: usize = 100;

/// The tool definition for `tools/list`.
pub(super) fn definition() -> Value {
    let topics: Vec<&str> = knowledge::documents().map(|d| d.topic).collect();
    tool(
        "get_review_knowledge",
        "Get review knowledge",
        "db-tabula's schema-design review rules (normalization, indexing, scaling, \
         fault-tolerance, data integrity, dialect notes, common schema anti-patterns and a \
         review checklist), each rule with an ID such as NORM-001, IDX-003 or AP-001. Call it \
         before or while reviewing a schema from the scaling, fault-tolerance, normalization, \
         indexing and anti-pattern perspectives, and cite \
         the rule IDs in your findings. No arguments: the index (topic titles, summaries and \
         every rule ID with its name). `topics`: whole documents. `rule_ids`: just those \
         rules. `query`: rules whose heading or text contains the phrase (case-insensitive, \
         at most 15). Arguments can be combined.",
        object(
            json!({
                "topics": {
                    "type": "array",
                    "items": { "type": "string", "enum": topics },
                    "description": "Documents to return in full."
                },
                "rule_ids": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Rule IDs to return (case-insensitive), e.g. [\"IDX-001\"]."
                },
                "query": {
                    "type": "string",
                    "description": "Case-insensitive phrase to search rule headings and text for."
                }
            }),
            &[],
        ),
    )
}

/// An optional array-of-strings argument.
fn opt_list(args: &Args, key: &str) -> Result<Option<Vec<String>>, String> {
    let items = match args.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(items)) if items.len() <= LIST_MAX => items,
        Some(Value::Array(_)) => return Err(format!("`{key}` takes at most {LIST_MAX} entries.")),
        Some(_) => return Err(format!("Argument `{key}` must be an array of strings.")),
    };
    items
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("Argument `{key}` must be an array of strings."))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// `get_review_knowledge`.
pub(super) fn get_review_knowledge(args: &Args) -> Result<ToolOutput, String> {
    let topics = opt_list(args, "topics")?;
    let rule_ids = opt_list(args, "rule_ids")?;
    let query = opt_str(args, "query")?
        .map(str::trim)
        .filter(|q| !q.is_empty());
    let mut out = Map::new();
    if topics.is_none() && rule_ids.is_none() && query.is_none() {
        out.insert("index".into(), index());
    }
    if let Some(topics) = topics {
        out.insert("documents".into(), documents(&topics));
    }
    if let Some(ids) = rule_ids {
        out.insert("rules".into(), rules_by_id(&ids));
    }
    if let Some(q) = query {
        out.insert("search".into(), search(q));
    }
    Ok(ToolOutput::Json(Value::Object(out)))
}

/// The index: every topic with its title, summary, URI and rules.
pub(super) fn index() -> Value {
    let topics: Vec<Value> = knowledge::documents()
        .map(|d| {
            let rules: Vec<Value> = d
                .rules()
                .into_iter()
                .map(|r| json!({ "id": r.id, "name": r.name }))
                .collect();
            json!({
                "topic": d.topic,
                "uri": d.uri(),
                "title": d.title(),
                "summary": d.summary(),
                "rules": rules,
            })
        })
        .collect();
    json!({ "topics": topics })
}

fn documents(topics: &[String]) -> Value {
    let mut found = Vec::new();
    let mut unknown = Vec::new();
    for t in topics {
        match knowledge::by_topic(t) {
            Some(d) => found.push(json!({
                "topic": d.topic,
                "title": d.title(),
                "content": d.markdown,
            })),
            None => unknown.push(t.clone()),
        }
    }
    json!({ "found": found, "unknownTopics": unknown })
}

fn rule_json(r: Rule) -> Value {
    json!({ "id": r.id, "name": r.name, "topic": r.topic, "text": r.text })
}

fn rules_by_id(ids: &[String]) -> Value {
    let all = knowledge::all_rules();
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for id in ids {
        match all.iter().find(|r| r.id.eq_ignore_ascii_case(id.trim())) {
            Some(r) => found.push(rule_json(r.clone())),
            None => missing.push(id.clone()),
        }
    }
    json!({ "found": found, "notFound": missing })
}

fn search(query: &str) -> Value {
    let needle = query.to_lowercase();
    let matches: Vec<Rule> = knowledge::all_rules()
        .into_iter()
        .filter(|r| r.text.to_lowercase().contains(&needle))
        .collect();
    let total = matches.len();
    let shown: Vec<Value> = matches
        .into_iter()
        .take(QUERY_MAX_SECTIONS)
        .map(rule_json)
        .collect();
    json!({
        "query": query,
        "totalMatches": total,
        "truncated": total > QUERY_MAX_SECTIONS,
        "matches": shown,
    })
}
