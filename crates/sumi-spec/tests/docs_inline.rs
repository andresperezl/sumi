//! Commands and parameters named in the prose of the docs must exist: only fenced blocks are run.
use std::collections::HashSet;
use std::path::Path;
use sumi_spec::registry::Registry;

/// Script objects and result fields that share a first segment with a command.
const NOT_COMMANDS: &[&str] = &[
    "doc.createElement",
    "doc.querySelector",
    "doc.getElementById",
    // fields of inkscape.trace's result
    "image.alpha_blend",
    "image.tones",
];
const CLI_GLOBALS: &[&str] = &[
    "session",
    "runtime-dir",
    "pretty",
    "no-spawn",
    "json",
    "help",
    "full",
    "errors",
    "version",
];

/// Inline code spans outside fenced blocks.
fn spans(markdown: &str) -> Vec<String> {
    let mut prose = String::new();
    let mut fenced = false;
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            prose.push('\n');
        } else if !fenced {
            prose.push_str(line);
            prose.push('\n');
        }
    }
    prose
        .split("\n\n")
        .flat_map(|paragraph| {
            paragraph
                .split('`')
                .skip(1)
                .step_by(2)
                .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
                .collect::<Vec<_>>()
        })
        .map(|s| s.replace("\\|", "|"))
        .collect()
}

/// The keys at the top level of the object that starts `s`.
fn keys(s: &str) -> Vec<String> {
    let mut depth = 0;
    let mut quoted = false;
    let mut items = vec![String::new()];
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            '{' | '[' | '(' if !quoted => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            '}' | ']' | ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            ',' if !quoted && depth == 1 => {
                items.push(String::new());
                continue;
            }
            _ => {}
        }
        items.last_mut().expect("never empty").push(c);
    }
    items
        .iter()
        // `a | b` names two parameters, `action: x|y` two values
        .flat_map(|i| match i.split_once(':') {
            Some((key, _)) => vec![key],
            None => i.split('|').collect(),
        })
        .filter_map(|i| {
            let key = i.trim().trim_matches(['"', '?']);
            let name =
                !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            name.then(|| key.to_string())
        })
        .collect()
}

/// (command as written, parameters named) if the span names a command.
fn mention(span: &str, namespaces: &HashSet<&str>) -> Option<(String, Vec<String>)> {
    let mut words: Vec<&str> = span.split(' ').collect();
    let cli = words.first() == Some(&"sumi");
    if cli {
        words.remove(0);
        while words.first().is_some_and(|w| w.starts_with("--")) {
            let takes_value = matches!(words[0], "--session" | "--runtime-dir");
            words.drain(..(1 + usize::from(takes_value)).min(words.len()));
        }
    }
    let rest = words.join(" ");
    let end = rest
        .find(|c: char| !(c.is_ascii_lowercase() || c == '.' || c == '_'))
        .unwrap_or(rest.len());
    let (mut name, after) = (rest[..end].trim_end_matches('.').to_string(), &rest[end..]);
    if cli && name == "script" {
        name = "script.run".into();
    }
    // `gimp.select.*`, `gimp.<group>.<name>`: a family, not a command
    if after.starts_with(['*', '<']) {
        return None;
    }
    let namespace = name.split(['.', '_']).next().unwrap_or("");
    let dotted = name.contains(['.', '_']) && namespaces.contains(namespace);
    // `sumi guide`, `sumi mcp`: single words are commands only after `sumi`
    let single = cli && !name.is_empty() && !matches!(name.as_str(), "mcp" | "daemon");
    if !(dotted || single) || NOT_COMMANDS.contains(&name.as_str()) {
        return None;
    }
    let mut params = Vec::new();
    // `name {..}`, `name({..})` or `name(a, {..})`
    let object = match after.trim_start() {
        a if a.starts_with('{') => Some(a),
        a if a.starts_with('(') => a.find('{').map(|i| &a[i..]),
        _ => None,
    };
    if let Some(o) = object {
        params = keys(o);
    }
    params.extend(
        after
            .split([' ', '[', ']'])
            .filter_map(|w| w.strip_prefix("--"))
            .map(|w| w.split('=').next().unwrap_or(w))
            .filter(|w| !w.is_empty() && !CLI_GLOBALS.contains(w))
            .map(|w| w.replace('-', "_")),
    );
    Some((name, params))
}

fn namespaces(reg: &Registry) -> HashSet<&str> {
    reg.all()
        .iter()
        .filter_map(|s| s.name.split_once('.').map(|n| n.0))
        .collect()
}

#[test]
fn commands_named_in_prose_exist_with_those_parameters() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![
        root.join("skills/sumi/SKILL.md"),
        root.join("crates/sumi-spec/src/guide.md"),
    ];
    files.extend(
        std::fs::read_dir(root.join("skills/sumi/references"))
            .unwrap()
            .map(|e| e.unwrap().path()),
    );
    let reg = Registry::global();
    let spaces = namespaces(reg);
    let (mut seen, mut wrong) = (0, Vec::new());
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for span in spans(&text) {
            let Some((name, params)) = mention(&span, &spaces) else {
                continue;
            };
            seen += 1;
            let at = file.file_name().unwrap().to_string_lossy().into_owned();
            let Some(spec) = reg.get(&name).or_else(|| reg.get_by_mcp_name(&name)) else {
                wrong.push(format!("{at}: `{span}`: no command {name}"));
                continue;
            };
            let known = spec.param_names();
            for p in params.iter().filter(|p| !known.contains(&p.as_str())) {
                wrong.push(format!("{at}: `{span}`: {} has no '{p}'", spec.name));
            }
        }
    }
    assert!(seen > 100, "only {seen} mentions found");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_spelling_is_read() {
    let spaces = ["session", "doc", "script"].into_iter().collect();
    let read = |s: &str| mention(s, &spaces);
    let got =
        |n: &str, p: &[&str]| Some((n.to_string(), p.iter().map(|s| s.to_string()).collect()));
    assert_eq!(
        read(r#"session.new {reproducible: true, size?: {w, h}}"#),
        got("session.new", &["reproducible", "size"])
    );
    assert_eq!(
        read("session_new {a | b, ...}"),
        got("session_new", &["a", "b"])
    );
    assert_eq!(
        read(r#"doc.export({path: "a,b"})"#),
        got("doc.export", &["path"])
    );
    assert_eq!(
        read("sumi --session x script - --timeout_ms 5 --pretty"),
        got("script.run", &["timeout_ms"])
    );
    assert_eq!(read("svg.byId(id)"), None);
    assert_eq!(read("session.*"), None);
    assert_eq!(
        read("doc.export {area: page|drawing}"),
        got("doc.export", &["area"])
    );
    assert_eq!(read("details.cause.code"), None);
}
