use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bt_core::ipc::{Command, Event, Page};
use bt_core::paths::AppPaths;
use bt_num::saturate;
use tao::dpi::{PhysicalPosition, PhysicalSize};
use tao::event::{Event as WindowEvent, WindowEvent as Win};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::{MonitorHandleExtWindows, WindowExtWindows};
use tao::window::{Icon, Theme, Window, WindowBuilder};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};
use wry::WebContext;

use crate::instance::{Claim, Instance, Names, claim};
use crate::launch::open_command;
use crate::page_view::{PageButtons, PageView};
use crate::pipe_client::{self, PipeLink};
use crate::pipe_server::PipeServer;
use crate::surface::{
    Engine, engine_at_start, engine_for, engine_url, page_message, split_hash, without_notices,
};
use crate::surfaces::Waits;
use crate::text;
use crate::window_state::{self, Area, SaveLater, WindowState};
use bt_core::art::{Mark, rgba};
use web_view::{WryPane, web_builder, web_runtime};

#[path = "web_view.rs"]
mod web_view;

pub const BACKGROUND: (u8, u8, u8) = (10, 12, 16);
const FORWARD_WAIT: Duration = Duration::from_secs(5);
const WEBVIEW_IDLE_GRACE: Duration = Duration::from_secs(30);
const WEBVIEW_REVEAL_WAIT: Duration = Duration::from_secs(2);

type Surfaces = crate::surfaces::Surfaces<WryPane, PageView>;

enum UserEvent {
    Recorder(Event),
    Command(Command),
    Dropped(PathBuf),
    Page { from: Engine, hash: String },
    Title { from: Engine, title: String },
    Wake(Arc<AtomicBool>),
    Stopped,
}

