use std::io::Write;

use windows::Win32::Foundation::{HWND, INVALID_HANDLE_VALUE};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND,
    MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::HSTRING;

fn has_output() -> bool {
    let valid = || {
        // SAFETY: GetStdHandle only reads the process's standard handle.
        let handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        handle.is_ok_and(|raw| !raw.is_invalid() && raw != INVALID_HANDLE_VALUE)
    };
    // SAFETY: AttachConsole takes no pointers and fails harmlessly when there is no parent console.
    valid() || (unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_ok() && valid())
}

pub fn message_box(text: &str, error: bool) {
    show_message_box(None, text, error);
}

pub fn message_box_over(owner: isize, text: &str, error: bool) {
    let owner = HWND(std::ptr::with_exposed_provenance_mut(owner.cast_unsigned()));
    show_message_box(Some(owner), text, error);
}

fn show_message_box(owner: Option<HWND>, text: &str, error: bool) {
    let icon: MESSAGEBOX_STYLE = if error {
        MB_ICONERROR
    } else {
        MB_ICONINFORMATION
    };
    // SAFETY: both HSTRINGs outlive the call and `owner` is a window on this thread or none.
    unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(text),
            &HSTRING::from(crate::text::WINDOW_TITLE),
            MB_OK | icon | MB_SETFOREGROUND,
        );
    }
}

pub fn report(result: &Result<String, String>) -> i32 {
    let (text, code) = match &result {
        Ok(text) => (text.as_str(), 0),
        Err(text) => (text.as_str(), 1),
    };
    if code == 0 {
        tracing::info!("{text}");
    } else {
        tracing::error!("{text}");
    }
    if !has_output() {
        message_box(text, code != 0);
    } else if code == 0 {
        let _ = writeln!(std::io::stdout(), "{text}");
    } else {
        let _ = writeln!(std::io::stderr(), "{text}");
    }
    code
}

#[must_use]
pub fn print(text: &str) -> bool {
    has_output() && writeln!(std::io::stdout(), "{text}").is_ok()
}

pub fn calm_this_thread() {
    bt_core::win::thread_background();
}

pub fn set_app_id(id: &str) {
    // SAFETY: the id HSTRING outlives the call.
    if let Err(err) = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(id)) } {
        tracing::warn!("app id: {err}");
    }
}

pub fn let_others_take_focus() {
    // SAFETY: AllowSetForegroundWindow takes no pointers.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}
