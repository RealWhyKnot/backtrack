pub(crate) fn normalize(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"').trim();
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        match ch {
            '/' => out.push('\\'),
            ascii if ascii.is_ascii() => out.push(ascii.to_ascii_lowercase()),
            other => out.extend(other.to_lowercase()),
        }
    }
    while out.len() > 3 && out.ends_with('\\') {
        out.pop();
    }
    out
}

pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub(crate) fn stem(path: &str) -> &str {
    let name = file_name(path);
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

pub(crate) fn is_inside(path: &str, folder: &str) -> bool {
    path.len() > folder.len()
        && path.starts_with(folder)
        && (folder.ends_with('\\') || path.as_bytes()[folder.len()] == b'\\')
}

pub(crate) fn ends_with_part(path: &str, suffix: &str) -> bool {
    path.ends_with(suffix)
        && (path.len() == suffix.len() || path.as_bytes()[path.len() - suffix.len() - 1] == b'\\')
}

pub(crate) fn depth(folder: &str) -> usize {
    folder.split('\\').filter(|part| !part.is_empty()).count()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UserList {
    entries: Vec<String>,
}

impl UserList {
    pub(crate) fn new(entries: &[String]) -> UserList {
        UserList {
            entries: entries
                .iter()
                .map(|entry| normalize(entry))
                .filter(|entry| !entry.is_empty())
                .collect(),
        }
    }

    pub(crate) fn matches(&self, path: &str) -> bool {
        let name = file_name(path);
        let stem = stem(name);
        self.entries.iter().any(|entry| {
            if entry.contains('\\') {
                path.contains(entry.as_str())
            } else {
                entry == name || entry == stem
            }
        })
    }
}
