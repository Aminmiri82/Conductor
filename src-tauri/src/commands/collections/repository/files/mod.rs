//! Versioned JSON, portable paths and checked filesystem operations.
pub(super) mod format;
pub(super) mod group;
pub(super) mod paths;
pub(super) mod validation;
pub(super) mod writes;

const MAX_FOLDERS: usize = 10_000;
const MAX_FOLDER_DEPTH: usize = 64;
#[cfg(test)]
mod tests;
