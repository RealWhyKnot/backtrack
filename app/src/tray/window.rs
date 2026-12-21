use bt_num::{saturate, truncate};
use bt_recorder::PowerAction;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{NIN_BALLOONUSERCLICK, NIN_SELECT};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetCursorPos,
    KillTimer, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassExW, RegisterWindowMessageW,
    SetForegroundWindow, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx,
    WINDOW_EX_STYLE, WM_CLOSE, WM_CONTEXTMENU, WM_ENDSESSION, WM_HOTKEY, WM_NULL,
    WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{HSTRING, PCWSTR, w};

use super::{
    HOTKEY_TIMER, NIN_KEYSELECT, SHELL, STATE, SUSPEND_WAIT, WM_TRAY, WM_WAKE, queue, wake,
    window_proc,
};
use crate::shell::{HotkeyAction, Input, MenuItem, Note};
use crate::text;
use crate::updater::UpdateInput;

pub(super) fn handle_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_WAKE => LRESULT(0),
        WM_CLOSE => {
            queue(Input::Menu(MenuItem::Quit));
            wake(hwnd);
            LRESULT(0)
        }
        WM_TRAY => {
            let event = truncate::<u32, _>(lparam.0) & 0xffff;
            match event {
                NIN_SELECT | NIN_KEYSELECT => queue(Input::Menu(MenuItem::OpenLibrary)),
                WM_CONTEXTMENU => show_menu(hwnd),
                NIN_BALLOONUSERCLICK => {
                    if let Some(path) = STATE.with(|state| state.borrow_mut().balloon_path.take()) {
                        queue(Input::OpenClip(path));
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if let Some(action) = HotkeyAction::from_id(saturate::<i32, _>(wparam.0)) {
                queue(Input::Hotkey(action));
            }
            LRESULT(0)
        }
        WM_TIMER => {
            // SAFETY: `hwnd` is the window the timer was set on.
            unsafe {
                let _ = KillTimer(Some(hwnd), wparam.0);
            }
            queue(if wparam.0 == HOTKEY_TIMER {
                Input::RetryHotkeys
            } else {
                Input::Update(UpdateInput::Timer)
            });
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            system_notice(msg, wparam, lparam);
            LRESULT(1)
        }
        WM_WTSSESSION_CHANGE => {
            system_notice(msg, wparam, lparam);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            STATE.with(|state| state.borrow_mut().retheme = true);
            // SAFETY: the arguments are the ones Windows passed to this window procedure.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                end_session();
            }
            LRESULT(0)
        }
        _ => {
            let created = STATE.with(|state| state.borrow().taskbar_created);
            if created != 0 && msg == created {
                STATE.with(|state| state.borrow_mut().readd = true);
                return LRESULT(0);
            }
            // SAFETY: the arguments are the ones Windows passed to this window procedure.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

fn end_session() {
    tracing::info!("Windows is signing out, shutting down");
    let shell = SHELL.with(|cell| cell.try_borrow_mut().map(|mut slot| slot.take()));
    match shell {
        Ok(Some(shell)) => drop(shell.finish()),
        Ok(None) => {}
        Err(_) => {
            tracing::warn!(
                "Windows is signing out while the tray is busy, pausing the recorder before exiting"
            );
            if let Some(power) = crate::recorder::power()
                && !power.suspend(SUSPEND_WAIT)
            {
                tracing::warn!(
                    "the recorder didn't pause within {} ms",
                    SUSPEND_WAIT.as_millis()
                );
            }
        }
    }
    bt_core::logging::flush();
    std::process::exit(0);
}

fn system_notice(msg: u32, wparam: WPARAM, lparam: LPARAM) {
    let Some(notice) = bt_recorder::decode(msg, wparam.0, lparam.0) else {
        return;
    };
    let action = STATE.with(|state| state.borrow_mut().away.on(notice));
    tracing::info!("system notice: {notice:?}, recorder action: {action:?}");
    let Some(power) = crate::recorder::power() else {
        return;
    };
    match action {
        PowerAction::Suspend => {
            if !power.suspend(SUSPEND_WAIT) {
                tracing::warn!(
                    "the recorder didn't pause within {} ms",
                    SUSPEND_WAIT.as_millis()
                );
            }
        }
        PowerAction::Wake => power.wake(),
        PowerAction::Nothing => {}
    }
}

#[derive(Default)]
pub(super) struct Clashes {
    announced: Vec<(HotkeyAction, String)>,
}

impl Clashes {
    pub(super) fn note(&mut self, taken: Vec<(HotkeyAction, String)>) -> Option<Note> {
        let known = !taken.is_empty() && taken.iter().all(|entry| self.announced.contains(entry));
        self.announced = taken;
        if known {
            return None;
        }
        clash_note(&self.announced)
    }
}

pub(super) fn clash_note(taken: &[(HotkeyAction, String)]) -> Option<Note> {
    let named = |(action, keys): &(HotkeyAction, String)| {
        (text::hotkey_action_name(action.key()), keys.clone())
    };
    let listed = |taken: &(HotkeyAction, String)| {
        let (action, keys) = named(taken);
        format!("{keys} for {action}")
    };
    let (title, body) = match taken {
        [] => return None,
        [one] => {
            let (action, keys) = named(one);
            ("Shortcut in use", text::hotkey_taken(action, &keys))
        }
        [rest @ .., last] => {
            let rest: Vec<String> = rest.iter().map(listed).collect();
            (
                "Shortcuts in use",
                format!(
                    "{} and {} are in use by other apps. Pick other shortcuts in Settings.",
                    rest.join(", "),
                    listed(last)
                ),
            )
        }
    };
    Some(Note {
        title: title.into(),
        body,
        open: None,
    })
}

fn show_menu(hwnd: HWND) {
    let entries = STATE.with(|state| state.borrow().menu.clone());
    if entries.is_empty() {
        return;
    }
    // SAFETY: the menu is created and destroyed in this block, and each label HSTRING outlives its AppendMenuW call.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        for entry in &entries {
            if entry.separator_before {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                saturate::<usize, _>(entry.item.id()),
                &HSTRING::from(entry.label.as_str()),
            );
        }
        let mut point = POINT::default();
        let _ = GetCursorPos(&raw mut point);
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN).0,
            point.x,
            point.y,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        if let Some(item) = MenuItem::from_id(chosen.0.cast_unsigned()) {
            queue(Input::Menu(item));
        }
    }
}

pub(super) fn create_window() -> Result<HWND, String> {
    // SAFETY: `window_proc` and the class name are static, and the window is owned by the tray until DestroyWindow.
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|err| err.message())?;
        let class = w!("BacktrackTray");
        let wc = WNDCLASSEXW {
            cbSize: saturate::<u32, _>(std::mem::size_of::<WNDCLASSEXW>()),
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&raw const wc) == 0 {
            return Err(windows::core::Error::from_thread().message());
        }
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        STATE.with(|state| state.borrow_mut().taskbar_created = taskbar_created);
        CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0),
            class,
            &HSTRING::from(text::WINDOW_TITLE),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|err| err.message())
    }
}
