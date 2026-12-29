//! Bindings, baseline, exceptions, and scope for the workspace.

pub mod change_hygiene;
pub mod cpp_floor;
pub mod edge_policy;
pub mod exceptions;
pub mod java_floor;
pub mod profile;
pub mod protected_inputs;
pub mod python_floor;
pub mod rust_floor;
pub mod schema_description;
#[cfg(test)]
mod schema_docs_tests;
pub mod scope;