#[must_use]
pub fn same_origin(base: &str, url: &str) -> bool {
    let origin = |url_str: &str| -> Option<String> {
        let rest = url_str.split_once("://")?;
        let host = rest.1.split(['/', '?', '#']).next()?;
        Some(format!(
            "{}://{}",
            rest.0.to_ascii_lowercase(),
            host.to_ascii_lowercase()
        ))
    };
    match (origin(base), origin(url)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

fn is_web_link(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

pub(crate) fn open_in_browser(url: &str) {
    if !is_web_link(url) {
        tracing::warn!("blocked a link that isn't a web address: {url}");
        return;
    }
    // SAFETY: every string argument is a live HSTRING or static wide literal that outlives the call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn forward(names: &Names, page: Page, file: Option<PathBuf>) -> Result<(), String> {
    let command = open_command(page, file.map(|path| path.display().to_string()));
    crate::win::let_others_take_focus();
    pipe_client::send(&names.editor_pipe, &command, FORWARD_WAIT)
        .map_err(|err| text::editor_failed(&err.to_string()))
}

fn link_to_recorder(
    names: &Names,
    proxy: Option<EventLoopProxy<UserEvent>>,
) -> Result<Arc<PipeLink>, String> {
    let proxy = proxy.map(Mutex::new);
    let link = PipeLink::start(
        &names.recorder_pipe,
        Box::new(move |event| {
            if let Some(proxy) = &proxy {
                let _ = proxy
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .send_event(UserEvent::Recorder(event));
            }
        }),
    )?;
    Ok(Arc::new(link))
}

fn monitors(window: &Window) -> Vec<Area> {
    window
        .available_monitors()
        .map(|monitor| {
            work_area(HMONITOR(std::ptr::without_provenance_mut(
                monitor.hmonitor().cast_unsigned(),
            )))
            .unwrap_or(Area {
                left: monitor.position().x,
                top: monitor.position().y,
                width: monitor.size().width,
                height: monitor.size().height,
            })
        })
        .collect()
}

fn monitor_rects(monitor: HMONITOR) -> Option<(RECT, RECT)> {
    let mut info = MONITORINFO {
        cbSize: saturate::<u32, _>(std::mem::size_of::<MONITORINFO>()),
        ..Default::default()
    };
    // SAFETY: `info` is a writable MONITORINFO with cbSize set, and `monitor` came from MonitorFromPoint.
    unsafe { GetMonitorInfoW(monitor, &raw mut info) }
        .as_bool()
        .then_some((info.rcMonitor, info.rcWork))
}

fn area(rect: RECT) -> Option<Area> {
    let width = u32::try_from(rect.right.checked_sub(rect.left)?).ok()?;
    let height = u32::try_from(rect.bottom.checked_sub(rect.top)?).ok()?;
    (width > 0 && height > 0).then_some(Area {
        left: rect.left,
        top: rect.top,
        width,
        height,
    })
}

fn work_area(monitor: HMONITOR) -> Option<Area> {
    monitor_rects(monitor).and_then(|(_, work)| area(work))
}

struct Tracker {
    normal: Option<WindowState>,
}

impl Tracker {
    fn update(&mut self, window: &Window) {
        if window.is_maximized() || window.is_minimized() {
            return;
        }
        if let Ok(position) = window.outer_position() {
            let size = window.inner_size();
            self.normal = Some(WindowState {
                left: position.x,
                top: position.y,
                width: size.width,
                height: size.height,
                maximized: false,
            });
        }
    }

    fn finish(&self, window: &Window) -> Option<WindowState> {
        self.normal.map(|mut state| {
            state.maximized = window.is_maximized();
            state
        })
    }
}

fn open_event(page: Page, path: Option<&PathBuf>) -> Event {
    Event::Open {
        page,
        path: path.map(|file_path| file_path.to_string_lossy().into_owned()),
    }
}

fn command_pipe(names: &Names, proxy: EventLoopProxy<UserEvent>) -> Option<PipeServer> {
    let command_proxy = Mutex::new(proxy);
    PipeServer::start(
        &names.editor_pipe,
        Box::new(move |command| {
            let _ = command_proxy
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .send_event(UserEvent::Command(command));
        }),
    )
    .map_err(|err| tracing::warn!("window command pipe: {err}"))
    .ok()
}

fn open_window(
    event_loop: &tao::event_loop::EventLoop<UserEvent>,
    paths: &AppPaths,
) -> Result<Window, String> {
    let (red, green, blue) = BACKGROUND;
    let icon = Icon::from_rgba(rgba(Mark::App, 32), 32, 32).ok();
    let window = WindowBuilder::new()
        .with_title(text::WINDOW_TITLE)
        .with_window_icon(icon)
        .with_theme(Some(Theme::Dark))
        .with_background_color((red, green, blue, 255))
        .with_inner_size(tao::dpi::LogicalSize::new(
            window_state::DEFAULT_WIDTH,
            window_state::DEFAULT_HEIGHT,
        ))
        .with_min_inner_size(tao::dpi::LogicalSize::new(
            window_state::MIN_WIDTH,
            window_state::MIN_HEIGHT,
        ))
        .with_visible(false)
        .build(event_loop)
        .map_err(|err| text::ui_failed(&err.to_string()))?;
    if let Some(saved) = window_state::load(&paths.data)
        .and_then(|state| window_state::place(state, &monitors(&window)))
    {
        window.set_outer_position(PhysicalPosition::new(saved.left, saved.top));
        window.set_inner_size(PhysicalSize::new(saved.width, saved.height));
        window.set_maximized(saved.maximized);
    }
    Ok(window)
}

fn open_pages(
    window: &Arc<Window>,
    buttons: PageButtons,
    url: &str,
    proxy: &EventLoopProxy<UserEvent>,
) -> Option<PageView> {
    let wake = Mutex::new(proxy.clone());
    let wake_pending = Arc::new(AtomicBool::new(false));
    let posts = proxy.clone();
    PageView::open(
        window,
        buttons,
        url,
        move || {
            if !wake_pending.swap(true, Ordering::AcqRel) {
                let _ = wake
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .send_event(UserEvent::Wake(Arc::clone(&wake_pending)));
            }
        },
        move |text| {
            if let Some(hash) = page_message(text) {
                let _ = posts.send_event(UserEvent::Page {
                    from: Engine::Pageframe,
                    hash,
                });
            }
        },
    )
    .map_err(|err| tracing::warn!("Pageframe couldn't open, using WebView2: {err}"))
    .ok()
}

type Running = (bt_ui::Server, Option<PipeServer>, Arc<PipeLink>, Instance);

fn push(state: Option<&Running>, event: &Event) {
    if let Some((server, ..)) = state {
        server.push(event);
    }
}

fn surface_event(surfaces: Option<&mut Surfaces>, event: &WindowEvent<'_, UserEvent>) -> bool {
    let Some(surfaces) = surfaces else {
        return false;
    };
    match event {
        WindowEvent::WindowEvent { event, .. } => {
            surfaces.window_event(event);
        }
        WindowEvent::MainEventsCleared => surfaces.flush_input(),
        WindowEvent::RedrawRequested(_) => surfaces.redraw(),
        WindowEvent::UserEvent(UserEvent::Wake(pending)) => {
            pending.store(false, Ordering::Release);
            return true;
        }
        WindowEvent::UserEvent(UserEvent::Page { from, hash }) => surfaces.page(*from, hash),
        WindowEvent::UserEvent(UserEvent::Title { from, title }) => surfaces.title(*from, title),
        _ => {}
    }
    false
}

fn stop_all(running: Running) {
    let (server, commands, link, instance) = running;
    if let Some(commands) = commands {
        commands.stop();
    }
    server.stop();
    link.stop();
    drop(instance);
    tracing::info!("window closed");
}

fn open_surfaces(
    window: &Arc<Window>,
    buttons: PageButtons,
    context: WebContext,
    start_url: &str,
    library_url: &str,
    proxy: &EventLoopProxy<UserEvent>,
) -> Result<Surfaces, String> {
    let (_, start_hash) = split_hash(start_url);
    let pageframe_copy = engine_url(library_url, Engine::Pageframe, true);
    let pageframe_copy = match engine_for(start_hash) {
        Engine::Pageframe => pageframe_copy,
        Engine::Wry => without_notices(&pageframe_copy),
    };
    let pages = open_pages(window, buttons, &pageframe_copy, proxy);
    let surfaces = Surfaces::new(
        pages,
        start_hash,
        split_hash(library_url).0,
        web_builder(window, context, proxy.clone()),
        Waits {
            idle: WEBVIEW_IDLE_GRACE,
            reveal: WEBVIEW_REVEAL_WAIT,
        },
    )?;
    tracing::info!("window open on {:?}", surfaces.active());
    Ok(surfaces)
}

fn report_surface_problems(window: &Window, surfaces: &mut Surfaces) -> bool {
    if let Some(problem) = surfaces.take_problem() {
        crate::win::message_box_over(window.hwnd(), &problem, true);
    }
    surfaces.is_blank()
}

fn earliest(first: Option<Instant>, second: Option<Instant>) -> Option<Instant> {
    match (first, second) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (left, right) => left.or(right),
    }
}

fn command_target(
    command: Command,
    link: Option<&Arc<PipeLink>>,
) -> Option<(Page, Option<PathBuf>)> {
    match command {
        Command::OpenLibrary => Some((Page::Library, None)),
        Command::OpenSettings => Some((Page::Settings, None)),
        Command::OpenEditor { path } => Some((Page::Editor, Some(PathBuf::from(path)))),
        other => {
            if let Some(link) = link
                && let Err(err) = link.send_command(&other)
            {
                tracing::warn!("couldn't pass a command to the recorder: {err}");
            }
            None
        }
    }
}

fn stop_editor(
    running: Running,
    saved: Option<WindowState>,
    save_path: PathBuf,
    proxy: EventLoopProxy<UserEvent>,
) -> ControlFlow {
    match std::thread::Builder::new()
        .name(String::from("editor-shutdown"))
        .spawn(move || {
            if let Some(saved) = saved {
                window_state::save(&save_path, &saved);
            }
            stop_all(running);
            let _ = proxy.send_event(UserEvent::Stopped);
        }) {
        Ok(_) => ControlFlow::Wait,
        Err(error) => {
            tracing::error!("couldn't start the editor shutdown task: {error}");
            ControlFlow::Exit
        }
    }
}

fn is_cursor_only(event: &WindowEvent<'_, UserEvent>) -> bool {
    matches!(
        event,
        WindowEvent::WindowEvent {
            event: Win::CursorMoved { .. },
            ..
        }
    )
}

fn handle_loop_event(
    event: WindowEvent<'_, UserEvent>,
    window: &Window,
    state: Option<&Running>,
    tracker: &mut Tracker,
    save_later: &mut SaveLater,
) -> bool {
    match event {
        WindowEvent::WindowEvent { event, .. } => match event {
            Win::CloseRequested | Win::Destroyed => return true,
            Win::Moved(_) | Win::Resized(_) => {
                tracker.update(window);
                save_later.touch(Instant::now());
            }
            _ => {}
        },
        WindowEvent::UserEvent(UserEvent::Recorder(event)) => push(state, &event),
        WindowEvent::UserEvent(UserEvent::Dropped(path)) => {
            push(state, &open_event(Page::Editor, Some(&path)));
        }
        WindowEvent::UserEvent(UserEvent::Command(Command::Quit)) => return true,
        WindowEvent::UserEvent(UserEvent::Command(command)) => {
            let link = state.map(|(_, _, link, ..)| link);
            if let (Some((page, path)), Some((server, ..))) = (command_target(command, link), state)
            {
                server.push(&open_event(page, path.as_ref()));
                window.set_minimized(false);
                window.set_visible(true);
                window.set_focus();
            }
        }
        _ => {}
    }
    false
}

pub fn run_editor(
    paths: AppPaths,
    names: &Names,
    page: Page,
    file: Option<PathBuf>,
) -> Result<(), String> {
    let instance = match claim(&names.editor_mutex)? {
        Claim::First(instance) => instance,
        Claim::Taken => {
            tracing::info!("window already open, passing the request on");
            return forward(names, page, file);
        }
    };
    crate::win::set_app_id(crate::install::APP_USER_MODEL_ID);
    if engine_at_start(page) == Engine::Wry {
        web_runtime().map_err(|failure| failure.at_start())?;
    } else {
        pageframe::host::prewarm_gpu();
    }
    let mut builder = EventLoopBuilder::<UserEvent>::with_user_event();
    let buttons = PageButtons::listen(&mut builder);
    let event_loop = builder.build();
    let link = link_to_recorder(names, Some(event_loop.create_proxy()))?;
    let server = bt_ui::Server::start(bt_ui::UiOptions {
        paths: paths.clone(),
        link: Arc::<PipeLink>::clone(&link),
    })
    .map_err(|err| text::ui_failed(&err))?;
    let commands = command_pipe(names, event_loop.create_proxy());

    let window = Arc::new(open_window(&event_loop, &paths)?);
    let mut tracker = Tracker { normal: None };
    tracker.update(&window);

    let surfaces = open_surfaces(
        &window,
        buttons,
        WebContext::new(Some(paths.webview())),
        &server.url(page, file.as_ref()),
        &server.url(Page::Library, None),
        &event_loop.create_proxy(),
    )?;
    window.set_visible(true);

    let mut state = Some((server, commands, link, instance));
    let data_dir = paths.data;
    let mut surfaces = Some(surfaces);
    let mut save_later = SaveLater::default();
    let close_proxy = event_loop.create_proxy();
    event_loop.run(move |event, _, control_flow| {
        if state.is_none() {
            *control_flow = if matches!(event, WindowEvent::UserEvent(UserEvent::Stopped)) {
                ControlFlow::Exit
            } else {
                ControlFlow::Wait
            };
            return;
        }
        let cursor_only = is_cursor_only(&event);
        let woken = surface_event(surfaces.as_mut(), &event);
        let mut close = handle_loop_event(
            event,
            &window,
            state.as_ref(),
            &mut tracker,
            &mut save_later,
        );
        if !close
            && !cursor_only
            && let Some(surfaces) = &mut surfaces
        {
            surfaces.pump(woken, Instant::now());
            if let Some(title) = surfaces.take_title() {
                window.set_title(&title);
            }
            close = report_surface_problems(&window, surfaces);
        }
        if !close
            && save_later.due(Instant::now())
            && let Some(saved) = tracker.finish(&window)
        {
            window_state::save(&data_dir, &saved);
        }
        let wake = surfaces.as_ref().and_then(Surfaces::next_wake);
        *control_flow = match earliest(save_later.deadline(), wake) {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        };
        if close && let Some(running) = state.take() {
            let saved = tracker.finish(&window);
            window.set_visible(false);
            if let Some(surfaces) = surfaces.take() {
                surfaces.close();
            }
            *control_flow = stop_editor(running, saved, data_dir.clone(), close_proxy.clone());
        }
    })
}

pub fn run_server(paths: AppPaths, names: &Names, page: Page) -> Result<String, String> {
    let link = link_to_recorder(names, None)?;
    let server = bt_ui::Server::start(bt_ui::UiOptions {
        paths,
        link: Arc::<PipeLink>::clone(&link),
    })
    .map_err(|err| text::ui_failed(&err))?;
    let url = server.url(page, None);
    if !crate::win::print(&url) {
        server.stop();
        link.stop();
        return Err(text::SERVER_NEEDS_CONSOLE.to_string());
    }
    let mut sink = Vec::new();
    let _ = std::io::stdin().read_to_end(&mut sink);
    server.stop();
    link.stop();
    Ok(String::new())
}
