use std::sync::Arc;
use std::time::Instant;

use pageframe::events::{
    Code, ImeEvent, Key, KeyEvent, KeyState, Location, Modifiers, MouseEventButton, NamedKey,
    WheelDelta,
};
use pageframe::host::{
    ColorScheme, CursorIcon as PageCursor, HostConfig, HostEvent, HostInputEvent, PageframeHost,
    Url,
};
use tao::dpi::{LogicalPosition, PhysicalPosition};
use tao::event::{ElementState, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent};
use tao::keyboard::{Key as TaoKey, KeyCode, KeyLocation, ModifiersState};
use tao::window::{CursorIcon, Window};

#[path = "page_buttons.rs"]
mod page_buttons;
use crate::surface::{set_hash_script, url_hash};
pub(crate) use page_buttons::PageButtons;

pub(crate) enum ViewEvent {
    Blocked(Url),
    Failed(String),
    Page(String),
    Title(String),
}

pub(crate) struct PageView {
    host: PageframeHost<Window>,
    shown: bool,
    minimized: bool,
    cursor: (f64, f64),
    pending_cursor: Option<(f64, f64)>,
    buttons: PageButtons,
    primary: Option<Primary>,
    mods: Modifiers,
    icon: CursorIcon,
    busy: bool,
    drop: FileDrop,
    wake_at: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileDrop {
    Idle,
    Armed,
}

enum Primary {
    Mouse,
    Contact {
        id: u64,
        tap: Option<PhysicalPosition<f64>>,
    },
}

#[must_use]
pub(crate) fn named_key(key: &TaoKey<'_>) -> Key {
    match key {
        TaoKey::Character(text) => Key::Character((*text).to_owned()),
        TaoKey::Space => Key::Character(String::from(" ")),
        TaoKey::Super => Key::Named(NamedKey::Meta),
        TaoKey::Dead(_) => Key::Named(NamedKey::Dead),
        TaoKey::Unidentified(_) => Key::Named(NamedKey::Unidentified),
        other => Key::Named(
            format!("{other:?}")
                .parse()
                .unwrap_or(NamedKey::Unidentified),
        ),
    }
}

#[must_use]
pub(crate) fn key_code(code: KeyCode) -> Code {
    let name = match code {
        KeyCode::SuperLeft => String::from("MetaLeft"),
        KeyCode::SuperRight => String::from("MetaRight"),
        KeyCode::Unidentified(_) => return Code::Unidentified,
        other => format!("{other:?}"),
    };
    name.parse().unwrap_or(Code::Unidentified)
}

#[must_use]
pub(crate) fn key_location(location: KeyLocation) -> Location {
    match location {
        KeyLocation::Left => Location::Left,
        KeyLocation::Right => Location::Right,
        KeyLocation::Numpad => Location::Numpad,
        _ => Location::Standard,
    }
}

#[must_use]
pub(crate) fn modifiers(state: ModifiersState) -> Modifiers {
    let mut mods = Modifiers::empty();
    mods.set(Modifiers::SHIFT, state.shift_key());
    mods.set(Modifiers::CONTROL, state.control_key());
    mods.set(Modifiers::ALT, state.alt_key());
    mods.set(Modifiers::META, state.super_key());
    mods
}

#[must_use]
pub(crate) fn mouse_button(button: MouseButton) -> Option<MouseEventButton> {
    match button {
        MouseButton::Left => Some(MouseEventButton::Main),
        MouseButton::Right => Some(MouseEventButton::Secondary),
        MouseButton::Middle => Some(MouseEventButton::Auxiliary),
        MouseButton::Other(1) => Some(MouseEventButton::Fourth),
        MouseButton::Other(2) => Some(MouseEventButton::Fifth),
        _ => None,
    }
}

#[must_use]
pub(crate) fn wheel(delta: MouseScrollDelta) -> WheelDelta {
    match delta {
        MouseScrollDelta::LineDelta(delta_x, delta_y) => {
            WheelDelta::Lines(f64::from(delta_x), f64::from(delta_y))
        }
        MouseScrollDelta::PixelDelta(at) => WheelDelta::Pixels(at.x, at.y),
        _ => WheelDelta::Pixels(0.0, 0.0),
    }
}

#[must_use]
pub(crate) fn cursor(icon: Option<PageCursor>) -> CursorIcon {
    match icon {
        Some(PageCursor::Pointer) => CursorIcon::Hand,
        Some(PageCursor::Text) => CursorIcon::Text,
        Some(PageCursor::VerticalText) => CursorIcon::VerticalText,
        Some(PageCursor::Wait) => CursorIcon::Wait,
        Some(PageCursor::Progress) => CursorIcon::Progress,
        Some(PageCursor::Help) => CursorIcon::Help,
        Some(PageCursor::Crosshair) => CursorIcon::Crosshair,
        Some(PageCursor::Move) => CursorIcon::Move,
        Some(PageCursor::NotAllowed) => CursorIcon::NotAllowed,
        Some(PageCursor::NoDrop) => CursorIcon::NoDrop,
        Some(PageCursor::Grab) => CursorIcon::Grab,
        Some(PageCursor::Grabbing) => CursorIcon::Grabbing,
        Some(PageCursor::Copy) => CursorIcon::Copy,
        Some(PageCursor::Alias) => CursorIcon::Alias,
        Some(PageCursor::Cell) => CursorIcon::Cell,
        Some(PageCursor::ContextMenu) => CursorIcon::ContextMenu,
        Some(PageCursor::AllScroll) => CursorIcon::AllScroll,
        Some(PageCursor::ZoomIn) => CursorIcon::ZoomIn,
        Some(PageCursor::ZoomOut) => CursorIcon::ZoomOut,
        Some(PageCursor::EwResize) => CursorIcon::EwResize,
        Some(PageCursor::NsResize) => CursorIcon::NsResize,
        Some(PageCursor::ColResize) => CursorIcon::ColResize,
        Some(PageCursor::RowResize) => CursorIcon::RowResize,
        Some(PageCursor::NeResize) => CursorIcon::NeResize,
        Some(PageCursor::NwResize) => CursorIcon::NwResize,
        Some(PageCursor::SeResize) => CursorIcon::SeResize,
        Some(PageCursor::SwResize) => CursorIcon::SwResize,
        Some(PageCursor::NeswResize) => CursorIcon::NeswResize,
        Some(PageCursor::NwseResize) => CursorIcon::NwseResize,
        Some(PageCursor::EResize) => CursorIcon::EResize,
        Some(PageCursor::WResize) => CursorIcon::WResize,
        Some(PageCursor::NResize) => CursorIcon::NResize,
        Some(PageCursor::SResize) => CursorIcon::SResize,
        _ => CursorIcon::Default,
    }
}

fn key_event(event: &tao::event::KeyEvent, mods: Modifiers) -> HostInputEvent {
    let key = KeyEvent {
        key: named_key(&event.logical_key),
        code: key_code(event.physical_key),
        modifiers: mods,
        location: key_location(event.location),
        is_auto_repeating: event.repeat,
        is_composing: false,
        state: match event.state {
            ElementState::Released => KeyState::Released,
            _ => KeyState::Pressed,
        },
        text: event.text.map(Into::into),
    };
    match event.state {
        ElementState::Released => HostInputEvent::KeyUp(key),
        _ => HostInputEvent::KeyDown(key),
    }
}

impl PageView {
    pub(crate) fn open(
        window: &Arc<Window>,
        mut buttons: PageButtons,
        url: &str,
        wake: impl Fn() + Send + Sync + 'static,
        on_post: impl FnMut(&str) + 'static,
    ) -> Result<PageView, String> {
        let url =
            Url::parse(url).map_err(|err| format!("couldn't read the page address: {err}"))?;
        let size = window.inner_size();
        let scale = window.scale_factor();
        let config = HostConfig::url(url)
            .size(
                f64::from(size.width) / scale,
                f64::from(size.height) / scale,
            )
            .scale_factor(scale)
            .color_scheme(ColorScheme::Dark)
            .wake(wake);
        let mut host = PageframeHost::new(Arc::clone(window), config)
            .map_err(|err| format!("couldn't start Pageframe: {err}"))?;
        if !host.is_active() {
            return Err(String::from("the Pageframe GPU surface didn't start"));
        }
        host.session_mut().on_post_message(on_post);
        buttons.register(window);
        let mut view = PageView {
            host,
            shown: false,
            minimized: window.is_minimized(),
            cursor: (0.0, 0.0),
            pending_cursor: None,
            buttons,
            primary: None,
            mods: Modifiers::empty(),
            icon: CursorIcon::Default,
            busy: false,
            drop: FileDrop::Idle,
            wake_at: None,
        };
        view.sync_hidden();
        view.wake_at = view.host.next_wake();
        Ok(view)
    }

