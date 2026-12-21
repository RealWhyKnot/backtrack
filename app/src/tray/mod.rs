mod icons;
mod window;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use bt_core::ipc::{Event, Page};
use bt_core::settings::{HotkeySpec, Hotkeys, Modifier, Settings, Voice};
use bt_num::saturate;
use bt_recorder::{Away, SystemNotices};
use crossbeam_channel::{Receiver, Sender};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIIF_WARNING,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, GetMessageW, MSG, PostMessageW, SetTimer, TranslateMessage,
    USER_TIMER_MAXIMUM, USER_TIMER_MINIMUM, WM_APP,
};

use crate::gamepad::{self, Gamepad};
use crate::launch::Launcher;
use crate::listener::Listener;
use crate::notify::{Toasts, play_save_sound};
use crate::pipe_server::PipeServer;
use crate::prep::Preparer;
use crate::shell::{Flow, Host, HotkeyAction, Input, Note, Shell, TrayView};
use crate::text;

use icons::{Icons, current_taskbar, fill};
use window::{Clashes, create_window, handle_message};

const WM_WAKE: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
const SUSPEND_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);
const HOTKEY_TIMER: usize = 2;

#[derive(Clone)]
pub struct Inbox {
    tx: Sender<Input>,
    hwnd: Arc<AtomicIsize>,
    woken: Arc<AtomicBool>,
}

impl Inbox {
    #[must_use]
    pub fn new() -> (Inbox, Receiver<Input>) {
        let (tx, rx) = crossbeam_channel::unbounded();
        (
            Inbox {
                tx,
                hwnd: Arc::new(AtomicIsize::new(0)),
                woken: Arc::new(AtomicBool::new(false)),
            },
            rx,
        )
    }

    pub fn post(&self, input: Input) {
        if self.tx.send(input).is_err() {
            return;
        }
        if self.woken.swap(true, Ordering::AcqRel) {
            return;
        }
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd != 0 {
            wake(HWND(std::ptr::without_provenance_mut(hwnd.cast_unsigned())));
        }
    }

    pub fn set_timer(&self, id: usize, after: std::time::Duration) {
        let hwnd = self.hwnd.load(Ordering::Acquire);
        if hwnd == 0 {
            return;
        }
        let ms = u32::try_from(after.as_millis())
            .unwrap_or(u32::MAX)
            .clamp(USER_TIMER_MINIMUM, USER_TIMER_MAXIMUM);
        // SAFETY: `hwnd` is our own message window, and SetTimer fails harmlessly once it is gone.
        unsafe {
            SetTimer(
                Some(HWND(std::ptr::without_provenance_mut(hwnd.cast_unsigned()))),
                id,
                ms,
                None,
            );
        }
    }

    fn attach(&self, hwnd: HWND) {
        self.hwnd
            .store(hwnd.0.addr().cast_signed(), Ordering::Release);
    }
}

fn wake(hwnd: HWND) {
    // SAFETY: `hwnd` is our own message window, and PostMessageW fails harmlessly once it is gone.
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_WAKE, WPARAM(0), LPARAM(0));
    }
}

#[derive(Default)]
struct TrayState {
    menu: Vec<crate::shell::MenuEntry>,
    pending: VecDeque<Input>,
    balloon_path: Option<String>,
    readd: bool,
    retheme: bool,
    taskbar_created: u32,
    away: Away,
}

thread_local! {
    static STATE: RefCell<TrayState> = RefCell::new(TrayState::default());
    static SHELL: RefCell<Option<Shell<WinHost>>> = const { RefCell::new(None) };
}

fn queue(input: Input) {
    STATE.with(|state| state.borrow_mut().pending.push_back(input));
}

pub struct WinHost {
    hwnd: HWND,
    icons: Icons,
    icon_added: bool,
    view: Option<TrayView>,
    hotkeys: Vec<i32>,
    taken: Vec<HotkeyAction>,
    hotkeys_changed: bool,
    clashes: Clashes,
    notices: Option<SystemNotices>,
    toasts: Toasts,
    inbox: Inbox,
    server: Option<PipeServer>,
    launcher: Launcher,
    settings_path: PathBuf,
    shortcut: Option<PathBuf>,
    listener: Option<Listener>,
    gamepad: Option<Gamepad>,
    preparer: Option<Preparer>,
}

pub struct HostParts {
    pub inbox: Inbox,
    pub server: Option<PipeServer>,
    pub launcher: Launcher,
    pub settings_path: PathBuf,
    pub shortcut: Option<PathBuf>,
    pub listener: Option<Listener>,
    pub preparer: Option<Preparer>,
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    bt_core::win::guard_callback("tray window", LRESULT(0), || {
        handle_message(hwnd, msg, wparam, lparam)
    })
}

