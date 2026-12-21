#[cfg(windows)]
pub(crate) fn display_drivers() -> String {
    use bt_core::win::{until_nul, wide};
    use bt_num::saturate;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::PCWSTR;

    const DISPLAY_CLASS: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    const SLOTS: u32 = 32;

    let value = wide("DriverVersion");
    let mut found = Vec::new();
    for slot in 0..SLOTS {
        let key = wide(format!(r"{DISPLAY_CLASS}\{slot:04}"));
        let mut buffer = [0u16; 128];
        let mut bytes = saturate::<u32, _>(size_of_val(&buffer));
        // SAFETY: `key` and `value` are NUL-terminated, and `buffer` holds `bytes` bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(key.as_ptr()),
                PCWSTR(value.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&raw mut bytes),
            )
        };
        if status == ERROR_SUCCESS {
            let units = (saturate::<usize, _>(bytes) / 2).min(buffer.len());
            found.push(String::from_utf16_lossy(until_nul(&buffer[..units])));
        }
    }
    if found.is_empty() {
        tracing::debug!("no display driver versions found under {DISPLAY_CLASS}");
    }
    found.join(",")
}

#[cfg(not(windows))]
pub(crate) fn display_drivers() -> String {
    String::new()
}
