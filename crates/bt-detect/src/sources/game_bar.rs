use crate::sources::{Hive, Host};

const STORE: &str = r"System\GameConfigStore\Children";

pub(crate) fn scan(host: &dyn Host) -> Vec<String> {
    host.subkeys(Hive::CurrentUser, STORE)
        .into_iter()
        .filter_map(|child| {
            host.string(
                Hive::CurrentUser,
                &format!(r"{STORE}\{child}"),
                "MatchedExeFullPath",
            )
        })
        .filter(|path| !path.trim().is_empty())
        .collect()
}