impl WinHost {
    pub fn create(parts: HostParts) -> Result<WinHost, String> {
        let icons = Icons::load(current_taskbar())?;
        let hwnd = create_window()?;
        parts.inbox.attach(hwnd);
        let notices = Some(SystemNotices::register(hwnd.0.addr().cast_signed()));
        Ok(WinHost {
            hwnd,
            icons,
            icon_added: false,
            view: None,
            hotkeys: Vec::new(),
            taken: Vec::new(),
            hotkeys_changed: false,
            clashes: Clashes::default(),
            notices,
            toasts: Toasts::new(crate::install::APP_USER_MODEL_ID),
            inbox: parts.inbox,
            server: parts.server,
            launcher: parts.launcher,
            settings_path: parts.settings_path,
            listener: parts.listener,
            gamepad: None,
            shortcut: parts.shortcut,
            preparer: parts.preparer,
        })
    }

    fn icon_data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: saturate::<u32, _>(std::mem::size_of::<NOTIFYICONDATAW>()),
            hWnd: self.hwnd,
            uID: ICON_ID,
            ..Default::default()
        }
    }

    fn apply_view(&mut self) {
        let Some(view) = self.view.clone() else {
            return;
        };
        let mut data = self.icon_data();
        data.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP;
        data.uCallbackMessage = WM_TRAY;
        data.hIcon = self.icons.get(view.look);
        fill(&mut data.szTip, &view.tooltip);
        // SAFETY: `data` is a fully initialised NOTIFYICONDATAW for our own window.
        unsafe {
            if self.icon_added {
                if Shell_NotifyIconW(NIM_MODIFY, &raw const data).as_bool() {
                    return;
                }
                self.icon_added = false;
            }
            if Shell_NotifyIconW(NIM_ADD, &raw const data).as_bool() {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &raw const data);
                self.icon_added = true;
            } else {
                tracing::warn!(
                    "couldn't add the tray icon yet, will retry when the taskbar comes back"
                );
            }
        }
    }

    fn balloon(&mut self, note: &Note) {
        if !self.icon_added {
            tracing::warn!("no tray icon to show a balloon on: {}", note.title);
            return;
        }
        let mut data = self.icon_data();
        data.uFlags = NIF_INFO;
        fill(&mut data.szInfoTitle, &note.title);
        fill(&mut data.szInfo, &note.body);
        data.dwInfoFlags = NIIF_NOSOUND
            | if note.open.is_some() {
                NIIF_INFO
            } else {
                NIIF_WARNING
            };
        STATE.with(|state| state.borrow_mut().balloon_path.clone_from(&note.open));
        // SAFETY: `data` is a fully initialised NOTIFYICONDATAW for our own window.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &raw const data);
        }
    }

    fn taskbar_restarted(&mut self) {
        self.icon_added = false;
        self.apply_view();
    }

    fn settings_changed(&mut self) {
        let taskbar = current_taskbar();
        if taskbar == self.icons.taskbar {
            return;
        }
        match Icons::load(taskbar) {
            Ok(icons) => {
                self.icons = icons;
                self.apply_view();
            }
            Err(err) => {
                tracing::warn!("couldn't redraw the tray icons for the new taskbar colour: {err}");
            }
        }
    }
}

impl Host for WinHost {
    fn show(&mut self, view: &TrayView) {
        STATE.with(|state| state.borrow_mut().menu.clone_from(&view.menu));
        self.view = Some(view.clone());
        self.apply_view();
    }

    fn register_hotkey(&mut self, action: HotkeyAction, spec: HotkeySpec) -> Result<(), String> {
        let mut modifiers = MOD_NOREPEAT;
        for (on, flag) in [
            (spec.modifiers.has(Modifier::Ctrl), MOD_CONTROL),
            (spec.modifiers.has(Modifier::Alt), MOD_ALT),
            (spec.modifiers.has(Modifier::Shift), MOD_SHIFT),
            (spec.modifiers.has(Modifier::Win), MOD_WIN),
        ] {
            if on {
                modifiers |= flag;
            }
        }
        // SAFETY: `self.hwnd` is our own window, and each hotkey id is registered once.
        unsafe {
            RegisterHotKey(
                Some(self.hwnd),
                action.id(),
                HOT_KEY_MODIFIERS(modifiers.0),
                saturate::<u32, _>(spec.vk),
            )
        }
        .map_err(|err| {
            if !self.taken.contains(&action) {
                self.taken.push(action);
            }
            err.message()
        })?;
        self.taken.retain(|item| *item != action);
        self.hotkeys_changed = true;
        self.hotkeys.push(action.id());
        Ok(())
    }

