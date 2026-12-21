use serde::Serialize;

use super::General;

pub const DEBUG_ENV: &str = "BACKTRACK_DEBUG";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct DebugMode {
    pub on: bool,
    pub default: bool,
    pub forced: Option<bool>,
}

impl DebugMode {
    #[must_use]
    pub fn decide(setting: Option<bool>, forced: Option<bool>, default: bool) -> DebugMode {
        DebugMode {
            on: forced.or(setting).unwrap_or(default),
            default,
            forced,
        }
    }
}

#[must_use]
pub fn debug_by_default() -> bool {
    cfg!(debug_assertions) || !crate::version::is_release()
}

#[must_use]
pub fn parse_debug_override(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

impl General {
    #[must_use]
    pub fn debug_mode(&self) -> DebugMode {
        let forced = std::env::var(DEBUG_ENV)
            .ok()
            .and_then(|value| parse_debug_override(&value));
        DebugMode::decide(self.debug, forced, debug_by_default())
    }
}
