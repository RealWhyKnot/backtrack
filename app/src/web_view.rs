use std::sync::Arc;

use tao::event_loop::EventLoopProxy;
use tao::platform::windows::WindowExtWindows;
use tao::window::Window;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, FindWindowExW};
use windows::core::{PCWSTR, w};
use wry::{
    DragDropEvent, NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewExtWindows,
};

use super::{BACKGROUND, UserEvent, open_in_browser, same_origin};
use crate::surface::{Engine, page_message};
use crate::surfaces::{BuildWeb, WebFailure, WebPane};

fn build_webview(
    window: &Window,
    context: &mut WebContext,
    start_url: &str,
    drop_proxy: EventLoopProxy<UserEvent>,
    visible: bool,
) -> Result<WebView, WebFailure> {
    let base = start_url.to_string();
    let (red, green, blue) = BACKGROUND;
    let page_proxy = drop_proxy.clone();
    let title_proxy = drop_proxy.clone();
    WebViewBuilder::new_with_web_context(context)
        .with_url(start_url)
        .with_visible(visible)
        .with_background_color((red, green, blue, 255))
        .with_ipc_handler(move |request| {
            if let Some(hash) = page_message(request.body()) {
                let _ = page_proxy.send_event(UserEvent::Page {
                    from: Engine::Wry,
                    hash,
                });
            }
        })
        .with_document_title_changed_handler(move |title| {
            let _ = title_proxy.send_event(UserEvent::Title {
                from: Engine::Wry,
                title,
            });
        })
        .with_devtools(cfg!(debug_assertions))
        .with_navigation_handler(move |url| {
            if same_origin(&base, &url) || url == "about:blank" {
                return true;
            }
            open_in_browser(&url);
            false
        })
        .with_new_window_req_handler(|url, _| {
            open_in_browser(&url);
            NewWindowResponse::Deny
        })
        .with_drag_drop_handler(move |event| {
            if let DragDropEvent::Drop { paths, .. } = event
                && let Some(path) = paths.into_iter().next()
            {
                let _ = drop_proxy.send_event(UserEvent::Dropped(path));
            }
            true
        })
        .build(window)
        .map_err(|err| WebFailure::Broken(err.to_string()))
}

pub(super) struct WryPane {
    webview: WebView,
    _container: WebContainer,
}

impl WebPane for WryPane {
    fn set_visible(&self, visible: bool) {
        let _ = self.webview.set_visible(visible);
    }

    fn focus(&self) {
        let _ = self.webview.focus();
    }

    fn focus_parent(&self) {
        let _ = self.webview.focus_parent();
    }

    fn run_script(&self, script: &str) {
        let _ = self.webview.evaluate_script(script);
    }

    fn load_url(&self, url: &str) {
        let _ = self.webview.load_url(url);
    }
}

struct WebContainer(HWND);

fn webview_container(parent: isize) -> Option<HWND> {
    let parent = HWND(std::ptr::with_exposed_provenance_mut(
        parent.cast_unsigned(),
    ));
    // SAFETY: `parent` is the live editor window and the class name is a static wide literal.
    unsafe { FindWindowExW(Some(parent), None, w!("WRY_WEBVIEW"), PCWSTR::null()) }.ok()
}

impl Drop for WebContainer {
    fn drop(&mut self) {
        // SAFETY: wry created this child window on this thread and its webview has already closed.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

pub(super) fn web_runtime() -> Result<(), WebFailure> {
    wry::webview_version().map(drop).map_err(|err| {
        tracing::error!("WebView2 runtime not found: {err}");
        WebFailure::Missing
    })
}

pub(super) fn web_builder(
    window: &Arc<Window>,
    mut context: WebContext,
    proxy: EventLoopProxy<UserEvent>,
) -> BuildWeb<WryPane> {
    let window = Arc::clone(window);
    Box::new(move |url, visible| {
        web_runtime()?;
        match build_webview(&window, &mut context, url, proxy.clone(), visible) {
            Ok(webview) => Ok(WryPane {
                _container: WebContainer(HWND(webview.hwnd().0)),
                webview,
            }),
            Err(failure) => {
                drop(webview_container(window.hwnd()).map(WebContainer));
                Err(failure)
            }
        }
    })
}
