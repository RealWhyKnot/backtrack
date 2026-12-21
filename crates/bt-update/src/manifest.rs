pub(crate) const MANIFEST_LIMIT: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expected {
    pub sha256: String,
    pub size: u64,
}

pub(crate) fn parse_integrity(text: &str, name: &str) -> Result<Expected, String> {
    for line in text.trim_start_matches('\u{feff}').lines() {
        let row = line.trim_end_matches('\r');
        if row.trim().is_empty() || row.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = row.split('\t').collect();
        if fields.len() != 3 || fields[2] != name {
            continue;
        }
        let sha256 = fields[0].trim().to_ascii_lowercase();
        if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!("the checksum for {name} isn't 64 hex characters"));
        }
        let size = fields[1].trim();
        if size.is_empty() || !size.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!("the size for {name} isn't a number"));
        }
        let size: u64 = size
            .parse()
            .map_err(|error| format!("the size for {name} is too large: {error}"))?;
        if size == 0 {
            return Err(format!("the size for {name} is zero"));
        }
        return Ok(Expected { sha256, size });
    }
    Err(format!("the checksum list has no row for {name}"))
}
