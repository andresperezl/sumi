//! The command registry. Built once; every consumer looks commands up here.

use crate::schema::{CommandSpec, Scope};
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub struct Registry {
    specs: Vec<CommandSpec>,
    by_name: BTreeMap<&'static str, usize>,
}

static REGISTRY: LazyLock<Registry> = LazyLock::new(|| Registry::from_specs(crate::specs::all()));

impl Registry {
    pub fn global() -> &'static Registry {
        &REGISTRY
    }

    pub fn from_specs(specs: Vec<CommandSpec>) -> Self {
        let mut by_name = BTreeMap::new();
        for (i, s) in specs.iter().enumerate() {
            let dup = by_name.insert(s.name, i);
            assert!(dup.is_none(), "duplicate command {}", s.name);
        }
        Self { specs, by_name }
    }

    pub fn get(&self, name: &str) -> Option<&CommandSpec> {
        self.by_name.get(name).map(|&i| &self.specs[i])
    }

    /// MCP tool name ("render_preview") -> spec.
    pub fn get_by_mcp_name(&self, tool: &str) -> Option<&CommandSpec> {
        self.specs.iter().find(|s| s.mcp_tool_name() == tool)
    }

    /// In registration order: session, gimp, inkscape, local.
    pub fn all(&self) -> &[CommandSpec] {
        &self.specs
    }

    pub fn by_scope(&self, scope: Scope) -> impl Iterator<Item = &CommandSpec> {
        self.specs.iter().filter(move |s| s.scope == scope)
    }

    pub fn mcp_tools(&self) -> impl Iterator<Item = &CommandSpec> {
        self.specs.iter().filter(|s| s.mcp_tool)
    }

    pub fn by_category(&self) -> BTreeMap<&'static str, Vec<&CommandSpec>> {
        let mut m: BTreeMap<&'static str, Vec<&CommandSpec>> = BTreeMap::new();
        for s in &self.specs {
            m.entry(s.category).or_default().push(s);
        }
        m
    }
}
