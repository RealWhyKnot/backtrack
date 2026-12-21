use std::cmp::Ordering;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Stable,
    Beta,
    Dev,
}

impl Kind {
    fn rank(self) -> u8 {
        match self {
            Kind::Dev => 0,
            Kind::Beta => 1,
            Kind::Stable => 2,
        }
    }

    fn from_suffix(suffix: &str) -> Option<Kind> {
        match suffix.to_ascii_lowercase().as_str() {
            "" => Some(Kind::Stable),
            "beta" => Some(Kind::Beta),
            "dev" => Some(Kind::Dev),
            stamp if stamp.len() == 4 && stamp.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
                Some(Kind::Dev)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub numbers: [u32; 4],
    pub kind: Kind,
}

impl Version {
    #[must_use]
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        let (head, suffix) = text.split_once('-').unwrap_or((text, ""));
        let kind = Kind::from_suffix(suffix)?;
        let parts: Vec<&str> = head.split('.').collect();
        let short_ok = suffix.eq_ignore_ascii_case("dev") && (1..=4).contains(&parts.len());
        let count_ok = parts.len() == 4 || short_ok;
        if !count_ok {
            return None;
        }
        let mut numbers = [0u32; 4];
        for (slot, part) in numbers.iter_mut().zip(&parts) {
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            *slot = part.parse().ok()?;
        }
        Some(Version { numbers, kind })
    }

    #[must_use]
    pub fn tag(&self) -> String {
        format!("v{self}")
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Version) -> Ordering {
        (self.numbers, self.kind.rank()).cmp(&(other.numbers, other.kind.rank()))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Version) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch, build] = self.numbers;
        write!(fmt, "{major}.{minor}.{patch}.{build}")?;
        match self.kind {
            Kind::Stable => Ok(()),
            Kind::Beta => fmt.write_str("-beta"),
            Kind::Dev => fmt.write_str("-dev"),
        }
    }
}
