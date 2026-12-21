use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;

use bt_core::win::guard_callback;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT};

type Hooks = RefCell<Vec<(HWINEVENTHOOK, Rc<dyn Fn()>)>>;

thread_local! {
    static HOOKS: Hooks = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn foreground_changed(
    hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    let callback = HOOKS.with(|hooks| {
        hooks
            .borrow()
            .iter()
            .find(|(known, _)| *known == hook)
            .map(|(_, callback)| Rc::clone(callback))
    });
    if let Some(callback) = callback {
        guard_callback("foreground hook", (), || callback());
    }
}

pub struct ForegroundWatch {
    hook: HWINEVENTHOOK,
    _thread_bound: PhantomData<*const ()>,
}

impl ForegroundWatch {
    pub fn install(on_change: Box<dyn Fn() + Send + 'static>) -> Result<ForegroundWatch, String> {
        // SAFETY: `foreground_changed` is a plain extern "system" fn that stays loaded for the whole process.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(foreground_changed),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_invalid() {
            return Err("Could not watch for window focus changes".into());
        }
        let on_change: Box<dyn Fn()> = on_change;
        let callback: Rc<dyn Fn()> = Rc::from(on_change);
        HOOKS.with(|hooks| hooks.borrow_mut().push((hook, callback)));
        Ok(ForegroundWatch {
            hook,
            _thread_bound: PhantomData,
        })
    }
}

impl Drop for ForegroundWatch {
    fn drop(&mut self) {
        // SAFETY: the hook is owned by this watch and unhooked only here.
        unsafe {
            let _ = UnhookWinEvent(self.hook);
        }
        HOOKS.with(|hooks| hooks.borrow_mut().retain(|(known, _)| *known != self.hook));
    }
}
