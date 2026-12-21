//! `sumi search`.

use crate::registry::Registry;
use crate::schema::CommandSpec;
use serde_json::Value;

/// Where names live that are not sumi commands.
pub const ELSEWHERE: &str = "Filters and effects are in gimp.filter.list {query}, GIMP procedures in gimp.pdb.search {query}, Inkscape actions in inkscape.action.list {query}.";

/// Words people search for and the one the commands use.
const SYNONYMS: &[(&[&str], &str)] = &[
    (
        &[
            "minify",
            "minified",
            "optimise",
            "optimize",
            "optimised",
            "optimized",
            "svgo",
            "tidy",
            "compact",
        ],
        "clean",
    ),
    (&["colour", "colours", "colors"], "color"),
    (&["animated", "animation", "animations"], "animate"),
];

/// Commands ranked by how many query words appear in them, weighted by where they appear.
pub fn search<'a>(reg: &'a Registry, query: &str) -> Vec<&'a CommandSpec> {
    let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, u32, &CommandSpec)> = reg
        .all()
        .iter()
        .filter_map(|s| {
            let fields = fields(s);
            let mut matched = 0;
            let mut score = 0;
            for w in &words {
                let alias = SYNONYMS
                    .iter()
                    .find(|(from, _)| from.contains(&w.as_str()))
                    .map(|(_, to)| *to);
                let best = fields
                    .iter()
                    .filter(|(_, text)| {
                        text.contains(w.as_str()) || alias.is_some_and(|a| text.contains(a))
                    })
                    .map(|(weight, _)| *weight)
                    .max();
                if let Some(b) = best {
                    matched += 1;
                    score += b;
                }
            }
            (matched > 0).then_some((matched, score, s))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(b.1.cmp(&a.1))
            .then(a.2.name.cmp(b.2.name))
    });
    scored.into_iter().map(|(_, _, s)| s).take(20).collect()
}

/// Lowercased searchable text with a weight: a word matching a higher-weight field ranks higher.
fn fields(s: &CommandSpec) -> Vec<(u32, String)> {
    let mut out = vec![
        (6, s.name.to_lowercase()),
        (4, s.summary.to_lowercase()),
        (3, s.category.to_lowercase()),
        (2, s.description.to_lowercase()),
    ];
    for ex in &s.examples {
        out.push((2, ex.note.to_lowercase()));
        out.push((1, ex.params.to_string().to_lowercase()));
    }
    if let Some(props) = s.params["properties"].as_object() {
        for (name, schema) in props {
            out.push((3, name.to_lowercase()));
            collect_schema_text(schema, &mut out);
        }
    }
    out
}

fn collect_schema_text(schema: &Value, out: &mut Vec<(u32, String)>) {
    if let Some(d) = schema["description"].as_str() {
        out.push((1, d.to_lowercase()));
    }
    if let Some(values) = schema["enum"].as_array() {
        for v in values.iter().filter_map(Value::as_str) {
            out.push((2, v.to_lowercase()));
        }
    }
    if let Some(props) = schema["properties"].as_object() {
        for (name, sub) in props {
            out.push((2, name.to_lowercase()));
            collect_schema_text(sub, out);
        }
    }
    if let Some(items) = schema.get("items") {
        collect_schema_text(items, out);
    }
}

/// Up to three registered names closest to an unknown one (for UNKNOWN_COMMAND hints).
pub fn nearest(reg: &Registry, name: &str) -> Vec<String> {
    let mut v: Vec<(usize, &str)> = reg
        .all()
        .iter()
        .map(|s| (edit_distance(s.name, name), s.name))
        .collect();
    v.sort();
    v.into_iter()
        .filter(|(d, _)| *d <= 4)
        .take(3)
        .map(|(_, n)| n.to_string())
        .collect()
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push(
                (prev[j] + usize::from(ca != *cb))
                    .min(prev[j + 1] + 1)
                    .min(cur[j] + 1),
            );
        }
        prev = cur;
    }
    prev[b.len()]
}
