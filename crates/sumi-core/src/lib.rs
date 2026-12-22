//! The interface every other crate builds against.

pub mod backend;
pub mod disk;
pub mod files;
pub mod guard;
pub mod memory;
pub mod mock;
pub mod paths;
pub mod runtime;
pub mod script;
pub mod sys;
#[doc(hidden)]
pub mod testing;

pub use backend::*;
pub use sumi_protocol::{ErrorCode, SumiError, SumiResult};