    #[must_use]
    pub(crate) fn show(&mut self) -> bool {
        if !self.host.resume() {
            self.shown = false;
            self.sync_hidden();
            return false;
        }
        self.shown = true;
        self.sync_hidden();
        self.host.request_redraw();
        self.host.window().request_redraw();
        true
    }

    pub(crate) fn hide(&mut self) {
        self.shown = false;
        self.pending_cursor = None;
        self.cancel_press();
        self.host.handle_input(HostInputEvent::PointerLeft);
        self.sync_hidden();
    }

    fn sync_hidden(&mut self) {
        self.host.set_hidden(!self.shown || self.minimized);
    }

    pub(crate) fn close(&mut self) {
        self.host
            .session_mut()
            .eval("window.dispatchEvent(new Event('pagehide'));");
        self.shown = false;
        self.sync_hidden();
    }

    fn track_minimized(&mut self, width: u32, height: u32) {
        self.minimized = width == 0 || height == 0 || self.host.window().is_minimized();
        self.sync_hidden();
    }

    pub(crate) fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        let icon = if busy {
            CursorIcon::Progress
        } else {
            self.icon
        };
        self.host.window().set_cursor_icon(icon);
    }

    pub(crate) fn set_hash(&mut self, hash: &str) {
        self.host.session_mut().eval(&set_hash_script(hash));
        self.host.window().request_redraw();
    }

