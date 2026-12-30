use std::cell::Cell;
use std::rc::Rc;

use bt_num::truncate;
use tao::event::{ElementState, MouseButton};
use tao::event_loop::EventLoopBuilder;
use tao::platform::windows::{EventLoopBuilderExtWindows, WindowExtWindows};
use tao::window::Window;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::Touch::{RegisterTouchWindow, TWF_WANTPALM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageExtraInfo, MSG, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

#[derive(Clone, Copy)]
struct Click {
    window: HWND,
    button: MouseButton,
    state: ElementState,
    position: (f64, f64),
}

impl Click {
    fn from_message(msg: &MSG) -> Option<Self> {
        let button = match msg.message {
            WM_LBUTTONDOWN | WM_LBUTTONUP => MouseButton::Left,
            WM_RBUTTONDOWN | WM_RBUTTONUP => MouseButton::Right,
            WM_MBUTTONDOWN | WM_MBUTTONUP => MouseButton::Middle,
            WM_XBUTTONDOWN | WM_XBUTTONUP => MouseButton::Other(truncate(msg.wParam.0 >> 16)),
            _ => return None,
        };
        let state = match msg.message {
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => ElementState::Released,
            _ => ElementState::Pressed,
        };
        let pos_x = truncate::<i16, _>(msg.lParam.0);
        let pos_y = truncate::<i16, _>(msg.lParam.0 >> 16);
        Some(Self {
            window: msg.hwnd,
            button,
            state,
            position: (f64::from(pos_x), f64::from(pos_y)),
        })
    }
}

#[derive(Default)]
pub(crate) struct PageButtons {
    current: Rc<Cell<Option<Click>>>,
    receives_touch: bool,
}

impl PageButtons {
    pub(crate) fn listen<UserEvent: 'static>(builder: &mut EventLoopBuilder<UserEvent>) -> Self {
        let input = Self::default();
        let current = Rc::clone(&input.current);
        builder.with_msg_hook(move |raw| {
            // SAFETY: Tao passes a live MSG for the duration of the message hook.
            let msg = unsafe { &*raw.cast::<MSG>() };
            current.set(Click::from_message(msg));
            false
        });
        input
    }

    pub(crate) fn register(&mut self, window: &Window) {
        let handle = HWND(std::ptr::with_exposed_provenance_mut(
            window.hwnd().cast_unsigned(),
        ));
        // SAFETY: the editor owns this live window on the calling thread.
        match unsafe { RegisterTouchWindow(handle, TWF_WANTPALM) } {
            Ok(()) => self.receives_touch = true,
            Err(error) => tracing::debug!(%error, "couldn't register the editor for touch input"),
        }
    }

    pub(super) fn is_duplicate(&self, extra: usize) -> bool {
        self.receives_touch && extra & 0xffff_ff80 == 0xff51_5780
    }

    pub(crate) fn position(
        &self,
        window: &Window,
        button: MouseButton,
        state: ElementState,
        fallback: (f64, f64),
    ) -> Option<(f64, f64)> {
        let click = self.current.take();
        // SAFETY: this reads only the current UI thread's message metadata.
        if self.is_duplicate(unsafe { GetMessageExtraInfo() }.0.cast_unsigned()) {
            return None;
        }
        let matching = click.filter(|event| {
            event.window.0.addr() == window.hwnd().cast_unsigned()
                && event.button == button
                && event.state == state
        });
        Some(matching.map_or(fallback, |event| event.position))
    }
}
