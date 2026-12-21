mod check;
mod feed;
pub mod helper;
mod manifest;
pub mod package;
mod select;
mod staging;
mod version;
#[cfg(windows)]
pub mod win;

pub use check::{Digest, NetError, Outcome, Request, Staged, Transport, fetch, find, verify};
pub use feed::{DEFAULT_FEED, FEED_VARIABLE, feed_url};
pub use manifest::Expected;
pub use package::Package;
pub use select::{Channel, Offer};
pub use staging::{Finished, Pending, Staging, State};
pub use version::{Kind, Version};