    fn unregister_hotkeys(&mut self) {
        for id in self.hotkeys.drain(..) {
            // SAFETY: `self.hwnd` is our own window and `id` was registered on it.
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), id);
            }
        }
        self.taken.clear();
        self.hotkeys_changed = true;
    }

    fn notify(&mut self, note: &Note) {
        let installed = self.shortcut.as_ref().is_some_and(|path| path.is_file());
        if installed {
            let inbox = self.inbox.clone();
            let opened: crate::notify::OpenClip =
                Arc::new(move |path| inbox.post(Input::OpenClip(path)));
            match self.toasts.show(note, opened) {
                Ok(()) => return,
                Err(err) => tracing::warn!("toast failed, using a balloon: {err}"),
            }
        }
        self.balloon(note);
    }

    fn play_save_sound(&mut self) {
        play_save_sound();
    }

    fn open_window(&mut self, page: Page, path: Option<String>) -> Result<(), String> {
        self.launcher.open(page, path)
    }

    fn close_window(&mut self) {
        self.launcher.close();
    }

    fn broadcast(&mut self, event: &Event) {
        if let Some(server) = &self.server {
            server.broadcast(event);
        }
    }

    fn load_settings(&mut self) -> Result<Settings, String> {
        Settings::load(&self.settings_path).map_err(|err| {
            tracing::error!("settings: {err}");
            text::settings_broken(&self.settings_path.display().to_string())
        })
    }

    fn apply_start_with_windows(&mut self, enabled: bool) -> Result<(), String> {
        crate::install_win::apply_start_with_windows(enabled)
    }

    fn listen(&mut self, voice: &Voice) {
        if let Some(listener) = &self.listener {
            listener.set(voice);
        }
    }

    fn retry_hotkeys_in(&mut self, after: std::time::Duration) {
        self.inbox.set_timer(HOTKEY_TIMER, after);
    }

    fn watch_gamepad(&mut self, on: bool) {
        if !on && self.gamepad.is_none() {
            return;
        }
        let inbox = self.inbox.clone();
        self.gamepad
            .get_or_insert_with(|| {
                Gamepad::start(
                    gamepad::xinput(),
                    Box::new(move || inbox.post(Input::Hotkey(HotkeyAction::SaveClip))),
                )
            })
            .set(on);
    }

    fn prepare_clip(&mut self, path: &Path) {
        if let Some(preparer) = &self.preparer {
            preparer.add(path);
        }
    }

    fn set_gaming(&mut self, gaming: bool) {
        if let Some(preparer) = &self.preparer {
            preparer.set_gaming(gaming);
        }
    }
}

impl WinHost {
    fn announce_clashes(&mut self, hotkeys: &Hotkeys) {
        if !std::mem::take(&mut self.hotkeys_changed) {
            return;
        }
        let taken = self
            .taken
            .iter()
            .map(|action| (*action, action.keys(hotkeys).trim().to_string()))
            .collect();
        if let Some(note) = self.clashes.note(taken) {
            tracing::info!("telling the user about shortcuts in use: {}", note.body);
            self.notify(&note);
        }
    }
}

impl Drop for WinHost {
    fn drop(&mut self) {
        self.unregister_hotkeys();
        self.notices.take();
        self.gamepad.take();
        self.listener.take();
        if let Some(server) = self.server.take() {
            server.stop();
        }
        if self.icon_added {
            let data = self.icon_data();
            // SAFETY: `data` names the icon this tray added.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &raw const data);
            }
        }
        self.inbox.hwnd.store(0, Ordering::Release);
        // SAFETY: `self.hwnd` was created by this tray and is destroyed only here.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn next_input(rx: &Receiver<Input>) -> Option<Input> {
    STATE
        .with(|state| state.borrow_mut().pending.pop_front())
        .or_else(|| rx.try_recv().ok())
}

fn drain(inbox: &Inbox, rx: &Receiver<Input>) -> Flow {
    inbox.woken.store(false, Ordering::Release);
    while let Some(input) = next_input(rx) {
        let flow = SHELL.with(|cell| cell.borrow_mut().as_mut().map(|shell| shell.handle(input)));
        if flow != Some(Flow::Continue) {
            return Flow::Quit;
        }
    }
    SHELL.with(|cell| {
        if let Some(shell) = cell.borrow_mut().as_mut() {
            let hotkeys = shell.settings().hotkeys.clone();
            shell.host().announce_clashes(&hotkeys);
        }
    });
    let retheme = STATE.with(|state| std::mem::take(&mut state.borrow_mut().retheme));
    if retheme {
        SHELL.with(|cell| {
            if let Some(shell) = cell.borrow_mut().as_mut() {
                shell.host().settings_changed();
            }
        });
    }
    let readd = STATE.with(|state| std::mem::take(&mut state.borrow_mut().readd));
    if readd {
        SHELL.with(|cell| {
            if let Some(shell) = cell.borrow_mut().as_mut() {
                shell.host().taskbar_restarted();
            }
        });
    }
    Flow::Continue
}

#[must_use]
pub fn run(shell: Shell<WinHost>, inbox: &Inbox, rx: &Receiver<Input>) -> Option<Shell<WinHost>> {
    SHELL.with(|cell| *cell.borrow_mut() = Some(shell));
    SHELL.with(|cell| {
        if let Some(shell) = cell.borrow_mut().as_mut() {
            shell.start();
        }
    });
    let mut flow = drain(inbox, rx);
    let mut msg = MSG::default();
    while flow == Flow::Continue {
        // SAFETY: `msg` is a writable MSG on this thread's stack.
        let got = unsafe { GetMessageW(&raw mut msg, None, 0, 0) };
        if got.0 == 0 || got.0 == -1 {
            break;
        }
        // SAFETY: `msg` was just filled in by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
        flow = drain(inbox, rx);
    }
    SHELL.with(|cell| cell.borrow_mut().take())
}
