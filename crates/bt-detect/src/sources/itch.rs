use crate::knowledge::{Install, Store};
use crate::sources::Host;

pub(crate) fn scan(host: &dyn Host, out: &mut Vec<Install>) {
    let Some(roaming) = host.roaming_app_data() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(roaming.join("itch").join("apps")) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            out.extend(Install::new(
                &entry.path().to_string_lossy(),
                None,
                Store::Itch,
            ));
        }
    }
}
