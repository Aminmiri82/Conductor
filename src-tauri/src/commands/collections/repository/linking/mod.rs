//! Publish, open, relocate and detach linked folders.
pub(super) mod credentials;
mod lifecycle;
mod open;

pub use lifecycle::{relink_repository, unlink_repository};
#[cfg(test)]
pub(super) use lifecycle::{relocate, unlink};
#[cfg(test)]
pub(super) use open::{clean_staging, connect_inner, Publish};
#[cfg(test)]
pub(crate) use open::{connect, publish_preview};
pub use open::{open_repository, preview_repository_publish};
