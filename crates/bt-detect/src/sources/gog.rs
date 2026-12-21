use crate::knowledge::{Install, Store};
use crate::sources::{Hive, Host};

const GAMES: &str = r"SOFTWARE\GOG.com\Games";

pub(crate) fn scan(host: &dyn Host, out: &mut Vec<Install>) {
    for id in host.subkeys(Hive::LocalMachine32, GAMES) {
        let key = format!(r"{GAMES}\{id}");
        let values = host.strings(Hive::LocalMachine32, &key, &["path", "gameName"]);
        if let [Some(path), name] = values.as_slice() {
            out.extend(Install::new(path, name.as_deref(), Store::Gog));
        }
    }
}
