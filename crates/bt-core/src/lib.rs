pub use bt_art as art;
pub mod clock;
pub mod file_cache;
pub mod game;
pub mod ipc;
pub mod limits;
pub mod logging;
pub mod media;
pub mod paths;
pub mod perf;
pub mod process;
pub mod settings;
pub mod temp;
pub mod time;
pub mod version;
#[cfg(windows)]
pub mod win;

pub const APP_NAME: &str = "Backtrack";
pub const APP_ID: &str = "backtrack";