    pub(crate) fn flush_input(&mut self) {
        if let Some((pos_x, pos_y)) = self.pending_cursor.take()
            && self.shown
            && self
                .host
                .handle_input(HostInputEvent::PointerMoved { x: pos_x, y: pos_y })
        {
            self.host.window().request_redraw();
        }
    }

    pub(crate) fn window_event(&mut self, event: &WindowEvent<'_>) {
        if let WindowEvent::CursorMoved { position, .. } = event {
            self.cursor = (position.x, position.y);
            if self.shown && !matches!(self.primary, Some(Primary::Contact { .. })) {
                self.pending_cursor = Some((position.x, position.y));
            }
            return;
        }
        self.flush_input();
        if matches!(event, WindowEvent::Focused(false)) {
            self.cancel_press();
        }
        let input = match event {
            WindowEvent::Resized(size) => {
                self.track_minimized(size.width, size.height);
                Some(HostInputEvent::Resized {
                    width: size.width,
                    height: size.height,
                })
            }
            WindowEvent::ScaleFactorChanged {
                scale_factor,
                new_inner_size,
            } => {
                self.host
                    .handle_input(HostInputEvent::ScaleFactorChanged(*scale_factor));
                Some(HostInputEvent::Resized {
                    width: new_inner_size.width,
                    height: new_inner_size.height,
                })
            }
            WindowEvent::ModifiersChanged(state) => {
                self.mods = modifiers(*state);
                Some(HostInputEvent::ModifiersChanged(self.mods))
            }
            other if self.shown => self.input(other),
            _ => None,
        };
        if let Some(input) = input
            && self.host.handle_input(input)
            && self.shown
        {
            self.host.window().request_redraw();
        }
    }

    fn cancel_press(&mut self) {
        if self.primary.take().is_some() {
            self.host.handle_input(HostInputEvent::PointerLeft);
            self.host.handle_input(HostInputEvent::PointerUp {
                x: -1.0,
                y: -1.0,
                button: MouseEventButton::Main,
            });
        }
    }

    fn contact(&mut self, touch: &Touch) -> Option<HostInputEvent> {
        let pos = touch.location;
        if self.primary.is_none() && touch.phase == TouchPhase::Started {
            self.primary = Some(Primary::Contact {
                id: touch.id,
                tap: Some(pos),
            });
            return Some(HostInputEvent::PointerDown {
                x: pos.x,
                y: pos.y,
                button: MouseEventButton::Main,
            });
        }
        let Some(Primary::Contact { id, tap }) = &mut self.primary else {
            return None;
        };
        if touch.id != *id {
            return None;
        }
        if tap.is_some_and(|start| {
            (pos.x - start.x).hypot(pos.y - start.y) > 5.0 * self.host.session().scale_factor()
        }) {
            *tap = None;
        }
        match touch.phase {
            TouchPhase::Moved if tap.is_none() => {
                Some(HostInputEvent::PointerMoved { x: pos.x, y: pos.y })
            }
            TouchPhase::Ended => {
                let pos = tap.unwrap_or(pos);
                self.primary = None;
                Some(HostInputEvent::PointerUp {
                    x: pos.x,
                    y: pos.y,
                    button: MouseEventButton::Main,
                })
            }
            TouchPhase::Cancelled => {
                self.cancel_press();
                Some(HostInputEvent::PointerLeft)
            }
            _ => None,
        }
    }

