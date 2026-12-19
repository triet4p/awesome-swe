//! External verifier process and JSON protocol for the workspace.
//!
//! The wire contract lives in [`wire`]: the manifest, context, and
//! result shapes of protocol major 1, their validation, and the
//! published JSON schemas generated from those same types. Process
//! spawning, discovery, and verdict policy belong to later layers
//! that consume this contract; nothing here executes plugin code.

pub mod manifest;
#[cfg(test)]
mod schema_docs_tests;
pub mod wire;
