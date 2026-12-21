use crate::limits::{EXTRA_APP_NAME_MAX, EXTRA_APPS_MAX};

pub fn normalize_app_name(input: &str) -> Result<String, String> {
    let name = input.trim().to_lowercase();
    if name.is_empty() {
        return Ok(name);
    }
    if name
        .chars()
        .any(|letter| letter < ' ' || "<>:\"/\\|?*".contains(letter))
    {
        return Err("Use an app name without a path or special characters.".into());
    }
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    if stem.is_empty() || stem.ends_with(['.', ' ']) {
        return Err("Enter an app name, like Discord.exe.".into());
    }
    let name = format!("{stem}.exe");
    if name.chars().count() > EXTRA_APP_NAME_MAX {
        return Err(format!(
            "App names can have up to {EXTRA_APP_NAME_MAX} characters, including .exe."
        ));
    }
    Ok(name)
}

pub fn normalize_extra_apps(names: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for input in names {
        let name = normalize_app_name(input)?;
        if !name.is_empty() && !out.contains(&name) {
            out.push(name);
            if out.len() > EXTRA_APPS_MAX {
                return Err(format!("You can add up to {EXTRA_APPS_MAX} apps."));
            }
        }
    }
    Ok(out)
}

pub(super) fn deserialize<'de, De: serde::Deserializer<'de>>(
    deserializer: De,
) -> Result<Vec<String>, De::Error> {
    let names = <Vec<String> as serde::Deserialize>::deserialize(deserializer)?;
    normalize_extra_apps(&names).map_err(serde::de::Error::custom)
}

pub(super) fn serialize<Ser: serde::Serializer>(
    names: &[String],
    serializer: Ser,
) -> Result<Ser::Ok, Ser::Error> {
    let normalized = normalize_extra_apps(names).map_err(serde::ser::Error::custom)?;
    serde::Serialize::serialize(&normalized, serializer)
}
