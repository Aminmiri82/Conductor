//! Turn workspace edits into checked changes to the owning files.
mod edit;
mod plan;
pub(crate) mod request_file;
mod request_save;

use edit::record_watch;
pub(crate) use edit::{mutate, rename};
pub(super) use plan::plan_projection;
use plan::read_group;
pub(crate) use request_save::save_linked_request;
