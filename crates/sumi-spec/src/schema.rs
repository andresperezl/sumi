//! The shape of a command spec, plus small builders for JSON Schema fragments.
//!
//! Schema conventions every consumer relies on:
//! - params are always `{"type":"object","additionalProperties":false,...}`;
//! - a string property with `"x-sumi-path": "read"|"write"` is a file path the daemon confines
//!   and absolutizes before dispatch (clients absolutize relative paths against their cwd);
//! - `"default"` documents the value a handler uses when the property is omitted; validators do
//!   not inject defaults, handlers apply them;
//! - colours are CSS strings: "#rgb", "#rrggbb", "#rrggbbaa", "rgb(...)", "rgba(...)", names.

use serde::Serialize;
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Handled by the daemon for any backend (session, script, snapshot, render, doc, image).
    Session,
    /// Forwarded to the GIMP backend; refused with UNSUPPORTED in Inkscape sessions.
    Gimp,
    /// Forwarded to the Inkscape backend; refused with UNSUPPORTED in GIMP sessions.
    Inkscape,
    /// Answered by the CLI / MCP process without a daemon (guide, describe, session.list...).
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    /// Leaves the document unchanged (may write output files: previews, exports).
    Read,
    /// Changes the document: one undoable round, marks the session dirty.
    Mutate,
    /// Session lifecycle (open/new/close/save/restore); manages rounds itself.
    Control,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptAccess {
    Allowed,
    /// Calling it from script.run fails with UNSUPPORTED.
    Refused,
}

/// What an Inkscape command needs from the script engine's DOM cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DocAccess {
    /// Does not look at the document text.
    None,
    /// Reads the current text: the engine serializes its DOM first if it changed.
    Read,
    /// May replace the text: the engine serializes first and re-parses afterwards.
    Write,
}

#[derive(Debug, Clone, Serialize)]
pub struct Example {
    pub params: Value,
    pub note: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommandSpec {
    pub name: &'static str,
    pub scope: Scope,
    pub category: &'static str,
    /// One line, imperative, no trailing period.
    pub summary: &'static str,
    pub description: &'static str,
    pub effect: Effect,
    pub script: ScriptAccess,
    pub doc_access: DocAccess,
    /// The result has a `path` to a PNG the MCP server attaches as an image.
    pub returns_image: bool,
    /// Exposed as its own MCP tool (name with '.' -> '_'); every other daemon command is reached
    /// through the `sumi_exec` tool.
    pub mcp_tool: bool,
    pub params: Value,
    pub result: Value,
    pub examples: Vec<Example>,
}

/// Backend commands that read the host's catalogue, not the document: they start the host on
/// demand and work without a document open.
pub const CATALOG: &[&str] = &[
    "gimp.filter.list",
    "gimp.filter.describe",
    "gimp.font.list",
    "gimp.brush.list",
    "gimp.pdb.search",
    "gimp.pdb.describe",
    "inkscape.action.list",
    "inkscape.font.list",
];

/// Where a catalogue lookup goes when no session is named, so that no document is needed.
pub fn lookup_session(command: &str) -> Option<String> {
    CATALOG
        .contains(&command)
        .then(|| format!("lookup-{}", command.split('.').next().unwrap_or_default()))
}

impl CommandSpec {
    pub fn mcp_tool_name(&self) -> String {
        self.name.replace('.', "_")
    }

    pub fn param_names(&self) -> Vec<&str> {
        self.params["properties"]
            .as_object()
            .map(|m| m.keys().map(String::as_str).collect())
            .unwrap_or_default()
    }

    /// Top-level params marked `x-sumi-path`, with their access ("read"/"write").
    pub fn path_params(&self) -> Vec<(&str, &str)> {
        self.params["properties"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        v.get("x-sumi-path")
                            .and_then(Value::as_str)
                            .map(|a| (k.as_str(), a))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Builders. `obj` produces a closed object schema; property builders take a description.
pub mod b {
    use super::*;

    pub fn obj(props: Vec<(&str, Value)>, required: &[&str]) -> Value {
        let mut m = Map::new();
        for (k, v) in props {
            m.insert(k.to_string(), v);
        }
        json!({"type": "object", "properties": m, "required": required, "additionalProperties": false})
    }
    /// An object result whose listed properties are always present; extra keys allowed.
    pub fn out(props: Vec<(&str, Value)>) -> Value {
        let required: Vec<&str> = props.iter().map(|(k, _)| *k).collect();
        let mut m = Map::new();
        for (k, v) in props {
            m.insert(k.to_string(), v);
        }
        json!({"type": "object", "properties": m, "required": required})
    }
    pub fn empty() -> Value {
        obj(vec![], &[])
    }
    pub fn any(desc: &str) -> Value {
        json!({"description": desc})
    }
    pub fn str(desc: &str) -> Value {
        json!({"type": "string", "description": desc})
    }
    pub fn int(desc: &str) -> Value {
        json!({"type": "integer", "description": desc})
    }
    pub fn num(desc: &str) -> Value {
        json!({"type": "number", "description": desc})
    }
    pub fn boolean(desc: &str) -> Value {
        json!({"type": "boolean", "description": desc})
    }
    pub fn enm(values: &[&str], desc: &str) -> Value {
        json!({"type": "string", "enum": values, "description": desc})
    }
    pub fn arr(items: Value, desc: &str) -> Value {
        json!({"type": "array", "items": items, "description": desc})
    }
    pub fn object(desc: &str) -> Value {
        json!({"type": "object", "description": desc})
    }
    pub fn path_read(desc: &str) -> Value {
        json!({"type": "string", "x-sumi-path": "read", "description": desc})
    }
    pub fn path_write(desc: &str) -> Value {
        json!({"type": "string", "x-sumi-path": "write", "description": desc})
    }
    pub fn color(desc: &str) -> Value {
        json!({"type": "string", "x-sumi-color": true, "description": desc})
    }
    pub fn point() -> Value {
        json!({"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2})
    }
    pub fn rect(desc: &str) -> Value {
        obj(
            vec![
                ("x", num("left")),
                ("y", num("top")),
                ("width", num("width")),
                ("height", num("height")),
            ],
            &["x", "y", "width", "height"],
        )
        .as_object()
        .cloned()
        .map(|mut m| {
            m.insert("description".into(), json!(desc));
            Value::Object(m)
        })
        .unwrap()
    }
    /// Add a keyword (default, minimum, maximum, minItems, ...) to a schema fragment.
    pub fn with(mut v: Value, key: &str, val: Value) -> Value {
        v.as_object_mut()
            .expect("schema fragment is an object")
            .insert(key.to_string(), val);
        v
    }
    pub fn def(v: Value, default: Value) -> Value {
        with(v, "default", default)
    }
    pub fn range(v: Value, min: f64, max: f64) -> Value {
        with(with(v, "minimum", json!(min)), "maximum", json!(max))
    }
}

/// Construct a spec with the common defaults (Read, Allowed, DocAccess::None, no image, no MCP
/// tool); the spec files override fields with struct-update syntax.
pub fn spec(
    name: &'static str,
    scope: Scope,
    category: &'static str,
    summary: &'static str,
    description: &'static str,
    params: Value,
    result: Value,
) -> CommandSpec {
    CommandSpec {
        name,
        scope,
        category,
        summary,
        description,
        effect: Effect::Read,
        script: ScriptAccess::Allowed,
        doc_access: DocAccess::None,
        returns_image: false,
        mcp_tool: false,
        params,
        result,
        examples: vec![],
    }
}

pub fn ex(params: Value, note: &'static str) -> Example {
    Example { params, note }
}
