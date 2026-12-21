use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    pub pid: u32,
    pub exe: String,
    pub name: String,
    pub window: isize,
    pub score: i32,
    pub reasons: Vec<String>,
}

impl Game {
    #[must_use]
    pub fn exe_name(&self) -> &str {
        self.exe.rsplit(['\\', '/']).next().unwrap_or(&self.exe)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub pid: u32,
    pub exe: String,
    pub name: String,
    pub score: i32,
    pub reasons: Vec<String>,
    pub is_game: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DetectEvent {
    Started { game: Game },
    Ended { game: Game },
}
