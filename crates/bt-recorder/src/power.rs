use std::time::Duration;

use crossbeam_channel::{Sender, bounded};

use crate::Control;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Suspend,
    Resume,
    DisplayOn,
    DisplayOff,
    Disconnected,
    Connected,
    Locked,
    Unlocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    Suspend,
    Wake,
    Nothing,
}

#[derive(Debug, Default)]
pub struct Away {
    asleep: bool,
    elsewhere: bool,
}

impl Away {
    pub fn on(&mut self, notice: Notice) -> PowerAction {
        let was = self.away();
        match notice {
            Notice::Suspend => self.asleep = true,
            Notice::Resume => self.asleep = false,
            Notice::Disconnected => self.elsewhere = true,
            Notice::Connected => self.elsewhere = false,
            Notice::DisplayOn | Notice::Unlocked => {
                return if was {
                    PowerAction::Nothing
                } else {
                    PowerAction::Wake
                };
            }
            Notice::DisplayOff | Notice::Locked => return PowerAction::Nothing,
        }
        match (was, self.away()) {
            (false, true) => PowerAction::Suspend,
            (_, false) if matches!(notice, Notice::Resume | Notice::Connected) => PowerAction::Wake,
            _ => PowerAction::Nothing,
        }
    }

    #[must_use]
    pub fn away(&self) -> bool {
        self.asleep || self.elsewhere
    }
}

#[derive(Clone)]
pub struct Power {
    pub(crate) control: Sender<Control>,
}

impl Power {
    #[must_use]
    pub fn suspend(&self, wait: Duration) -> bool {
        let (done, finished) = bounded(1);
        if self.control.send(Control::Suspend(done)).is_err() {
            return false;
        }
        finished.recv_timeout(wait).is_ok()
    }

    pub fn wake(&self) {
        let _ = self.control.send(Control::Wake);
    }
}

#[cfg(windows)]
pub use win::{SystemNotices, decode};

#[cfg(windows)]
mod win {
    use bt_num::saturate;
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::System::Power::{
        HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
        UnregisterPowerSettingNotification,
    };
    use windows::Win32::System::RemoteDesktop::{
        NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DEVICE_NOTIFY_WINDOW_HANDLE, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND,
        PBT_POWERSETTINGCHANGE, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WTS_CONSOLE_CONNECT,
        WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK,
        WTS_SESSION_UNLOCK,
    };
    use windows::core::GUID;

    use super::Notice;

    const CONSOLE_DISPLAY_STATE: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

    #[must_use]
    pub fn decode(msg: u32, wparam: usize, lparam: isize) -> Option<Notice> {
        match msg {
            WM_POWERBROADCAST => match saturate::<u32, _>(wparam) {
                PBT_APMSUSPEND => Some(Notice::Suspend),
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => Some(Notice::Resume),
                PBT_POWERSETTINGCHANGE => display_state(lparam),
                _ => None,
            },
            WM_WTSSESSION_CHANGE => match saturate::<u32, _>(wparam) {
                WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => Some(Notice::Disconnected),
                WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => Some(Notice::Connected),
                WTS_SESSION_LOCK => Some(Notice::Locked),
                WTS_SESSION_UNLOCK => Some(Notice::Unlocked),
                _ => None,
            },
            _ => None,
        }
    }

    fn display_state(lparam: isize) -> Option<Notice> {
        let setting =
            std::ptr::with_exposed_provenance::<POWERBROADCAST_SETTING>(lparam.cast_unsigned());
        if setting.is_null() {
            return None;
        }
        // SAFETY: Windows sends a POWERBROADCAST_SETTING pointer with PBT_POWERSETTINGCHANGE, and null was ruled out above.
        let (guid, length) = unsafe { ((*setting).PowerSetting, (*setting).DataLength) };
        if guid != CONSOLE_DISPLAY_STATE || length < 4 {
            return None;
        }
        // SAFETY: DataLength is at least 4, so Data holds a u32, read unaligned to be safe.
        let state = unsafe {
            std::ptr::addr_of!((*setting).Data)
                .cast::<u32>()
                .read_unaligned()
        };
        Some(match state {
            0 => Notice::DisplayOff,
            _ => Notice::DisplayOn,
        })
    }

    pub struct SystemNotices {
        hwnd: HWND,
        display: Option<HPOWERNOTIFY>,
        session: bool,
    }

    impl SystemNotices {
        #[must_use]
        pub fn register(hwnd: isize) -> SystemNotices {
            let hwnd = HWND(std::ptr::without_provenance_mut(hwnd.cast_unsigned()));
            let recipient = HANDLE(hwnd.0);
            // SAFETY: `recipient` is our own message window, and the GUID is a static.
            let display = unsafe {
                RegisterPowerSettingNotification(
                    recipient,
                    &CONSOLE_DISPLAY_STATE,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
            }
            .inspect_err(|err| tracing::warn!("couldn't ask for display on and off notices: {err}"))
            .ok();
            // SAFETY: `hwnd` is our own message window.
            let session = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }
                .inspect_err(|err| {
                    tracing::warn!("couldn't ask for sign-in session notices: {err}");
                })
                .is_ok();
            SystemNotices {
                hwnd,
                display,
                session,
            }
        }
    }

    impl Drop for SystemNotices {
        fn drop(&mut self) {
            // SAFETY: each registration is undone once, only if it was made.
            unsafe {
                if let Some(handle) = self.display.take() {
                    let _ = UnregisterPowerSettingNotification(handle);
                }
                if self.session {
                    let _ = WTSUnRegisterSessionNotification(self.hwnd);
                }
            }
        }
    }
}
