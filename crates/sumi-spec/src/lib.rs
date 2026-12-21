//! Command registry (`schema`, `registry`, `specs`: names, scopes, effects, params, results) and
//! its renderings (`describe`, `search`, `guide`, `validator`).

pub mod describe;
pub mod guide;
pub mod registry;
pub mod schema;
pub mod search;
pub mod specs;
pub mod validator;

pub use registry::Registry;
pub use schema::{
    CATALOG, CommandSpec, DocAccess, Effect, Example, Scope, ScriptAccess, lookup_session,
};
