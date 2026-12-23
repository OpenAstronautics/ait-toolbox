#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::ObservedChild;
#[cfg(windows)]
pub(super) use windows::*;

#[cfg(not(windows))]
mod portable;
#[cfg(not(windows))]
pub(super) use portable::*;
#[cfg(not(windows))]
pub type ObservedChild = std::process::Child;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FileIdentity {
    volume: u64,
    file_id: [u8; 16],
}
