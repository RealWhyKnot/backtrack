#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Win,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers(u8);

impl Modifiers {
    #[must_use]
    pub fn with(self, modifier: Modifier) -> Modifiers {
        Modifiers(self.0 | Modifiers::bit(modifier))
    }

    #[must_use]
    pub fn has(self, modifier: Modifier) -> bool {
        self.0 & Modifiers::bit(modifier) != 0
    }

    fn bit(modifier: Modifier) -> u8 {
        match modifier {
            Modifier::Ctrl => 1,
            Modifier::Alt => 2,
            Modifier::Shift => 4,
            Modifier::Win => 8,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HotkeySpec {
    pub modifiers: Modifiers,
    pub vk: u16,
}

pub fn parse_hotkey(text: &str) -> Result<HotkeySpec, String> {
    let mut spec = HotkeySpec::default();
    let parts: Vec<&str> = text
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let Some((key, mods)) = parts.split_last() else {
        return Err("Press a key for the shortcut.".into());
    };
    for modifier in mods {
        match modifier.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => spec.modifiers = spec.modifiers.with(Modifier::Ctrl),
            "alt" => spec.modifiers = spec.modifiers.with(Modifier::Alt),
            "shift" => spec.modifiers = spec.modifiers.with(Modifier::Shift),
            "win" | "windows" => spec.modifiers = spec.modifiers.with(Modifier::Win),
            _ => {
                return Err(format!(
                    "{modifier} isn't a modifier. Use Ctrl, Alt, Shift or Win."
                ));
            }
        }
    }
    let upper = key.to_ascii_uppercase();
    let function = upper
        .strip_prefix('F')
        .and_then(|num| num.parse::<u16>().ok())
        .filter(|num| (1..=24).contains(num));
    let numpad = upper
        .strip_prefix("NUM")
        .filter(|num| num.len() == 1)
        .and_then(|num| num.parse::<u16>().ok());
    let numbered = function
        .map(|num| 0x6F + num)
        .or(numpad.map(|num| 0x60 + num));
    spec.vk = match numbered {
        Some(vk) => vk,
        None => match upper.as_str() {
            single if single.len() == 1 && single.chars().all(|ch| ch.is_ascii_alphanumeric()) => {
                u16::from(single.as_bytes()[0])
            }
            "PRINTSCREEN" | "PRTSC" => 0x2C,
            "SCROLLLOCK" => 0x91,
            "PAUSE" => 0x13,
            "INSERT" | "INS" => 0x2D,
            "DELETE" | "DEL" => 0x2E,
            "HOME" => 0x24,
            "END" => 0x23,
            "PAGEUP" | "PGUP" => 0x21,
            "PAGEDOWN" | "PGDN" => 0x22,
            "SPACE" => 0x20,
            _ => return Err(format!("{key} isn't a key Backtrack knows.")),
        },
    };
    let lone_ok = (0x70..=0x87).contains(&spec.vk) || [0x2C, 0x91, 0x13].contains(&spec.vk);
    let strong = [Modifier::Ctrl, Modifier::Alt, Modifier::Win];
    if !(strong.iter().any(|modifier| spec.modifiers.has(*modifier)) || lone_ok) {
        return Err(
            "Add Ctrl, Alt or Win, or use a function key, so typing doesn't set it off.".into(),
        );
    }
    Ok(spec)
}
