use bt_core::art::{Mark, Taskbar, dib};
use bt_num::saturate;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, DestroyIcon, GetSystemMetrics, HICON, LR_DEFAULTCOLOR, SM_CXSMICON,
};
use windows::core::w;

use crate::shell::Look;

pub(super) struct Icons {
    pub(super) taskbar: Taskbar,
    idle: HICON,
    recording: HICON,
    problem: HICON,
}

impl Icons {
    pub(super) fn load(taskbar: Taskbar) -> Result<Icons, String> {
        // SAFETY: GetSystemMetrics only reads a value.
        let size = (unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64)).cast_unsigned();
        let make = |kind| {
            let image = dib(kind, taskbar, size);
            // SAFETY: `image` is a complete icon resource that outlives the call.
            unsafe {
                CreateIconFromResourceEx(
                    &image,
                    true,
                    0x0003_0000,
                    size.cast_signed(),
                    size.cast_signed(),
                    LR_DEFAULTCOLOR,
                )
            }
            .map_err(|err| err.message())
        };
        Ok(Icons {
            taskbar,
            idle: make(Mark::Idle)?,
            recording: make(Mark::Recording)?,
            problem: make(Mark::Problem)?,
        })
    }

    pub(super) fn get(&self, look: Look) -> HICON {
        match look {
            Look::Idle => self.idle,
            Look::Recording => self.recording,
            Look::Problem => self.problem,
        }
    }
}

pub(super) fn current_taskbar() -> Taskbar {
    let mut value = 0u32;
    let mut bytes = saturate::<u32, _>(std::mem::size_of::<u32>());
    // SAFETY: the key path and value name are static, and `value` and `bytes` are writable locals of the declared size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut value).cast()),
            Some(&raw mut bytes),
        )
    };
    if status.is_ok() && value != 0 {
        Taskbar::Light
    } else {
        Taskbar::Dark
    }
}

impl Drop for Icons {
    fn drop(&mut self) {
        // SAFETY: the icons are owned by this struct and destroyed only here.
        unsafe {
            let _ = DestroyIcon(self.idle);
            let _ = DestroyIcon(self.recording);
            let _ = DestroyIcon(self.problem);
        }
    }
}

pub(super) fn fill(target: &mut [u16], value: &str) {
    let wide: Vec<u16> = clip_utf16(value, target.len() - 1).encode_utf16().collect();
    target[..wide.len()].copy_from_slice(&wide);
    target[wide.len()] = 0;
}

pub(super) fn clip_utf16(value: &str, max: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for ch in value.chars() {
        used += ch.len_utf16();
        if used > max {
            break;
        }
        out.push(ch);
    }
    out
}
