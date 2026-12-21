use std::path::PathBuf;

use bt_core::win::{known_folder, until_nul, wide};
use bt_num::saturate;
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    REG_SAM_FLAGS, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows::Win32::UI::Shell::{FOLDERID_ProgramData, FOLDERID_RoamingAppData};
use windows::core::{PCWSTR, PWSTR};

use super::MAX_PATH_UNITS;
use crate::sources::{Hive, Host};

const DRIVE_FIXED: u32 = 3;

pub(crate) struct RegistryHost;

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is owned by this guard and closed only here.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open_key(hive: Hive, path: &str) -> Option<Key> {
    let (root, view): (HKEY, REG_SAM_FLAGS) = match hive {
        Hive::CurrentUser => (HKEY_CURRENT_USER, REG_SAM_FLAGS(0)),
        Hive::LocalMachine => (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        Hive::LocalMachine32 => (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
    };
    let path = wide(path);
    let mut key = HKEY::default();
    let status =
        // SAFETY: `path` is NUL-terminated, and `key` is a writable local.
        unsafe { RegOpenKeyExW(root, PCWSTR(path.as_ptr()), None, KEY_READ | view, &raw mut key) };
    (status == ERROR_SUCCESS).then_some(Key(key))
}

fn read_string(key: &Key, name: &str) -> Option<String> {
    let name = wide(name);
    let mut buffer: Vec<u16> = vec![0; 512];
    loop {
        let mut bytes = saturate::<u32, _>(buffer.len() * 2);
        // SAFETY: `buffer` holds `bytes` bytes, and `name` is NUL-terminated.
        let status = unsafe {
            RegGetValueW(
                key.0,
                PCWSTR::null(),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&raw mut bytes),
            )
        };
        if status == ERROR_MORE_DATA && buffer.len() < MAX_PATH_UNITS {
            buffer.resize(
                (saturate::<usize, _>(bytes) / 2 + 1).max(buffer.len() * 2),
                0,
            );
            continue;
        }
        if status != ERROR_SUCCESS {
            return None;
        }
        let units = until_nul(&buffer[..(saturate::<usize, _>(bytes) / 2).min(buffer.len())]);
        return Some(String::from_utf16_lossy(units));
    }
}

impl Host for RegistryHost {
    fn subkeys(&self, hive: Hive, path: &str) -> Vec<String> {
        let Some(key) = open_key(hive, path) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut name = vec![0u16; 256];
        let mut index = 0;
        loop {
            let mut length = saturate::<u32, _>(name.len());
            // SAFETY: `name` holds `length` u16s, and `key` is open.
            let status = unsafe {
                RegEnumKeyExW(
                    key.0,
                    index,
                    Some(PWSTR(name.as_mut_ptr())),
                    &raw mut length,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if status == ERROR_NO_MORE_ITEMS {
                break;
            }
            index += 1;
            if status == ERROR_SUCCESS {
                out.push(String::from_utf16_lossy(
                    &name[..saturate::<usize, _>(length)],
                ));
            }
        }
        out
    }

    fn strings(&self, hive: Hive, path: &str, names: &[&str]) -> Vec<Option<String>> {
        match open_key(hive, path) {
            Some(key) => names.iter().map(|name| read_string(&key, name)).collect(),
            None => names.iter().map(|_| None).collect(),
        }
    }

    fn program_data(&self) -> Option<PathBuf> {
        known_folder(&FOLDERID_ProgramData)
    }

    fn roaming_app_data(&self) -> Option<PathBuf> {
        known_folder(&FOLDERID_RoamingAppData)
    }

    fn fixed_drives(&self) -> Vec<PathBuf> {
        // SAFETY: GetLogicalDrives takes no arguments.
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|bit| mask & (1 << bit) != 0)
            .map(|bit| format!("{}:\\", char::from(b'A' + bit)))
            // SAFETY: the wide root string lives until the end of the statement.
            .filter(|root| unsafe { GetDriveTypeW(PCWSTR(wide(root).as_ptr())) } == DRIVE_FIXED)
            .map(PathBuf::from)
            .collect()
    }
}
