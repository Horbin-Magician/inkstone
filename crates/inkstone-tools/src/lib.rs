//! The stdio bridge uses only the typed catalog. File access and proposal
//! generation are compiled into the desktop workspace.
pub mod request;
pub use request::{Call, Definition};

#[cfg(feature = "notebook")]
mod notebook;
#[cfg(feature = "notebook")]
pub use notebook::*;
