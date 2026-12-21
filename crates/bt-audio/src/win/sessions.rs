use bt_core::win::{OwnedHandle, until_nul};
use bt_num::saturate;
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2,
    eConsole, eRender,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::core::Interface;

use crate::apps::{Process, Session};

pub(crate) fn processes() -> windows::core::Result<Vec<Process>> {
    // SAFETY: the snapshot handle is owned and the entry buffer has its required size.
    unsafe {
        let snapshot = OwnedHandle::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut entry = PROCESSENTRY32W {
            dwSize: saturate(std::mem::size_of::<PROCESSENTRY32W>()),
            ..Default::default()
        };
        Process32FirstW(snapshot.raw(), &raw mut entry)?;
        let mut out = Vec::new();
        loop {
            out.push(Process {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(until_nul(&entry.szExeFile)),
            });
            if Process32NextW(snapshot.raw(), &raw mut entry).is_err() {
                break;
            }
        }
        Ok(out)
    }
}

pub(crate) fn sessions() -> windows::core::Result<Vec<Session>> {
    let enumerator = super::devices::enumerator()?;
    let default = super::devices::default_id(&enumerator, eRender, eConsole);
    // SAFETY: COM is initialized; each index is bounded by its live collection's count.
    unsafe {
        let devices = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut out = Vec::new();
        for index in 0..devices.GetCount()? {
            let device = devices.Item(index)?;
            let is_default = Some(super::devices::device_id(&device)?) == default;
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            for index in 0..sessions.GetCount()? {
                let Ok(session) = sessions.GetSession(index) else {
                    continue;
                };
                if session.GetState().ok() != Some(AudioSessionStateActive) {
                    continue;
                }
                let Ok(control) = session.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                if let Ok(pid) = control.GetProcessId()
                    && pid != 0
                {
                    out.push(Session {
                        pid,
                        default: is_default,
                    });
                }
            }
        }
        Ok(out)
    }
}

pub(crate) fn playing_apps() -> Vec<String> {
    let _com = bt_core::win::Apartment::mta();
    let Ok(processes) = processes() else {
        return Vec::new();
    };
    let Ok(sessions) = sessions() else {
        return Vec::new();
    };
    let mut names: Vec<_> = processes
        .iter()
        .filter(|process| sessions.iter().any(|session| session.pid == process.pid))
        .filter_map(|process| bt_core::settings::normalize_app_name(&process.name).ok())
        .collect();
    names.sort();
    names.dedup();
    names
}
