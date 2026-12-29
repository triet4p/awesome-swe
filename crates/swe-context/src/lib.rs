//! Changed set, file index, imports, and language detection for the workspace.

pub mod budget;
pub mod cargo_graph;
pub mod change_content;
pub mod commit_stats;
pub mod discovery;
pub mod git;
pub mod git_command;
pub mod inventory;
pub mod python;
pub mod rust_imports;
pub mod scope_diff;
pub mod snapshot;
pub(crate) mod snapshot_git;
pub mod worktree;