    fn input(&mut self, event: &WindowEvent<'_>) -> Option<HostInputEvent> {
        let (pos_x, pos_y) = self.cursor;
        match event {
            WindowEvent::Touch(touch) => self.contact(touch),
            WindowEvent::CursorLeft { .. }
                if matches!(self.primary, Some(Primary::Contact { .. })) =>
            {
                None
            }
            WindowEvent::CursorLeft { .. } => Some(HostInputEvent::PointerLeft),
            WindowEvent::MouseInput { state, button, .. } => {
                let (pos_x, pos_y) =
                    self.buttons
                        .position(self.host.window(), *button, *state, self.cursor)?;
                if matches!(self.primary, Some(Primary::Contact { .. })) {
                    return None;
                }
                self.cursor = (pos_x, pos_y);
                if *button == MouseButton::Left {
                    if *state == ElementState::Released && self.primary.is_none() {
                        return None;
                    }
                    self.primary = (*state == ElementState::Pressed).then_some(Primary::Mouse);
                }
                let button = mouse_button(*button)?;
                Some(match state {
                    ElementState::Released => HostInputEvent::PointerUp {
                        x: pos_x,
                        y: pos_y,
                        button,
                    },
                    _ => HostInputEvent::PointerDown {
                        x: pos_x,
                        y: pos_y,
                        button,
                    },
                })
            }
            WindowEvent::MouseWheel { delta, .. } => Some(HostInputEvent::Wheel(wheel(*delta))),
            WindowEvent::KeyboardInput { event, .. } => Some(key_event(event, self.mods)),
            WindowEvent::ReceivedImeText(text) => {
                Some(HostInputEvent::Ime(ImeEvent::Commit(text.clone())))
            }
            WindowEvent::Focused(focused) => Some(HostInputEvent::Focused(*focused)),
            WindowEvent::HoveredFile(_) => {
                self.drop = FileDrop::Armed;
                Some(HostInputEvent::FilesHovered { x: pos_x, y: pos_y })
            }
            WindowEvent::HoveredFileCancelled => {
                self.drop = FileDrop::Idle;
                Some(HostInputEvent::FilesHoverLeft)
            }
            WindowEvent::DroppedFile(path) => {
                let armed = std::mem::replace(&mut self.drop, FileDrop::Idle) == FileDrop::Armed;
                armed.then(|| HostInputEvent::FilesDropped {
                    x: pos_x,
                    y: pos_y,
                    paths: vec![path.clone()],
                })
            }
            _ => None,
        }
    }

    pub(crate) fn pump(&mut self, woken: bool) -> Vec<ViewEvent> {
        self.flush_input();
        if woken || self.wake_at.is_some_and(|at| at <= Instant::now()) {
            self.wake_at = None;
            if self.host.poll() && self.shown && !self.minimized {
                self.host.window().request_redraw();
            }
        }
        let mut out = Vec::new();
        for event in self.host.session_mut().take_events() {
            match event {
                HostEvent::CursorChanged(icon) if self.shown => {
                    self.icon = cursor(icon);
                    if !self.busy {
                        self.host.window().set_cursor_icon(self.icon);
                    }
                }
                HostEvent::ImeCursorArea {
                    x: ime_x, y: ime_y, ..
                } if self.shown => {
                    self.host
                        .window()
                        .set_ime_position(LogicalPosition::new(f64::from(ime_x), f64::from(ime_y)));
                }
                HostEvent::UrlChanged(url) => out.extend(url_hash(&url).map(ViewEvent::Page)),
                HostEvent::TitleChanged(title) => out.push(ViewEvent::Title(title)),
                HostEvent::NavigationBlocked(url) => out.push(ViewEvent::Blocked(url)),
                HostEvent::LoadFailed { url, reason } => {
                    out.push(ViewEvent::Failed(format!("{}: {reason}", url.path())));
                }
                HostEvent::CursorChanged(_)
                | HostEvent::ImeCursorArea { .. }
                | HostEvent::ClipboardRequested
                | HostEvent::ClipboardText(_)
                | HostEvent::Navigated(_)
                | HostEvent::ImeEnabled(_)
                | HostEvent::CloseRequested => {}
            }
        }
        self.wake_at = self.wake_at.into_iter().chain(self.host.next_wake()).min();
        out
    }

    #[must_use]
    pub(crate) fn next_wake(&self) -> Option<Instant> {
        self.wake_at
    }

    pub(crate) fn redraw(&mut self) {
        self.flush_input();
        if self.shown && !self.minimized {
            self.host.redraw();
        }
    }
}
