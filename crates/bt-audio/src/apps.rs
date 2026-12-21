#[derive(Clone, Debug)]
pub(crate) struct Process {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Session {
    pub pid: u32,
    pub default: bool,
}

pub(crate) fn within(pid: u32, root: u32, processes: &[Process]) -> bool {
    let mut at = pid;
    for _ in 0..=processes.len() {
        if at == root {
            return true;
        }
        let Some(process) = processes.iter().find(|process| process.pid == at) else {
            return false;
        };
        if process.parent == at || process.parent == 0 {
            return false;
        }
        at = process.parent;
    }
    false
}

pub(crate) fn roots(names: &[String], processes: &[Process]) -> Vec<u32> {
    let selected: Vec<_> = processes
        .iter()
        .filter(|process| {
            names
                .iter()
                .any(|name| name == &process.name.to_lowercase())
        })
        .collect();
    selected
        .iter()
        .filter(|process| {
            !selected
                .iter()
                .any(|other| process.pid != other.pid && within(process.pid, other.pid, processes))
        })
        .map(|process| process.pid)
        .collect()
}

pub(crate) fn overlaps(root: u32, game: u32, processes: &[Process]) -> bool {
    within(root, game, processes) || within(game, root, processes)
}

pub(crate) fn on_default(root: u32, processes: &[Process], sessions: &[Session]) -> bool {
    sessions
        .iter()
        .any(|session| session.default && within(session.pid, root, processes))
}
